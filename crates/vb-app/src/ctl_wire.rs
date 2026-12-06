//! How `voxelbase ctl` reaches the running app (board Ctl 01 A, R1): a
//! Unix socket only this user can open (0600), one JSON line each way.
//!
//! The app side ([`Listener`]) accepts on a thread and hands each request
//! to the window through a channel, with a one-shot sender for the
//! answer; the window carries it out on its own thread (`perform`) and
//! answers when the screen has settled. The client side is [`send`].
//! Windows (named pipe) comes later: there [`Listener::start`] and
//! [`send`] say so.

use crate::ctl::CtlError;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::mpsc;

/// What the client sends.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Request {
    pub words: Vec<String>,
    /// The caller's working directory, for relative paths.
    #[serde(default)]
    pub cwd: Option<PathBuf>,
}

/// What the app answers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Response {
    /// Board Ctl 03 A: 0 done, 1 the command's words, 2 the app could
    /// not, 3 not open.
    pub code: u8,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json: Option<serde_json::Value>,
}

/// One request waiting for the window.
pub struct Pending {
    pub request: Request,
    pub reply: mpsc::Sender<Response>,
}

/// Where the socket lives: the user's runtime directory on Linux, the
/// per-user temporary directory on macOS. `VOXELBASE_CTL` overrides it
/// (tests, several apps at once).
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("VOXELBASE_CTL") {
        return PathBuf::from(p);
    }
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir).join("voxelbase-ctl.sock");
    }
    let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
    std::env::temp_dir().join(format!("voxelbase-ctl-{user}.sock"))
}

/// The app's end. Dropping it removes the socket.
pub struct Listener {
    path: PathBuf,
    pub rx: mpsc::Receiver<Pending>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(unix)]
impl Listener {
    /// Listen at `path`. Another live app there is an error; a socket
    /// left by one that crashed is replaced.
    pub fn start(path: PathBuf) -> std::io::Result<Listener> {
        use std::io::{BufRead, BufReader};
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::{UnixListener, UnixStream};
        if path.exists() {
            if UnixStream::connect(&path).is_ok() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AddrInUse,
                    "another VoxelBase already listens",
                ));
            }
            std::fs::remove_file(&path)?;
        }
        // The directory is the user's own on macOS ($TMPDIR) and Linux
        // ($XDG_RUNTIME_DIR); the socket itself is 0600 as well.
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        let (tx, rx) = mpsc::channel::<Pending>();
        std::thread::Builder::new().name("ctl".into()).spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let tx = tx.clone();
                // One thread per client: `watch` and `wait` stay open.
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(match stream.try_clone() {
                        Ok(s) => s,
                        Err(_) => return,
                    });
                    let mut out = stream;
                    let mut line = String::new();
                    while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
                        let request = serde_json::from_str::<Request>(&line);
                        line.clear();
                        let request = match request {
                            Ok(r) => r,
                            Err(e) => {
                                let bad = Response { code: 1, text: format!("bad request: {e}"), json: None };
                                if write(&mut out, &bad).is_err() {
                                    return;
                                }
                                continue;
                            }
                        };
                        let (rtx, rrx) = mpsc::channel();
                        if tx.send(Pending { request, reply: rtx }).is_err() {
                            return;
                        }
                        // `watch` answers many times: every answer but the
                        // last carries `"more": true` in its JSON.
                        let mut finished = false;
                        for r in rrx.iter() {
                            if write(&mut out, &r).is_err() {
                                return;
                            }
                            if !more(&r) {
                                finished = true;
                                break;
                            }
                        }
                        if !finished {
                            let dropped = Response { code: 2, text: "the app dropped the request".into(), json: None };
                            if write(&mut out, &dropped).is_err() {
                                return;
                            }
                        }
                    }
                });
            }
        })?;
        Ok(Listener { path, rx })
    }
}

/// Whether more answers follow this one (`watch`).
pub fn more(r: &Response) -> bool {
    r.json.as_ref().and_then(|j| j.get("more")).is_some_and(|m| m == true)
}

#[cfg(unix)]
fn write(out: &mut impl std::io::Write, r: &Response) -> std::io::Result<()> {
    let mut s = serde_json::to_string(r).unwrap_or_default();
    s.push('\n');
    out.write_all(s.as_bytes())
}

#[cfg(not(unix))]
impl Listener {
    pub fn start(_path: PathBuf) -> std::io::Result<Listener> {
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "command-line control needs macOS or Linux for now"))
    }
}

/// The client's end: send one line of words, read every answer (one, or a
/// stream for `watch`), calling `each` on it. The last answer is returned.
#[cfg(unix)]
pub fn send(path: &std::path::Path, words: Vec<String>, mut each: impl FnMut(&Response)) -> Result<Response, CtlError> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    let mut stream = UnixStream::connect(path).map_err(|_| CtlError::NotOpen)?;
    let cwd = std::env::current_dir().ok();
    let mut s = serde_json::to_string(&Request { words, cwd }).unwrap_or_default();
    s.push('\n');
    stream.write_all(s.as_bytes()).map_err(|_| CtlError::NotOpen)?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).map_err(|_| CtlError::NotOpen)? == 0 {
            return Err(CtlError::failed("App 中途关了", "The app closed the connection"));
        }
        let r: Response = serde_json::from_str(&line)
            .map_err(|e| CtlError::failed(format!("App 的回答读不懂：{e}"), format!("Could not read the app's answer: {e}")))?;
        each(&r);
        if !more(&r) {
            return Ok(r);
        }
    }
}

#[cfg(not(unix))]
pub fn send(_path: &std::path::Path, _words: Vec<String>, _each: impl FnMut(&Response)) -> Result<Response, CtlError> {
    Err(CtlError::NotOpen)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_request_and_its_answer() {
        let dir = std::env::temp_dir().join(format!("vb-ctl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.sock");
        let l = Listener::start(path.clone()).unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let app = std::thread::spawn(move || {
            let p = l.rx.recv().unwrap();
            p.reply.send(Response { code: 0, text: p.request.words.join("+"), json: None }).unwrap();
            l
        });
        let r = send(&path, vec!["layout".into(), "single".into()], |_| {}).unwrap();
        assert_eq!(r.text, "layout+single");
        drop(app.join().unwrap());
        assert!(!path.exists());
        assert_eq!(send(&path, vec![], |_| {}).unwrap_err(), CtlError::NotOpen);
    }
}
