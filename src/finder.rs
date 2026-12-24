//! File search for agents (MCP). It only ever reads directory listings and
//! metadata: no file is opened, so no content can leave through it.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    Any,
    Folder,
    Document,
    Spreadsheet,
    Presentation,
    Pdf,
    Image,
    Video,
    Audio,
    Code,
    Archive,
    Text,
}
impl Kind {
    pub const NAMES: [&'static str; 12] = [
        "any",
        "folder",
        "document",
        "spreadsheet",
        "presentation",
        "pdf",
        "image",
        "video",
        "audio",
        "code",
        "archive",
        "text",
    ];
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "any" | "all" | "" => Self::Any,
            "folder" | "directory" => Self::Folder,
            "document" => Self::Document,
            "spreadsheet" => Self::Spreadsheet,
            "presentation" => Self::Presentation,
            "pdf" => Self::Pdf,
            "image" | "picture" | "photo" => Self::Image,
            "video" => Self::Video,
            "audio" | "music" => Self::Audio,
            "code" | "source" => Self::Code,
            "archive" => Self::Archive,
            "text" => Self::Text,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }
    fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Any | Self::Folder => &[],
            Self::Document => &[
                "doc", "docx", "docm", "dot", "dotx", "odt", "rtf", "pages", "txt", "md",
                "markdown", "pdf", "epub",
            ],
            Self::Spreadsheet => &[
                "xls", "xlsx", "xlsm", "xlsb", "xltx", "csv", "tsv", "ods", "numbers",
            ],
            Self::Presentation => &["ppt", "pptx", "pptm", "potx", "odp", "key"],
            Self::Pdf => &["pdf"],
            Self::Image => &[
                "png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff", "ico", "svg", "heic",
                "avif",
            ],
            Self::Video => &[
                "mp4", "mov", "mkv", "webm", "avi", "m4v", "wmv", "mpg", "mpeg",
            ],
            Self::Audio => &["mp3", "wav", "flac", "aac", "m4a", "ogg", "opus", "wma"],
            Self::Code => &[
                "py", "pyw", "pyi", "ipynb", "js", "mjs", "cjs", "ts", "jsx", "tsx", "css", "html",
                "htm", "json", "xml", "yaml", "yml", "toml", "rs", "go", "c", "cpp", "h", "hpp",
                "cs", "java", "php", "kt", "vue", "svelte", "swift", "dart", "rb", "sh", "ps1",
                "bat", "cmd", "lua", "sql",
            ],
            Self::Archive => &[
                "zip", "rar", "7z", "tar", "gz", "bz2", "xz", "tgz", "jar", "war",
            ],
            Self::Text => &[
                "txt", "md", "markdown", "log", "csv", "tsv", "json", "xml", "yaml", "yml", "toml",
                "ini", "cfg", "conf",
            ],
        }
    }
    fn accepts(self, name: &str, folder: bool) -> bool {
        match self {
            Self::Any => true,
            Self::Folder => folder,
            _ => {
                !folder && extension(name).is_some_and(|e| self.extensions().contains(&e.as_str()))
            }
        }
    }
}
pub fn extension(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty() && !ext.is_empty()).then(|| ext.to_lowercase())
}
/// The most specific kind of a path, for display.
pub fn describe(name: &str, folder: bool) -> &'static str {
    if folder {
        return "folder";
    }
    for kind in [
        Kind::Spreadsheet,
        Kind::Presentation,
        Kind::Pdf,
        Kind::Image,
        Kind::Video,
        Kind::Audio,
        Kind::Archive,
        Kind::Code,
        Kind::Document,
        Kind::Text,
    ] {
        if kind.accepts(name, false) {
            return kind.name();
        }
    }
    "file"
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sort {
    #[default]
    BestMatch,
    Newest,
    Oldest,
    Largest,
    Smallest,
    Name,
}
impl Sort {
    pub const NAMES: [&'static str; 6] = [
        "best_match",
        "modified_newest",
        "modified_oldest",
        "largest",
        "smallest",
        "name",
    ];
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "best_match" | "" => Self::BestMatch,
            "modified_newest" => Self::Newest,
            "modified_oldest" => Self::Oldest,
            "largest" => Self::Largest,
            "smallest" => Self::Smallest,
            "name" => Self::Name,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Query {
    /// Words that must all appear in the name or the relative path, or glob
    /// patterns (`*`, `?`) that must match the whole name.
    pub text: String,
    pub kind: Kind,
    /// Extra extensions (without the dot) to accept, besides the kind.
    pub extensions: Vec<String>,
    pub modified_after: Option<SystemTime>,
    pub modified_before: Option<SystemTime>,
    pub min_bytes: Option<u64>,
    pub max_bytes: Option<u64>,
    /// Folder to search, inside the workspace.
    pub folder: PathBuf,
    pub limit: usize,
    pub sort: Sort,
    pub deadline: Duration,
}
impl Query {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            text: String::new(),
            kind: Kind::Any,
            extensions: vec![],
            modified_after: None,
            modified_before: None,
            min_bytes: None,
            max_bytes: None,
            folder,
            limit: 20,
            sort: Sort::BestMatch,
            deadline: Duration::from_secs(20),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Match {
    pub path: PathBuf,
    pub relative: String,
    pub name: String,
    pub folder: bool,
    pub bytes: u64,
    pub modified: Option<SystemTime>,
    rank: u8,
}
#[derive(Debug, Default)]
pub struct Found {
    pub matches: Vec<Match>,
    /// How many items matched in total (counting stops at `COUNT_CAP`).
    pub total: usize,
    pub scanned: usize,
    pub skipped: usize,
    /// The scan stopped early (time limit or cancellation).
    pub incomplete: bool,
}
pub const COUNT_CAP: usize = 20_000;
/// Folders that only hold generated or vendored files.
const NOISE: [&str; 3] = [".git", "node_modules", "target"];

/// Case-insensitive match of a whole name against a pattern with `*` and `?`.
pub fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut i, mut j) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while j < t.len() {
        if i < p.len() && (p[i] == '?' || p[i] == t[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if let Some(s) = star {
            i = s + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == '*')
}

struct Terms {
    words: Vec<String>,
    globs: Vec<String>,
}
impl Terms {
    fn parse(text: &str) -> Self {
        let mut terms = Terms {
            words: vec![],
            globs: vec![],
        };
        for word in text.split_whitespace() {
            if word.contains(['*', '?']) {
                terms.globs.push(word.to_owned());
            } else {
                terms.words.push(word.to_lowercase());
            }
        }
        terms
    }
    /// 0 exact name, 1 starts with, 2 in the name, 3 only in the path.
    fn rank(&self, lower_name: &str, lower_path: &str) -> Option<u8> {
        if self.words.is_empty() && self.globs.is_empty() {
            return Some(2);
        }
        if !self.globs.iter().all(|g| glob(g, lower_name)) {
            return None;
        }
        if self.words.is_empty() {
            return Some(if self.globs.len() == 1 { 1 } else { 2 });
        }
        if !self.words.iter().all(|w| lower_path.contains(w.as_str())) {
            return None;
        }
        let joined = self.words.join(" ");
        Some(
            if lower_name == joined || self.words.len() == 1 && lower_name == self.words[0] {
                0
            } else if lower_name.starts_with(&self.words[0])
                && self.words.iter().all(|w| lower_name.contains(w.as_str()))
            {
                1
            } else if self.words.iter().all(|w| lower_name.contains(w.as_str())) {
                2
            } else {
                3
            },
        )
    }
}

pub fn search(root: &Path, query: &Query, cancel: &AtomicBool) -> Found {
    let started = Instant::now();
    let terms = Terms::parse(&query.text);
    let extensions: Vec<String> = query
        .extensions
        .iter()
        .map(|e| e.trim_start_matches('.').to_lowercase())
        .filter(|e| !e.is_empty())
        .collect();
    let mut found = Found::default();
    let mut all: Vec<Match> = vec![];
    let mut todo = vec![query.folder.clone()];
    'scan: while let Some(dir) = todo.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            found.skipped += 1;
            continue;
        };
        for entry in entries {
            if cancel.load(Ordering::Relaxed) || started.elapsed() > query.deadline {
                found.incomplete = true;
                break 'scan;
            }
            let Ok(entry) = entry else {
                found.skipped += 1;
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                found.skipped += 1;
                continue;
            };
            if is_link(&entry.path(), &meta) || !(meta.is_dir() || meta.is_file()) {
                continue;
            }
            found.scanned += 1;
            let name = entry.file_name().to_string_lossy().into_owned();
            let folder = meta.is_dir();
            if folder && !NOISE.contains(&name.as_str()) {
                todo.push(entry.path());
            }
            let by_extension = !folder && extension(&name).is_some_and(|e| extensions.contains(&e));
            let accepted = if extensions.is_empty() {
                query.kind.accepts(&name, folder)
            } else {
                by_extension || (query.kind != Kind::Any && query.kind.accepts(&name, folder))
            };
            if !accepted {
                continue;
            }
            let modified = meta.modified().ok();
            if let Some(after) = query.modified_after
                && !modified.is_some_and(|m| m >= after)
            {
                continue;
            }
            if let Some(before) = query.modified_before
                && !modified.is_some_and(|m| m <= before)
            {
                continue;
            }
            let bytes = if folder { 0 } else { meta.len() };
            if query.min_bytes.is_some_and(|m| bytes < m)
                || query.max_bytes.is_some_and(|m| bytes > m)
            {
                continue;
            }
            if (query.min_bytes.is_some() || query.max_bytes.is_some()) && folder {
                continue;
            }
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let Some(rank) = terms.rank(&name.to_lowercase(), &relative.to_lowercase()) else {
                continue;
            };
            found.total += 1;
            if all.len() < COUNT_CAP {
                all.push(Match {
                    path,
                    relative,
                    name,
                    folder,
                    bytes,
                    modified,
                    rank,
                });
            }
            if found.total >= COUNT_CAP {
                found.incomplete = true;
                break 'scan;
            }
        }
    }
    all.sort_by(|a, b| {
        let by_time = || b.modified.cmp(&a.modified);
        match query.sort {
            // Closest name first; among equals the newest wins.
            Sort::BestMatch => a
                .rank
                .cmp(&b.rank)
                .then_with(by_time)
                .then_with(|| a.relative.len().cmp(&b.relative.len()))
                .then_with(|| a.relative.cmp(&b.relative)),
            Sort::Newest => by_time().then_with(|| a.relative.cmp(&b.relative)),
            Sort::Oldest => a
                .modified
                .cmp(&b.modified)
                .then_with(|| a.relative.cmp(&b.relative)),
            Sort::Largest => b
                .bytes
                .cmp(&a.bytes)
                .then_with(|| a.relative.cmp(&b.relative)),
            Sort::Smallest => a
                .bytes
                .cmp(&b.bytes)
                .then_with(|| a.relative.cmp(&b.relative)),
            Sort::Name => a
                .name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.relative.cmp(&b.relative)),
        }
    });
    all.truncate(query.limit);
    found.matches = all;
    found
}

/// Symbolic links and Windows junctions are never followed.
fn is_link(path: &Path, meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let _ = path;
        meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        path.is_symlink()
    }
}

/// Parses `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM[:SS][Z|±HH:MM]`. Without an
/// offset the time is UTC+8, the zone the app displays.
pub fn parse_time(text: &str) -> Result<SystemTime, String> {
    use time::{Date, Month, PrimitiveDateTime, Time, UtcOffset};
    let bad = || {
        format!(
            "無法解析時間 \"{text}\"，請使用 YYYY-MM-DD 或 YYYY-MM-DDTHH:MM:SS+08:00 (cannot parse \"{text}\": use YYYY-MM-DD or YYYY-MM-DDTHH:MM:SS+08:00)"
        )
    };
    let text = text.trim();
    let (date, rest) = match text.split_once(['T', ' ']) {
        Some((d, r)) => (d, Some(r)),
        None => (text, None),
    };
    let mut parts = date.split('-');
    let mut number =
        || -> Result<i32, String> { parts.next().ok_or_else(bad)?.parse().map_err(|_| bad()) };
    let (year, month, day) = (number()?, number()?, number()?);
    if parts.next().is_some() {
        return Err(bad());
    }
    let date = Date::from_calendar_date(
        year,
        Month::try_from(month as u8).map_err(|_| bad())?,
        day as u8,
    )
    .map_err(|_| bad())?;
    let mut offset = UtcOffset::from_hms(8, 0, 0).unwrap();
    let mut clock = Time::MIDNIGHT;
    if let Some(rest) = rest {
        let (hms, zone) = match rest.find(['Z', 'z', '+']).or_else(|| rest.rfind('-')) {
            Some(i) => rest.split_at(i),
            None => (rest, ""),
        };
        let mut fields = hms.split(':');
        let mut next = || -> Result<u8, String> {
            fields
                .next()
                .map_or(Ok(0), |f| f.parse().map_err(|_| bad()))
        };
        clock = Time::from_hms(next()?, next()?, next()?).map_err(|_| bad())?;
        offset = match zone {
            "" => offset,
            "Z" | "z" => UtcOffset::UTC,
            z => {
                let sign = if z.starts_with('-') { -1 } else { 1 };
                let (h, m) = z[1..].split_once(':').unwrap_or((&z[1..], "0"));
                let (h, m): (i8, i8) =
                    (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
                UtcOffset::from_hms(sign * h, sign * m, 0).map_err(|_| bad())?
            }
        };
    }
    Ok(PrimitiveDateTime::new(date, clock)
        .assume_offset(offset)
        .into())
}

/// RFC 3339 in the zone the app shows (UTC+8).
pub fn format_time(t: SystemTime) -> String {
    use time::UtcOffset;
    let zone = UtcOffset::from_hms(8, 0, 0).unwrap();
    time::OffsetDateTime::from(t)
        .checked_to_offset(zone)
        .map(|d| rfc3339(d, "+08:00"))
        .unwrap_or_default()
}
/// The same instant in UTC, ending in `Z`.
pub fn format_utc(t: SystemTime) -> String {
    rfc3339(time::OffsetDateTime::from(t), "Z")
}
fn rfc3339(d: time::OffsetDateTime, zone: &str) -> String {
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{zone}",
        d.year(),
        u8::from(d.month()),
        d.day(),
        d.hour(),
        d.minute(),
        d.second()
    )
}
