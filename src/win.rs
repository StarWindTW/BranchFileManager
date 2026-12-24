use std::{
    ffi::{OsStr, OsString},
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Storage::FileSystem::MoveFileW,
    System::Com::*,
    UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
};

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

pub fn choose_folder() -> io::Result<Option<PathBuf>> {
    let mut display = [0u16; 260];
    let mut path = [0u16; 260];
    let info = BROWSEINFOW {
        pszDisplayName: display.as_mut_ptr(),
        lpszTitle: windows_sys::w!("選擇要用 Branchfile 管理的資料夾"),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
        ..Default::default()
    };
    // Both buffers live through the modal call. Release the shell PIDL and
    // balance COM initialization before GPUI takes over the thread.
    unsafe {
        let hr = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        if hr < 0 {
            return Err(io::Error::other(format!("COM {hr:x}")));
        }
        let id = SHBrowseForFolderW(&info);
        let result = if id.is_null() {
            Ok(None)
        } else {
            let ok = SHGetPathFromIDListW(id, path.as_mut_ptr());
            CoTaskMemFree(id.cast());
            if ok == 0 {
                Err(io::Error::other("無法取得資料夾位置"))
            } else {
                let end = path.iter().position(|&v| v == 0).unwrap_or(path.len());
                Ok(Some(PathBuf::from(OsString::from_wide(&path[..end]))))
            }
        };
        CoUninitialize();
        result
    }
}

pub fn rename(src: &Path, dest: &Path) -> io::Result<()> {
    // MoveFileW refuses to replace existing destinations.
    let from = wide(src.as_os_str());
    let to = wide(dest.as_os_str());
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn open(path: &Path) -> io::Result<()> {
    let file = wide(path.as_os_str());
    let code = unsafe {
        ShellExecuteW(
            null_mut(),
            windows_sys::w!("open"),
            file.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if code <= 32 {
        return Err(io::Error::other(format!("無法開啟檔案 ({code})")));
    }
    Ok(())
}

pub fn recycle(path: &Path) -> io::Result<()> {
    use windows::Win32::{System::Com, UI::Shell};
    use windows::core::PCWSTR;

    fn run(path: &[u16]) -> windows::core::Result<bool> {
        // Shell operations require a single-threaded COM apartment.
        unsafe {
            let item: Shell::IShellItem =
                Shell::SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None)?;
            let op: Shell::IFileOperation =
                Com::CoCreateInstance(&Shell::FileOperation, None, Com::CLSCTX_INPROC_SERVER)?;
            op.SetOperationFlags(Shell::FOFX_RECYCLEONDELETE | Shell::FOF_WANTNUKEWARNING)?;
            op.DeleteItem(&item, None)?;
            op.PerformOperations()?;
            Ok(!op.GetAnyOperationsAborted()?.as_bool())
        }
    }
    let name = wide(path.as_os_str());
    let done = std::thread::spawn(move || unsafe {
        Com::CoInitializeEx(None, Com::COINIT_APARTMENTTHREADED).ok()?;
        let result = run(&name);
        Com::CoUninitialize();
        result
    })
    .join()
    .map_err(|_| io::Error::other("回收作業中斷"))?
    .map_err(io::Error::other)?;
    if !done {
        return Err(io::Error::other("已取消刪除"));
    }
    Ok(())
}

// CF_HDROP is a DROPFILES header followed by a double-NUL-terminated UTF-16 list.
pub fn copy_file(path: &Path) -> io::Result<()> {
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{DataExchange::*, Memory::*},
        UI::Input::KeyboardAndMouse::GetActiveWindow,
    };
    let mut names = wide(path.as_os_str());
    names.push(0);
    let header = DROPFILES {
        pFiles: std::mem::size_of::<DROPFILES>() as u32,
        fWide: 1,
        ..Default::default()
    };
    // The clipboard takes ownership of the movable block only on success.
    unsafe {
        let mem = GlobalAlloc(
            GMEM_MOVEABLE,
            std::mem::size_of::<DROPFILES>() + names.len() * 2,
        );
        if mem.is_null() {
            return Err(io::Error::last_os_error());
        }
        let result = (|| {
            let ptr = GlobalLock(mem).cast::<DROPFILES>();
            if ptr.is_null() {
                return Err(io::Error::last_os_error());
            }
            ptr.write_unaligned(header);
            std::ptr::copy_nonoverlapping(names.as_ptr(), ptr.add(1).cast(), names.len());
            GlobalUnlock(mem);
            if OpenClipboard(GetActiveWindow()) == 0 {
                return Err(io::Error::last_os_error());
            }
            let ok = EmptyClipboard() != 0 && !SetClipboardData(15, mem).is_null();
            let error = io::Error::last_os_error();
            CloseClipboard();
            if !ok {
                return Err(error);
            }
            Ok(())
        })();
        if result.is_err() {
            GlobalFree(mem);
        }
        result
    }
}

pub fn reveal(path: &Path) -> io::Result<()> {
    let file = wide(path.as_os_str());
    // With cidl=0 the shell selects the item named by the absolute PIDL.
    unsafe {
        let pidl = ILCreateFromPathW(file.as_ptr());
        if pidl.is_null() {
            return Err(io::Error::other("找不到項目"));
        }
        let result = SHOpenFolderAndSelectItems(pidl, 0, null(), 0);
        CoTaskMemFree(pidl.cast());
        if result < 0 {
            return Err(io::Error::other(format!(
                "無法在檔案總管中開啟 ({result:x})"
            )));
        }
    }
    Ok(())
}
