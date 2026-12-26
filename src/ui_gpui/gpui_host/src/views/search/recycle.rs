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

// One STA and one confirmation for the exact set of selected local paths.
// None means the user declined. Shell success alone does not prove removal.
pub(super) fn confirm_and_recycle(
    owner: u64,
    paths: &[String],
    prompt: &str,
) -> Result<Option<Vec<String>>, ()> {
    if owner == 0 {
        return Err(());
    }
    let hwnd = HWND(owner as *mut _);
    let mut question = format!("{prompt}  ({})", paths.len());
    for path in paths.iter().take(8) {
        question.push_str(&format!("\n\n\u{2066}{path}\u{2069}"));
    }
    if paths.len() > 8 {
        question.push_str(&format!("\n… +{}", paths.len() - 8));
    }
    let question = wide(&question);
    recycle_paths(hwnd, paths, || unsafe {
        IsWindow(Some(hwnd)).as_bool()
            && MessageBoxW(
                Some(hwnd),
                PCWSTR(question.as_ptr()),
                w!("Tools3000"),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
            ) == IDYES
    })
}

fn recycle_paths(
    hwnd: HWND,
    paths: &[String],
    confirm: impl FnOnce() -> bool,
) -> Result<Option<Vec<String>>, ()> {
    if paths.is_empty() || !paths.iter().all(|p| local_leaf(p)) {
        return Err(());
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|_| ())?;
        let _apartment = Apartment;
        let op: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER).map_err(|_| ())?;
        op.SetOwnerWindow(hwnd).map_err(|_| ())?;
        op.SetOperationFlags(
            FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOFX_ADDUNDORECORD | FOF_WANTNUKEWARNING,
        )
        .map_err(|_| ())?;
        let mut drives = std::collections::HashSet::new();
        let mut guards = Vec::with_capacity(paths.len());
        for path in paths {
            if drives.insert(&path[..3]) {
                let root = wide(&path[..3]);
                if GetDriveTypeW(PCWSTR(root.as_ptr())) != DRIVE_FIXED {
                    return Err(());
                }
                let mut info = SHQUERYRBINFO {
                    cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
                    ..Default::default()
                };
                SHQueryRecycleBinW(PCWSTR(root.as_ptr()), &mut info).map_err(|_| ())?;
            }
            for part in Path::new(path).ancestors() {
                if part.symlink_metadata().map_err(|_| ())?.file_attributes()
                    & FILE_ATTRIBUTE_REPARSE_POINT.0
                    != 0
                {
                    return Err(());
                }
            }
            guards.push(
                std::fs::OpenOptions::new()
                    .access_mode(0)
                    .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
                    .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
                    .open(path)
                    .map_err(|_| ())?,
            );
            let full = wide(path);
            let item: IShellItem =
                SHCreateItemFromParsingName(PCWSTR(full.as_ptr()), None).map_err(|_| ())?;
            op.DeleteItem(&item, None).map_err(|_| ())?;
        }
        if !confirm() {
            return Ok(None);
        }
        drop(guards);
        let performed = op.PerformOperations();
        let removed: Vec<_> = paths
            .iter()
            .filter(|p| matches!(Path::new(p).try_exists(), Ok(false)))
            .cloned()
            .collect();
        if removed.is_empty() {
            if performed.is_ok() && op.GetAnyOperationsAborted().map_err(|_| ())?.as_bool() {
                return Ok(None);
            }
            return Err(());
        }
        Ok(Some(removed))
    }
}

#[cfg(test)]
mod tests {
    use super::local_leaf;
    #[test]
    #[ignore = "Uses the Windows Recycle Bin for two newly created fixtures"]
    fn recycle_new_scratch_files_only() {
        let root = std::env::current_dir()
            .unwrap()
            .join(format!("recycle-fixture-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let mut paths = Vec::new();
        for name in ["sample-1.txt", "测试 2.txt"] {
            let file = root.join(name);
            std::fs::File::create_new(&file).unwrap();
            paths.push(file.into_os_string().into_string().unwrap());
        }
        let owner = unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
        assert_eq!(super::recycle_paths(owner, &paths, || false), Ok(None));
        assert!(paths.iter().all(|p| std::path::Path::new(p).is_file()));
        assert_eq!(
            super::recycle_paths(owner, &paths, || true),
            Ok(Some(paths))
        );
        std::fs::remove_dir(root).unwrap();
    }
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
