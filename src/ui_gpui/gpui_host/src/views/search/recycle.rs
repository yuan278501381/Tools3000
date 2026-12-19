//! Recycle only explicit local search results. No permanent delete fallback.
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use windows::core::{w, PCWSTR};
use windows::Win32::{
    Foundation::HWND,
    Storage::FileSystem::{
        GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
    },
    System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    },
    System::WindowsProgramming::DRIVE_FIXED,
    UI::Shell::{
        FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName, SHQueryRecycleBinW,
        FOFX_ADDUNDORECORD, FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO, FOF_WANTNUKEWARNING,
        SHQUERYRBINFO,
    },
    UI::WindowsAndMessaging::{
        IsWindow, MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_YESNO,
    },
};

fn local_leaf(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && &bytes[1..3] == b":\\"
        && !path[3..].contains(['/', ':', '\0'])
        && path[3..].split('\\').all(|s| {
            !s.is_empty() && !s.ends_with(['.', ' ']) && !s.eq_ignore_ascii_case("$Recycle.Bin")
        })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

// Called on a dedicated STA thread. Ok(false) means the user declined.
pub(super) fn confirm_and_recycle(owner: u64, path: &str, prompt: &str) -> Result<bool, ()> {
    if !local_leaf(path) || owner == 0 {
        return Err(());
    }
    let hwnd = HWND(owner as *mut _);
    let root = wide(&path[..3]);
    let full = wide(path);
    let question = wide(&format!("{prompt}\n\n\u{2066}{path}\u{2069}"));
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|_| ())?;
        let _apartment = Apartment;
        if GetDriveTypeW(PCWSTR(root.as_ptr())) != DRIVE_FIXED {
            return Err(());
        }
        let mut info = SHQUERYRBINFO {
            cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        SHQueryRecycleBinW(PCWSTR(root.as_ptr()), &mut info).map_err(|_| ())?;
        // Refuse redirected parents and cloud placeholders. Hold the original
        // item without delete sharing while the confirmation is visible.
        for part in Path::new(path).ancestors() {
            if part.symlink_metadata().map_err(|_| ())?.file_attributes()
                & FILE_ATTRIBUTE_REPARSE_POINT.0
                != 0
            {
                return Err(());
            }
        }
        let guard = std::fs::OpenOptions::new()
            .access_mode(0)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
            .open(path)
            .map_err(|_| ())?;
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(full.as_ptr()), None).map_err(|_| ())?;
        let op: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER).map_err(|_| ())?;
        op.SetOwnerWindow(hwnd).map_err(|_| ())?;
        op.SetOperationFlags(
            FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOFX_ADDUNDORECORD | FOF_WANTNUKEWARNING,
        )
        .map_err(|_| ())?;
        op.DeleteItem(&item, None).map_err(|_| ())?;
        if !IsWindow(hwnd).as_bool()
            || MessageBoxW(
                hwnd,
                PCWSTR(question.as_ptr()),
                w!("Tools3000"),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
            ) != IDYES
        {
            return Ok(false);
        }
        drop(guard);
        op.PerformOperations().map_err(|_| ())?;
        Ok(!op.GetAnyOperationsAborted().map_err(|_| ())?.as_bool())
    }
}

#[cfg(test)]
mod tests {
    use super::local_leaf;
    #[test]
    fn reject_nonlocal_roots_and_ambiguous_paths() {
        assert!(local_leaf(r"C:\工作\报告.docx"));
        for path in [
            r"C:\",
            r"C:\..",
            r"\\server\share\report",
            r"\\?\C:\file",
            r"C:\x\..\y",
            r"C:\$RECYCLE.BIN\file",
            r"C:\x:stream",
            "https://example.org",
            "",
        ] {
            assert!(!local_leaf(path), "{path}");
        }
    }
}
