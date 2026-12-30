#![allow(dead_code)]
//! Phase 4 Dialog Ribbon, Dialog Search Popup, Quick Translate Popup & Selection Badge,
//! File Locksmith, Window Picker & QuickLook Native Host overlays.

#[allow(dead_code)]
pub mod dialog_ribbon;
#[allow(dead_code)]
pub mod dialog_search_popup;
#[allow(dead_code)]
pub mod file_locksmith;
#[allow(dead_code)]
pub mod quick_translate;
#[allow(dead_code)]
pub mod quick_translate_ui;
#[allow(dead_code)]
pub mod quicklook_native_preview;
#[allow(dead_code)]
pub mod window_picker_ql;

pub use dialog_ribbon::*;
#[allow(unused_imports)]
pub use dialog_search_popup::*;
pub use file_locksmith::*;
pub use quick_translate::*;
#[allow(unused_imports)]
pub use quicklook_native_preview::*;
pub use window_picker_ql::*;

use std::sync::{Mutex, OnceLock};

static DIALOG_RIBBON: OnceLock<Mutex<DialogRibbonOverlay>> = OnceLock::new();
static QUICK_TRANSLATE: OnceLock<Mutex<QuickTranslatePopupWindow>> = OnceLock::new();
static SELECTION_BADGE: OnceLock<Mutex<SelectionTranslateBadge>> = OnceLock::new();
static FILE_LOCKSMITH: OnceLock<Mutex<FileLocksmithWindow>> = OnceLock::new();
static WINDOW_PICKER: OnceLock<Mutex<ScreenWindowPicker>> = OnceLock::new();
static QUICKLOOK_HOST: OnceLock<Mutex<QuickLookNativeHost>> = OnceLock::new();

pub fn global_dialog_ribbon() -> &'static Mutex<DialogRibbonOverlay> {
    DIALOG_RIBBON.get_or_init(|| Mutex::new(DialogRibbonOverlay::default()))
}

pub fn global_quick_translate_popup() -> &'static Mutex<QuickTranslatePopupWindow> {
    QUICK_TRANSLATE.get_or_init(|| Mutex::new(QuickTranslatePopupWindow::default()))
}

pub fn global_selection_translate_badge() -> &'static Mutex<SelectionTranslateBadge> {
    SELECTION_BADGE.get_or_init(|| Mutex::new(SelectionTranslateBadge::default()))
}

pub fn global_file_locksmith() -> &'static Mutex<FileLocksmithWindow> {
    FILE_LOCKSMITH.get_or_init(|| Mutex::new(FileLocksmithWindow::default()))
}

pub fn global_screen_window_picker() -> &'static Mutex<ScreenWindowPicker> {
    WINDOW_PICKER.get_or_init(|| Mutex::new(ScreenWindowPicker::default()))
}

pub fn global_quicklook_host() -> &'static Mutex<QuickLookNativeHost> {
    QUICKLOOK_HOST.get_or_init(|| Mutex::new(QuickLookNativeHost::default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_graphics::RectI;
    use t3k_overlays::{QuickTranslatePopup, SANDBOXED_HTML_CSP_HEADER};
    use t3k_system::safe_path::{PathMediaClass, ProbeStatus, SafePathProbeResult};

    #[test]
    fn quick_translate_and_quicklook_cloud_placeholder_never_block() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut qt = QuickTranslatePopupWindow::default();
        qt.show_at_cursor("  Hello\r\nWorld  ", (1880, 1020), RectI::new(0, 0, 1920, 1040));
        assert_eq!(qt.source_text, "Hello\nWorld");
        assert!(qt.rect.right <= 1920 - QuickTranslatePopup::WORK_AREA_MARGIN_PX);

        let mut ql = QuickLookNativeHost::default();
        let probe = SafePathProbeResult {
            status: ProbeStatus::CloudPlaceholderBlocked,
            attributes: 0,
            media_class: PathMediaClass::LocalFixed,
            resolved_path: r"C:\OneDrive\design.png".to_string(),
            is_directory: false,
            is_cloud_placeholder: true,
            from_circuit_breaker: false,
            used_elevated_unc_fallback: false,
            win32_error: 0,
            file_size: 4096,
        };
        ql.open_from_safe_probe(
            r"C:\OneDrive\design.png",
            &probe,
            RectI::new(0, 0, 1920, 1040),
            1200,
            800,
        );
        assert!(ql.visible);
        assert!(ql.payload.as_ref().is_some_and(|p| p.cloud_placeholder));
        assert_eq!(ql.sandbox_csp_header, SANDBOXED_HTML_CSP_HEADER);
        ql.close();
        crate::native_win::destroy_native_window("quick_translate_popup", &mut qt.hwnd_raw);
        crate::native_win::destroy_native_window("quicklook_native_host", &mut ql.hwnd_raw);
    }
}
