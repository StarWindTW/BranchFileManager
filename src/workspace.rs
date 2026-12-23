use crate::{Manager, Node, PAGE};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
pub struct Workspace {
    #[serde(default)]
    pub dark: bool,
    root: PathBuf,
    pub zoom: f32,
    pub offset: [f32; 2],
    pub split: f32,
    expanded: BTreeMap<PathBuf, usize>,
}

fn location(root: &Path) -> io::Result<PathBuf> {
    #[cfg(windows)]
    let base = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/state")));
    let mut key = DefaultHasher::new();
    root.hash(&mut key);
    Ok(base
        .ok_or_else(|| io::Error::other("找不到使用者設定目錄"))?
        .join("Branchfile")
        .join(format!("{:016x}.json", key.finish())))
}
impl Workspace {
    fn capture(root: &Node, zoom: f32, offset: [f32; 2], split: f32) -> Self {
        let mut state = Self {
            dark: false,
            root: root.path.clone(),
            zoom,
            offset,
            split,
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
        if let Some(children) = &mut node.children {
            node.page = (*page).min(children.len().saturating_sub(1) / PAGE);
            for child in children {
                self.restore(child)
            }
        }
    }
    pub fn load(root: &mut Node) -> Option<Self> {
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
    pub fn save_workspace(&self) -> io::Result<()> {
        let mut state = Workspace::capture(
            &self.root,
            self.zoom,
            [self.offset.x.into(), self.offset.y.into()],
            self.split,
        );
        state.dark = self.dark;
        state.write(&location(&self.root.path)?)
    }
}
#[test]
fn reopen_nested_notes_and_view() {
    let dir = env::temp_dir().join(format!("branch-session-{}", std::process::id()));
    let root = dir.join("root");
    fs::create_dir_all(root.join("nested")).unwrap();
    fs::write(root.join("nested/a.txt"), "original").unwrap();
    let mut tree = Node::root(root.clone()).unwrap();
    tree.get_mut(&[0]).expand().unwrap();
    for note in ["一", "二"] {
        tree.get_mut(&[0, 0]).change_text(None, Some(note)).unwrap();
    }
    let path = dir.join("view.json");
    Workspace::capture(&tree, 1.5, [31., -2.], 0.6)
        .write(&path)
        .unwrap();
    let saved: Workspace = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let mut reopened = Node::root(root).unwrap();
    saved.restore(&mut reopened);
    assert_eq!(reopened.get(&[0, 0]).notes, ["一", "二"]);
    assert_eq!(
        (saved.zoom, saved.offset, saved.split),
        (1.5, [31., -2.], 0.6)
    );
    fs::remove_dir_all(dir).unwrap();
}
