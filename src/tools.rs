//! The three tools an agent can use through MCP. They run inside the app, so
//! they see the folder that is open. They only find and show: nothing here
//! can write, move, delete or run a file, and no file is ever read.
use crate::finder::{self, Kind, Query, Sort};
use serde_json::{Value, json};
use std::{
    path::{Component, Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, SystemTime},
};

/// What the app tells the tools about itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// `None` while the home page is shown (no folder open).
    pub root: Option<PathBuf>,
    pub folder: Option<PathBuf>,
    pub selected: Option<PathBuf>,
    pub page: &'static str,
    pub direction: &'static str,
    pub scheme: &'static str,
    pub dark: bool,
    pub visible: Vec<String>,
}
/// The app side of the tools, so they can be tested without a window.
pub trait Host {
    fn state(&self) -> Result<State, String>;
    /// Opens branches down to `path`, selects it, centres it and ripples.
    fn reveal(&self, path: &Path) -> Result<(), String>;
}

#[derive(Debug)]
pub struct Out {
    pub text: String,
    pub data: Value,
}

pub const SEARCH: &str = "search_files";
pub const REVEAL: &str = "reveal_file";
pub const STATE: &str = "get_app_state";

pub fn definitions() -> Value {
    json!([
        {
            "name": SEARCH,
            "title": "Search files in the open Branchfile workspace",
            "description": "Find files and folders inside the folder that is currently open in the Branchfile app. Matches names and paths and filters by type, modified time and size; it never reads file contents. By default the best match is also shown in the app: its branches open, the view moves to it and a water ripple plays on it, so the user sees where it is. Use this when the user asks you to find or show a file. Results are metadata only (name, path, size, modified time). If Branchfile is not running, this call starts it with the folder the user used last; if there is no such folder it opens on its home page and you must ask the user to pick one.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Words that must all appear in the file name or its relative path (case-insensitive), e.g. \"budget 2026\". Words with * or ? are wildcard patterns for the whole name, e.g. \"*.xlsx\" or \"report-??.pdf\". Leave empty to match everything (then use the filters)."
                    },
                    "file_type": {
                        "type": "string",
                        "enum": Kind::NAMES,
                        "description": "Kind of item. \"document\" includes Word, PDF, text and markdown; \"code\" covers common source files. Default \"any\"."
                    },
                    "extensions": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Extra file extensions to accept, without the dot, e.g. [\"xlsx\", \"csv\"]. Combined with file_type as an alternative (either one matches)."
                    },
                    "modified_after": {
                        "type": "string",
                        "description": "Only items modified at or after this time. \"YYYY-MM-DD\" or \"YYYY-MM-DDTHH:MM:SS+08:00\". Without an offset the time is UTC+8."
                    },
                    "modified_before": {
                        "type": "string",
                        "description": "Only items modified at or before this time. Same format as modified_after."
                    },
                    "modified_within_days": {
                        "type": "number",
                        "minimum": 0,
                        "description": "Only items modified during the last N days (e.g. 7 for \"last week\"). Call get_app_state first if you need today's date."
                    },
                    "min_size_bytes": { "type": "integer", "minimum": 0, "description": "Only files at least this large. Folders are excluded when a size filter is used." },
                    "max_size_bytes": { "type": "integer", "minimum": 0, "description": "Only files at most this large." },
                    "folder": {
                        "type": "string",
                        "description": "Search only inside this folder: a path inside the open workspace (absolute, or relative to its root). Default: the whole workspace."
                    },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Maximum results returned. Default 20." },
                    "sort": {
                        "type": "string",
                        "enum": Sort::NAMES,
                        "description": "Order of results. Default \"best_match\" (closest name first, newer first among equals)."
                    },
                    "reveal": {
                        "type": "boolean",
                        "description": "Show the best (first) result in the app with a ripple. Default true. Set false to only list."
                    }
                },
                "additionalProperties": false
            },
            "annotations": {
                "title": "Search files",
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        },
        {
            "name": REVEAL,
            "title": "Show a file in the Branchfile map",
            "description": "Show one file or folder in the Branchfile app: its parent branches open, the view moves to it, it is selected and a water ripple plays on it. Use it to point at a result of search_files other than the first one. It only changes what the app displays; the file itself is untouched. If Branchfile is not running, this call starts it with the folder the user used last.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Absolute path, or a path relative to the workspace root. Must be inside the folder that is open in Branchfile."
                    }
                },
                "required": ["path"],
                "additionalProperties": false
            },
            "annotations": {
                "title": "Show file in app",
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        },
        {
            "name": STATE,
            "title": "Read what Branchfile is showing",
            "description": "Report what the Branchfile app is showing now: the open workspace folder, the folder in view, the selected item, the names visible on screen, the layout and colour scheme, and the current date and time (UTC and UTC+8) so relative dates like \"last week\" can be turned into filters. Changes nothing and never starts the app: when it is not running this says so, and a search will open it.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": {
                "title": "Read app state",
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }
    ])
}

pub fn run(host: &dyn Host, name: &str, args: &Value, cancel: &AtomicBool) -> Result<Out, String> {
    match name {
        SEARCH => search(host, args, cancel),
        REVEAL => reveal(host, args),
        STATE => state(host),
        other => Err(format!("unknown tool \"{other}\"")),
    }
}

fn need_workspace(state: &State) -> Result<&Path, String> {
    state.root.as_deref().ok_or_else(|| {
        "Branchfile is running but no folder is open (it is on the home page). Ask the user to open a folder first.".to_owned()
    })
}

/// `path` as a path under `root`, or an error. Rejects `..`, other drives and
/// anything that is not below the workspace.
pub fn inside(root: &Path, path: &str) -> Result<PathBuf, String> {
    let outside = || {
        format!(
            "\"{path}\" is outside the open workspace ({}); only items inside it can be shown",
            root.display()
        )
    };
    let given = Path::new(path.trim());
    let relative: PathBuf = if given.is_absolute() {
        let mut have = given.components();
        for want in root.components() {
            let same = have.next().is_some_and(|c| same_component(&c, &want));
            if !same {
                return Err(outside());
            }
        }
        have.as_path().to_path_buf()
    } else {
        given.to_path_buf()
    };
    let mut full = root.to_path_buf();
    for part in relative.components() {
        match part {
            Component::Normal(p) => full.push(p),
            Component::CurDir => {}
            _ => return Err(outside()),
        }
    }
    Ok(full)
}
fn same_component(a: &Component, b: &Component) -> bool {
    if cfg!(windows) {
        a.as_os_str().to_string_lossy().to_lowercase()
            == b.as_os_str().to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

fn string<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("\"{key}\" must be a string")),
    }
}
fn number(args: &Value, key: &str) -> Result<Option<f64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0.)
            .map(Some)
            .ok_or_else(|| format!("\"{key}\" must be a number that is zero or more")),
    }
}

pub fn parse_query(args: &Value, root: &Path, now: SystemTime) -> Result<(Query, bool), String> {
    if !args.is_object() && !args.is_null() {
        return Err("arguments must be an object".into());
    }
    let mut query = Query::new(root.to_path_buf());
    query.text = string(args, "query")?.unwrap_or_default().trim().to_owned();
    if let Some(kind) = string(args, "file_type")? {
        query.kind = Kind::parse(kind).ok_or_else(|| {
            format!(
                "unknown file_type \"{kind}\"; use one of: {}",
                Kind::NAMES.join(", ")
            )
        })?;
    }
    if let Some(list) = args.get("extensions") {
        let list = list
            .as_array()
            .ok_or("\"extensions\" must be a list of strings")?;
        for item in list {
            query.extensions.push(
                item.as_str()
                    .ok_or("\"extensions\" must be a list of strings")?
                    .to_owned(),
            );
        }
    }
    if let Some(t) = string(args, "modified_after")? {
        query.modified_after = Some(finder::parse_time(t)?);
    }
    if let Some(t) = string(args, "modified_before")? {
        query.modified_before = Some(finder::parse_time(t)?);
    }
    if let Some(days) = number(args, "modified_within_days")? {
        let since = now
            .checked_sub(Duration::from_secs_f64((days * 86_400.).min(1e10)))
            .unwrap_or(SystemTime::UNIX_EPOCH);
        query.modified_after = Some(query.modified_after.map_or(since, |a| a.max(since)));
    }
    query.min_bytes = number(args, "min_size_bytes")?.map(|n| n as u64);
    query.max_bytes = number(args, "max_size_bytes")?.map(|n| n as u64);
    if let (Some(lo), Some(hi)) = (query.min_bytes, query.max_bytes)
        && lo > hi
    {
        return Err("min_size_bytes is larger than max_size_bytes".into());
    }
    if let (Some(a), Some(b)) = (query.modified_after, query.modified_before)
        && a > b
    {
        return Err("modified_after is later than modified_before".into());
    }
    if let Some(folder) = string(args, "folder")?.filter(|f| !f.trim().is_empty()) {
        query.folder = inside(root, folder)?;
    }
    if let Some(limit) = number(args, "limit")? {
        query.limit = (limit as usize).clamp(1, 100);
    }
    if let Some(sort) = string(args, "sort")? {
        query.sort = Sort::parse(sort).ok_or_else(|| {
            format!(
                "unknown sort \"{sort}\"; use one of: {}",
                Sort::NAMES.join(", ")
            )
        })?;
    }
    let reveal = match args.get("reveal") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("\"reveal\" must be true or false".into()),
    };
    Ok((query, reveal))
}

fn item(m: &finder::Match) -> Value {
    json!({
        "name": m.name,
        "path": m.path.to_string_lossy(),
        "relative_path": m.relative,
        "kind": finder::describe(&m.name, m.folder),
        "is_folder": m.folder,
        "size_bytes": (!m.folder).then_some(m.bytes),
        "modified": m.modified.map(finder::format_time),
    })
}

fn search(host: &dyn Host, args: &Value, cancel: &AtomicBool) -> Result<Out, String> {
    let state = host.state()?;
    let root = need_workspace(&state)?.to_path_buf();
    let (query, reveal) = parse_query(args, &root, SystemTime::now())?;
    if !query.folder.is_dir() {
        return Err(format!(
            "folder \"{}\" does not exist",
            query.folder.display()
        ));
    }
    let found = finder::search(&root, &query, cancel);
    let mut lines = vec![];
    for (i, m) in found.matches.iter().enumerate() {
        let size = if m.folder {
            "folder".to_owned()
        } else {
            format!("{} bytes", m.bytes)
        };
        let when = m
            .modified
            .map(finder::format_time)
            .unwrap_or_else(|| "unknown".into());
        lines.push(format!(
            "{}. {} ({size}, modified {when})",
            i + 1,
            m.path.display()
        ));
    }
    let mut revealed = None;
    let mut note = String::new();
    if reveal && let Some(first) = found.matches.first() {
        match host.reveal(&first.path) {
            Ok(()) => revealed = Some(first.path.to_string_lossy().into_owned()),
            Err(e) => note = format!("Could not show it in the app: {e}"),
        }
    }
    let shown = found.matches.len();
    let mut text = if shown == 0 {
        format!("No matches in {}.", root.display())
    } else {
        format!(
            "{} match{} in {} (showing {shown}):\n{}",
            found.total,
            if found.total == 1 { "" } else { "es" },
            root.display(),
            lines.join("\n")
        )
    };
    if let Some(p) = &revealed {
        text += &format!("\nShown in the Branchfile app with a ripple: {p}");
    }
    if !note.is_empty() {
        text += &format!("\n{note}");
    }
    if found.incomplete {
        text += "\nThe search stopped early (time or result limit); narrow it with more filters.";
    }
    Ok(Out {
        text,
        data: json!({
            "workspace": root.to_string_lossy(),
            "total_matches": found.total,
            "returned": shown,
            "incomplete": found.incomplete,
            "scanned_items": found.scanned,
            "unreadable_folders": found.skipped,
            "revealed": revealed,
            "note": (!note.is_empty()).then_some(note),
            "results": found.matches.iter().map(item).collect::<Vec<_>>(),
        }),
    })
}

fn reveal(host: &dyn Host, args: &Value) -> Result<Out, String> {
    let state = host.state()?;
    let root = need_workspace(&state)?.to_path_buf();
    let path = string(args, "path")?.ok_or("\"path\" is required")?;
    let full = inside(&root, path)?;
    let meta = std::fs::symlink_metadata(&full)
        .map_err(|_| format!("\"{}\" does not exist", full.display()))?;
    if meta.file_type().is_symlink() {
        return Err("links are not shown".into());
    }
    host.reveal(&full)?;
    Ok(Out {
        text: format!(
            "Shown in the Branchfile app with a ripple: {}",
            full.display()
        ),
        data: json!({ "revealed": full.to_string_lossy() }),
    })
}

fn state(host: &dyn Host) -> Result<Out, String> {
    let s = host.state()?;
    let now = SystemTime::now();
    let at = |p: &Option<PathBuf>| p.as_ref().map(|p| p.to_string_lossy().into_owned());
    let utc = finder::format_utc(now);
    let local = finder::format_time(now);
    let data = json!({
        "app": "Branchfile",
        "page": s.page,
        "workspace": at(&s.root),
        "current_folder": at(&s.folder),
        "selected": at(&s.selected),
        "visible_names": s.visible,
        "layout": s.direction,
        "color_scheme": s.scheme,
        "dark_mode": s.dark,
        "now_utc": utc,
        "now_utc_plus_8": local,
    });
    let text = match &s.root {
        Some(root) => format!(
            "Branchfile has {} open (layout {}, scheme {}). In view: {}. Selected: {}. Now: {local}.",
            root.display(),
            s.direction,
            s.scheme,
            at(&s.folder).unwrap_or_default(),
            at(&s.selected).unwrap_or_else(|| "nothing".into()),
        ),
        None => format!("Branchfile is on its home page; no folder is open. Now: {local}."),
    };
    Ok(Out { text, data })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, fs};

    struct Fake {
        state: State,
        shown: RefCell<Vec<PathBuf>>,
        fail: bool,
    }
    impl Host for Fake {
        fn state(&self) -> Result<State, String> {
            Ok(self.state.clone())
        }
        fn reveal(&self, path: &Path) -> Result<(), String> {
            if self.fail {
                return Err("window closed".into());
            }
            self.shown.borrow_mut().push(path.to_path_buf());
            Ok(())
        }
    }
    fn fake(root: Option<&Path>) -> Fake {
        Fake {
            state: State {
                root: root.map(Path::to_path_buf),
                folder: root.map(Path::to_path_buf),
                page: if root.is_some() { "files" } else { "home" },
                direction: "around",
                scheme: "classic",
                ..Default::default()
            },
            shown: RefCell::default(),
            fail: false,
        }
    }
    fn tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        fs::create_dir_all(r.join("Work/2026")).unwrap();
        fs::create_dir_all(r.join("Pictures")).unwrap();
        fs::write(r.join("Work/2026/budget-2026.xlsx"), vec![0u8; 5000]).unwrap();
        fs::write(r.join("Work/budget-old.xlsx"), vec![0u8; 50]).unwrap();
        fs::write(r.join("Work/notes.md"), "hello").unwrap();
        fs::write(r.join("Pictures/cat.PNG"), vec![0u8; 900]).unwrap();
        fs::write(r.join("readme.txt"), "x").unwrap();
        dir
    }
    fn call(host: &Fake, name: &str, args: Value) -> Result<Out, String> {
        run(host, name, &args, &AtomicBool::new(false))
    }
    fn names(out: &Out) -> Vec<String> {
        out.data["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["relative_path"].as_str().unwrap().to_owned())
            .collect()
    }

    #[::core::prelude::v1::test]
    fn every_tool_has_a_description_and_an_object_schema() {
        let defs = definitions();
        let list = defs.as_array().unwrap();
        assert_eq!(list.len(), 3);
        for tool in list {
            assert!(tool["description"].as_str().unwrap().len() > 60);
            assert_eq!(tool["inputSchema"]["type"], "object");
            assert_eq!(tool["annotations"]["destructiveHint"], false);
            assert_eq!(tool["annotations"]["openWorldHint"], false);
            for (_, p) in tool["inputSchema"]["properties"].as_object().unwrap() {
                assert!(p["description"].as_str().is_some(), "{tool}");
            }
        }
        let tools: Vec<&str> = list.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(tools, [SEARCH, REVEAL, STATE]);
        // Nothing that could change a file is offered.
        for banned in [
            "delete", "remove", "move", "rename", "write", "run", "exec", "content",
        ] {
            assert!(!tools.iter().any(|t| t.contains(banned)));
        }
    }

    #[::core::prelude::v1::test]
    fn search_filters_by_name_type_size_and_folder() {
        let dir = tree();
        let host = fake(Some(dir.path()));
        let out = call(&host, SEARCH, json!({"query": "budget"})).unwrap();
        assert_eq!(names(&out).len(), 2);
        let out = call(&host, SEARCH, json!({"query": "budget 2026"})).unwrap();
        assert_eq!(names(&out), ["Work/2026/budget-2026.xlsx"]);
        let out = call(
            &host,
            SEARCH,
            json!({"query": "*.xlsx", "min_size_bytes": 1000}),
        )
        .unwrap();
        assert_eq!(names(&out), ["Work/2026/budget-2026.xlsx"]);
        let out = call(&host, SEARCH, json!({"file_type": "image"})).unwrap();
        assert_eq!(names(&out), ["Pictures/cat.PNG"]);
        assert_eq!(out.data["results"][0]["kind"], "image");
        let out = call(&host, SEARCH, json!({"file_type": "folder", "query": "20"})).unwrap();
        assert_eq!(names(&out), ["Work/2026"]);
        let out = call(&host, SEARCH, json!({"extensions": [".md", "txt"]})).unwrap();
        let mut got = names(&out);
        got.sort();
        assert_eq!(got, ["Work/notes.md", "readme.txt"]);
        let out = call(&host, SEARCH, json!({"folder": "Pictures", "limit": 5})).unwrap();
        assert_eq!(names(&out), ["Pictures/cat.PNG"]);
        let out = call(&host, SEARCH, json!({"query": "nothing-like-this"})).unwrap();
        assert_eq!(out.data["total_matches"], 0);
        assert!(out.text.starts_with("No matches"));
    }

    #[::core::prelude::v1::test]
    fn search_filters_by_modified_time_and_limits_results() {
        let dir = tree();
        let host = fake(Some(dir.path()));
        let old = dir.path().join("Work/budget-old.xlsx");
        let when = SystemTime::now() - Duration::from_secs(40 * 86_400);
        fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(when)
            .unwrap();
        let out = call(
            &host,
            SEARCH,
            json!({"query": "budget", "modified_within_days": 7}),
        )
        .unwrap();
        assert_eq!(names(&out), ["Work/2026/budget-2026.xlsx"]);
        let out = call(&host, SEARCH, json!({"query": "budget", "modified_before": "2999-01-01", "modified_within_days": 60, "sort": "modified_oldest"})).unwrap();
        assert_eq!(names(&out)[0], "Work/budget-old.xlsx");
        let out = call(&host, SEARCH, json!({"query": "budget", "limit": 1})).unwrap();
        assert_eq!(out.data["returned"], 1);
        assert_eq!(out.data["total_matches"], 2);
        let out = call(&host, SEARCH, json!({"query": "budget", "sort": "largest"})).unwrap();
        assert_eq!(names(&out)[0], "Work/2026/budget-2026.xlsx");
    }

    #[::core::prelude::v1::test]
    fn the_best_match_is_revealed_unless_asked_not_to() {
        let dir = tree();
        let host = fake(Some(dir.path()));
        let out = call(&host, SEARCH, json!({"query": "cat"})).unwrap();
        assert_eq!(
            host.shown.borrow().as_slice(),
            [dir.path().join("Pictures/cat.PNG")]
        );
        assert!(out.data["revealed"].is_string());
        call(&host, SEARCH, json!({"query": "cat", "reveal": false})).unwrap();
        assert_eq!(host.shown.borrow().len(), 1);
        call(&host, SEARCH, json!({"query": "zzz"})).unwrap();
        assert_eq!(host.shown.borrow().len(), 1);
        let mut broken = fake(Some(dir.path()));
        broken.fail = true;
        let out = call(&broken, SEARCH, json!({"query": "cat"})).unwrap();
        assert!(out.data["revealed"].is_null());
        assert!(out.text.contains("window closed"));
    }

    #[::core::prelude::v1::test]
    fn exact_names_beat_partial_names() {
        let dir = tree();
        fs::write(dir.path().join("cat"), "x").unwrap();
        fs::write(dir.path().join("concatenate.txt"), "x").unwrap();
        let host = fake(Some(dir.path()));
        let out = call(&host, SEARCH, json!({"query": "cat", "reveal": false})).unwrap();
        assert_eq!(names(&out)[0], "cat");
    }

    #[::core::prelude::v1::test]
    fn paths_outside_the_workspace_are_refused() {
        let dir = tree();
        let host = fake(Some(dir.path()));
        for bad in [
            "../x",
            "Work/../../x",
            "..",
            "C:/Windows/System32",
            "/etc/passwd",
        ] {
            let e = call(&host, REVEAL, json!({"path": bad})).unwrap_err();
            assert!(
                e.contains("outside") || e.contains("does not exist"),
                "{bad}: {e}"
            );
            assert!(
                call(&host, SEARCH, json!({"folder": bad})).is_err(),
                "{bad}"
            );
        }
        assert!(host.shown.borrow().is_empty());
        call(&host, REVEAL, json!({"path": "Work/notes.md"})).unwrap();
        call(
            &host,
            REVEAL,
            json!({"path": dir.path().join("Work").to_string_lossy()}),
        )
        .unwrap();
        assert_eq!(host.shown.borrow().len(), 2);
        let e = call(&host, REVEAL, json!({"path": "Work/missing.md"})).unwrap_err();
        assert!(e.contains("does not exist"));
        assert!(call(&host, REVEAL, json!({})).is_err());
    }

    #[::core::prelude::v1::test]
    fn bad_arguments_get_clear_errors() {
        let dir = tree();
        let host = fake(Some(dir.path()));
        for (args, word) in [
            (json!({"file_type": "movie"}), "file_type"),
            (json!({"sort": "random"}), "sort"),
            (json!({"modified_after": "yesterday"}), "parse"),
            (json!({"limit": -3}), "limit"),
            (json!({"query": 4}), "query"),
            (json!({"min_size_bytes": 9, "max_size_bytes": 1}), "larger"),
            (
                json!({"modified_after": "2026-02-01", "modified_before": "2026-01-01"}),
                "later",
            ),
            (json!({"reveal": "yes"}), "reveal"),
        ] {
            let e = call(&host, SEARCH, args.clone()).unwrap_err();
            assert!(e.contains(word), "{args}: {e}");
        }
        assert!(
            call(&host, "delete_file", json!({}))
                .unwrap_err()
                .contains("unknown tool")
        );
    }

    #[::core::prelude::v1::test]
    fn without_an_open_folder_the_tools_say_so() {
        let host = fake(None);
        for name in [SEARCH, REVEAL] {
            let e = call(&host, name, json!({"path": "a", "query": "a"})).unwrap_err();
            assert!(e.contains("no folder is open"), "{e}");
        }
        let out = call(&host, STATE, json!({})).unwrap();
        assert_eq!(out.data["page"], "home");
        assert!(out.data["workspace"].is_null());
    }

    #[::core::prelude::v1::test]
    fn state_reports_time_and_workspace() {
        let dir = tree();
        let mut host = fake(Some(dir.path()));
        host.state.visible = vec!["Work".into()];
        host.state.selected = Some(dir.path().join("Work"));
        let out = call(&host, STATE, json!({})).unwrap();
        assert_eq!(out.data["layout"], "around");
        assert_eq!(out.data["visible_names"][0], "Work");
        assert!(
            out.data["now_utc_plus_8"]
                .as_str()
                .unwrap()
                .ends_with("+08:00")
        );
        assert!(out.data["now_utc"].as_str().unwrap().ends_with('Z'));
    }

    #[::core::prelude::v1::test]
    fn times_parse_in_the_documented_forms() {
        let a = finder::parse_time("2026-03-01").unwrap();
        let b = finder::parse_time("2026-03-01T00:00:00+08:00").unwrap();
        let c = finder::parse_time("2026-02-28T16:00:00Z").unwrap();
        assert_eq!(a, b);
        assert_eq!(b, c);
        assert!(finder::parse_time("2026-03-01T09:30").unwrap() > a);
        assert!(finder::parse_time("2026-13-01").is_err());
        assert!(finder::parse_time("soon").is_err());
        assert_eq!(finder::format_time(c), "2026-03-01T00:00:00+08:00");
    }

    #[::core::prelude::v1::test]
    fn wildcards_match_whole_names() {
        assert!(finder::glob("*.xlsx", "Budget.XLSX"));
        assert!(finder::glob("report-??.pdf", "report-07.pdf"));
        assert!(!finder::glob("report-??.pdf", "report-7.pdf"));
        assert!(finder::glob("a*b*c", "aXXbYYc"));
        assert!(!finder::glob("*.md", "notes.md.bak"));
        assert!(finder::glob("*", ""));
    }
}
