# Branchfile

以 Rust 和 GPUI Kit 製作的繁體中文檔案導圖，支援 Windows x64 和 Linux X11。

## Windows

從 [Releases](https://github.com/StarWindTW/FileManager/releases) 下載 Windows x64 ZIP，解壓縮並執行 `Branchfile.exe`，選取管理的資料夾。也可以將資料夾拖到執行檔上。建議使用 Windows 11 x64。此版本未簽署，Windows 可能顯示安全性提示。可用 PowerShell 的 `Get-FileHash` 比對發行頁提供的 SHA-256。

## Linux X11

預設開啟目前目錄，也能指定資料夾。

```sh
cargo build --locked
cargo test --locked
cargo run --locked -- "$HOME"
```

使用 Rust stable、pkg-config、Fontconfig、FreeType、XCB、xkbcommon 與 Vulkan 驅動。建議安裝 Noto Sans CJK TC。開啟檔案需要 xdg-open 以及對應的桌面應用程式。

## 操作

畫布固定在該根目錄，沒有向上導覽。點資料夾展開或收合，每頁 12 項。選取展開的資料夾後可在右下角翻頁。

- 按「儲存工作區」或正常關閉視窗即可儲存。再次選取同一資料夾會還原展開的分支、頁碼、縮放、平移及預覽寬度。設定存在 Windows 的 `%LOCALAPPDATA%\Branchfile` 或 Linux 的 `$XDG_STATE_HOME/Branchfile`（預設為 `~/.local/state/Branchfile`）。附加文字在編輯確認時立即儲存。
- 所有標籤共用 14 像素圓角，在 100% 縮放時檔案和資料夾固定為 264 × 56 像素，文字固定為 264 × 44 像素。只有畫布縮放會改變標籤尺寸，拖曳預覽面板或縮小視窗時可平移查看被遮住的節點。檔案右下角顯示最後修改時間（UTC+8），右鍵重新整理可更新。圖示依副檔名選擇，未知類型使用通用文件圖示。
- 半透明節點下方的網格每四格加深一次。拖曳空白處平移，滾輪依游標位置縮放（50% 至 200%）。「置中」還原為 100%。
- 雙擊檔案在右側預覽，拖曳面板左側分隔線調整寬度。點右上角 × 返回完整畫布。文字預覽顯示行號和總行數，JSON 按排版後的內容計算，長行可橫向捲動。支援 UTF-8 TXT、JSON、Markdown、CSV 等，無效 JSON 保留原文。DOCX 只擷取本文文字，舊版 DOC 需自行安裝 antiword 並加入 PATH（需輸出 UTF-8）。預覽限制為 16 MiB、前 64,000 個字元，不顯示圖片及原版面。
- 右鍵選單可重新命名、新增文字、在同層新增空白檔案或資料夾。資料夾另可在內部新增項目。根目錄不能重新命名或向外新增。檔案操作直接寫入磁碟，不覆寫同名項目。
- 右鍵選「新增文字」可為同一項目附加多筆文字，依新增順序在右側排列。點文字即可編輯或刪除該筆。舊提示會保留為第一筆。文字存在 Windows NTFS 替代資料流或 Linux 延伸屬性 `user.branchfile.note`，每個項目合計上限 2048 位元組。不支援對應功能的磁碟無法儲存文字，Git 也不會同步。
- 「重新整理」會收合子分支並重讀目錄。符號連結不展開或預覽。
