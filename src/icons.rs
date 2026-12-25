use std::path::Path;
// Google Material Icons, Round, Apache-2.0.
pub const HOME: &[u8] = include_bytes!("../assets/material/home.svg");
pub const FOLDER_OPEN: &[u8] = include_bytes!("../assets/material/folder_open.svg");
pub const SETTINGS: &[u8] = include_bytes!("../assets/material/settings.svg");
pub const SEARCH: &[u8] = include_bytes!("../assets/material/search.svg");
pub const CLOSE: &[u8] = include_bytes!("../assets/material/close.svg");
pub const CHEVRON_LEFT: &[u8] = include_bytes!("../assets/material/chevron_left.svg");
pub const CHEVRON_RIGHT: &[u8] = include_bytes!("../assets/material/chevron_right.svg");
pub const ADD: &[u8] = include_bytes!("../assets/material/add.svg");
pub const REMOVE: &[u8] = include_bytes!("../assets/material/remove.svg");
pub const CHECK: &[u8] = include_bytes!("../assets/material/check.svg");
pub const FOLDER: &[u8] = include_bytes!("../assets/material/folder.svg");
pub const IMAGE: &[u8] = include_bytes!("../assets/material/image.svg");

pub fn folder_color(dark: bool) -> u32 {
    if dark { 0xffd54f } else { 0xe9a400 }
}
pub fn item(path: &Path, folder: bool, dark: bool) -> (&'static [u8], u32) {
    if folder {
        return (FOLDER, folder_color(dark));
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (data, light, night): (&'static [u8], u32, u32) = match ext.as_str() {
        "txt" | "log" => (
            include_bytes!("../assets/material/article.svg"),
            0x475569,
            0xcbd5e1,
        ),
        "doc" | "docx" | "odt" | "rtf" | "docm" => (
            include_bytes!("../assets/material/description.svg"),
            0x1456ba,
            0x76baff,
        ),
        "json" | "jsonl" | "json5" => (
            include_bytes!("../assets/material/data_object.svg"),
            0x995500,
            0xffd166,
        ),
        "csv" | "xls" | "xlsx" | "ods" | "tsv" | "xlsm" => (
            include_bytes!("../assets/material/table_chart.svg"),
            0x087448,
            0x58e4a4,
        ),
        "pdf" => (
            include_bytes!("../assets/material/picture_as_pdf.svg"),
            0xc62828,
            0xff8484,
        ),
        "png" | "jpg" | "jpeg" | "webp" | "svg" | "gif" | "bmp" | "tiff" | "avif" | "heic" => (
            include_bytes!("../assets/material/image.svg"),
            0x7734ba,
            0xc4a1ff,
        ),
        "mp3" | "wav" | "ogg" | "flac" | "m4a" => (
            include_bytes!("../assets/material/audio_file.svg"),
            0xac1766,
            0xff8fc6,
        ),
        "mp4" | "mov" | "avi" | "mkv" | "webm" => (
            include_bytes!("../assets/material/video_file.svg"),
            0x5935c2,
            0xaea3ff,
        ),
        "zip" | "jar" | "war" | "apk" | "rar" | "tar" | "gz" | "7z" | "xz" => (
            include_bytes!("../assets/material/folder_zip.svg"),
            0x975604,
            0xffb95b,
        ),
        "ppt" | "pptx" | "pptm" | "odp" => (
            include_bytes!("../assets/material/slideshow.svg"),
            0xc44313,
            0xff996c,
        ),
        "md" | "markdown" => (
            include_bytes!("../assets/material/notes.svg"),
            0x065e92,
            0x81d4fa,
        ),
        "js" | "jsx" | "mjs" => (
            include_bytes!("../assets/material/javascript.svg"),
            0x996000,
            0xffda56,
        ),
        "html" | "htm" => (
            include_bytes!("../assets/material/html.svg"),
            0xc44313,
            0xff996c,
        ),
        "css" => (
            include_bytes!("../assets/material/css.svg"),
            0x155cc0,
            0x85bcff,
        ),
        "rs" | "py" | "pyw" | "pyi" | "pyx" | "ipynb" | "h" | "hpp" | "cs" | "php" | "vue"
        | "svelte" | "kt" | "swift" | "dart" | "rb" | "lua" | "sql" | "ps1" | "bat" | "cmd"
        | "bash" | "zsh" | "ini" | "cfg" | "conf" | "ts" | "tsx" | "xml" | "c" | "cpp" | "go"
        | "java" | "sh" | "yaml" | "yml" | "toml" => (
            include_bytes!("../assets/material/code.svg"),
            0x006b75,
            0x5eead4,
        ),
        _ => (
            include_bytes!("../assets/material/insert_drive_file.svg"),
            0x485970,
            0xc3cee0,
        ),
    };
    (data, if dark { night } else { light })
}
#[test]
fn app_icon_has_every_size() {
    let ico = include_bytes!("../assets/icon/branchfile.ico");
    let count = usize::from(ico[4]);
    let sizes: Vec<u32> = (0..count)
        .map(|i| match ico[6 + 16 * i] {
            0 => 256,
            s => s.into(),
        })
        .collect();
    assert_eq!(sizes, [16, 20, 24, 32, 40, 48, 64, 128, 256]);
    assert!(crate::window_icon().is_some_and(|i| i.dimensions() == (256, 256)));
}

#[test]
fn icons_follow_extensions() {
    for dark in [false, true] {
        let file = |name: &str| item(Path::new(name), false, dark);
        assert_eq!(file("A.DocX"), file("b.doc"));
        assert_ne!(file("a.txt"), file("a.json"));
        assert_eq!(file("x"), file("a.unknown"));
        assert_eq!(
            item(Path::new("folder.doc"), true, dark),
            (FOLDER, folder_color(dark))
        );
        assert_ne!(file("a.xlsx").1, file("a.doc").1);
        assert_ne!(file("a.pdf").1, file("a.doc").1);
    }
}

pub(super) fn menu(action: super::Action) -> &'static [u8] {
    use super::{Action, Edit};
    match action {
        Action::Reveal => FOLDER_OPEN,
        Action::Edit(Edit::Workspace) => include_bytes!("../assets/material/create_new_folder.svg"),
        Action::MovePage(delta) => {
            if delta < 0 {
                CHEVRON_LEFT
            } else {
                CHEVRON_RIGHT
            }
        }
        Action::Preview => include_bytes!("../assets/material/visibility.svg"),
        Action::Open => include_bytes!("../assets/material/open_in_new.svg"),
        Action::CopyFile => include_bytes!("../assets/material/content_copy.svg"),
        Action::CopyPath => include_bytes!("../assets/material/link.svg"),
        Action::Edit(Edit::Rename) => {
            include_bytes!("../assets/material/drive_file_rename_outline.svg")
        }
        Action::Edit(Edit::New { file: true, .. }) => {
            include_bytes!("../assets/material/note_add.svg")
        }
        Action::Edit(Edit::New { file: false, .. }) => {
            include_bytes!("../assets/material/create_new_folder.svg")
        }
        Action::Edit(Edit::Text(_)) => include_bytes!("../assets/material/post_add.svg"),
        Action::Edit(Edit::Color(_)) => include_bytes!("../assets/material/palette.svg"),
        Action::Sort(_) => include_bytes!("../assets/material/sort_by_alpha.svg"),
        Action::Refresh => include_bytes!("../assets/material/refresh.svg"),
        Action::Edit(Edit::Delete) => include_bytes!("../assets/material/delete_outline.svg"),
        _ => unreachable!("action outside context menu"),
    }
}
