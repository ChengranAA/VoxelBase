//! Sync client: a WebSocket connection on a background thread, exposed to
//! the (synchronous) UI through channels.

use std::sync::mpsc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message;
use vb_seg::StrokeOp;

use crate::protocol::{ClientMsg, PROTOCOL, PeerInfo, ServerMsg, StrokeWire, decode, encode};

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("connect: {0}")]
    Connect(String),
    #[error("server: {0}")]
    Server(String),
    #[error("timed out waiting for the server")]
    Timeout,
}

/// What the server told us when we joined.
#[derive(Debug, Clone)]
pub struct Welcome {
    /// Our author id for this session.
    pub author: u32,
    /// Every op so far, in the order the server received them.
    pub history: Vec<StrokeOp>,
    pub peers: Vec<PeerInfo>,
}

/// Something that happened on the server.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Op(StrokeOp),
    Cursor { author: u32, world: [f64; 3] },
    PeerJoined { author: u32, name: String },
    PeerLeft { author: u32 },
    Error(String),
    Disconnected(String),
}

pub struct SyncClient {
    out: tokio::sync::mpsc::UnboundedSender<ClientMsg>,
    events: mpsc::Receiver<Event>,
    pub author: u32,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl SyncClient {
    /// Connect to `url`, join `room` as `name`, and wait for the welcome.
    pub fn connect(
        url: &str,
        room: &str,
        name: &str,
        timeout: Duration,
    ) -> Result<(Self, Welcome), SyncError> {
        let (welcome_tx, welcome_rx) = mpsc::channel::<Result<Welcome, SyncError>>();
        let (event_tx, events) = mpsc::channel::<Event>();
        let (out, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<ClientMsg>();
        let (url, room, name) = (url.to_string(), room.to_string(), name.to_string());

        let thread = std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = welcome_tx.send(Err(SyncError::Connect(e.to_string())));
                    return;
                }
            };
            rt.block_on(async move {
                let (ws, _) = match tokio_tungstenite::connect_async(&url).await {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = welcome_tx.send(Err(SyncError::Connect(e.to_string())));
                        return;
                    }
                };
                let (mut sink, mut stream) = ws.split();
                let join = ClientMsg::Join { room, name, protocol: PROTOCOL };
                if let Err(e) = sink.send(Message::Binary(encode(&join).into())).await {
                    let _ = welcome_tx.send(Err(SyncError::Connect(e.to_string())));
                    return;
                }
                // Welcome.
                loop {
                    match stream.next().await {
                        Some(Ok(Message::Binary(b))) => match decode::<ServerMsg>(&b) {
                            Ok(ServerMsg::Welcome { author, history, peers }) => {
                                let history = history.iter().map(StrokeWire::decode).collect();
                                let _ = welcome_tx.send(Ok(Welcome { author, history, peers }));
                                break;
                            }
                            Ok(ServerMsg::Error(e)) => {
                                let _ = welcome_tx.send(Err(SyncError::Server(e)));
                                return;
                            }
                            _ => continue,
                        },
                        Some(Ok(_)) => continue,
                        Some(Err(e)) => {
                            let _ = welcome_tx.send(Err(SyncError::Connect(e.to_string())));
                            return;
                        }
                        None => {
                            let _ = welcome_tx.send(Err(SyncError::Connect("closed during join".into())));
                            return;
                        }
                    }
                }
                let reason = loop {
                    tokio::select! {
                        msg = out_rx.recv() => match msg {
                            Some(m) => if let Err(e) = sink.send(Message::Binary(encode(&m).into())).await {
                                break e.to_string();
                            },
                            None => {
                                let _ = sink.close().await;
                                break "client closed".to_string();
                            }
                        },
                        msg = stream.next() => match msg {
                            Some(Ok(Message::Binary(b))) => {
                                let ev = match decode::<ServerMsg>(&b) {
                                    Ok(ServerMsg::Op(w)) => Event::Op(w.decode()),
                                    Ok(ServerMsg::Cursor { author, world }) => Event::Cursor { author, world },
                                    Ok(ServerMsg::PeerJoined { author, name }) => Event::PeerJoined { author, name },
                                    Ok(ServerMsg::PeerLeft { author }) => Event::PeerLeft { author },
                                    Ok(ServerMsg::Error(e)) => Event::Error(e),
                                    Ok(ServerMsg::Welcome { .. }) => continue,
                                    Err(e) => Event::Error(format!("bad message: {e}")),
                                };
                                if event_tx.send(ev).is_err() {
                                    break "client dropped".to_string();
                                }
                            }
                            Some(Ok(Message::Close(_))) | None => break "server closed the connection".to_string(),
                            Some(Ok(_)) => {}
                            Some(Err(e)) => break e.to_string(),
                        },
                    }
                };
                let _ = event_tx.send(Event::Disconnected(reason));
            });
        });

        let welcome = match welcome_rx.recv_timeout(timeout) {
            Ok(r) => r?,
            Err(_) => return Err(SyncError::Timeout),
        };
        Ok((
            Self {
                out,
                events,
                author: welcome.author,
                thread: Some(thread),
            },
            welcome,
        ))
    }

    pub fn send_op(&self, op: &StrokeOp) {
        let _ = self.out.send(ClientMsg::Op(StrokeWire::encode(op)));
    }

    pub fn send_cursor(&self, world: [f64; 3]) {
        let _ = self.out.send(ClientMsg::Cursor { world });
    }

    /// Events received so far, without waiting.
    pub fn poll(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }

    /// Wait up to `timeout` for the next event.
    pub fn wait(&self, timeout: Duration) -> Option<Event> {
        self.events.recv_timeout(timeout).ok()
    }
}

impl Drop for SyncClient {
    fn drop(&mut self) {
        // Closing the outgoing channel makes the connection task close the socket.
        let (dead, _) = tokio::sync::mpsc::unbounded_channel();
        self.out = dead;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
