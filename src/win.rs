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
