//! A session's keystrokes on one long-lived connection, written by a single thread in queue order.

use super::client::connect;
use anyhow::{anyhow, bail, Context, Result};
use kyra_protocol::{read_frame, write_frame, Bytes, Message, Request, SessionId};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

struct Job {
    data: Vec<u8>,
    done: Sender<Result<()>>,
}

/// Cheap to clone; the writer thread and its connection end when the last clone is dropped.
#[derive(Clone)]
pub struct InputChannel {
    jobs: Sender<Job>,
}

/// The daemon's answer to one queued input.
pub struct PendingInput(Receiver<Result<()>>);

impl PendingInput {
    pub fn wait(self) -> Result<()> {
        self.0
            .recv()
            .map_err(|_| anyhow!("the input writer stopped"))?
    }
}

impl InputChannel {
    pub(super) fn open(socket: PathBuf, id: SessionId) -> Result<Self> {
        let (jobs, queue) = mpsc::channel::<Job>();
        thread::Builder::new()
            .name("kyra-input".into())
            .spawn(move || write_in_order(&socket, &id, &queue))
            .context("cannot start the input writer")?;
        Ok(Self { jobs })
    }

    /// Queues `data` behind every earlier input; the reply arrives on the returned handle.
    pub fn enqueue(&self, data: Vec<u8>) -> Result<PendingInput> {
        let (done, reply) = mpsc::channel();
        self.jobs
            .send(Job { data, done })
            .map_err(|_| anyhow!("the input writer stopped"))?;
        Ok(PendingInput(reply))
    }

    pub fn send(&self, data: Vec<u8>) -> Result<()> {
        self.enqueue(data)?.wait()
    }
}

fn write_in_order(socket: &Path, id: &SessionId, queue: &Receiver<Job>) {
    let mut conn = None;
    for job in queue {
        let request = Request::Input {
            id: id.clone(),
            data: Bytes(job.data),
        };
        let result = deliver(&mut conn, socket, &request);
        // The caller may have stopped waiting; the input was still handled in order.
        let _ = job.done.send(result);
    }
}

/// A failed send never reached the PTY, so it is retried once on a new connection. A failed reply
/// read is not retried: the daemon may already have written the bytes, and a resend would type them twice.
fn deliver(conn: &mut Option<UnixStream>, socket: &Path, request: &Request) -> Result<()> {
    if let Err(first) = send(conn, socket, request) {
        *conn = None;
        if let Err(second) = send(conn, socket, request) {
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

fn send(conn: &mut Option<UnixStream>, socket: &Path, request: &Request) -> Result<()> {
    let stream = match conn {
        Some(stream) => stream,
        None => conn.insert(connect(socket)?),
    };
    write_frame(stream, request).context("cannot send the input")
}
