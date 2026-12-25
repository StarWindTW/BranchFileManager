use crate::preview;
use calamine::{Reader, Xlsx};
use gpui_kit::RenderImage;
use std::{
    fs,
    io::{Cursor, Read},
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

pub type Picture = Arc<RenderImage>;
pub enum View {
    Message(String),
    Text(preview::Document),
    Markdown(String),
    Picture(Picture),
    Pdf(crate::pages::Document),
    Sheet {
        title: String,
        total: usize,
        rows: Arc<Vec<Vec<String>>>,
    },
    Movie(Video),
}
pub fn load(path: &Path, page: usize) -> Result<View, String> {
    let meta = fs::symlink_metadata(path).map_err(err)?;
    if !meta.is_file() {
        return Err("僅能預覽一般檔案".into());
    }
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" | "wmv" | "mpeg" | "mpg" => {
            Video::start(path).map(View::Movie)
        }
        "pdf" => crate::pages::Document::open(path.to_owned(), None).map(View::Pdf),
        "docx" => word(path),
        "xlsx" | "xlsm" | "xltx" | "xltm" => sheet(path, page),
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tiff" | "tif" | "ico" => {
            if meta.len() > 64 << 20 {
                return Err("圖片超過 64 MiB".into());
            }
            decode(fs::read(path).map_err(err)?).map(View::Picture)
        }
        "md" | "markdown" | "mdown" | "mkd" => Ok(View::Markdown(preview::document(path)?.body)),
        _ => preview::document(path).map(View::Text),
    }
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn command(name: &str) -> Command {
    let mut cmd = Command::new(name);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.stdin(Stdio::null());
    cmd
}
fn frame(buf: image::RgbaImage) -> Picture {
    Arc::new(RenderImage::new([image::Frame::new(buf)]))
}
fn decode(bytes: Vec<u8>) -> Result<Picture, String> {
    decode_scaled(bytes, 2000)
}
/// Decodes a picture the right way up, no longer than `side` pixels.
pub fn decode_scaled(bytes: Vec<u8>, side: u32) -> Result<Picture, String> {
    use image::ImageDecoder;
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(err)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(192 << 20);
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(err)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > 50_000_000 || decoder.total_bytes() > 192 << 20 {
        return Err("圖片尺寸過大".into());
    }
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut pic = image::DynamicImage::from_decoder(decoder).map_err(err)?;
    if pic.width().max(pic.height()) > side {
        pic = pic.thumbnail(side, side)
    }
    pic.apply_orientation(orientation);
    let mut buf = pic.into_rgba8();
    for p in buf.pixels_mut() {
        p.0.swap(0, 2)
    }
    Ok(frame(buf))
}
#[cfg(not(windows))]
pub fn pdf(path: &Path, page: usize) -> Result<(Picture, usize), String> {
    let missing = |_| "請安裝 Poppler 並將 pdfinfo 和 pdftocairo 加入 PATH".to_string();
    let info = command("pdfinfo")
        .env("LC_ALL", "C")
        .arg(path)
        .output()
        .map_err(missing)?;
    let total = String::from_utf8_lossy(&info.stdout)
        .lines()
        .find_map(|s| s.strip_prefix("Pages:")?.trim().parse::<usize>().ok())
        .ok_or("無法讀取 PDF，請確認文件未加密")?;
    if page >= total {
        return Err("此頁不存在".into());
    }
    let output = command("pdftocairo")
        .args([
            "-png",
            "-singlefile",
            "-scale-to",
            "1600",
            "-f",
            &(page + 1).to_string(),
        ])
        .arg(path)
        .arg("-")
        .output()
        .map_err(missing)?;
    if !output.status.success() {
        return Err("PDF 頁面轉換失敗".into());
    }
    Ok((decode(output.stdout)?, total))
}
fn sheet(path: &Path, page: usize) -> Result<View, String> {
    let mut zip = zip::ZipArchive::new(fs::File::open(path).map_err(err)?).map_err(err)?;
    let mut size = 0u64;
    for i in 0..zip.len() {
        size = size.saturating_add(zip.by_index_raw(i).map_err(err)?.size());
        if size > 128 << 20 {
            return Err("試算表解壓後超過 128 MiB".into());
        }
    }
    let mut book: Xlsx<_> = calamine::open_workbook(path).map_err(err)?;
    let names = book.sheet_names();
    let title = names.get(page).ok_or("無可顯示的工作表")?.clone();
    let mut cells = book.worksheet_cells_reader(&title).map_err(err)?;
    let mut rows = Vec::new();
    let mut width = 0;
    while let Some(cell) = cells.next_cell().map_err(err)? {
        let (r, c) = cell.get_position();
        if r >= 500 {
            break;
        }
        if c >= 40 {
            continue;
        }
        let (r, c) = (r as usize, c as usize);
        if rows.len() <= r {
            rows.resize_with(r + 1, Vec::new)
        }
        let row = &mut rows[r];
        if row.len() <= c {
            row.resize(c + 1, String::new())
        }
        row[c] = calamine::Data::from(cell.get_value().clone())
            .to_string()
            .chars()
            .take(256)
            .collect();
        width = width.max(c + 1);
    }
    for row in &mut rows {
        row.resize(width, String::new())
    }
    Ok(View::Sheet {
        title,
        total: names.len(),
        rows: Arc::new(rows),
    })
}

pub struct Video {
    frames: mpsc::Receiver<Picture>,
    pub current: Option<Picture>,
    pub paused: bool,
    pub ended: bool,
    next: Instant,
}
impl Video {
    fn start(path: &Path) -> Result<Self, String> {
        let mut child=command("ffmpeg").args(["-nostdin","-v","error","-protocol_whitelist","file,pipe","-format_whitelist","mov,matroska,webm,avi,asf,mpeg,mpegts","-i"])
            .arg(path).args(["-an","-vf","fps=15,scale=640:360:force_original_aspect_ratio=decrease,pad=640:360:(ow-iw)/2:(oh-ih)/2","-pix_fmt","bgra","-f","rawvideo","pipe:1"])
            .stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_|"請安裝 FFmpeg 並加入 PATH")?;
        let (tx, frames) = mpsc::sync_channel(2);
        std::thread::spawn(move || {
            let mut out = child.stdout.take().unwrap();
            loop {
                let mut buf = image::RgbaImage::new(640, 360);
                if out.read_exact(buf.as_mut()).is_err() || tx.send(frame(buf)).is_err() {
                    break;
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        });
        Ok(Self {
            frames,
            current: None,
            paused: false,
            ended: false,
            next: Instant::now(),
        })
    }
    pub fn tick(&mut self) -> bool {
        if self.paused || self.ended {
            return false;
        }
        if Instant::now() >= self.next {
            match self.frames.try_recv() {
                Ok(image) => {
                    self.current = Some(image);
                    self.next = Instant::now() + Duration::from_secs_f32(1. / 15.);
                }
                Err(mpsc::TryRecvError::Disconnected) => self.ended = true,
                Err(_) => {}
            }
        }
        !self.ended
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_is_inert_and_markdown_has_its_own_view() {
        let dir = std::env::temp_dir().join(format!("bf-source-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for ext in ["HTML", "css", "js", "md"] {
            let path = dir.join(format!("source.{ext}"));
            let source = "<script>alert(1)</script>\n# Sample";
            fs::write(&path, source).unwrap();
            match load(&path, 0).unwrap() {
                View::Text(doc) => {
                    assert_ne!(ext, "md");
                    assert_eq!(doc.body, source);
                    assert_eq!(doc.gutter.unwrap().1, 2);
                }
                View::Markdown(s) => {
                    assert_eq!(ext, "md");
                    assert_eq!(s, source);
                }
                _ => panic!(),
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn png_channels() {
        let mut data = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2, 3, image::Rgba([120, 30, 90, 255]))
            .write_to(&mut data, image::ImageFormat::Png)
            .unwrap();
        let pic = decode(data.into_inner()).unwrap();
        assert_eq!(&pic.as_bytes(0).unwrap()[..4], &[90, 30, 120, 255]);
        assert!(decode(vec![1, 2, 3]).is_err());
    }
}

#[cfg(windows)]
pub fn pdf(path: &Path, page: usize) -> Result<(Picture, usize), String> {
    use windows::{
        Data::Pdf::{PdfDocument, PdfPageRenderOptions},
        Storage::{
            StorageFile,
            Streams::{DataReader, InMemoryRandomAccessStream},
        },
        Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        core::HSTRING,
    };
    // All WinRT objects and the apartment guard live on the preview worker.
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(err)?;
    let _guard = Apartment;
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))
        .and_then(|op| op.join())
        .map_err(err)?;
    let doc = PdfDocument::LoadFromFileAsync(&file)
        .and_then(|op| op.join())
        .map_err(|e| format!("無法讀取 PDF，請確認檔案未損毀或加密。{e}"))?;
    let total = doc.PageCount().map_err(err)? as usize;
    if page >= total {
        return Err("此頁不存在".into());
    }
    let current = doc.GetPage(page as u32).map_err(err)?;
    let size = current.Size().map_err(err)?;
    let options = PdfPageRenderOptions::new().map_err(err)?;
    if size.Width > size.Height {
        options.SetDestinationWidth(1600)
    } else {
        options.SetDestinationHeight(1600)
    }
    .map_err(err)?;
    let stream = InMemoryRandomAccessStream::new().map_err(err)?;
    current
        .RenderWithOptionsToStreamAsync(&stream, &options)
        .and_then(|op| op.join())
        .map_err(err)?;
    current.Close().map_err(err)?;
    let len = stream.Size().map_err(err)?;
    if len == 0 || len > 32 << 20 {
        return Err("PDF 頁面影像大小異常".into());
    }
    let input = stream.GetInputStreamAt(0).map_err(err)?;
    let reader = DataReader::CreateDataReader(&input).map_err(err)?;
    if reader
        .LoadAsync(len as u32)
        .and_then(|op| op.join())
        .map_err(err)? as u64
        != len
    {
        return Err("PDF 頁面影像不完整".into());
    }
    let mut bytes = vec![0; len as usize];
    reader.ReadBytes(&mut bytes).map_err(err)?;
    Ok((decode(bytes)?, total))
}

fn embedded_word(path: &Path, output: &Path) -> Result<(), String> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(err)?
        .take((64 << 20) + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() > 64 << 20 {
        return Err("文件過大".into());
    }
    let pdf = std::panic::catch_unwind(|| {
        docxide_pdf::convert(&bytes, &docxide_pdf::ConvertOptions::new())
    })
    .map_err(|_| "文件排版失敗")?
    .map_err(err)?
    .pdf;
    fs::write(output, pdf).map_err(err)
}

fn word(path: &Path) -> Result<View, String> {
    let dir = tempfile::tempdir().map_err(err)?;
    let output = dir.path().join("preview.pdf");
    let input = dir.path().join("preview.docx");
    #[cfg(windows)]
    let converted = word_export(path, &output);
    #[cfg(not(windows))]
    let converted = false;
    if !converted {
        fs::copy(path, &input).map_err(err)?;
        let profile = url::Url::from_directory_path(dir.path().join("profile"))
            .map_err(|_| "無法建立預覽設定")?;
        #[cfg(windows)]
        let program = ["ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|p| std::path::PathBuf::from(p).join("LibreOffice/program/soffice.com"))
            .find(|p| p.is_file());
        #[cfg(not(windows))]
        let program = Some(std::path::PathBuf::from("soffice"));
        let success = program.is_some_and(|exe| {
            command(&exe.to_string_lossy())
                .arg(format!("-env:UserInstallation={profile}"))
                .args([
                    "--headless",
                    "--convert-to",
                    "pdf:writer_pdf_Export",
                    "--outdir",
                ])
                .arg(dir.path())
                .arg(&input)
                .output()
                .is_ok_and(|o| o.status.success() && output.is_file())
        });
        if !success && embedded_word(path, &output).is_err() {
            let mut text = preview::document(path)?;
            text.body.insert_str(
                0,
                "無法產生版面預覽，目前僅顯示純文字。請確認文件完整或未加密。\n\n",
            );
            return Ok(View::Text(text));
        }
    }
    crate::pages::Document::open(output, Some(dir)).map(View::Pdf)
}

#[cfg(windows)]
fn word_export(path: &Path, output: &Path) -> bool {
    let Some(root) = std::env::var_os("SystemRoot") else {
        return false;
    };
    let shell =
        std::path::PathBuf::from(root).join("System32/WindowsPowerShell/v1.0/powershell.exe");
    command(&shell.to_string_lossy())
        .env("BRANCHFILE_INPUT", path)
        .env("BRANCHFILE_OUTPUT", output)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            r#"
 $ErrorActionPreference='Stop'
 try {
   $app=New-Object -ComObject Word.Application
   $app.Visible=$false
   $app.AutomationSecurity=3
   $app.DisplayAlerts=0
   $doc=$app.Documents.Open($env:BRANCHFILE_INPUT,$false,$true,$false)
   $doc.ExportAsFixedFormat($env:BRANCHFILE_OUTPUT,17)
 } finally {
   if($doc){$doc.Close(0)}
   if($app){$app.Quit(0)}
 }
 "#,
        ])
        .output()
        .is_ok_and(|o| o.status.success() && output.is_file())
}

#[test]
#[ignore = "requires a local Office renderer and PDF backend"]
fn paginated_documents() {
    for name in ["layout.docx", "mixed.pdf"] {
        let input = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name);
        let View::Pdf(doc) = load(&input, 0).unwrap() else {
            panic!("layout unavailable for {name}")
        };
        assert_eq!(doc.total, 3);
        let path = doc.source.path.clone();
        let (second, count) = pdf(&path, 1).unwrap();
        assert_eq!(count, 3);
        if name == "mixed.pdf" {
            assert!(second.size(0).width.0 > second.size(0).height.0);
        } else {
            assert!(
                second
                    .as_bytes(0)
                    .unwrap()
                    .chunks_exact(4)
                    .any(|p| p[2] > 220 && p[1] < 40 && p[0] < 40)
            );
        }
        let (last, _) = pdf(&path, 2).unwrap();
        assert!(doc.first.as_bytes(0).unwrap() != last.as_bytes(0).unwrap());
        assert!(pdf(&path, 3).is_err());
        drop(doc);
        assert_eq!(path.exists(), name == "mixed.pdf");
        assert!(input.exists());
    }
}

#[test]
#[ignore = "requires PDF backend only"]
fn offline_word_layout() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("embedded.pdf");
    let input = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/layout.docx");
    embedded_word(&input, &path).unwrap();
    let (pic, count) = pdf(&path, 1).unwrap();
    assert_eq!(count, 3);
    assert!(
        pic.as_bytes(0)
            .unwrap()
            .chunks_exact(4)
            .any(|p| p[2] > 220 && p[1] < 40 && p[0] < 40)
    );
}
