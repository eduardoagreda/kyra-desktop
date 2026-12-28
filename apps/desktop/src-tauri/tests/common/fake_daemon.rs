//! An in-process stand-in for `kyra-sessiond` that records every connection and frame it sees.
//! Like the real daemon it serves many request frames per connection and answers each in order.

use kyra_protocol::{read_frame, write_frame, Message, Request};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tempfile::TempDir;

#[derive(Debug, Clone, PartialEq)]
pub enum Seen {
    Opened(usize),
    Frame(usize, Request),
    Closed(usize),
}

/// How the fake treats `Input` frames.
#[derive(Clone, Copy, PartialEq)]
pub enum OnInput {
    Reply,
    /// Replies `Ok`, then closes that connection.
    ReplyThenClose,
    /// Closes the connection without replying, after reading the frame.
    CloseWithoutReply,
    /// Reads the frame and never replies, but keeps reading: a daemon stuck on a full PTY.
    NeverReply,
}

pub struct FakeDaemon {
    pub home: PathBuf,
    seen: Arc<Mutex<Vec<Seen>>>,
    /// Indexed by connection id; `None` once that connection's socket is fully closed.
    streams: Arc<Mutex<Vec<Option<UnixStream>>>>,
    on_input: Arc<Mutex<OnInput>>,
    /// One-shot: the next `Input` reply waits this long, like a daemon blocked writing to a busy PTY.
    reply_delay: Arc<Mutex<Option<Duration>>>,
    version_reply: Arc<Mutex<Message>>,
    _tmp: TempDir,
}

impl FakeDaemon {
    pub fn start() -> Self {
        let tmp = super::short_tmp();
        let home = tmp.path().join("h");
        std::fs::create_dir(&home).expect("home");
        let listener = UnixListener::bind(home.join("sessiond.sock")).expect("bind");
        let fake = FakeDaemon {
            home,
            seen: Arc::default(),
            streams: Arc::default(),
            on_input: Arc::new(Mutex::new(OnInput::Reply)),
            reply_delay: Arc::default(),
            version_reply: Arc::new(Mutex::new(Message::Ok)),
            _tmp: tmp,
        };
        fake.accept_on(listener);
        fake
    }

    /// Listens again on the socket path after `stop_listening`; connection ids keep counting up.
    pub fn rebind(&self) {
        let listener = UnixListener::bind(self.home.join("sessiond.sock")).expect("rebind");
        self.accept_on(listener);
    }

    fn accept_on(&self, listener: UnixListener) {
        let (seen, streams, on_input, reply_delay, version_reply) = (
            Arc::clone(&self.seen),
            Arc::clone(&self.streams),
            Arc::clone(&self.on_input),
            Arc::clone(&self.reply_delay),
            Arc::clone(&self.version_reply),
        );
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let conn = {
                    let mut all = streams.lock().unwrap();
                    all.push(Some(stream.try_clone().expect("clone")));
                    all.len() - 1
                };
                seen.lock().unwrap().push(Seen::Opened(conn));
                let (seen, streams, on_input, reply_delay, version_reply) = (
                    Arc::clone(&seen),
                    Arc::clone(&streams),
                    Arc::clone(&on_input),
                    Arc::clone(&reply_delay),
                    Arc::clone(&version_reply),
                );
                thread::spawn(move || {
                    serve(conn, stream, &seen, &on_input, &reply_delay, &version_reply);
                    // Drop the last fd so the client sees a closed socket, as with the real daemon.
                    streams.lock().unwrap()[conn] = None;
                    seen.lock().unwrap().push(Seen::Closed(conn));
                });
            }
        });
    }

    pub fn delay_next_input_reply(&self, delay: Duration) {
        *self.reply_delay.lock().unwrap() = Some(delay);
    }

    /// What every `Version` request gets from now on.
    pub fn set_version_reply(&self, reply: Message) {
        *self.version_reply.lock().unwrap() = reply;
    }

    pub fn set_on_input(&self, behavior: OnInput) {
        *self.on_input.lock().unwrap() = behavior;
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    /// Ids of connections that carried at least one `Input` frame.
    pub fn input_connections(&self) -> Vec<usize> {
        let mut conns: Vec<usize> = self
            .seen()
            .into_iter()
            .filter_map(|seen| match seen {
                Seen::Frame(conn, Request::Input { .. }) => Some(conn),
                _ => None,
            })
            .collect();
        conns.dedup();
        conns
    }

    /// Every `Input` payload, in the order the fake read them.
    pub fn inputs(&self) -> Vec<Vec<u8>> {
        self.seen()
            .into_iter()
            .filter_map(|seen| match seen {
                Seen::Frame(_, Request::Input { data, .. }) => Some(data.0),
                _ => None,
            })
            .collect()
    }

    pub fn closed(&self, conn: usize) -> bool {
        self.seen().contains(&Seen::Closed(conn))
    }

    /// Connections that closed without sending a single frame.
    pub fn silent_connections(&self) -> usize {
        let seen = self.seen();
        seen.iter()
            .filter(|s| match s {
                Seen::Closed(conn) => !seen
                    .iter()
                    .any(|other| matches!(other, Seen::Frame(c, _) if c == conn)),
                _ => false,
            })
            .count()
    }

    /// The connection that carried the first frame matching `pick`.
    pub fn connection_of(&self, pick: impl Fn(&Request) -> bool) -> Option<usize> {
        self.seen().into_iter().find_map(|seen| match seen {
            Seen::Frame(conn, request) if pick(&request) => Some(conn),
            _ => None,
        })
    }

    /// Shuts down one accepted connection, as the daemon does when it cuts a stream.
    pub fn close(&self, conn: usize) {
        if let Some(stream) = &self.streams.lock().unwrap()[conn] {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Shuts down every connection the fake has accepted (attach streams included).
    pub fn close_all(&self) {
        for stream in self.streams.lock().unwrap().iter().flatten() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Stops accepting: the socket file goes, so new connects fail.
    pub fn stop_listening(&self) {
        std::fs::remove_file(self.home.join("sessiond.sock")).expect("remove socket");
    }
}

fn serve(
    conn: usize,
    mut stream: UnixStream,
    seen: &Mutex<Vec<Seen>>,
    on_input: &Mutex<OnInput>,
    reply_delay: &Mutex<Option<Duration>>,
    version_reply: &Mutex<Message>,
) {
    while let Ok(request) = read_frame::<_, Request>(&mut stream) {
        let record = |request: &Request| {
            seen.lock()
                .unwrap()
                .push(Seen::Frame(conn, request.clone()))
        };
        let reply = match &request {
            Request::Attach { id } => Message::ReplayEnd { id: id.clone() },
            Request::List => Message::Sessions(vec![]),
            Request::Version => version_reply.lock().unwrap().clone(),
            Request::Input { .. } => {
                let behavior = *on_input.lock().unwrap();
                // Taken before sleeping so other connections never wait on this lock.
                let delay = reply_delay.lock().unwrap().take();
                if let Some(delay) = delay {
                    thread::sleep(delay);
                }
                // Recorded when applied: a delayed input reaches the "PTY" only after its delay.
                record(&request);
                if behavior == OnInput::NeverReply {
                    continue;
                }
                if behavior == OnInput::CloseWithoutReply
                    || write_frame(&mut stream, &Message::Ok).is_err()
                    || behavior == OnInput::ReplyThenClose
                {
                    break;
                }
                continue;
            }
            _ => Message::Ok,
        };
        record(&request);
        if write_frame(&mut stream, &reply).is_err() {
            break;
        }
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
}
