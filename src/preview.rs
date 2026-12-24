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
    if matches!(
        ext.as_str(),
        "zip" | "jar" | "war" | "apk" | "epub" | "pptx" | "pptm"
    ) {
        let slides = matches!(ext.as_str(), "pptx" | "pptm");
        let mut body = archive_text(path, slides).map_err(|e| format!("無法讀取封裝檔 · {e}"))?;
        if let Some((at, _)) = body.char_indices().nth(64000) {
            body.truncate(at);
            body.push_str("\n已顯示前 64,000 個字元。");
        }
        if body.is_empty() {
            body = "沒有可顯示的項目".into();
        }
        return Ok(Document { body, gutter: None });
    }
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
        _ => {
            let bytes = fs::read(path).map_err(|e| e.to_string())?;
            let raw = decode_text(&bytes, &ext)?;
            if ext == "ipynb" {
                notebook(&raw).unwrap_or(raw)
            } else if ext == "json" {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) {
                    serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?
                } else {
                    warning = "JSON 格式有誤，顯示原文\n\n";
                    raw
                }
            } else {
                raw
            }
        }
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
    office_text(&xml)
}
fn office_text(xml: &[u8]) -> io::Result<String> {
    let mut reader = Reader::from_reader(xml);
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
fn decode_text(bytes: &[u8], ext: &str) -> Result<String, String> {
    use encoding_rs::Encoding;
    let mut encoding = Encoding::for_bom(bytes);
    // Python permits an encoding declaration in the first two comment lines.
    if encoding.is_none() && matches!(ext, "py" | "pyw" | "pyi" | "pyx") {
        for line in bytes.split(|b| *b == b'\n').take(2) {
            let line = String::from_utf8_lossy(&line[..line.len().min(512)]);
            let line = line.trim_start();
            if line.is_empty() {
                continue;
            }
            if !line.starts_with('#') {
                break;
            }
            if let Some((_, tail)) = line
                .split_once("coding")
                .filter(|(_, t)| t.starts_with([':', '=']))
            {
                let name = tail[1..]
                    .trim_start()
                    .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '.'))
                    .next()
                    .unwrap_or("");
                encoding = Encoding::for_label(name.as_bytes()).map(|enc| (enc, 0));
                break;
            }
        }
    }
    let (enc, skip) = encoding.unwrap_or((encoding_rs::UTF_8, 0));
    let text = enc
        .decode_without_bom_handling_and_without_replacement(&bytes[skip..])
        .ok_or("不支援此二進位格式或文字編碼")?;
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n' | '\x0c'))
    {
        return Err("檔案含有二進位資料，無法以文字預覽".into());
    }
    Ok(text.into_owned())
}

fn notebook(raw: &str) -> Option<String> {
    let data: serde_json::Value = serde_json::from_str(raw).ok()?;
    let mut body = String::new();
    for cell in data["cells"].as_array()? {
        let label = match cell["cell_type"].as_str()? {
            "code" => "程式碼",
            "markdown" => "Markdown",
            _ => "文字",
        };
        body.push_str(&format!("── {label} ──\n"));
        match &cell["source"] {
            serde_json::Value::String(s) => body.push_str(s),
            serde_json::Value::Array(lines) => {
                for line in lines {
                    body.push_str(line.as_str()?);
                }
            }
            _ => return None,
        }
        body.push_str("\n\n");
    }
    Some(body)
}

fn archive_text(path: &Path, slides: bool) -> io::Result<String> {
    use std::fmt::Write;
    let mut archive = zip::ZipArchive::new(fs::File::open(path)?)?;
    let mut body = String::new();
    if !slides {
        for i in 0..archive.len() {
            let item = archive.by_index_raw(i)?;
            writeln!(body, "{}  ·  {} B", item.name(), item.size()).unwrap();
            if body.len() > 256000 {
                break;
            }
        }
        return Ok(body);
    }
    let mut ids: Vec<_> = archive
        .file_names()
        .filter_map(|name| {
            name.strip_prefix("ppt/slides/slide")?
                .strip_suffix(".xml")?
                .parse::<u32>()
                .ok()
        })
        .collect();
    ids.sort_unstable();
    if ids.is_empty() {
        return Err(io::Error::other("找不到投影片"));
    }
    let mut remaining = LIMIT;
    for id in ids {
        let file = archive.by_name(&format!("ppt/slides/slide{id}.xml"))?;
        let mut xml = Vec::new();
        file.take(remaining as u64 + 1).read_to_end(&mut xml)?;
        remaining = remaining
            .checked_sub(xml.len())
            .ok_or_else(|| io::Error::other("簡報內容過大"))?;
        writeln!(body, "── 投影片 {id} ──\n{}\n", office_text(&xml)?).unwrap();
        if body.len() > 256000 {
            break;
        }
    }
    Ok(body)
}

#[test]
fn source_and_encoding_previews() {
    let dir = tempfile::tempdir().unwrap();
    let source = "def hello():\n    print('你好')\n";
    for name in [
        "main.PY",
        "app.pyw",
        "lib.pyi",
        "a.cpp",
        "a.go",
        "a.sql",
        "run.ps1",
        "Dockerfile",
        ".env",
        "config.ini",
        "file.unknown",
    ] {
        let path = dir.path().join(name);
        fs::write(&path, source).unwrap();
        let doc = document(&path).unwrap();
        assert_eq!(doc.body, source);
        assert_eq!(doc.gutter.unwrap().1, 2);
    }
    let legacy = "# coding: big5\nprint('中文')";
    assert_eq!(
        decode_text(&encoding_rs::BIG5.encode(legacy).0, "py").unwrap(),
        legacy
    );
    assert_eq!(decode_text(&[255, 254, 65, 0], "txt").unwrap(), "A");
    assert!(decode_text(b"abc\0xyz", "py").is_err());
    assert!(decode_text(&[0xff, 0xa0], "bin").is_err());
}
#[test]
fn notebooks_ignore_embedded_outputs() {
    let raw = r#"{"cells":[{"cell_type":"markdown","source":"Intro"},{"cell_type":"code","source":["x = 1\n","print(x)"],"outputs":["hidden"]}]}"#;
    let body = notebook(raw).unwrap();
    assert!(body.contains("Intro") && body.contains("x = 1\nprint(x)") && !body.contains("hidden"));
}
#[test]
fn archive_listing_and_slide_text() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.pptx");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    for id in [10, 2] {
        zip.start_file(
            format!("ppt/slides/slide{id}.xml"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        write!(zip, "<a:p><a:t>內容 {id} &amp; 範例</a:t></a:p>").unwrap();
    }
    zip.finish().unwrap();
    let doc = document(&path).unwrap();
    assert!(doc.body.starts_with("── 投影片 2"));
    assert!(doc.body.contains("內容 10 & 範例"));
    let list = archive_text(&path, false).unwrap();
    assert!(list.contains("ppt/slides/slide2.xml") && !list.contains("內容"));
}
