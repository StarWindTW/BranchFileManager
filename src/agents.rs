use super::*;
use std::{
    fs::File,
    path::{Component, Path},
    time::SystemTime,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Identity(u64, u64);
fn denied() -> io::Error {
    io::Error::other("工作區位置或檔案已變更，請重新檢查")
}

#[cfg(target_os = "linux")]
mod local {
    use super::*;
    use rustix::fs::*;
    use std::os::unix::fs::MetadataExt;
    pub struct Root(File);
    pub fn identity(f: &File) -> io::Result<Identity> {
        let m = f.metadata()?;
        if !(m.is_dir() || (m.is_file() && m.nlink() == 1)) {
            return Err(denied());
        }
        Ok(Identity(m.dev(), m.ino()))
    }
    impl Root {
        pub fn open(path: &Path) -> io::Result<Self> {
            Ok(Self(
                openat2(
                    CWD,
                    path,
                    OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
                    Mode::empty(),
                    ResolveFlags::NO_SYMLINKS,
                )?
                .into(),
            ))
        }
        pub fn id(&self) -> io::Result<Identity> {
            identity(&self.0)
        }
        pub fn child(&self, name: &str, dir: bool) -> io::Result<File> {
            let flags = OFlags::PATH
                | OFlags::CLOEXEC
                | if dir {
                    OFlags::DIRECTORY
                } else {
                    OFlags::empty()
                };
            Ok(openat2(
                &self.0,
                name,
                flags,
                Mode::empty(),
                ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
            )?
            .into())
        }
        pub fn move_one(&self, name: &str, group: &str) -> io::Result<()> {
            match mkdirat(&self.0, group, Mode::RWXU) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => (),
                Err(e) => return Err(e.into()),
            }
            let dest = self.child(group, true)?;
            renameat_with(&self.0, name, &dest, name, RenameFlags::NOREPLACE)?;
            Ok(())
        }
    }
}
#[cfg(windows)]
mod local {
    use super::*;
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::*;
    pub struct Root(PathBuf, Vec<File>);
    pub fn identity(f: &File) -> io::Result<Identity> {
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        // The File owns the live handle for this call.
        if unsafe { GetFileInformationByHandle(f.as_raw_handle().cast(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 && info.nNumberOfLinks != 1)
        {
            return Err(denied());
        }
        Ok(Identity(
            info.dwVolumeSerialNumber as u64,
            ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
        ))
    }
    fn checked(path: &Path, dir: bool) -> io::Result<File> {
        let f = File::options()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(if dir {
                FILE_SHARE_READ
            } else {
                FILE_SHARE_READ | FILE_SHARE_DELETE
            })
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        identity(&f)?;
        if f.metadata()?.is_dir() != dir {
            return Err(denied());
        }
        Ok(f)
    }
    impl Root {
        pub fn open(path: &Path) -> io::Result<Self> {
            use std::path::Prefix;
            if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
            {
                return Err(denied());
            }
            // Pin each directory before resolving the next component.
            let mut guards = vec![];
            let mut current = PathBuf::new();
            for part in path.components() {
                current.push(part.as_os_str());
                match part {
                    Component::Normal(_) => guards.push(checked(&current, true)?),
                    Component::Prefix(_) | Component::RootDir => (),
                    _ => return Err(denied()),
                }
            }
            Ok(Self(current, guards))
        }
        pub fn id(&self) -> io::Result<Identity> {
            identity(self.1.last().ok_or_else(denied)?)
        }
        pub fn child(&self, name: &str, dir: bool) -> io::Result<File> {
            checked(&self.0.join(name), dir)
        }
        pub fn move_one(&self, name: &str, group: &str) -> io::Result<()> {
            let dir = self.0.join(group);
            match std::fs::create_dir(&dir) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e),
            }
            let _guard = self.child(group, true)?;
            win::rename(&self.0.join(name), &dir.join(name))
        }
    }
}
fn scope(path: &Path) -> io::Result<local::Root> {
    if !path.is_absolute()
        || path.parent().is_none()
        || path.components().any(|c| matches!(c, Component::ParentDir))
    {
        return Err(denied());
    }
    local::Root::open(path)
}
pub fn bind(path: &Path) -> Option<Identity> {
    scope(path).and_then(|r| r.id()).ok()
}
fn leaf(name: &str) -> bool {
    !name.starts_with('.')
        && !name.ends_with([' ', '.'])
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
        && matches!(
            Path::new(name).components().next(),
            Some(Component::Normal(_))
        )
}
#[derive(PartialEq)]
struct Stamp(Identity, u64, SystemTime);
fn stamp(root: &local::Root, name: &str) -> io::Result<Stamp> {
    if !leaf(name) {
        return Err(denied());
    }
    let f = root.child(name, false)?;
    let m = f.metadata()?;
    if !m.is_file() {
        return Err(denied());
    }
    Ok(Stamp(local::identity(&f)?, m.len(), m.modified()?))
}
struct Item {
    name: String,
    group: String,
    stamp: Stamp,
    selected: bool,
}
pub struct Plan {
    path: PathBuf,
    id: Identity,
    month: bool,
    items: Vec<Item>,
}
impl Plan {
    fn create(node: &Node, binding: Option<Identity>, month: bool) -> io::Result<Self> {
        use search::Kind::*;
        let root = scope(&node.path)?;
        let id = root.id()?;
        if Some(id) != binding {
            return Err(denied());
        }
        let mut items = vec![];
        for child in node.children.iter().flatten().filter(|n| !n.folder) {
            let Some(name) = child.path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let Ok(stamp) = stamp(&root, name) else {
                continue;
            };
            let group = if month {
                let Some(date) = tree::timestamp(stamp.2) else {
                    continue;
                };
                date[..7].replace('/', "-")
            } else {
                match search::kind(&child.path, false) {
                    Document => "文件",
                    Picture => "圖片",
                    Media => "影音",
                    Archive => "壓縮檔",
                    Code => "程式碼",
                    _ => continue,
                }
                .to_string()
            };
            if leaf(&group) {
                items.push(Item {
                    name: name.into(),
                    group,
                    stamp,
                    selected: true,
                });
            }
        }
        items.sort_by(|a, b| a.group.cmp(&b.group).then(a.name.cmp(&b.name)));
        Ok(Self {
            path: node.path.clone(),
            id,
            month,
            items,
        })
    }
    fn execute(self, path: &Path) -> io::Result<(Vec<(PathBuf, PathBuf)>, usize)> {
        if path != self.path {
            return Err(denied());
        }
        let root = scope(path)?;
        if root.id()? != self.id {
            return Err(denied());
        }
        let mut moved = vec![];
        let mut skipped = 0;
        for item in self.items.into_iter().filter(|i| i.selected) {
            if !leaf(&item.group)
                || stamp(&root, &item.name).ok() != Some(item.stamp)
                || root.move_one(&item.name, &item.group).is_err()
            {
                skipped += 1;
            } else {
                moved.push((path.join(&item.name), path.join(item.group).join(item.name)));
            }
        }
        Ok((moved, skipped))
    }
}

impl Manager {
    fn apply_plan(&mut self, cx: &mut Context<Self>) -> io::Result<()> {
        let plan = self.plan.take().ok_or_else(denied)?;
        if self.page != Page::Agents || Some(plan.id) != self.agent_root {
            return Err(denied());
        }
        let (moves, skipped) = plan.execute(&self.root.path)?;
        self.message = format!(
            "已移動 {} 個檔案，跳過 {skipped} 個（同名、檔案變動或權限限制）",
            moves.len()
        );
        if moves.is_empty() {
            return Ok(());
        }
        self.folder_key.clear();
        self.selected.clear();
        self.preview = None;
        self.slide = None;
        self.reveal = 0.;
        self.search = None;
        self.spotlight = None;
        self.sorting = Default::default();
        // Update only known nodes. Never traverse an existing destination to refresh it.
        let children = self.root.children.get_or_insert_with(Vec::new);
        for (old, new) in moves {
            self.colors.rename(&old, &new);
            self.orders.forget(&old);
            children.retain(|n| n.path != old);
            let dir = new.parent().unwrap();
            if let Some(n) = children.iter_mut().find(|n| n.path == dir) {
                n.children = None;
            } else {
                children.push(Node {
                    path: dir.to_owned(),
                    page_size: self.root.page_size,
                    ..Node::unloaded()
                });
            }
        }
        children.sort_by_cached_key(tree::sort_key);
        self.root.page = 0;
        self.orders.apply(&mut self.root);
        self.schedule_save(cx);
        Ok(())
    }
    pub fn agent_page(&self, cx: &Context<Self>) -> Div {
        let p = reader::palette(self.dark);
        let mut page = div()
            .flex()
            .flex_col()
            .gap_4()
            .w_full()
            .child(
                div()
                    .text_size(px(26.))
                    .font_weight(FontWeight::BOLD)
                    .child("Agents"),
            )
            .child(self.connect_section(cx))
            .child(
                div()
                    .mt_4()
                    .pt_4()
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .text_size(px(20.))
                    .font_weight(FontWeight::BOLD)
                    .child("檔案整理助手"),
            )
            .child(div().text_color(rgb(p.gray)).child(
                "這是 Branchfile 內建的本機小工具，和 AI Agent 無關。僅整理工作區根目錄的檔案，保留子資料夾內容。",
            ));
        if self.root.path.as_os_str().is_empty() {
            return page.child("請先到首頁開啟要整理的工作區。");
        }
        page = page.child(
            div()
                .p_4()
                .rounded_xl()
                .bg(rgb(p.surface))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(self.workspace_name(&self.root.path)),
                )
                .child(
                    div()
                        .text_color(rgb(p.gray))
                        .child(self.root.path.display().to_string()),
                ),
        );
        if self.agent_root.is_none() {
            return page.child("無法安全確認工作區位置，已停用整理。請選擇本機一般資料夾。");
        }
        let mut modes = div().flex().gap_2();
        for (month, label) in [(false, "依檔案類型"), (true, "依修改月份")] {
            let active = self.plan.as_ref().is_some_and(|plan| plan.month == month);
            modes = modes.child(
                div()
                    .id(label)
                    .px_4()
                    .py_2()
                    .rounded_lg()
                    .cursor_pointer()
                    .bg(rgb(if active { ACCENT } else { p.surface }))
                    .when(active, |d| d.text_color(rgb(0xffffff)))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.message.clear();
                        this.plan = match Plan::create(&this.root, this.agent_root, month) {
                            Ok(plan) => Some(plan),
                            Err(e) => {
                                this.message = e.to_string();
                                None
                            }
                        };
                        cx.notify();
                    })),
            );
        }
        page = page.child(modes);
        if !self.message.is_empty() {
            page = page.child(self.message.clone());
        }
        let Some(plan) = &self.plan else {
            return page.child("選擇整理方式以預覽搬移清單。確認前不會修改檔案。");
        };
        if plan.items.is_empty() {
            return page.child("沒有符合條件的檔案。");
        }
        let count = plan.items.iter().filter(|i| i.selected).count();
        page = page
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(format!("搬移預覽　{count} / {}", plan.items.len()))
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("discard")
                            .cursor_pointer()
                            .p_2()
                            .child("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.plan = None;
                                cx.notify();
                            })),
                    )
                    .when(count > 0, |d| {
                        d.child(
                            div()
                                .id("apply-plan")
                                .cursor_pointer()
                                .rounded_lg()
                                .px_4()
                                .py_2()
                                .bg(rgb(ACCENT))
                                .text_color(rgb(0xffffff))
                                .child(format!("確認移動 {count} 個檔案"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Err(e) = this.apply_plan(cx) {
                                        this.message = e.to_string();
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .text_color(rgb(p.gray))
                    .child("點擊項目切換勾選。將建立缺少的資料夾，跳過同名檔案與連結。"),
            );
        let mut list = div().flex().flex_col().gap_1();
        for (i, item) in plan.items.iter().enumerate() {
            list = list.child(
                div()
                    .id(("agent-item", i))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .rounded_lg()
                    .bg(rgb(p.surface))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(p.hover_bg)))
                    .child(
                        div()
                            .size(px(18.))
                            .border_1()
                            .border_color(rgb(if item.selected { ACCENT } else { p.gray }))
                            .rounded_md()
                            .when(item.selected, |d| {
                                d.bg(rgb(ACCENT)).child(
                                    svg()
                                        .data(icons::CHECK)
                                        .size(px(16.))
                                        .text_color(rgb(0xffffff)),
                                )
                            }),
                    )
                    .child(div().flex_1().min_w_0().child(item.name.clone()))
                    .child(
                        svg()
                            .data(icons::CHEVRON_RIGHT)
                            .size(px(18.))
                            .text_color(rgb(p.gray)),
                    )
                    .child(
                        svg()
                            .data(icons::FOLDER)
                            .size(px(20.))
                            .text_color(rgb(icons::folder_color(self.dark))),
                    )
                    .child(item.group.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(item) =
                            this.plan.as_mut().and_then(|plan| plan.items.get_mut(i))
                        {
                            item.selected = !item.selected;
                        }
                        cx.notify();
                    })),
            );
        }
        page.child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[::core::prelude::v1::test]
    fn plan_is_scoped_and_never_overwrites() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path();
        for name in ["a.pdf", "b.pdf", "c.pdf", "d.pdf"] {
            fs::write(path.join(name), name).unwrap();
        }
        fs::create_dir(path.join("文件")).unwrap();
        fs::write(path.join("文件/b.pdf"), "keep").unwrap();
        let node = Node::root(path.to_owned()).unwrap();
        let make = || Plan::create(&node, bind(path), false).unwrap();
        assert!(make().execute(path.parent().unwrap()).is_err());
        let mut plan = make();
        assert_eq!(plan.items.len(), 4);
        plan.items[2].selected = false;
        fs::write(path.join("d.pdf"), "changed").unwrap();
        let (moved, skipped) = plan.execute(path).unwrap();
        assert_eq!((moved.len(), skipped), (1, 2));
        assert!(path.join("文件/a.pdf").is_file() && path.join("c.pdf").exists());
        assert_eq!(fs::read_to_string(path.join("文件/b.pdf")).unwrap(), "keep");
        assert!(
            Plan::create(&node, bind(path), true)
                .unwrap()
                .items
                .iter()
                .all(|i| i.group.len() == 7)
        );
        for name in ["..", "/tmp", "../escape", "C:escape", "a\\b", "x:stream"] {
            assert!(!leaf(name));
        }
    }
    #[cfg(target_os = "linux")]
    #[::core::prelude::v1::test]
    fn links_and_replaced_root_are_blocked() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("root");
        fs::create_dir(&path).unwrap();
        let external = tmp.path().join("outside.pdf");
        fs::write(&external, "safe").unwrap();
        symlink(&external, path.join("link.pdf")).unwrap();
        fs::hard_link(&external, path.join("hard.pdf")).unwrap();
        fs::write(path.join("a.pdf"), "a").unwrap();
        let node = Node::root(path.clone()).unwrap();
        let id = bind(&path);
        let plan = Plan::create(&node, id, false).unwrap();
        assert_eq!(plan.items.len(), 1);
        symlink(tmp.path(), path.join("文件")).unwrap();
        assert_eq!(plan.execute(&path).unwrap().1, 1);
        assert!(!tmp.path().join("a.pdf").exists());
        let plan = Plan::create(&node, id, false).unwrap();
        fs::rename(&path, tmp.path().join("old")).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(plan.execute(&path).is_err());
        assert_eq!(fs::read_to_string(external).unwrap(), "safe");
    }
}
