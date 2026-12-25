//! The private line between the running app and `branchfile --mcp`.
//!
//! The app listens on a loopback port only (127.0.0.1, never a network
//! address) and every request has to carry a random token that is made again
//! on each start and written to `bridge.json` in the user's own settings
//! folder. Nothing else can find or use the port. When the app is not running
//! the file is gone (or stale and refused) and callers get a plain message.
use crate::tools::{self, Host, Out, State};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

pub const NOT_RUNNING: &str =
    "Branchfile is not running. Open the Branchfile app, open a folder in it, then try again.";
const STALE: &str =
    "something else is using Branchfile's port (stale bridge.json); start Branchfile again";
const WRONG_TOKEN: &str = "wrong token: this is not the Branchfile that started this connection";
const FILE: &str = "bridge.json";
/// One request is one line; anything longer is refused.
const MAX_LINE: u64 = 256 * 1024;
const MAX_CLIENTS: usize = 8;
/// Loopback answers at once; Windows otherwise spends 2 s on a closed port.
const CONNECT: Duration = Duration::from_millis(500);
const UI_TIMEOUT: Duration = Duration::from_secs(10);

/// A question for the window; the answer goes back through `reply`.
pub enum Ask {
    State,
    Reveal(PathBuf),
    /// An agent asked for a tool; the window shows who asked last.
    Seen {
        tool: String,
        client: Option<String>,
    },
}
pub enum Answer {
    State(State),
    Done,
}
pub struct Job {
    pub ask: Ask,
    pub reply: mpsc::Sender<Result<Answer, String>>,
}

struct Channel(mpsc::Sender<Job>);
impl Channel {
    fn ask(&self, ask: Ask) -> Result<Answer, String> {
        let (reply, answer) = mpsc::channel();
        self.0
            .send(Job { ask, reply })
            .map_err(|_| "the Branchfile window is closing".to_owned())?;
        answer
            .recv_timeout(UI_TIMEOUT)
            .map_err(|_| "Branchfile did not answer in time".to_owned())?
    }
}
impl Host for Channel {
    fn state(&self) -> Result<State, String> {
        match self.ask(Ask::State)? {
            Answer::State(s) => Ok(s),
            Answer::Done => Err("unexpected answer".into()),
        }
    }
    fn reveal(&self, path: &Path) -> Result<(), String> {
        self.ask(Ask::Reveal(path.to_path_buf())).map(|_| ())
    }
}

pub fn random_token() -> io::Result<String> {
    let mut bytes = [0u8; 24];
    fill_random(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
#[cfg(windows)]
fn fill_random(bytes: &mut [u8]) -> io::Result<()> {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    // SAFETY: the buffer is valid for `len` bytes and no algorithm handle is
    // used with the system-preferred generator.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::other("no system random numbers"))
    }
}
#[cfg(not(windows))]
fn fill_random(bytes: &mut [u8]) -> io::Result<()> {
    fs::File::open("/dev/urandom")?.read_exact(bytes)
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

pub struct Bridge {
    dir: PathBuf,
    token: String,
    pub port: u16,
    stop: Arc<AtomicBool>,
}
impl Bridge {
    /// Starts listening. Requests for the window arrive on the returned receiver.
    pub fn start(dir: &Path) -> io::Result<(Self, mpsc::Receiver<Job>)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let token = random_token()?;
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let clients = Arc::new(AtomicUsize::new(0));
        let channel = Arc::new(Channel(tx));
        {
            let (token, stop) = (token.clone(), stop.clone());
            thread::Builder::new()
                .name("branchfile-bridge".into())
                .spawn(move || {
                    for stream in listener.incoming() {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        let Ok(stream) = stream else { continue };
                        if clients.fetch_add(1, Ordering::AcqRel) >= MAX_CLIENTS {
                            clients.fetch_sub(1, Ordering::AcqRel);
                            let _ = respond(&stream, &Err("too many requests at once".into()));
                            continue;
                        }
                        let (token, channel, done) =
                            (token.clone(), channel.clone(), clients.clone());
                        let spawned = thread::Builder::new()
                            .name("branchfile-request".into())
                            .spawn(move || {
                                let _ = serve(&stream, &token, channel.as_ref());
                                done.fetch_sub(1, Ordering::AcqRel);
                            });
                        if spawned.is_err() {
                            clients.fetch_sub(1, Ordering::AcqRel);
                        }
                    }
                })?;
        }
        let bridge = Self {
            dir: dir.to_path_buf(),
            token,
            port,
            stop,
        };
        bridge.publish()?;
        Ok((bridge, rx))
    }
    fn publish(&self) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let body = json!({ "port": self.port, "token": self.token, "pid": std::process::id() });
        let temp = self.dir.join(format!("{FILE}.tmp"));
        {
            let mut options = fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&temp)?;
            file.write_all(body.to_string().as_bytes())?;
        }
        fs::rename(temp, self.dir.join(FILE))
    }
    /// Whether agents are still sent here: a newer window takes over the file.
    pub fn current(&self) -> bool {
        fs::read_to_string(self.dir.join(FILE))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .is_some_and(|v| v["token"] == self.token.as_str())
    }
    /// Removes the discovery file (only if it is still ours) and stops listening.
    pub fn close(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if self.current() {
            let _ = fs::remove_file(self.dir.join(FILE));
        }
        // Wake the accept loop so the thread ends.
        let _ = TcpStream::connect_timeout(
            &SocketAddr::from((Ipv4Addr::LOCALHOST, self.port)),
            Duration::from_millis(200),
        );
    }
}

fn respond(mut stream: &TcpStream, result: &Result<Out, String>) -> io::Result<()> {
    let body = match result {
        Ok(out) => json!({ "ok": true, "text": out.text, "data": out.data }),
        Err(e) => json!({ "ok": false, "error": e }),
    };
    stream.write_all(format!("{body}\n").as_bytes())?;
    stream.flush()
}

/// Reads one request line, checks the token and runs the tool.
fn serve(stream: &TcpStream, token: &str, host: &Channel) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut line = String::new();
    BufReader::new(stream.take(MAX_LINE)).read_line(&mut line)?;
    let result = (|| {
        let request: Value =
            serde_json::from_str(line.trim()).map_err(|_| "malformed request".to_owned())?;
        if !request["token"].as_str().is_some_and(|t| same(t, token)) {
            return Err(WRONG_TOKEN.to_owned());
        }
        let name = request["tool"].as_str().ok_or("missing tool name")?;
        // The app's own checks that a window is there are not agent requests.
        if request["probe"] != true && [tools::SEARCH, tools::REVEAL, tools::STATE].contains(&name)
        {
            let _ = host.ask(Ask::Seen {
                tool: name.to_owned(),
                client: request["client"].as_str().map(str::to_owned),
            });
        }
        let cancel = AtomicBool::new(false);
        tools::run(host, name, &request["arguments"], &cancel)
    })();
    respond(stream, &result)
}

/// `None` when no window of ours answers: no discovery file, one left behind
/// by a crash, or its port now belongs to another program. Otherwise the folder
/// the window has open (if any), or why it cannot say just now.
pub fn probe(dir: &Path) -> Option<Result<Option<String>, String>> {
    // Longer than the app's own wait for its window, so a busy app still counts.
    let wait = UI_TIMEOUT + Duration::from_secs(2);
    match ask(
        dir,
        tools::STATE,
        &json!({}),
        wait,
        json!({ "probe": true }),
    ) {
        Ok(out) => Some(Ok(out.data["workspace"].as_str().map(str::to_owned))),
        Err(e)
            if [NOT_RUNNING, STALE, WRONG_TOKEN].contains(&e.as_str())
                || e.starts_with("could not reach Branchfile")
                || e.starts_with("Branchfile did not answer:") =>
        {
            None
        }
        Err(e) => Some(Err(e)),
    }
}

/// Asks the running app (found through the discovery file in `dir`) to run a tool.
/// `client` is the name the MCP client gave itself, if any.
pub fn call(
    dir: &Path,
    tool: &str,
    arguments: &Value,
    client: Option<&str>,
) -> Result<Out, String> {
    let extra = json!({ "client": client });
    ask(dir, tool, arguments, Duration::from_secs(60), extra)
}

fn ask(
    dir: &Path,
    tool: &str,
    arguments: &Value,
    wait: Duration,
    extra: Value,
) -> Result<Out, String> {
    let text = fs::read_to_string(dir.join(FILE)).map_err(|_| NOT_RUNNING.to_owned())?;
    let found: Value = serde_json::from_str(&text).map_err(|_| NOT_RUNNING.to_owned())?;
    let (Some(port), Some(token)) = (found["port"].as_u64(), found["token"].as_str()) else {
        return Err(NOT_RUNNING.into());
    };
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port as u16));
    let stream =
        TcpStream::connect_timeout(&address, CONNECT).map_err(|_| NOT_RUNNING.to_owned())?;
    stream.set_read_timeout(Some(wait)).ok();
    stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
    let mut request = json!({ "token": token, "tool": tool, "arguments": arguments });
    // A window from before these fields existed ignores them.
    if let (Some(request), Value::Object(extra)) = (request.as_object_mut(), extra) {
        request.extend(extra);
    }
    (&stream)
        .write_all(format!("{request}\n").as_bytes())
        .map_err(|e| format!("could not reach Branchfile: {e}"))?;
    let mut line = String::new();
    BufReader::new((&stream).take(8 * 1024 * 1024))
        .read_line(&mut line)
        .map_err(|e| format!("Branchfile did not answer: {e}"))?;
    let answer: Value = serde_json::from_str(line.trim()).map_err(|_| STALE.to_owned())?;
    if answer["ok"] == true {
        Ok(Out {
            text: answer["text"].as_str().unwrap_or_default().to_owned(),
            data: answer["data"].clone(),
        })
    } else {
        Err(answer["error"]
            .as_str()
            .unwrap_or("unknown error")
            .to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{REVEAL, SEARCH, STATE};

    /// A stand-in for the window: answers every question from `root`.
    type Seen = Arc<std::sync::Mutex<Vec<(String, Option<String>)>>>;
    fn window(
        rx: mpsc::Receiver<Job>,
        root: PathBuf,
        shown: Arc<std::sync::Mutex<Vec<PathBuf>>>,
        seen: Seen,
    ) {
        thread::spawn(move || {
            for job in rx {
                let answer = match job.ask {
                    Ask::State => Ok(Answer::State(State {
                        root: Some(root.clone()),
                        folder: Some(root.clone()),
                        page: "files",
                        direction: "around",
                        scheme: "classic",
                        ..Default::default()
                    })),
                    Ask::Reveal(p) => {
                        shown.lock().unwrap().push(p);
                        Ok(Answer::Done)
                    }
                    Ask::Seen { tool, client } => {
                        seen.lock().unwrap().push((tool, client));
                        Ok(Answer::Done)
                    }
                };
                let _ = job.reply.send(answer);
            }
        });
    }

    #[::core::prelude::v1::test]
    fn a_client_finds_the_app_asks_a_tool_and_the_window_is_told_to_show_it() {
        let data = tempfile::tempdir().unwrap();
        let files = tempfile::tempdir().unwrap();
        fs::write(files.path().join("plan-2026.md"), "x").unwrap();
        let (bridge, rx) = Bridge::start(data.path()).unwrap();
        let shown = Arc::default();
        let seen = Seen::default();
        window(
            rx,
            files.path().to_path_buf(),
            Arc::clone(&shown),
            Arc::clone(&seen),
        );
        // The app's own check is not an agent request.
        assert!(probe(data.path()).is_some());
        assert!(seen.lock().unwrap().is_empty());
        assert!(bridge.current());
        let query = json!({"query": "plan"});
        let out = call(data.path(), SEARCH, &query, Some("claude-code")).unwrap();
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            [(SEARCH.to_owned(), Some("claude-code".to_owned()))]
        );
        assert_eq!(out.data["returned"], 1);
        assert_eq!(
            shown.lock().unwrap().as_slice(),
            [files.path().join("plan-2026.md")]
        );
        let out = call(data.path(), STATE, &json!({}), None).unwrap();
        assert_eq!(
            out.data["workspace"],
            files.path().to_string_lossy().as_ref()
        );
        let e = call(data.path(), REVEAL, &json!({"path": "../escape"}), None).unwrap_err();
        assert!(e.contains("outside"), "{e}");
        assert!(call(data.path(), "delete_file", &json!({}), None).is_err());
        bridge.close();
        assert!(!data.path().join(FILE).exists());
        assert_eq!(
            call(data.path(), STATE, &json!({}), None).unwrap_err(),
            NOT_RUNNING
        );
    }

    #[::core::prelude::v1::test]
    fn the_port_is_loopback_only_and_wrong_tokens_are_refused() {
        let data = tempfile::tempdir().unwrap();
        let (bridge, rx) = Bridge::start(data.path()).unwrap();
        window(
            rx,
            data.path().to_path_buf(),
            Arc::default(),
            Seen::default(),
        );
        let found: Value =
            serde_json::from_str(&fs::read_to_string(data.path().join(FILE)).unwrap()).unwrap();
        assert_eq!(found["port"], bridge.port);
        let token = found["token"].as_str().unwrap();
        assert!(token.len() >= 32);
        let ask = |request: String| {
            let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, bridge.port)).unwrap();
            (&stream).write_all(request.as_bytes()).unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            serde_json::from_str::<Value>(&line).unwrap()
        };
        let no = ask(format!("{}\n", json!({"token": "guess", "tool": STATE})));
        assert_eq!(no["ok"], false);
        assert!(no["error"].as_str().unwrap().contains("token"));
        let no = ask(format!("{}\n", json!({"tool": STATE})));
        assert_eq!(no["ok"], false);
        let no = ask("not json\n".into());
        assert_eq!(no["ok"], false);
        let yes = ask(format!(
            "{}\n",
            json!({"token": token, "tool": STATE, "arguments": {}})
        ));
        assert_eq!(yes["ok"], true);
        // Each start makes a new token.
        assert_ne!(random_token().unwrap(), random_token().unwrap());
        bridge.close();
    }

    #[::core::prelude::v1::test]
    fn a_stale_or_missing_file_means_not_running() {
        let data = tempfile::tempdir().unwrap();
        assert_eq!(
            call(data.path(), STATE, &json!({}), None).unwrap_err(),
            NOT_RUNNING
        );
        // A port nobody listens on any more.
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        fs::write(
            data.path().join(FILE),
            json!({"port": free, "token": "t", "pid": 1}).to_string(),
        )
        .unwrap();
        assert_eq!(
            call(data.path(), STATE, &json!({}), None).unwrap_err(),
            NOT_RUNNING
        );
        fs::write(data.path().join(FILE), "garbage").unwrap();
        assert_eq!(
            call(data.path(), STATE, &json!({}), None).unwrap_err(),
            NOT_RUNNING
        );
    }

    #[::core::prelude::v1::test]
    fn tokens_compare_whole() {
        assert!(same("abc", "abc"));
        assert!(!same("abc", "abd"));
        assert!(!same("abc", "abcd"));
    }
}
