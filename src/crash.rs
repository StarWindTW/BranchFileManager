//! A crash leaves a line in the state folder. Without it the window just
//! vanishes: a release build has no console to print the panic to.

use std::{fs, io, io::Write, panic, path::Path};

const FILE: &str = "crash.log";
/// The log starts over once it has grown past this.
const LIMIT: u64 = 64 * 1024;

pub fn install() {
    let next = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        if let Ok(dir) = crate::workspace::state_dir() {
            let location = info.location().map(ToString::to_string);
            // Nothing more can be done from here if the disk refuses.
            let _ = record(
                &dir,
                info.payload_as_str().unwrap_or("unknown panic"),
                location.as_deref().unwrap_or("unknown location"),
            );
        }
        next(info);
    }));
}

fn record(dir: &Path, message: &str, location: &str) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join(FILE);
    let full = fs::metadata(&path).is_ok_and(|m| m.len() > LIMIT);
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(!full)
        .write(true)
        .truncate(full)
        .open(path)?;
    writeln!(
        file,
        "{} Branchfile {} at {location}\n{message}\n",
        time::OffsetDateTime::now_utc(),
        env!("CARGO_PKG_VERSION"),
    )
}

#[test]
fn a_crash_is_appended_and_the_log_stays_small() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("Branchfile");
    record(&state, "first", "src/a.rs:1:2").unwrap();
    record(&state, "second", "src/b.rs:3:4").unwrap();
    let log = fs::read_to_string(state.join(FILE)).unwrap();
    assert!(log.contains("first") && log.contains("second"));
    assert!(log.contains("src/a.rs:1:2") && log.contains(env!("CARGO_PKG_VERSION")));
    record(&state, &"x".repeat(LIMIT as usize), "src/c.rs:5:6").unwrap();
    record(&state, "after", "src/d.rs:7:8").unwrap();
    let log = fs::read_to_string(state.join(FILE)).unwrap();
    assert!(log.contains("after") && !log.contains("first"));
}
