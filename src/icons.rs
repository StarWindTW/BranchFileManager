use std::path::Path;

// Monochrome 24-unit line drawings. GPUI applies the same ink to every type.
macro_rules! glyph {
    ($path:literal) => {
        concat!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d=""#, $path, r#""/></svg>"#).as_bytes()
    };
}
pub const FOLDER: &[u8] = glyph!("M2 6Q2 4 4 4H10L12 7H20Q22 7 22 9V18Q22 20 20 20H4Q2 20 2 18Z");
pub const CLOSE: &[u8] = glyph!("M6 6L18 18M18 6L6 18");
pub fn file(path: &Path) -> &'static [u8] {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "txt" | "log" => glyph!("M5 2h10l4 4v16H5z M14 2v5h5 M8 11h8 M8 15h8 M8 19h4"),
        "doc" | "docx" | "odt" | "rtf" => glyph!("M5 2h14v20H5z M7.5 8l2 8 2.5-6 2.5 6 2-8"),
        "json" | "jsonl" | "json5" => glyph!(
            "M9 3Q6 3 6 6v3q0 3-3 3 3 0 3 3v3q0 3 3 3 M15 3q3 0 3 3v3q0 3 3 3-3 0-3 3v3q0 3-3 3 M12 9v.5 M12 14v.5"
        ),
        "csv" | "xls" | "xlsx" | "ods" | "tsv" => {
            glyph!("M3 4h18v16H3z M3 9h18 M3 14h18 M9 9v11 M15 9v11")
        }
        "pdf" => glyph!("M5 2h14v20H5z M7 17C15 10 13 4 11 6S13 16 17 15 8 11 7 17Z"),
        "png" | "jpg" | "jpeg" | "webp" | "svg" | "gif" | "bmp" | "tiff" | "avif" | "heic" => {
            glyph!("M2 4h20v16H2z M2 17l6-6 6 6 4-4 4 4 M17 8a1.5 1.5 0 1 0 0 .1")
        }
        "mp3" | "wav" | "ogg" | "flac" | "m4a" => {
            glyph!("M9 18V6l11-3v12 M9 10l11-3 M9 18a3 2.5 0 1 1 0-.1 M20 15a3 2.5 0 1 1 0-.1")
        }
        "mp4" | "mov" | "avi" | "mkv" | "webm" => glyph!("M2 5h20v14H2z M10 9l5 3-5 3z"),
        "zip" | "rar" | "tar" | "gz" | "7z" | "xz" => glyph!("M2 4h20v4H2z M4 8v12h16V8 M9 12h6"),
        "ppt" | "pptx" | "odp" => glyph!("M3 4h18v12H3z M12 16v5 M8 21l4-3 4 3 M7 12l4-4 3 3 3-3"),
        "md" | "markdown" => glyph!("M2 5h20v14H2z M5 15V9l3 4 3-4v6 M17 9v6l-2-2m2 2 2-2"),
        "rs" | "py" | "js" | "jsx" | "ts" | "tsx" | "html" | "css" | "xml" | "c" | "cpp" | "go"
        | "java" | "sh" | "yaml" | "yml" | "toml" => {
            glyph!("M7 7l-5 5 5 5 M17 7l5 5-5 5 M14 4l-4 16")
        }
        _ => glyph!("M5 2h9l5 5v15H5z M14 2v5h5"),
    }
}
#[test]
fn icons_follow_extensions() {
    assert_eq!(file(Path::new("A.DocX")), file(Path::new("b.doc")));
    assert_ne!(file(Path::new("a.txt")), file(Path::new("a.json")));
    assert_eq!(file(Path::new("x")), file(Path::new("a.unknown")));
}
