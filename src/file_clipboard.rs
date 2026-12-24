// X11 selections are served by their owner until the clipboard changes.
use std::path::Path;
use x11rb::{
    connection::Connection,
    protocol::{Event, xproto::*},
    wrapper::ConnectionExt as _,
};

pub fn copy_file(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let uri = url::Url::from_file_path(path).map_err(|_| "無效路徑")?;
    let (conn, screen) = x11rb::connect(None)?;
    let window = conn.generate_id()?;
    conn.create_window(
        0,
        window,
        conn.setup().roots[screen].root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &Default::default(),
    )?
    .check()?;
    let atom = |name: &str| -> Result<_, Box<dyn std::error::Error>> {
        Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
    };
    let clipboard = atom("CLIPBOARD")?;
    let targets = atom("TARGETS")?;
    let files = atom("text/uri-list")?;
    let gnome = atom("x-special/gnome-copied-files")?;
    conn.set_selection_owner(window, clipboard, x11rb::CURRENT_TIME)?
        .check()?;
    if conn.get_selection_owner(clipboard)?.reply()?.owner != window {
        return Err("無法存取剪貼簿".into());
    }
    std::thread::spawn(move || {
        while let Ok(event) = conn.wait_for_event() {
            let req = match event {
                Event::SelectionClear(_) => break,
                Event::SelectionRequest(req) => req,
                _ => continue,
            };
            let mut property = if req.property == 0 {
                req.target
            } else {
                req.property
            };
            let mode = PropMode::REPLACE;
            if req.target == targets {
                let _ = conn.change_property32(
                    mode,
                    req.requestor,
                    property,
                    AtomEnum::ATOM,
                    &[targets, files, gnome],
                );
            } else if req.target == files || req.target == gnome {
                let value = if req.target == files {
                    format!("{uri}\r\n")
                } else {
                    format!("copy\n{uri}")
                };
                let _ = conn.change_property8(
                    mode,
                    req.requestor,
                    property,
                    req.target,
                    value.as_bytes(),
                );
            } else {
                property = 0;
            }
            let reply = SelectionNotifyEvent {
                response_type: SELECTION_NOTIFY_EVENT,
                sequence: 0,
                time: req.time,
                requestor: req.requestor,
                selection: req.selection,
                target: req.target,
                property,
            };
            let _ = conn.send_event(false, req.requestor, EventMask::NO_EVENT, reply);
            if conn.flush().is_err() {
                break;
            }
        }
    });
    Ok(())
}
