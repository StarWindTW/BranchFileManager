use crate::{Direction, Manager, Node, scheme::Scheme, tree::PAGE};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
};

pub type Names = BTreeMap<PathBuf, String>;

#[derive(Serialize, Deserialize)]
pub struct Workspace {
    #[serde(default)]
    name: String,
    #[serde(default)]
    pub colors: crate::colors::Colors,
    #[serde(default)]
    pub orders: crate::order::Orders,
    #[serde(default)]
    pub dark: bool,
    #[serde(default)]
    opened: u64,
    root: PathBuf,
    pub zoom: f32,
    #[serde(default)]
    direction: Direction,
    offset: [f32; 2],
    pub split: f32,
    #[serde(default = "legacy_size")]
    page_size: usize,
    expanded: BTreeMap<PathBuf, usize>,
}

/// Where Branchfile keeps its settings and workspaces.
pub fn state_dir() -> io::Result<PathBuf> {
    #[cfg(windows)]
    let base = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/state")));
    Ok(base
        .ok_or_else(|| io::Error::other("找不到使用者設定目錄"))?
        .join("Branchfile"))
}
fn location(root: &Path) -> io::Result<PathBuf> {
    let mut key = DefaultHasher::new();
    root.hash(&mut key);
    Ok(state_dir()?.join(format!("{:016x}.json", key.finish())))
}
impl Workspace {
    pub fn offset_for(&self, direction: Direction) -> [f32; 2] {
        if self.direction == direction {
            self.offset
        } else {
            [0., 0.]
        }
    }
    fn capture(root: &Node, zoom: f32, offset: [f32; 2], split: f32) -> Self {
        let mut state = Self {
            name: String::new(),
            colors: Default::default(),
            orders: Default::default(),
            dark: false,
            opened: 0,
            direction: Direction::default(),
            root: root.path.clone(),
            zoom,
            offset,
            split,
            page_size: root.page_size,
            expanded: BTreeMap::new(),
        };
        state.record(root);
        state
    }
    fn record(&mut self, node: &Node) {
        if let Some(children) = &node.children {
            self.expanded.insert(node.path.clone(), node.page);
            for child in children {
                self.record(child)
            }
        }
    }
    fn restore(&self, node: &mut Node) {
        if !node.folder {
            return;
        }
        let Some(page) = self.expanded.get(&node.path) else {
            node.children = None;
            return;
        };
        if node.children.is_none() && node.expand().is_err() {
            return;
        }
        self.orders.apply(node);
        if let Some(children) = &mut node.children {
            node.page = page
                .saturating_mul(self.page_size)
                .min(children.len().saturating_sub(1))
                / node.page_size;
            for child in children {
                self.restore(child)
            }
        }
    }
    pub fn load(root: &mut Node) -> Option<Self> {
        if root.path.as_os_str().is_empty() {
            return None;
        }
        let state: Self =
            serde_json::from_slice(&fs::read(location(&root.path).ok()?).ok()?).ok()?;
        if state.root != root.path {
            return None;
        }
        state.restore(root);
        Some(state)
    }
    fn write(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&temp, serde_json::to_vec(self)?)?;
        fs::rename(temp, path)
    }
}
impl Manager {
    pub fn unload_workspace(&mut self) {
        self.autosave = None;
        if let Some(bridge) = self.bridge.take() {
            bridge.close();
        }
        if self.root.path.as_os_str().is_empty() {
            return;
        }
        if let Err(err) = self.save_workspace() {
            eprintln!("工作區儲存失敗 {err}");
        }
        self.preview = None;
        self.thumbs.clear();
        self.search = None;
        self.sorting = Default::default();
        self.spotlight = None;
        self.menu = None;
        self.editing = None;
        self.folder_key.clear();
        self.selected.clear();
        self.colors = Default::default();
        self.orders = Default::default();
        self.root = Node::unloaded();
        self.page = crate::home::Page::Home;
    }
    // Dropping the previous task cancels its timer during continuous drags.
    pub fn schedule_save(&mut self, cx: &mut gpui_kit::Context<Self>) {
        let delay = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(500));
        self.autosave = Some(cx.spawn(async move |this, cx| {
            delay.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(err) = this.save_workspace() {
                    this.message = format!("工作區自動儲存失敗 · {err}");
                    cx.notify();
                }
            });
        }));
    }
    pub fn save_workspace(&self) -> io::Result<()> {
        if self.root.path.as_os_str().is_empty() {
            return Ok(());
        }
        let mut state = Workspace::capture(
            &self.root,
            self.zoom,
            [self.offset.x.into(), self.offset.y.into()],
            self.split,
        );
        state.name = self.names.get(&self.root.path).cloned().unwrap_or_default();
        state.colors = self.colors.clone();
        state.orders = self.orders.clone();
        state.direction = self.direction;
        state.dark = self.dark;
        state.opened = self.opened;
        state.write(&location(&self.root.path)?)
    }
}
#[test]
fn reopen_nested_notes_and_view() {
    let dir = env::temp_dir().join(format!("branch-session-{}", std::process::id()));
    let root = dir.join("root");
    fs::create_dir_all(root.join("nested")).unwrap();
    fs::write(root.join("nested/a.txt"), "original").unwrap();
    fs::write(root.join("nested/b.txt"), "second").unwrap();
    let mut tree = Node::root(root.clone()).unwrap();
    tree.get_mut(&[0]).expand().unwrap();
    for note in ["一", "二"] {
        tree.get_mut(&[0, 0]).change_text(None, Some(note)).unwrap();
    }
    let path = dir.join("view.json");
    let mut state = Workspace::capture(&tree, 1.5, [31., -2.], 0.6);
    assert!(state.orders.reorder(tree.get_mut(&[0]), 0, 1));
    state.write(&path).unwrap();
    tree = Node::unloaded();
    assert!(tree.children.is_none() && tree.path.as_os_str().is_empty());
    assert!(Workspace::load(&mut tree).is_none());
    let saved: Workspace = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let mut reopened = Node::root(root).unwrap();
    saved.restore(&mut reopened);
    assert_eq!(reopened.get(&[0, 0]).name(), "b.txt");
    assert_eq!(reopened.get(&[0, 1]).notes, ["一", "二"]);
    assert_eq!(
        (saved.zoom, saved.offset, saved.split),
        (1.5, [31., -2.], 0.6)
    );
    fs::remove_dir_all(dir).unwrap();
}

pub fn now() -> u64 {
    std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_millis() as u64
}
fn theme_path() -> io::Result<PathBuf> {
    Ok(location(Path::new(""))?.with_file_name("appearance"))
}
pub fn theme() -> Option<bool> {
    fs::read_to_string(theme_path().ok()?).ok()?.parse().ok()
}
pub fn save_theme(dark: bool) -> io::Result<()> {
    let path = theme_path()?;
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, dark.to_string())
}
pub fn history(names: &mut Names) -> Vec<PathBuf> {
    let Ok(file) = location(Path::new("")) else {
        return vec![];
    };
    let Ok(entries) = fs::read_dir(file.parent().unwrap()) else {
        return vec![];
    };
    sorted_history(entries, names)
}
fn sorted_history(entries: fs::ReadDir, names: &mut Names) -> Vec<PathBuf> {
    let mut rows: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension()? != "json" {
                return None;
            }
            let state: Workspace = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
            if !state.root.is_absolute()
                || location(&state.root).ok()?.file_name()? != path.file_name()?
            {
                return None;
            }
            let time = if state.opened == 0 {
                entry
                    .metadata()
                    .ok()?
                    .modified()
                    .ok()?
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()?
                    .as_millis() as u64
            } else {
                state.opened
            };
            if !state.name.trim().is_empty() {
                names.insert(state.root.clone(), state.name);
            }
            Some((time, state.root))
        })
        .collect();
    rows.sort_unstable_by(|a, b| b.cmp(a));
    rows.into_iter().map(|(_, path)| path).collect()
}

#[test]
fn history_uses_open_time_and_ignores_invalid_entries() {
    let dir = env::temp_dir().join(format!("branch-history-{}-{}", std::process::id(), now()));
    fs::create_dir_all(&dir).unwrap();
    let paths = [dir.join("new"), dir.join("old")];
    for (path, time) in paths.iter().zip([20, 10]) {
        fs::create_dir(path).unwrap();
        let root = Node::root(path.clone()).unwrap();
        let mut state = Workspace::capture(&root, 1., [0., 0.], 0.4);
        state.opened = time;
        if time == 20 {
            state.name = "企劃工作室".into();
        }
        state
            .write(&dir.join(location(path).unwrap().file_name().unwrap()))
            .unwrap();
    }
    fs::write(dir.join("broken.json"), "{").unwrap();
    let mut names = Names::new();
    assert_eq!(
        sorted_history(fs::read_dir(&dir).unwrap(), &mut names),
        paths
    );
    assert_eq!(names[&paths[0]], "企劃工作室");
    assert!(!names.contains_key(&paths[1]));
    fs::remove_dir_all(dir).unwrap();
}

pub fn direction() -> Direction {
    theme_path()
        .ok()
        .and_then(|p| fs::read(p.with_file_name("direction")).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
pub fn save_direction(direction: Direction) -> io::Result<()> {
    let path = theme_path()?.with_file_name("direction");
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, serde_json::to_vec(&direction)?)
}

/// Whether image files show thumbnails on the map. Off unless switched on.
pub fn thumbnails() -> bool {
    theme_path()
        .ok()
        .and_then(|p| fs::read_to_string(p.with_file_name("thumbnails")).ok())
        .is_some_and(|s| s == "true")
}
pub fn save_thumbnails(on: bool) -> io::Result<()> {
    let path = theme_path()?.with_file_name("thumbnails");
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, on.to_string())
}

/// Whether the new user's card on the home page has been closed.
pub fn guide_dismissed() -> bool {
    theme_path().is_ok_and(|p| p.with_file_name("guide-dismissed").exists())
}
pub fn dismiss_guide() -> io::Result<()> {
    let path = theme_path()?.with_file_name("guide-dismissed");
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, "true")
}

fn scheme_path() -> io::Result<PathBuf> {
    Ok(theme_path()?.with_file_name("scheme"))
}
fn read_scheme(path: &Path) -> Scheme {
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
fn write_scheme(path: &Path, scheme: Scheme) -> io::Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temp, serde_json::to_vec(&scheme)?)?;
    fs::rename(temp, path)
}
/// The map colour preset, shared by every workspace.
pub fn scheme() -> Scheme {
    scheme_path().map_or_else(|_| Scheme::default(), |p| read_scheme(&p))
}
pub fn save_scheme(scheme: Scheme) -> io::Result<()> {
    write_scheme(&scheme_path()?, scheme)
}

#[test]
fn scheme_survives_a_restart_and_bad_files_fall_back() {
    let dir = env::temp_dir().join(format!("branch-scheme-{}-{}", std::process::id(), now()));
    let path = dir.join("nested").join("scheme");
    assert_eq!(read_scheme(&path), Scheme::default());
    for scheme in Scheme::ALL {
        write_scheme(&path, scheme).unwrap();
        assert_eq!(read_scheme(&path), scheme);
    }
    fs::write(&path, "\"Unknown\"").unwrap();
    assert_eq!(read_scheme(&path), Scheme::default());
    fs::write(&path, [0xff, 0x00]).unwrap();
    assert_eq!(read_scheme(&path), Scheme::default());
    fs::remove_dir_all(dir).unwrap();
}

pub fn shortcut() -> String {
    theme_path()
        .ok()
        .and_then(|p| fs::read_to_string(p.with_file_name("search-shortcut")).ok())
        .unwrap_or_else(|| "Ctrl+K".into())
}
pub fn save_shortcut(value: &str) -> io::Result<()> {
    let path = theme_path()?.with_file_name("search-shortcut");
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, value)
}

fn legacy_size() -> usize {
    PAGE
}
pub fn pagination() -> crate::pagination::Pagination {
    theme_path()
        .ok()
        .and_then(|p| fs::read(p.with_file_name("pagination")).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
pub fn save_pagination(value: crate::pagination::Pagination) -> io::Result<()> {
    let path = theme_path()?.with_file_name("pagination");
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, serde_json::to_vec(&value)?)
}
