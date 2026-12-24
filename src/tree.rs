#[cfg(target_os = "linux")]
use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const NOTE: &str = "user.branchfile.note";
#[cfg(windows)]
fn stream(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(":");
    name.push(NOTE);
    PathBuf::from(name)
}
pub(crate) fn notes(path: &Path) -> Vec<String> {
    let mut buf = [0u8; 2048];
    #[cfg(windows)]
    let len = {
        use std::io::Read;
        if path.is_symlink() {
            return vec![];
        }
        fs::File::open(stream(path))
            .and_then(|mut f| f.read(&mut buf))
            .unwrap_or(0)
    };
    #[cfg(target_os = "linux")]
    let len = rustix::fs::lgetxattr(path, NOTE, &mut buf[..]).unwrap_or(0);
    // NUL separates entries and cannot occur in the single-line editor.
    // Legacy attributes contain just one unseparated string.
    String::from_utf8_lossy(&buf[..len])
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
pub const PAGE: usize = 12;
#[derive(Debug)]
pub struct Node {
    pub path: PathBuf,
    pub folder: bool,
    pub notes: Vec<String>,
    pub length: u64,
    pub modified: String,
    pub children: Option<Vec<Node>>,
    pub page_size: usize,
    pub page: usize,
}

pub fn sort_key(n: &Node) -> (bool, String) {
    (!n.folder, n.name().to_lowercase())
}
impl Node {
    pub fn repaginate(&mut self, size: usize, selected: Option<&[usize]>) {
        let anchor = self.page.saturating_mul(self.page_size);
        self.page_size = size;
        self.page = 0;
        if let Some(children) = &mut self.children {
            let focus = selected.and_then(|path| path.split_first());
            self.page = focus
                .map_or(anchor, |(&i, _)| i)
                .min(children.len().saturating_sub(1))
                / size;
            for (i, child) in children.iter_mut().enumerate() {
                child.repaginate(
                    size,
                    focus.and_then(|(&index, tail)| (index == i).then_some(tail)),
                );
            }
        }
    }
    pub fn unloaded() -> Self {
        Node {
            path: PathBuf::new(),
            folder: true,
            notes: vec![],
            length: 0,
            modified: String::new(),
            children: None,
            page_size: PAGE,
            page: 0,
        }
    }
    pub fn root(path: PathBuf) -> io::Result<Self> {
        let mut node = Self {
            notes: notes(&path),
            path,
            folder: true,
            length: 0,
            modified: String::new(),
            children: None,
            page_size: PAGE,
            page: 0,
        };
        node.expand()?;
        Ok(node)
    }
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
            .into_owned()
    }
    pub fn expand(&mut self) -> io::Result<()> {
        let mut entries = fs::read_dir(&self.path)?
            .map(|e| {
                let e = e?;
                let m = e.metadata()?;
                Ok(Self {
                    notes: notes(&e.path()),
                    path: e.path(),
                    folder: m.is_dir(),
                    length: m.len(),
                    modified: m
                        .modified()
                        .ok()
                        .and_then(timestamp)
                        .unwrap_or_else(|| "—".into()),
                    children: None,
                    page_size: self.page_size,
                    page: 0,
                })
            })
            .collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_cached_key(sort_key);
        if let Some(old) = self.children.take() {
            let mut old: std::collections::HashMap<_, _> = old
                .into_iter()
                .filter(|n| n.children.is_some())
                .map(|n| (n.path.clone(), n))
                .collect();
            for e in entries.iter_mut().filter(|n| n.folder) {
                if let Some(n) = old.remove(&e.path) {
                    *e = n
                }
            }
        }
        self.page = self
            .page
            .min(entries.len().saturating_sub(1) / self.page_size);
        self.children = Some(entries);
        Ok(())
    }
    pub fn get(&self, index: &[usize]) -> &Self {
        index
            .iter()
            .fold(self, |n, i| &n.children.as_ref().unwrap()[*i])
    }
    pub fn get_mut(&mut self, index: &[usize]) -> &mut Self {
        index
            .iter()
            .fold(self, |n, i| &mut n.children.as_mut().unwrap()[*i])
    }
    pub fn change_text(&mut self, index: Option<usize>, value: Option<&str>) -> io::Result<()> {
        let mut next = self.notes.clone();
        if let Some(text) = value {
            let text = text.trim();
            if text.is_empty() || text.contains('\0') {
                return Err(io::Error::other("請輸入文字"));
            }
            if let Some(i) = index {
                next[i] = text.into();
            } else {
                next.push(text.into());
            }
        } else if let Some(i) = index {
            next.remove(i);
        }
        let encoded = next.join("\0");
        if encoded.len() > 2048 {
            return Err(io::Error::other("此項目的文字合計最多 2048 位元組"));
        }
        #[cfg(windows)]
        {
            if self.path.is_symlink() {
                return Err(io::Error::other("無法在連結上加入文字"));
            }
            fs::write(stream(&self.path), encoded.as_bytes())?;
        }
        #[cfg(target_os = "linux")]
        if next.is_empty() {
            rustix::fs::lremovexattr(&self.path, NOTE)?;
        } else {
            rustix::fs::lsetxattr(
                &self.path,
                NOTE,
                encoded.as_bytes(),
                rustix::fs::XattrFlags::empty(),
            )?;
        }
        self.notes = next;
        Ok(())
    }
    pub fn edit(&mut self, original: Option<&Path>, name: &str, file: bool) -> io::Result<usize> {
        if name.trim().is_empty() || Path::new(name).file_name() != Some(name.as_ref()) {
            return Err(io::Error::other("請輸入單一名稱，不可包含路徑"));
        }
        #[cfg(windows)]
        if name.contains(':') || name.ends_with([' ', '.']) {
            return Err(io::Error::other("無效的 Windows 名稱"));
        }
        let dest = self.path.join(name);
        if let Some(src) = original {
            if src != dest {
                #[cfg(windows)]
                crate::win::rename(src, &dest)?;
                #[cfg(target_os = "linux")]
                renameat_with(CWD, src, CWD, &dest, RenameFlags::NOREPLACE)?;
            }
        } else {
            if file {
                fs::File::create_new(&dest)?;
            } else {
                fs::create_dir(&dest)?;
            }
        }
        self.expand()?;
        let i = self
            .children
            .as_ref()
            .unwrap()
            .iter()
            .position(|n| n.path == dest)
            .ok_or_else(|| io::Error::other("找不到新項目"))?;
        self.page = i / self.page_size;
        Ok(i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn operations() {
        let dir = std::env::temp_dir().join(format!("branchfile-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("a"), "keep").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&dir, dir.join("link")).unwrap();
        let mut root = Node::root(dir.clone()).unwrap();
        #[cfg(unix)]
        assert!(!root.get(&[1]).folder);
        for bad in ["", "..", ".", "../foo", "/tmp", "a/"] {
            assert!(root.edit(None, bad, false).is_err());
        }
        assert_eq!(root.edit(None, "資料", false).unwrap(), 0);
        assert!(root.edit(None, "資料", false).is_err());
        let i = root.edit(None, "短文.txt", true).unwrap();
        let item = root.get_mut(&[i]);
        item.change_text(None, Some("草稿")).unwrap();
        assert_eq!(notes(&item.path), ["草稿"]);
        item.change_text(None, Some("待確認")).unwrap();
        item.change_text(Some(0), Some("一稿")).unwrap();
        assert_eq!(notes(&item.path), ["一稿", "待確認"]);
        assert!(item.change_text(None, Some(&"x".repeat(2049))).is_err());
        item.change_text(Some(0), None).unwrap();
        assert!(root.edit(None, "a", true).is_err());
        let j = root
            .edit(Some(&dir.join("短文.txt")), "改名.txt", false)
            .unwrap();
        assert_eq!(root.get(&[j]).notes, ["待確認"]);
        let src = dir.join("資料");
        assert!(root.edit(Some(&src), "a", false).is_err());
        assert_eq!(fs::read_to_string(dir.join("a")).unwrap(), "keep");
        root.edit(Some(&src), "新名稱", false).unwrap();
        assert!(dir.join("新名稱").is_dir());
        fs::remove_dir_all(dir).unwrap();
    }
}

pub(crate) fn timestamp(t: std::time::SystemTime) -> Option<String> {
    use time::{OffsetDateTime, UtcOffset};
    let date = OffsetDateTime::from(t).checked_to_offset(UtcOffset::from_hms(8, 0, 0).ok()?)?;
    Some(format!(
        "{:04}/{:02}/{:02} {:02}:{:02}",
        date.year(),
        date.month() as u8,
        date.day(),
        date.hour(),
        date.minute()
    ))
}

#[test]
fn timestamp_rolls_date_forward_in_taipei() {
    assert_eq!(
        timestamp(std::time::UNIX_EPOCH + std::time::Duration::from_secs(60000)).as_deref(),
        Some("1970/01/02 00:40")
    );
}

#[cfg(windows)]
pub use crate::win::recycle;
#[cfg(target_os = "linux")]
pub fn recycle(path: &Path) -> io::Result<()> {
    let output = std::process::Command::new("gio")
        .arg("trash")
        .arg("--")
        .arg(path)
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "無法移至回收筒 {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

impl Node {
    pub fn delete_file(
        &mut self,
        index: usize,
        trash: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let children = self
            .children
            .as_mut()
            .ok_or_else(|| io::Error::other("請重新整理目錄"))?;
        let file = children
            .get(index)
            .ok_or_else(|| io::Error::other("找不到檔案"))?;
        if file.folder || !fs::symlink_metadata(&file.path)?.is_file() {
            return Err(io::Error::other("僅能刪除一般檔案"));
        }
        trash(&file.path)?;
        children.remove(index);
        self.page = self
            .page
            .min(children.len().saturating_sub(1) / self.page_size);
        Ok(())
    }
}

#[test]
fn deletion_handles_cancel_and_last_page() {
    let dir = std::env::temp_dir().join(format!("bf-delete-{}", std::process::id()));
    fs::create_dir_all(dir.join("folder")).unwrap();
    for i in 0..PAGE {
        fs::write(dir.join(format!("{i:02}.txt")), "keep").unwrap();
    }
    let mut root = Node::root(dir.clone()).unwrap();
    root.page = 1;
    assert!(root.delete_file(0, |_| panic!()).is_err());
    assert!(
        root.delete_file(PAGE, |_| Err(io::Error::other("cancel")))
            .is_err()
    );
    assert_eq!(root.page, 1);
    let path = root.get(&[PAGE]).path.clone();
    root.delete_file(PAGE, |p| fs::rename(p, dir.join("folder/recovered")))
        .unwrap();
    assert!(!path.exists());
    assert_eq!(root.page, 0);
    assert_eq!(root.children.unwrap().len(), PAGE);
    fs::remove_dir_all(dir).unwrap();
}
