//! An in-process stand-in for `kyra-sessiond` that records every connection and frame it sees.
//! Like the real daemon it serves many request frames per connection and answers each in order.

use kyra_protocol::{read_frame, write_frame, Message, Request};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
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
}

pub struct FakeDaemon {
    pub home: PathBuf,
    seen: Arc<Mutex<Vec<Seen>>>,
    /// Indexed by connection id; `None` once that connection's socket is fully closed.
    streams: Arc<Mutex<Vec<Option<UnixStream>>>>,
    on_input: Arc<Mutex<OnInput>>,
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
            _tmp: tmp,
        };
        let (seen, streams, on_input) = (
            Arc::clone(&fake.seen),
            Arc::clone(&fake.streams),
            Arc::clone(&fake.on_input),
        );
        thread::spawn(move || {
            for (conn, stream) in listener.incoming().enumerate() {
                let Ok(stream) = stream else { return };
                seen.lock().unwrap().push(Seen::Opened(conn));
                streams
                    .lock()
                    .unwrap()
                    .push(Some(stream.try_clone().expect("clone")));
                let (seen, streams, on_input) = (
                    Arc::clone(&seen),
                    Arc::clone(&streams),
                    Arc::clone(&on_input),
                );
                thread::spawn(move || {
                    serve(conn, stream, &seen, &on_input);
                    // Drop the last fd so the client sees a closed socket, as with the real daemon.
                    streams.lock().unwrap()[conn] = None;
                    seen.lock().unwrap().push(Seen::Closed(conn));
                });
            }
        });
        fake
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

fn serve(conn: usize, mut stream: UnixStream, seen: &Mutex<Vec<Seen>>, on_input: &Mutex<OnInput>) {
    while let Ok(request) = read_frame::<_, Request>(&mut stream) {
        seen.lock()
            .unwrap()
            .push(Seen::Frame(conn, request.clone()));
        let reply = match request {
            Request::Attach { id } => Message::ReplayEnd { id },
            Request::List => Message::Sessions(vec![]),
            Request::Input { .. } => {
                let behavior = *on_input.lock().unwrap();
                if behavior == OnInput::CloseWithoutReply {
                    break;
                }
                if write_frame(&mut stream, &Message::Ok).is_err() {
                    break;
                }
                if behavior == OnInput::ReplyThenClose {
                    break;
                }
                continue;
            }
            _ => Message::Ok,
        };
        if write_frame(&mut stream, &reply).is_err() {
            break;
        }
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
}
