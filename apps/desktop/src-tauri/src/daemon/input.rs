//! A session's keystrokes on one long-lived connection, written by a single thread in queue order.
//! The connection has no timeouts: a reply is never abandoned, so the stream never desyncs and a later
//! input never needs a second connection that could overtake an earlier one. Only callers time out.

use super::client::connect;
use anyhow::{anyhow, bail, Context, Result};
use kyra_protocol::{read_frame, write_frame, Bytes, Message, Request, SessionId};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

struct Job {
    data: Vec<u8>,
    done: Sender<Result<()>>,
}

/// What the writer shares with the channel handles: a copy of the live connection, to unblock it on close.
#[derive(Default)]
struct Shared {
    closed: AtomicBool,
    stream: Mutex<Option<UnixStream>>,
}

impl Shared {
    fn stream(&self) -> MutexGuard<'_, Option<UnixStream>> {
        self.stream.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Dropped with the last channel handle: stops the writer even while it is blocked on a stuck daemon.
struct Closer(Arc<Shared>);

impl Drop for Closer {
    fn drop(&mut self) {
        self.0.closed.store(true, Ordering::SeqCst);
        if let Some(stream) = self.0.stream().as_ref() {
            // Fails only when the socket is already closed, which is the state we want.
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

/// Cheap to clone; the writer thread and its connection end when the last clone is dropped.
#[derive(Clone)]
pub struct InputChannel {
    jobs: Sender<Job>,
    timeout: Duration,
    _closer: Arc<Closer>,
}

/// The caller stopped waiting before the daemon confirmed an input. The input stays queued in order on
/// the same connection and is never sent again; only its confirmation is late.
#[derive(Debug)]
pub struct Unconfirmed(pub Duration);

impl std::fmt::Display for Unconfirmed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the session has not taken this input after {:?}; it is still queued and will not be sent again",
            self.0
        )
    }
}

impl std::error::Error for Unconfirmed {}

/// The daemon's answer to one queued input.
pub struct PendingInput {
    reply: Receiver<Result<()>>,
    timeout: Duration,
}

impl PendingInput {
    /// The daemon's reply, or `Unconfirmed` once the timeout passes; the input itself stays queued.
    pub fn wait(self) -> Result<()> {
        match self.reply.recv_timeout(self.timeout) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => Err(Unconfirmed(self.timeout).into()),
            Err(RecvTimeoutError::Disconnected) => Err(anyhow!("the input writer stopped")),
        }
    }
}

impl InputChannel {
    /// `timeout` bounds how long a caller waits for a confirmation, never the connection itself.
    pub(super) fn open(socket: PathBuf, id: SessionId, timeout: Duration) -> Result<Self> {
        let (jobs, queue) = mpsc::channel::<Job>();
        let shared = Arc::new(Shared::default());
        let writer = Arc::clone(&shared);
        thread::Builder::new()
            .name("kyra-input".into())
            .spawn(move || write_in_order(&socket, &id, &queue, &writer))
            .context("cannot start the input writer")?;
        Ok(Self {
            jobs,
            timeout,
            _closer: Arc::new(Closer(shared)),
        })
    }

    /// Queues `data` behind every earlier input; the reply arrives on the returned handle.
    pub fn enqueue(&self, data: Vec<u8>) -> Result<PendingInput> {
        let (done, reply) = mpsc::channel();
        self.jobs
            .send(Job { data, done })
            .map_err(|_| anyhow!("the input writer stopped"))?;
        Ok(PendingInput {
            reply,
            timeout: self.timeout,
        })
    }

    pub fn send(&self, data: Vec<u8>) -> Result<()> {
        self.enqueue(data)?.wait()
    }
}

fn write_in_order(socket: &Path, id: &SessionId, queue: &Receiver<Job>, shared: &Shared) {
    let mut conn = None;
    for job in queue {
        if shared.closed.load(Ordering::SeqCst) {
            return;
        }
        let request = Request::Input {
            id: id.clone(),
            data: Bytes(job.data),
        };
        let result = deliver(&mut conn, socket, &request, shared);
        // The caller may have stopped waiting; the input was still handled in order.
        let _ = job.done.send(result);
    }
}

/// A failed send never reached the PTY, so it is retried once on a new connection. A failed reply
/// read is not retried: the daemon may already have written the bytes, and a resend would type them twice.
fn deliver(
    conn: &mut Option<UnixStream>,
    socket: &Path,
    request: &Request,
    shared: &Shared,
) -> Result<()> {
    if let Err(first) = send(conn, socket, request, shared) {
        *conn = None;
        if let Err(second) = send(conn, socket, request, shared) {
            *conn = None;
            return Err(second.context(format!(
                "input connection broke ({first:#}); reopening it failed"
            )));
        }
    }
    let Some(stream) = conn.as_mut() else {
        bail!("no input connection after a successful send");
    };
    let reply = read_frame(stream);
    match reply {
        Ok(Message::Ok) => Ok(()),
        Ok(Message::Error { code, message }) => bail!("daemon error {code}: {message}"),
        Ok(other) => {
            *conn = None;
            bail!("unexpected daemon reply: {other:?}")
        }
        Err(error) => {
            *conn = None;
            Err(error).context("cannot read the input reply")
        }
    }
}

fn send(
    conn: &mut Option<UnixStream>,
    socket: &Path,
    request: &Request,
    shared: &Shared,
) -> Result<()> {
    let stream = match conn {
        Some(stream) => stream,
        None => conn.insert(open_connection(socket, shared)?),
    };
    write_frame(stream, request).context("cannot send the input")
}

/// A blocking connection whose copy is published, so closing the channel can always unblock it.
fn open_connection(socket: &Path, shared: &Shared) -> Result<UnixStream> {
    let stream = connect(socket)?;
    stream.set_read_timeout(None)?;
    stream.set_write_timeout(None)?;
    let mut published = shared.stream();
    *published = Some(
        stream
            .try_clone()
            .context("cannot clone the input connection")?,
    );
    // Checked under the lock `Closer` takes, so a close either sees this copy or is seen here.
    if shared.closed.load(Ordering::SeqCst) {
        bail!("the input channel is closed");
    }
    Ok(stream)
}
