use quick_xml::{Reader, events::Event};
use std::{
    fs,
    io::{self, Cursor, Read},
    path::Path,
    process::Command,
};
const LIMIT: usize = 16 * 1024 * 1024;
pub struct Document {
    pub body: String,
    pub gutter: Option<(String, usize)>,
}
pub fn document(path: &Path) -> Result<Document, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("僅能預覽一般檔案".into());
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if meta.len() > LIMIT as u64 {
        return Err("檔案超過 16 MiB，請使用外部程式開啟".into());
    }
    let mut warning = "";
    let mut body = match ext.as_str() {
        "docx" => docx(&fs::read(path).map_err(|e| e.to_string())?)
            .map_err(|_| "無法讀取 Word 文件，請確認文件完整且未加密")?,
        "doc" => {
            let out = Command::new("antiword")
                .args(["-m", "UTF-8.txt", "-w", "0"])
                .arg(path)
                .output()
                .map_err(|_| "舊版 DOC 需要安裝 antiword")?;
            if !out.status.success() {
                return Err("無法讀取此 DOC 文件".into());
            }
            String::from_utf8_lossy(&out.stdout).into_owned()
        }
        "txt" | "md" | "markdown" | "js" | "mjs" | "cjs" | "css" | "html" | "htm" | "ts"
        | "jsx" | "tsx" | "json" | "csv" | "rs" | "toml" | "log" | "xml" | "yaml" | "yml" => {
            let raw = fs::read_to_string(path).map_err(|_| "無法讀取，請確認為 UTF-8 文字")?;
            let raw = raw.trim_start_matches('\u{feff}');
            if ext == "json" {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) {
                    serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?
                } else {
                    warning = "JSON 格式有誤，顯示原文\n\n";
                    raw.to_owned()
                }
            } else {
                raw.to_owned()
            }
        }
        _ => return Err("尚未支援此格式。可預覽 TXT、JSON、DOCX、DOC 及常見文字檔。".into()),
    };
    let numbered = !matches!(ext.as_str(), "doc" | "docx");
    if body.is_empty() || (!numbered && body.trim().is_empty()) {
        return Ok(Document {
            body: "沒有可顯示的文字".into(),
            gutter: numbered.then_some((String::new(), 0)),
        });
    }
    if body.contains('\r') {
        body = body.replace("\r\n", "\n").replace('\r', "\n");
    }
    let cut = body.char_indices().nth(64000).map(|(i, _)| i);
    let gutter = numbered.then(|| {
        use std::fmt::Write;
        let count = body.lines().count();
        let mut numbers = String::from("\n".repeat(warning.lines().count()));
        for i in 1..=body[..cut.unwrap_or(body.len())].lines().count() {
            writeln!(numbers, "{i}").unwrap();
        }
        (numbers, count)
    });
    if let Some(at) = cut {
        body.truncate(at);
        body.push_str("\n\n已顯示前 64,000 個字元。");
    }
    body.insert_str(0, warning);
    Ok(Document { body, gutter })
}

fn docx(bytes: &[u8]) -> io::Result<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
    let file = archive.by_name("word/document.xml")?;
    let mut xml = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut xml)?;
    if xml.len() > LIMIT {
        return Err(io::Error::other("文件內容過大"));
    }
    let mut reader = Reader::from_reader(xml.as_slice());
    let mut text = String::new();
    let mut in_text = false;
    loop {
        match reader.read_event().map_err(io::Error::other)? {
            Event::Start(e) if e.local_name().as_ref() == b"t" => in_text = true,
            Event::End(e) => match e.local_name().as_ref() {
                b"t" => in_text = false,
                b"p" => text.push('\n'),
                _ => (),
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                b"p" | b"br" | b"cr" => text.push('\n'),
                b"tab" => text.push('\t'),
                _ => (),
            },
            Event::Text(e) if in_text => text.push_str(&e.decode().map_err(io::Error::other)?),
            Event::CData(e) if in_text => text.push_str(&e.decode().map_err(io::Error::other)?),
            Event::GeneralRef(e) if in_text => {
                let entity = format!("&{};", e.decode().map_err(io::Error::other)?);
                text.push_str(&quick_xml::escape::unescape(&entity).map_err(io::Error::other)?);
            }
            Event::Eof => break,
            _ => (),
        }
    }
    Ok(text)
}

#[test]
fn word_paragraphs() {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    z.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    z.write_all("<w:document><w:p><w:t>草稿 &amp; </w:t><w:t>筆記</w:t></w:p><w:p><w:t>第二段</w:t></w:p></w:document>".as_bytes()).unwrap();
    assert_eq!(
        docx(&z.finish().unwrap().into_inner()).unwrap(),
        "草稿 & 筆記\n第二段\n"
    );
    assert!(docx(b"bad").is_err());
}

#[test]
fn text_json_and_limits() {
    let dir = std::env::temp_dir().join(format!("branch-preview-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let text = dir.join("草稿.TXT");
    fs::write(&text, "繁體中文").unwrap();
    assert_eq!(document(&text).unwrap().body, "繁體中文");
    fs::write(&text, "一\r\n\r\n三\r\n").unwrap();
    assert_eq!(
        document(&text).unwrap().gutter,
        Some(("1\n2\n3\n".into(), 3))
    );
    fs::write(&text, "").unwrap();
    assert_eq!(document(&text).unwrap().gutter, Some((String::new(), 0)));
    fs::write(&text, "文".repeat(64001)).unwrap();
    assert!(document(&text).unwrap().body.contains("64,000"));
    let json = dir.join("data.json");
    fs::write(&json, r#"{"abc":[1,2]}"#).unwrap();
    assert!(document(&json).unwrap().body.contains("\n  \"abc\": ["));
    fs::write(&json, "{oops").unwrap();
    assert!(document(&json).unwrap().body.contains("{oops"));
    #[cfg(unix)]
    {
        let link = dir.join("link.txt");
        std::os::unix::fs::symlink(&text, &link).unwrap();
        assert!(document(&link).is_err());
    }
    fs::remove_dir_all(dir).unwrap();
}
