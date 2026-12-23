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
    Pdf(Picture, usize),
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
        "pdf" => pdf(path, page),
        "xlsx" => sheet(path, page),
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tiff" | "tif" | "ico" => {
            if meta.len() > 64 << 20 {
                return Err("圖片超過 64 MiB".into());
            }
            decode(fs::read(path).map_err(err)?).map(View::Picture)
        }
        "md" | "markdown" => Ok(View::Markdown(preview::document(path)?.body)),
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
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(err)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(192 << 20);
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    reader.limits(limits);
    let mut pic = reader.decode().map_err(err)?;
    if pic.width().max(pic.height()) > 2000 {
        pic = pic.thumbnail(2000, 2000)
    }
    let mut buf = pic.into_rgba8();
    for p in buf.pixels_mut() {
        p.0.swap(0, 2)
    }
    Ok(frame(buf))
}
fn pdf(path: &Path, page: usize) -> Result<View, String> {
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
    Ok(View::Pdf(decode(output.stdout)?, total))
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
