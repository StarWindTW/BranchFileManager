//! Opening the app for `branchfile --mcp` when a find or reveal call needs it.
//!
//! The only thing this can start is Branchfile itself (`current_exe`) with the
//! fixed flag [`OPEN_LAST`]. Nothing an agent sends reaches the command line,
//! and the app, not the agent, decides which folder to open.
use crate::{bridge, tools};
use serde_json::{Value, json};
use std::{
    fs::{self, File, TryLockError},
    io,
    path::Path,
    thread,
    time::{Duration, Instant, SystemTime},
};

/// Tells the app to reopen the folder that was used last.
pub const OPEN_LAST: &str = "--open-last";
/// How long a call waits for a new window before giving up.
pub const START_LIMIT: Duration = Duration::from_secs(30);
/// Held while a window is being opened, so that two agents open only one.
const LOCK: &str = "launch.lock";
const POLL: Duration = Duration::from_millis(100);

/// The process that was just started.
pub trait Started {
    /// `Some` once it has ended, with its exit code if there is one.
    fn exited(&mut self) -> Option<Option<i32>>;
    /// Ends a window that never became usable.
    fn stop(&mut self);
}
pub trait Starter {
    fn start(&self) -> io::Result<Box<dyn Started>>;
}

/// Runs a tool, opening the app first when the tool is one that shows files.
pub fn call(
    data: &Path,
    starter: &dyn Starter,
    limit: Duration,
    name: &str,
    arguments: &Value,
    client: Option<&str>,
) -> Result<tools::Out, String> {
    let opens = matches!(name, tools::SEARCH | tools::REVEAL);
    if !(opens || name == tools::STATE) || bridge::probe(data).is_some() {
        return bridge::call(data, name, arguments, client);
    }
    if !opens {
        return Ok(closed_state(SystemTime::now()));
    }
    let opened = ensure_running(data, starter, limit)?;
    if opened.started && opened.folder.is_none() {
        return Err("Branchfile was not running, so it was opened on its home page: there is no last-used folder, or that folder no longer exists. Ask the user to pick a folder in the Branchfile window, then try again. Do not guess a folder.".into());
    }
    let mut out = bridge::call(data, name, arguments, client)?;
    if opened.started {
        let folder = opened.folder.unwrap_or_default();
        out.text = format!(
            "Branchfile was not running, so it was opened with the last-used folder {folder}.\n{}",
            out.text
        );
        if let Some(data) = out.data.as_object_mut() {
            data.insert("started_app".into(), true.into());
        }
    }
    Ok(out)
}

fn closed_state(now: SystemTime) -> tools::Out {
    let local = crate::finder::format_time(now);
    tools::Out {
        text: format!(
            "Branchfile is not running. Calling search_files or reveal_file will open it with the folder used last. Now: {local}."
        ),
        data: json!({
            "app": "Branchfile",
            "running": false,
            "now_utc": crate::finder::format_utc(now),
            "now_utc_plus_8": local,
        }),
    }
}

#[derive(Debug)]
pub struct Opened {
    /// This call opened the window.
    pub started: bool,
    /// The folder the window has open, if any.
    pub folder: Option<String>,
}

/// Returns once a window answers, starting one if none does.
pub fn ensure_running(
    data: &Path,
    starter: &dyn Starter,
    limit: Duration,
) -> Result<Opened, String> {
    let deadline = Instant::now() + limit;
    let late = || {
        format!(
            "Branchfile did not start within {} seconds. Ask the user to open it by hand, then try again.",
            limit.as_secs()
        )
    };
    let failed = |e: io::Error| format!("Branchfile could not be started: {e}");
    fs::create_dir_all(data).map_err(failed)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data.join(LOCK))
        .map_err(failed)?;
    // Released when `lock` is dropped, also if this process dies.
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => thread::sleep(POLL),
            Err(TryLockError::WouldBlock) => return Err(late()),
            Err(TryLockError::Error(e)) => return Err(failed(e)),
        }
    }
    // Someone else may have opened it while we waited.
    if let Some(answer) = bridge::probe(data) {
        return Ok(Opened {
            started: false,
            folder: answer?,
        });
    }
    let mut app = starter.start().map_err(failed)?;
    loop {
        if let Some(Ok(folder)) = bridge::probe(data) {
            return Ok(Opened {
                started: true,
                folder,
            });
        }
        if let Some(code) = app.exited() {
            let code = code.map_or_else(|| "unknown".into(), |c| c.to_string());
            return Err(format!(
                "Branchfile closed right after starting (exit code {code}). Ask the user to open it by hand."
            ));
        }
        if Instant::now() >= deadline {
            // Left running, it would show up late next to a second window.
            app.stop();
            return Err(late());
        }
        thread::sleep(POLL);
    }
}

/// Starts this same executable as the desktop app.
pub struct ThisExe;

#[cfg(windows)]
mod os {
    use super::{OPEN_LAST, Started, Starter, ThisExe};
    use std::{io, os::windows::ffi::OsStrExt, ptr::null};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
        System::Threading::*,
    };

    struct Process(HANDLE);
    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: the handle came from CreateProcessW and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }
    impl Started for Process {
        fn exited(&mut self) -> Option<Option<i32>> {
            // SAFETY: the handle is open for as long as `self` lives.
            unsafe {
                if WaitForSingleObject(self.0, 0) != WAIT_OBJECT_0 {
                    return None;
                }
                let mut code = 0;
                Some((GetExitCodeProcess(self.0, &mut code) != 0).then_some(code as i32))
            }
        }
        fn stop(&mut self) {
            // SAFETY: as above; this is the process we started ourselves.
            unsafe { TerminateProcess(self.0, 1) };
        }
    }

    impl Starter for ThisExe {
        /// Not `std::process::Command`: that hands every inheritable handle to
        /// the child, including the agent's pipe to this server, which would
        /// then stay open for as long as the window does.
        fn start(&self) -> io::Result<Box<dyn Started>> {
            let exe = std::env::current_exe()?;
            let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
            let program = wide(exe.as_os_str());
            // Not the agent's working directory, which the window would keep busy.
            let folder = exe.parent().map(|p| wide(p.as_os_str()));
            let mut line = std::ffi::OsString::from("\"");
            line.push(&exe);
            line.push(format!("\" {OPEN_LAST}"));
            let mut line = wide(&line);
            let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
            // Leave the agent's job object so that the window outlives the
            // agent. A job may forbid that; then start inside it.
            let mut create = |flags| {
                let startup = STARTUPINFOW {
                    cb: size_of::<STARTUPINFOW>() as u32,
                    ..Default::default()
                };
                let mut made = PROCESS_INFORMATION::default();
                // SAFETY: all strings are NUL-terminated and outlive the call,
                // `line` is writable, and no handles are inherited.
                let ok = unsafe {
                    CreateProcessW(
                        program.as_ptr(),
                        line.as_mut_ptr(),
                        null(),
                        null(),
                        0,
                        flags,
                        null(),
                        folder.as_ref().map_or(null(), |f| f.as_ptr()),
                        &startup,
                        &mut made,
                    )
                };
                if ok == 0 {
                    return Err(io::Error::last_os_error());
                }
                // SAFETY: the thread handle is not needed.
                unsafe { CloseHandle(made.hThread) };
                Ok(Box::new(Process(made.hProcess)) as Box<dyn Started>)
            };
            create(flags | CREATE_BREAKAWAY_FROM_JOB).or_else(|_| create(flags))
        }
    }
}

#[cfg(not(windows))]
mod os {
    use super::{OPEN_LAST, Started, Starter, ThisExe};
    use std::{
        io,
        os::unix::process::CommandExt,
        process::{Child, Command, Stdio},
    };

    impl Started for Child {
        fn exited(&mut self) -> Option<Option<i32>> {
            self.try_wait().ok().flatten().map(|s| s.code())
        }
        fn stop(&mut self) {
            let _ = self.kill();
            let _ = self.wait();
        }
    }
    impl Starter for ThisExe {
        fn start(&self) -> io::Result<Box<dyn Started>> {
            let child = Command::new(std::env::current_exe()?)
                .arg(OPEN_LAST)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn()?;
            Ok(Box::new(child))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{Answer, Ask, Bridge};
    use std::{
        net::{Ipv4Addr, TcpListener},
        path::PathBuf,
        sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
        },
    };

    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Opens,
        Dies,
        Hangs,
        Refuses,
    }
    /// A stand-in for starting the app: it serves a bridge from this process.
    struct Fake {
        mode: Mode,
        data: PathBuf,
        root: Option<PathBuf>,
        starts: AtomicUsize,
        stopped: Arc<AtomicUsize>,
        windows: Mutex<Vec<Bridge>>,
    }
    struct FakeProcess(Mode, Arc<AtomicUsize>);
    impl Started for FakeProcess {
        fn exited(&mut self) -> Option<Option<i32>> {
            (self.0 == Mode::Dies).then_some(Some(3))
        }
        fn stop(&mut self) {
            self.1.fetch_add(1, Ordering::SeqCst);
        }
    }
    impl Fake {
        fn new(mode: Mode, data: &Path, root: Option<&Path>) -> Self {
            Self {
                mode,
                data: data.to_path_buf(),
                root: root.map(Path::to_path_buf),
                starts: Default::default(),
                stopped: Default::default(),
                windows: Default::default(),
            }
        }
        fn starts(&self) -> usize {
            self.starts.load(Ordering::SeqCst)
        }
        fn open(&self) {
            let (bridge, jobs) = Bridge::start(&self.data).unwrap();
            let root = self.root.clone();
            thread::spawn(move || {
                for job in jobs {
                    let answer = match job.ask {
                        Ask::State => Answer::State(tools::State {
                            root: root.clone(),
                            folder: root.clone(),
                            ..Default::default()
                        }),
                        Ask::Reveal(_) | Ask::Seen { .. } => Answer::Done,
                    };
                    let _ = job.reply.send(Ok(answer));
                }
            });
            self.windows.lock().unwrap().push(bridge);
        }
    }
    impl Drop for Fake {
        fn drop(&mut self) {
            for window in self.windows.lock().unwrap().iter() {
                window.close();
            }
        }
    }
    impl Starter for Fake {
        fn start(&self) -> io::Result<Box<dyn Started>> {
            self.starts.fetch_add(1, Ordering::SeqCst);
            match self.mode {
                Mode::Refuses => return Err(io::Error::other("no such program")),
                Mode::Opens => {
                    // A real window needs a moment.
                    thread::sleep(Duration::from_millis(150));
                    self.open();
                }
                Mode::Dies | Mode::Hangs => {}
            }
            Ok(Box::new(FakeProcess(self.mode, self.stopped.clone())))
        }
    }

    const LIMIT: Duration = Duration::from_secs(10);
    fn files() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("plan.md"), "x").unwrap();
        dir
    }
    fn search(data: &Path, app: &Fake) -> Result<tools::Out, String> {
        let query = json!({"query": "plan"});
        call(data, app, LIMIT, tools::SEARCH, &query, None)
    }

    #[::core::prelude::v1::test]
    fn a_search_opens_a_closed_app_once_and_then_reuses_it() {
        let (data, root) = (tempfile::tempdir().unwrap(), files());
        let app = Fake::new(Mode::Opens, data.path(), Some(root.path()));
        let out = search(data.path(), &app).unwrap();
        assert!(out.text.starts_with("Branchfile was not running"));
        assert_eq!(out.data["started_app"], true);
        assert_eq!(out.data["returned"], 1);
        let out = search(data.path(), &app).unwrap();
        assert_eq!(out.data["started_app"], Value::Null);
        assert_eq!(app.starts(), 1);
    }

    #[::core::prelude::v1::test]
    fn reveal_opens_the_app_too() {
        let (data, root) = (tempfile::tempdir().unwrap(), files());
        let app = Fake::new(Mode::Opens, data.path(), Some(root.path()));
        let arguments = json!({"path": "plan.md"});
        let out = call(data.path(), &app, LIMIT, tools::REVEAL, &arguments, None).unwrap();
        assert_eq!(out.data["started_app"], true);
        assert_eq!(app.starts(), 1);
    }

    #[::core::prelude::v1::test]
    fn state_and_unknown_tools_never_open_a_window() {
        let data = tempfile::tempdir().unwrap();
        let app = Fake::new(Mode::Opens, data.path(), None);
        let out = call(data.path(), &app, LIMIT, tools::STATE, &json!({}), None).unwrap();
        assert_eq!(out.data["running"], false);
        assert!(out.text.contains("not running") && out.text.contains("search_files"));
        assert!(call(data.path(), &app, LIMIT, "delete_file", &json!({}), None).is_err());
        assert_eq!(app.starts(), 0);
    }

    #[::core::prelude::v1::test]
    fn two_agents_at_once_open_one_window() {
        let (data, root) = (tempfile::tempdir().unwrap(), files());
        let app = Fake::new(Mode::Opens, data.path(), Some(root.path()));
        thread::scope(|scope| {
            let calls: Vec<_> = (0..4)
                .map(|_| scope.spawn(|| search(data.path(), &app)))
                .collect();
            for c in calls {
                assert_eq!(c.join().unwrap().unwrap().data["returned"], 1);
            }
        });
        assert_eq!(app.starts(), 1);
    }

    #[::core::prelude::v1::test]
    fn a_stale_file_from_a_crash_does_not_count_as_running() {
        let (data, root) = (tempfile::tempdir().unwrap(), files());
        // The port is now used by something that says nothing sensible.
        let other = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = other.local_addr().unwrap().port();
        thread::spawn(move || {
            for stream in other.incoming() {
                let Ok(mut stream) = stream else { break };
                let _ = io::Write::write_all(&mut stream, b"HTTP/1.1 400 Bad Request\r\n");
            }
        });
        let stale = json!({"port": port, "token": "old", "pid": 1}).to_string();
        fs::write(data.path().join("bridge.json"), stale).unwrap();
        let app = Fake::new(Mode::Opens, data.path(), Some(root.path()));
        assert_eq!(search(data.path(), &app).unwrap().data["returned"], 1);
        assert_eq!(app.starts(), 1);
    }

    #[::core::prelude::v1::test]
    fn a_window_without_a_folder_asks_the_user_and_is_not_opened_twice() {
        let data = tempfile::tempdir().unwrap();
        let app = Fake::new(Mode::Opens, data.path(), None);
        let e = search(data.path(), &app).unwrap_err();
        assert!(
            e.contains("home page") && e.contains("pick a folder"),
            "{e}"
        );
        let e = search(data.path(), &app).unwrap_err();
        assert!(e.contains("no folder is open"), "{e}");
        assert_eq!(app.starts(), 1);
    }

    #[::core::prelude::v1::test]
    fn failed_and_slow_starts_give_a_clear_error_in_time() {
        let data = tempfile::tempdir().unwrap();
        let limit = Duration::from_millis(600);
        for (mode, words) in [
            (Mode::Refuses, "could not be started"),
            (Mode::Dies, "exit code 3"),
            (Mode::Hangs, "did not start"),
        ] {
            let app = Fake::new(mode, data.path(), None);
            let began = Instant::now();
            let e = ensure_running(data.path(), &app, limit).unwrap_err();
            assert!(e.contains(words), "{e}");
            assert!(began.elapsed() < Duration::from_secs(5));
            assert_eq!(
                app.stopped.load(Ordering::SeqCst),
                usize::from(mode == Mode::Hangs)
            );
        }
        // Waiting for another agent's start is limited as well.
        let held = File::create(data.path().join(LOCK)).unwrap();
        held.lock().unwrap();
        let app = Fake::new(Mode::Opens, data.path(), None);
        let e = ensure_running(data.path(), &app, limit).unwrap_err();
        assert!(e.contains("did not start"), "{e}");
        assert_eq!(app.starts(), 0);
    }
}
