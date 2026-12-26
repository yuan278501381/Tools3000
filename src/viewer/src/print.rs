// ─────────────────────────────────────────────────────────────────────────────
// print.rs — Picasa 极速看图器原生双通道打印引擎（零阻塞异步 STA 线程 + 100% 系统兜底）
//
// 架构分层：
//   1. 格式、魔数与路径安全物化（Format, Magic & Shell-Path Materialization）
//      - 旋转 / 翻转 / 动图当前帧 / 非传统静态格式（WebP/AVIF/SVG/HEIC/ICO/GIF/JFIF/RAW 等）
//        自动按当前渲染姿态无损物化为安全短路径标准 PNG；
//      - 文件头魔数嗅探：自动识别伪装扩展名（例如 `.jpg` 实为 WebP/AVIF/PNG），不匹配时强制物化，
//        杜绝 `photowiz.dll`（WIC / GDI+）解码失败报「Windows 无法找到此图片」；
//      - 路径与文件属性安检：超长路径（>= 240 UTF-16，规避 `photowiz.dll` 固定 `WCHAR[260]` 截断）、
//        `\\?\` 前缀、UNC 网络盘、`#`/`%`/`?`/`;`/`,` 特殊字符、云盘占位（OneDrive 仅在线文件）
//        均自动安全物化为本地规范短路径 PNG；
//      - 仅对本地短路径、真实魔数与扩展名严格吻合的静态无变换 `jpg/jpeg/png/bmp/tif/tiff` 零拷贝直通；
//      - 惰性清理超过 1 小时的残留临时打印文件，绝不在向导/打印后台读取期间过早删除当前文件。
//   2. 双通道原生打印引擎（含完整异步 STA 生命周期托管）
//      - 主通道 1A：进程内优先 COM `CLSID_PhotoPrintingWizard` (`photowiz.dll`) + Shell `IDataObject` + `IDropTarget::Drop`；
//        关键根治：`photowiz.dll` 的 `IDropTarget::Drop` 会将 `IDataObject` 经 `CoMarshalInterThreadInterfaceInStream`
//        封送至 `SHCreateThread(CTF_COINIT_STA | CTF_PROCESS_REF)` 异步新线程后立刻返回。
//        本引擎通过 `SHSetInstanceExplorer` 注册轻量 `ShellProcessRef` COM 对象，在 `Drop` 后持续运行 STA
//        消息循环（`MsgWaitForMultipleObjects` + `PeekMessageW`/`DispatchMessageW`）服务跨线程 COM RPC，
//        直至向导线程完整退出并释放进程引用计数后才清理并 `OleUninitialize()`，彻底根治 `RPC_E_DISCONNECTED`
//        导致的 `photowiz.dll` ID=3006「Windows 无法找到此图片。请检查此位置，然后重试。」；
//      - 主通道 1B：若 COM 不可用，先经 `AssocQueryStringW` 防自身回环自检，再静默尝试 `ShellExecuteExW(lpVerb = "print")`；
//      - 兜底通道 2：原生 Win32 GDI `PrintDlgW` + 自动匹配横纵纸张方向 + `StartDocW` + 高画质 `StretchDIBits`
//        （透明像素精准合成至白纸底色，按可打印区域物理 DPI 等比自适应居中，兼容 Win10/11/Server/精简版 LTSC）。
//   3. 线程安全与防重入
//      - 打印在独立后台 STA 线程执行，绝不阻塞 Direct2D 渲染消息循环；
//      - 原子防重入守卫阻止连按 Ctrl+P 并发弹出多个打印对话框，向导彻底关闭后通过 `WM_VIEWER_PRINT_DONE` 通知 UI。
// ─────────────────────────────────────────────────────────────────────────────

use crate::decode::decode_image_file;
use crate::folder::normalize_full_path;
use crate::i18n::{ViewerLanguage, ViewerStrings};
use crate::integration::{
    apply_transform_to_frame, save_frame_as_png_dialog, save_premul_bgra_as_png,
};
use crate::types::{
    DecodeError, DecodedImage, ImageFrame, RotationQuarter, SharedImage, ToolbarAction,
};
use std::borrow::Cow;
use std::ffi::{c_void, OsStr, OsString};
use std::io::Read;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, E_NOINTERFACE, E_POINTER, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, POINTL, S_OK,
    WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    DeleteDC, GetDeviceCaps, SetBrushOrgEx, SetStretchBltMode, StretchDIBits, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DEVMODEW, DIB_RGB_COLORS, DMORIENT_LANDSCAPE, DMORIENT_PORTRAIT,
    DM_ORIENTATION, GET_DEVICE_CAPS_INDEX, HALFTONE, HDC, HORZRES, LOGPIXELSX, LOGPIXELSY,
    SRCCOPY, VERTRES,
};
use windows::Win32::Storage::FileSystem::{
    GetFileAttributesW, GetShortPathNameW, FILE_ATTRIBUTE_OFFLINE,
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN, INVALID_FILE_ATTRIBUTES,
};
use windows::Win32::Storage::Xps::{AbortDoc, EndDoc, EndPage, StartDocW, StartPage, DOCINFOW};
use windows::Win32::System::Com::{
    CoCreateInstance, IDataObject, CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{
    IDropTarget, OleInitialize, OleUninitialize, DROPEFFECT_COPY,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, PrintDlgW, PD_NOPAGENUMS, PD_NOSELECTION, PD_RETURNDC, PD_RETURNDEFAULT,
    PD_USEDEVMODECOPIESANDCOLLATE, PRINTDLGW,
};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    AssocQueryStringW, ILCreateFromPathW, ILFree, IShellFolder, SHBindToParent, SHCreateDataObject,
    SHSetInstanceExplorer, ShellExecuteExW, ASSOCF_NONE, ASSOCSTR_EXECUTABLE, SEE_MASK_FLAG_NO_UI,
    SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MsgWaitForMultipleObjects, PeekMessageW, PostMessageW, TranslateMessage, MSG,
    PM_REMOVE, QS_ALLINPUT, SW_SHOWNORMAL, WM_APP,
};

/// 后台打印任务结束通知消息（紧接 cache.rs 的 WM_APP + 101..103）
pub const WM_VIEWER_PRINT_DONE: u32 = WM_APP + 104;

/// Windows 系统原生「打印图片向导」COM CLSID (`photowiz.dll` -> `{60fd46de-f830-4894-a628-6fa81bc0190d}`)
pub const CLSID_PHOTO_PRINTING_WIZARD: GUID =
    GUID::from_u128(0x60fd46de_f830_4894_a628_6fa81bc0190d);

/// `%TEMP%` 下临时打印文件专属子目录名
pub const PRINT_TEMP_SUBDIR: &str = "Tools3000_Print";

/// 临时打印文件文件名前缀（仅清扫匹配此前缀的 `.png`，防止误删用户无关文件）
pub const PRINT_TEMP_FILE_PREFIX: &str = "print_";

/// 残留临时打印文件惰性清扫宽限时长（1 小时 = 3600 秒）
pub const STALE_TEMP_PRINT_MAX_AGE: Duration = Duration::from_secs(3600);

/// `photowiz.dll` 内部固定 `WCHAR[260]` 路径缓冲区安全上限（留足 20 字符安全裕量，防止 `SHGetPathFromIDListW` 截断）
pub const WIZARD_SAFE_MAX_PATH_UTF16: usize = 240;

/// 异步向导线程附着观测宽限时长（毫秒）：应对极端慢调度下 `Drop()` 返回后稍晚触发的 `AddRef`
const ASYNC_WIZARD_ATTACH_GRACE_MS: u64 = 250;

/// STA 消息泵单次等待超时（毫秒），兼顾零 CPU 休眠与状态变更快速响应
const STA_PUMP_POLL_MS: u32 = 100;

/// Windows 照片打印向导 (`photowiz.dll`) 原生稳妥直通的传统静态光栅扩展名白名单
/// （注：`photowiz.dll` 对 `.gif`/`.ico`/`.rle`/`.dib` 设有特殊过滤标记，`.jpe`/`.jfif` 在部分精简系统中缺失映射，
/// 故统一无损物化为标准 `.png` 以保 100% 打印成功率）
pub const WIZARD_DIRECT_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "bmp", "tif", "tiff"];

/// 真实文件头魔数嗅探类别（防御伪装扩展名，如 `.jpg` 实为 WebP/AVIF/PNG 导致 `photowiz.dll` 报错）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetectedImageMagic {
    Jpeg,
    Png,
    Bmp,
    Tiff,
    Gif,
    WebP,
    IsoBmff,
    Unknown,
}

/// 触发临时标准 PNG 物化的明确根因分类（单一事实源，便于诊断与回归测试）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterializationReason {
    /// 无需物化，可直接零拷贝直通原文件
    None,
    /// 看图器内存在旋转或水平/垂直镜像翻转
    Transformed,
    /// 多帧动图，必须固化当前停驻帧
    Animated,
    /// 扩展名不在 `photowiz.dll` 稳妥直通白名单内
    ExtensionNotDirect,
    /// 路径存在超长、UNC、`\\?\` 或 `photowiz`/`urlmon` 敏感字符风险
    UnsafeShellPath,
    /// 源文件缺失、不可读、零字节或属于云盘占位（仅在线）文件
    SourceUnavailableOrCloudPlaceholder,
    /// 文件头魔数与扩展名不匹配（例如伪装成 `.jpg` 的 WebP/AVIF）
    MagicMismatch,
}

/// GDI 打印失败时的最小错误描述与防重入标志
static PRINT_IN_PROGRESS: AtomicBool = AtomicBool::new(false);
static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(0);

/// 打印任务输入载荷（跨线程 `Send`，绝不携带 UI HWND 模态归属）
pub struct PrintJobRequest {
    pub source_path: PathBuf,
    pub rotation: RotationQuarter,
    pub flip_h: bool,
    pub flip_v: bool,
    pub is_animated: bool,
    pub frame_index: usize,
    /// 可选预缓存原始帧；静态图若已在 GPU 上传后释放 CPU 像素则为 `None`，由后台线程按需重解
    pub frame: Option<ImageFrame>,
}

/// 打印工作流执行通道与结果语义
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrintOutcome {
    /// 已通过 Windows 照片打印向导（或 Shell print）完成交互
    WizardCompleted { elapsed_ms: u64 },
    /// 已通过原生 Win32 GDI 兜底通道将图像成功发送至打印机
    GdiPrinted,
    /// 用户主动在打印对话框中取消打印（静默结束，不弹错误）
    Cancelled,
    /// 全部通道均无法启动打印
    Failed(String),
}

/// GDI 打印页面物理目标绘制矩形（单位：打印机设备像素）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrintDestRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// 获取剪贴板复制 / PNG 导出 / 打印所需的当前帧完整像素；若静态图 CPU 像素已在 GPU 上传后释放，则从磁盘无缝按需重解单帧
pub(crate) fn resolve_frame_for_export(
    img: &DecodedImage,
    frame_idx: usize,
) -> Result<Cow<'_, ImageFrame>, DecodeError> {
    let safe_idx = frame_idx.min(img.frames.len().saturating_sub(1));
    if img.has_cpu_pixels(safe_idx) {
        return Ok(Cow::Borrowed(&img.frames[safe_idx]));
    }
    let redecoded = decode_image_file(&img.path)?;
    let re_idx = frame_idx.min(redecoded.frames.len().saturating_sub(1));
    redecoded
        .frames
        .into_iter()
        .nth(re_idx)
        .ok_or(DecodeError::NoValidFrames { format: "IMAGE" })
        .map(Cow::Owned)
}

/// 交互式另存当前帧/当前图为无损 PNG（内部按需重解已释放的 CPU 像素），返回可选轻提示文案
#[allow(clippy::too_many_arguments)]
pub(crate) fn export_current_frame_png_interactive(
    hwnd: HWND,
    img: &DecodedImage,
    path: &Path,
    frame_index: usize,
    rotation: RotationQuarter,
    flip_h: bool,
    flip_v: bool,
    lang: ViewerLanguage,
    on_modal_state: impl FnMut(bool),
) -> Option<String> {
    let mut on_modal_state = on_modal_state;
    let s = lang.strings();
    let safe_idx = frame_index.min(img.frames.len().saturating_sub(1));
    let frame = match resolve_frame_for_export(img, safe_idx) {
        Ok(f) => f,
        Err(e) => return Some(format!("{}{e}", s.toast_save_png_failed_prefix)),
    };
    on_modal_state(true);
    let res = save_frame_as_png_dialog(
        hwnd,
        frame.as_ref(),
        rotation,
        flip_h,
        flip_v,
        path,
        safe_idx,
        img.is_animated(),
        lang,
    );
    on_modal_state(false);
    match res {
        Ok(Some(saved)) => {
            let name = saved
                .file_name()
                .map(|st| st.to_string_lossy().to_string())
                .unwrap_or_default();
            Some(format!("{}{name}", s.toast_saved_png_prefix))
        }
        Ok(None) => None,
        Err(e) => Some(format!("{}{e}", s.toast_save_png_failed_prefix)),
    }
}

/// 统一裁决打印 (`Ctrl+P`，不含 Shift/Alt) 与屏幕贴图 (`P`，不含 Ctrl/Alt) 快捷键，杜绝按键冲突
pub(crate) fn resolve_print_or_pin_shortcut(
    vk: u16,
    ctrl: bool,
    shift: bool,
    alt: bool,
) -> Option<ToolbarAction> {
    if vk != b'P' as u16 || alt {
        return None;
    }
    if ctrl && !shift {
        Some(ToolbarAction::PrintImage)
    } else if !ctrl {
        Some(ToolbarAction::PinToScreen)
    } else {
        None
    }
}

/// 从看图器当前状态构造跨线程 `Send` 打印任务请求（若静态图 CPU 像素已释放则延迟在后台重解）
pub(crate) fn build_print_job_request(
    source_path: PathBuf,
    rotation: RotationQuarter,
    flip_h: bool,
    flip_v: bool,
    current_image: Option<&SharedImage>,
    frame_index: usize,
) -> PrintJobRequest {
    let (is_animated, safe_idx, cached_frame) = if let Some(img) = current_image {
        let idx = frame_index.min(img.frames.len().saturating_sub(1));
        let frame = if img.has_cpu_pixels(idx) {
            Some(img.frames[idx].clone())
        } else {
            None
        };
        (img.is_animated(), idx, frame)
    } else {
        (false, 0, None)
    };
    PrintJobRequest {
        source_path,
        rotation,
        flip_h,
        flip_v,
        is_animated,
        frame_index: safe_idx,
        frame: cached_frame,
    }
}

/// 将后台打印任务结果映射为可选轻提示文案（用户取消或模态向导交互超时返回则静默）
pub(crate) fn format_print_outcome_toast(
    outcome: PrintOutcome,
    s: &ViewerStrings,
) -> Option<String> {
    match outcome {
        PrintOutcome::WizardCompleted { elapsed_ms } => {
            // 若向导调用在 1.2s 内异步快速返回，立即反馈已打开向导；
            // 若模态向导由用户交互多秒后才关闭，静默退场不突兀弹窗打扰。
            if elapsed_ms < 1200 {
                Some(s.toast_print_wizard_opened.to_string())
            } else {
                None
            }
        }
        PrintOutcome::GdiPrinted => Some(s.toast_print_sent.to_string()),
        PrintOutcome::Cancelled => None,
        PrintOutcome::Failed(detail) => Some(format!("{}{detail}", s.toast_print_failed_prefix)),
    }
}

/// 查询当前是否已有打印任务正在进行（防重入）
pub fn is_print_in_progress() -> bool {
    PRINT_IN_PROGRESS.load(Ordering::Acquire)
}

/// 纯函数：依据文件前若干字节精准识别真实图像文件头魔数
pub fn detect_image_magic(header: &[u8]) -> DetectedImageMagic {
    if header.len() >= 3 && header[0..3] == [0xFF, 0xD8, 0xFF] {
        return DetectedImageMagic::Jpeg;
    }
    if header.len() >= 8 && header[0..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return DetectedImageMagic::Png;
    }
    if header.len() >= 2 && &header[0..2] == b"BM" {
        return DetectedImageMagic::Bmp;
    }
    if header.len() >= 4 && (&header[0..4] == b"II*\0" || &header[0..4] == b"MM\0*") {
        return DetectedImageMagic::Tiff;
    }
    if header.len() >= 6 && (&header[0..6] == b"GIF87a" || &header[0..6] == b"GIF89a") {
        return DetectedImageMagic::Gif;
    }
    if header.len() >= 12 && &header[0..4] == b"RIFF" && &header[8..12] == b"WEBP" {
        return DetectedImageMagic::WebP;
    }
    if header.len() >= 12 && &header[4..8] == b"ftyp" {
        return DetectedImageMagic::IsoBmff;
    }
    DetectedImageMagic::Unknown
}

/// 纯函数：判断文件扩展名与真实文件头魔数是否严格匹配且属于 `photowiz.dll` 稳妥直通格式
pub fn magic_matches_wizard_direct_extension(ext: &str, magic: DetectedImageMagic) -> bool {
    if ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg") {
        magic == DetectedImageMagic::Jpeg
    } else if ext.eq_ignore_ascii_case("png") {
        magic == DetectedImageMagic::Png
    } else if ext.eq_ignore_ascii_case("bmp") {
        magic == DetectedImageMagic::Bmp
    } else if ext.eq_ignore_ascii_case("tif") || ext.eq_ignore_ascii_case("tiff") {
        magic == DetectedImageMagic::Tiff
    } else {
        false
    }
}

/// 纯函数：将任意路径规整为适配 Windows Shell / `photowiz.dll` 的规范 Win32 路径：
/// - 剥离 `\\?\UNC\` 前缀为 `\\`；
/// - 剥离短路径（< 256 UTF-16 码元）上的 `\\?\` verbatim 前缀；
/// - 统一将正斜杠 `/` 转为反斜杠 `\`，并折叠路径中间多余重复反斜杠（保留 UNC / 设备前缀的起始 `\\`）。
pub fn normalize_path_for_shell(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let replaced = raw.replace('/', "\\");
    let stripped = if let Some(rest) = replaced.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = replaced.strip_prefix(r"\\?\") {
        if rest.encode_utf16().count() < 256 {
            rest.to_string()
        } else {
            replaced
        }
    } else {
        replaced
    };

    // 保留起始的 `\\`（UNC / verbatim / device 路径），折叠后续重复的 `\`
    let (prefix, tail) = if let Some(rest) = stripped.strip_prefix(r"\\") {
        (r"\\", rest)
    } else {
        ("", stripped.as_str())
    };
    let mut cleaned = String::with_capacity(stripped.len());
    cleaned.push_str(prefix);
    let mut prev_sep = false;
    for ch in tail.chars() {
        if ch == '\\' {
            if !prev_sep {
                cleaned.push('\\');
                prev_sep = true;
            }
        } else {
            cleaned.push(ch);
            prev_sep = false;
        }
    }
    PathBuf::from(cleaned)
}

/// 纯函数：判断给定路径是否对 `photowiz.dll` 存在解析截断或找不到文件风险，从而必须物化到本地安全短路径 PNG：
/// - UTF-16 长度 >= `WIZARD_SAFE_MAX_PATH_UTF16` (240)，避免撞上 `photowiz.dll` 固定 `WCHAR[260]` 上限；
/// - 仍带 `\\?\` / `\\.\` 前缀或属于 UNC 网络路径 `\\server\share\...`（跨权限/网络映射易丢凭据）；
/// - 不是标准驱动器绝对路径（例如 `X:\...`）；
/// - 包含 `photowiz.dll` / `urlmon` (`file://` / `CoInternetParseUrl`) 或 Shell 命令行敏感字符：`#`, `%`, `?`, `;`, `,`。
pub fn path_needs_temp_png_for_wizard(path: &Path) -> bool {
    let s = path.to_string_lossy();
    if s.is_empty() {
        return true;
    }
    if s.encode_utf16().count() >= WIZARD_SAFE_MAX_PATH_UTF16 {
        return true;
    }
    if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") || s.starts_with(r"\\") {
        return true;
    }
    // 必须具备标准本地盘符绝对路径头（例如 `C:\...`）
    let bytes = s.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return true;
    }
    // 防御 `urlmon` / `CoInternetParseUrl` / `file://` 解析截断与 `rundll32` 分隔符暗坑
    if s.chars()
        .any(|c| matches!(c, '#' | '%' | '?' | ';' | ',' | '/'))
    {
        return true;
    }
    false
}

/// 读取文件前 16 字节探测真实图像魔数（极速、只读）
fn probe_file_magic(path: &Path) -> Option<DetectedImageMagic> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut header = [0u8; 16];
    let n = f.read(&mut header).ok()?;
    if n < 2 {
        return None;
    }
    Some(detect_image_magic(&header[..n]))
}

/// 检查磁盘文件属性是否属于云盘占位（如 OneDrive 仅在线文件）或不可访问状态
fn file_attributes_need_materialization(path: &Path) -> bool {
    let wide = to_wide_os(path.as_os_str());
    let attrs = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
    if attrs == INVALID_FILE_ATTRIBUTES {
        return true;
    }
    let cloud_placeholder_mask = FILE_ATTRIBUTE_OFFLINE.0
        | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;
    (attrs & cloud_placeholder_mask) != 0
}

/// 纯函数：基于变换状态、动图标记与扩展名做静态分类（单一事实源，供全量文件评估与纯函数判定复用）
fn classify_static_materialization(
    path: &Path,
    rotation: RotationQuarter,
    flip_h: bool,
    flip_v: bool,
    is_animated: bool,
) -> MaterializationReason {
    if rotation != RotationQuarter::Deg0 || flip_h || flip_v {
        return MaterializationReason::Transformed;
    }
    if is_animated {
        return MaterializationReason::Animated;
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return MaterializationReason::ExtensionNotDirect;
    };
    if !WIZARD_DIRECT_EXTENSIONS
        .iter()
        .any(|&allowed| ext.eq_ignore_ascii_case(allowed))
    {
        return MaterializationReason::ExtensionNotDirect;
    }
    MaterializationReason::None
}

/// 综合评估图片文件在送入 Windows 照片打印向导前是否需要物化为标准本地短路径 PNG 及具体原因
pub fn assess_materialization_for_file(
    io_path: &Path,
    shell_path: &Path,
    rotation: RotationQuarter,
    flip_h: bool,
    flip_v: bool,
    is_animated: bool,
) -> MaterializationReason {
    let static_reason =
        classify_static_materialization(shell_path, rotation, flip_h, flip_v, is_animated);
    if static_reason != MaterializationReason::None {
        return static_reason;
    }
    if path_needs_temp_png_for_wizard(shell_path) {
        return MaterializationReason::UnsafeShellPath;
    }
    let Ok(meta) = std::fs::metadata(io_path) else {
        return MaterializationReason::SourceUnavailableOrCloudPlaceholder;
    };
    if !meta.is_file() || meta.len() == 0 || file_attributes_need_materialization(io_path) {
        return MaterializationReason::SourceUnavailableOrCloudPlaceholder;
    }
    let Some(magic) = probe_file_magic(io_path) else {
        return MaterializationReason::SourceUnavailableOrCloudPlaceholder;
    };
    let ext = shell_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    if !magic_matches_wizard_direct_extension(ext, magic) {
        return MaterializationReason::MagicMismatch;
    }
    MaterializationReason::None
}

/// 纯函数：判断当前图片在交给 Windows 照片打印向导前是否必须物化为无损临时 PNG（基于变换/动图/扩展名）。
///
/// 满足以下任一条件即必须物化：
/// - 存在看图器内旋转 (`rotation != Deg0`) 或水平/垂直镜像翻转 (`flip_h || flip_v`)；
/// - 属于多帧动图（必须固化当前停驻/展示帧）；
/// - 扩展名不在传统静态光栅直通白名单（`jpg/jpeg/png/bmp/tif/tiff`）内，
///   如 `.webp`、`.avif`、`.gif`、`.jfif`、`.svg`、`.heic`、`.ico`、`.psd`、`.tga`、`.qoi`、`.jxl`、`.raw` 等。
#[allow(dead_code)]
pub fn needs_temp_png_materialization(
    path: &Path,
    rotation: RotationQuarter,
    flip_h: bool,
    flip_v: bool,
    is_animated: bool,
) -> bool {
    classify_static_materialization(path, rotation, flip_h, flip_v, is_animated)
        != MaterializationReason::None
}

/// 纯函数：按看图器当前旋转与翻转状态无损变换像素帧（单一事实源复用 `integration::apply_transform_to_frame`）
pub fn apply_pixel_transforms<'a>(
    frame: &'a ImageFrame,
    rotation: RotationQuarter,
    flip_h: bool,
    flip_v: bool,
) -> Cow<'a, ImageFrame> {
    apply_transform_to_frame(frame, rotation, flip_h, flip_v)
}

/// 纯函数：计算 GDI 打印目标矩形（等比适配、物理 DPI 比例校正、可选页边距与精准居中）。
///
/// - `img_w`, `img_h`: 变换后图像像素宽高；
/// - `page_w`, `page_h`: 打印机可打印区域设备像素宽高 (`HORZRES`, `VERTRES`)；
/// - `dpi_x`, `dpi_y`: 打印机水平/垂直物理 DPI (`LOGPIXELSX`, `LOGPIXELSY`)，用于纠正非方形像素打印机变形；
/// - `margin_px`: 在可打印区域内额外保留的四边安全边距（单位：设备像素，自动夹紧防负宽）。
pub fn compute_gdi_fit_rect(
    img_w: u32,
    img_h: u32,
    page_w: i32,
    page_h: i32,
    dpi_x: i32,
    dpi_y: i32,
    margin_px: i32,
) -> Option<PrintDestRect> {
    if img_w == 0 || img_h == 0 || page_w <= 0 || page_h <= 0 {
        return None;
    }
    let safe_dpi_x = dpi_x.max(1) as f64;
    let safe_dpi_y = dpi_y.max(1) as f64;
    let max_margin = ((page_w.min(page_h) - 1) / 2).max(0);
    let m = margin_px.clamp(0, max_margin);
    let avail_w = (page_w - m * 2).max(1) as f64;
    let avail_h = (page_h - m * 2).max(1) as f64;

    // 换算至物理英寸空间计算严格等比缩放系数，确保各向异性 DPI（如 600x300）打印机输出零拉伸
    let avail_in_w = avail_w / safe_dpi_x;
    let avail_in_h = avail_h / safe_dpi_y;
    let scale_in = (avail_in_w / (img_w as f64)).min(avail_in_h / (img_h as f64));
    if !scale_in.is_finite() || scale_in <= 0.0 {
        return None;
    }

    let dst_w = ((img_w as f64) * scale_in * safe_dpi_x)
        .round()
        .clamp(1.0, avail_w) as i32;
    let dst_h = ((img_h as f64) * scale_in * safe_dpi_y)
        .round()
        .clamp(1.0, avail_h) as i32;
    let x = m + ((page_w - m * 2 - dst_w) / 2).max(0);
    let y = m + ((page_h - m * 2 - dst_h) / 2).max(0);

    Some(PrintDestRect {
        x,
        y,
        width: dst_w,
        height: dst_h,
    })
}

/// 纯函数：根据变换后图像宽高比自动决定默认纸张方向（横图选横向，竖图或方图选纵向）
pub fn preferred_paper_orientation(img_w: u32, img_h: u32) -> i16 {
    if img_w > img_h {
        DMORIENT_LANDSCAPE as i16
    } else {
        DMORIENT_PORTRAIT as i16
    }
}

/// 纯函数：将预乘 Alpha BGRA8 像素精准合成至纯白纸面 `(255, 255, 255)`，输出 GDI 32bpp BGRX 缓冲。
///
/// 数学推导：对预乘通道 `c_premul = round(c * a / 255)`，合成在白底 `255` 上得：
/// `out = min(255, c_premul + (255 - a))`，彻底杜绝透明 PNG 在白纸上印出黑底或黑边。
pub fn composite_premul_bgra_on_white(bgra_premul: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; bgra_premul.len()];
    for (s, d) in bgra_premul
        .as_chunks::<4>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = s[3];
        if a == 255 {
            d[0] = s[0];
            d[1] = s[1];
            d[2] = s[2];
            d[3] = 255;
        } else if a == 0 {
            d.copy_from_slice(&[255, 255, 255, 255]);
        } else {
            let inv_a = 255u16 - a as u16;
            d[0] = (s[0] as u16 + inv_a).min(255) as u8;
            d[1] = (s[1] as u16 + inv_a).min(255) as u8;
            d[2] = (s[2] as u16 + inv_a).min(255) as u8;
            d[3] = 255;
        }
    }
    out
}

/// 返回系统临时打印缓存目录：`%TEMP%\Tools3000_Print`
pub fn print_temp_dir() -> PathBuf {
    std::env::temp_dir().join(PRINT_TEMP_SUBDIR)
}

/// 在指定目录内物化无损临时 PNG 文件（命名为 `print_<pid>_<ts_ms>_<seq>.png`）
pub fn materialize_temp_print_png_in_dir(
    frame: &ImageFrame,
    dir: &Path,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("create temp print dir failed: {e}"))?;
    let pid = std::process::id();
    let ts_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = format!("{PRINT_TEMP_FILE_PREFIX}{pid}_{ts_ms}_{seq}.png");
    let out_path = dir.join(file_name);
    save_premul_bgra_as_png(frame, &out_path)?;
    Ok(out_path)
}

/// 在默认 `%TEMP%\Tools3000_Print` 目录物化无损临时 PNG
pub fn materialize_temp_print_png(frame: &ImageFrame) -> Result<PathBuf, String> {
    let dir = print_temp_dir();
    materialize_temp_print_png_in_dir(frame, &dir)
}

/// 纯可测惰性清理函数：删除 `dir` 下所有超过 `max_age` 的 `print_*.png` 旧临时文件，返回已删文件数量。
/// 绝不触碰非 `print_*.png` 文件，也绝不删除宽限期内的活跃打印文件。
pub fn cleanup_stale_print_files_in_dir(
    dir: &Path,
    max_age: Duration,
    now: SystemTime,
) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with(PRINT_TEMP_FILE_PREFIX)
            || !name.to_ascii_lowercase().ends_with(".png")
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let Ok(age) = now.duration_since(modified) else {
            continue;
        };
        if age >= max_age && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// 清理默认 `%TEMP%\Tools3000_Print` 下超过 1 小时的陈旧打印临时文件
pub fn cleanup_stale_temp_print_files() -> usize {
    let dir = print_temp_dir();
    cleanup_stale_print_files_in_dir(&dir, STALE_TEMP_PRINT_MAX_AGE, SystemTime::now())
}

/// 尝试通过 Win32 `GetShortPathNameW` 将路径转换为 8.3 短路径（应对用户名含 `#`/`%` 或目录层级极深的 `%TEMP%`）
fn try_get_short_path(path: &Path) -> Option<PathBuf> {
    let wide = to_wide_os(path.as_os_str());
    unsafe {
        let needed = GetShortPathNameW(PCWSTR(wide.as_ptr()), None);
        if needed == 0 {
            return None;
        }
        let mut buf = vec![0u16; needed as usize + 1];
        let written = GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buf));
        if written > 0 && (written as usize) < buf.len() {
            return Some(PathBuf::from(OsString::from_wide(&buf[..written as usize])));
        }
    }
    None
}

/// 构造适配 `photowiz.dll` 的安全短路径临时 PNG：
/// 1. 优先落盘至 `%TEMP%\Tools3000_Print\print_<pid>_<ts>_<seq>.png`；
/// 2. 若 `%TEMP%` 路径本身超长或含 `#`/`%`/`,` 等敏感字符，先尝试 `GetShortPathNameW` 转为 8.3 短路径；
/// 3. 若卷禁用 8.3 短名且路径仍不安全，自动回退尝试 `%PUBLIC%\Documents\Tools3000_Print` 或 `%ProgramData%\Tools3000\PrintTemp`。
fn materialize_safe_temp_print_png(frame: &ImageFrame) -> Result<PathBuf, String> {
    let primary = materialize_temp_print_png(frame);
    if let Ok(path) = primary {
        let norm = normalize_path_for_shell(&normalize_full_path(&path));
        if !path_needs_temp_png_for_wizard(&norm) {
            return Ok(norm);
        }
        if let Some(short) = try_get_short_path(&norm) {
            let short_norm = normalize_path_for_shell(&short);
            if !path_needs_temp_png_for_wizard(&short_norm) {
                return Ok(short_norm);
            }
        }
        // `%TEMP%` 本身包含敏感字符且无 8.3 短名时，尝试公共安全短目录
        let mut fallbacks = Vec::new();
        if let Ok(public_dir) = std::env::var("PUBLIC") {
            fallbacks.push(PathBuf::from(public_dir).join("Documents").join(PRINT_TEMP_SUBDIR));
        }
        if let Ok(prog_data) = std::env::var("ProgramData") {
            fallbacks.push(PathBuf::from(prog_data).join("Tools3000").join(PRINT_TEMP_SUBDIR));
        }
        for dir in fallbacks {
            let _ = cleanup_stale_print_files_in_dir(
                &dir,
                STALE_TEMP_PRINT_MAX_AGE,
                SystemTime::now(),
            );
            if let Ok(alt) = materialize_temp_print_png_in_dir(frame, &dir) {
                let alt_norm = normalize_path_for_shell(&normalize_full_path(&alt));
                if !path_needs_temp_png_for_wizard(&alt_norm) {
                    let _ = std::fs::remove_file(&path);
                    return Ok(alt_norm);
                }
            }
        }
        return Ok(norm);
    }
    primary
}

fn to_wide_os(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

fn to_wide_str(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// 防重入 RAII 守卫：后台打印线程任何路径退出时 100% 释放 `PRINT_IN_PROGRESS`
struct PrintBusyGuard;

impl Drop for PrintBusyGuard {
    fn drop(&mut self) {
        PRINT_IN_PROGRESS.store(false, Ordering::Release);
    }
}

/// OLE STA 生命周期 RAII 守卫（`photowiz.dll` Windows 照片打印向导要求完整 OLE STA 环境）
struct OleStaGuard {
    should_uninit: bool,
}

impl OleStaGuard {
    fn init() -> Self {
        let should_uninit = unsafe { OleInitialize(None).is_ok() };
        Self { should_uninit }
    }
}

impl Drop for OleStaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                OleUninitialize();
            }
        }
    }
}

/// Shell PIDL 自动释放 RAII 守卫
struct PidlGuard(*mut ITEMIDLIST);

impl Drop for PidlGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                ILFree(Some(self.0 as *const _));
            }
        }
    }
}

/// GDI 打印机 DC 与 DEVMODE/DEVNAMES 句柄自动释放守卫
struct PrintDialogResources {
    hdc: HDC,
    h_dev_mode: HGLOBAL,
    h_dev_names: HGLOBAL,
}

impl Drop for PrintDialogResources {
    fn drop(&mut self) {
        unsafe {
            if !self.hdc.is_invalid() {
                let _ = DeleteDC(self.hdc);
            }
            if !self.h_dev_mode.is_invalid() {
                let _ = GlobalFree(Some(self.h_dev_mode));
            }
            if !self.h_dev_names.is_invalid() {
                let _ = GlobalFree(Some(self.h_dev_names));
            }
        }
    }
}

/// 异步在独立后台 STA 线程中启动端到端打印工作流（不阻塞主渲染循环，防重入）。
/// 若已有打印窗口活跃则返回 `false`；成功启动后台打印线程则返回 `true`。
pub fn spawn_print_job(
    request: PrintJobRequest,
    notify_hwnd: HWND,
    outcome_slot: Arc<Mutex<Option<PrintOutcome>>>,
) -> bool {
    if PRINT_IN_PROGRESS
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return false;
    }
    let hwnd_raw = notify_hwnd.0 as isize;
    let spawned = std::thread::Builder::new()
        .name("t3k-viewer-print".to_string())
        .spawn(move || {
            let _busy = PrintBusyGuard;
            let outcome = execute_print_pipeline(request);
            if let Ok(mut guard) = outcome_slot.lock() {
                *guard = Some(outcome);
            }
            if hwnd_raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        WM_VIEWER_PRINT_DONE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });
    if spawned.is_err() {
        PRINT_IN_PROGRESS.store(false, Ordering::Release);
        return false;
    }
    true
}

/// 托管手动重置 Win32 Event 句柄（线程安全 RAII，归属 `Arc<ShellProcessRefState>`，杜绝 UAF 与句柄泄漏）
struct OwnedEventHandle(isize);

impl OwnedEventHandle {
    fn new_manual_reset() -> Option<Self> {
        unsafe {
            CreateEventW(None, true, false, PCWSTR::null())
                .ok()
                .filter(|h| !h.is_invalid())
                .map(|h| Self(h.0 as isize))
        }
    }

    fn as_handle(&self) -> HANDLE {
        HANDLE(self.0 as *mut c_void)
    }

    fn signal(&self) {
        if self.0 != 0 {
            unsafe {
                let _ = SetEvent(self.as_handle());
            }
        }
    }
}

impl Drop for OwnedEventHandle {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                let _ = CloseHandle(self.as_handle());
            }
            self.0 = 0;
        }
    }
}

/// 跨线程共享的 Shell 进程引用生命周期状态（与 `SHSetInstanceExplorer` 配合精准追踪 `photowiz.dll` 异步向导线程）
struct ShellProcessRefState {
    /// 仅在 `SHSetInstanceExplorer(Some)` 完成注册后置 `true`，将注册自身与后续外部线程引用精准分离
    tracking_armed: AtomicBool,
    /// `tracking_armed` 之后至少被外部（例如 `photowiz.dll` 内 `SHCreateThread(CTF_PROCESS_REF)`）`AddRef` 过
    external_addref_seen: AtomicBool,
    /// COM 引用计数已彻底归零并释放 `ShellProcessRefObject`
    completed: AtomicBool,
    /// 引用彻底归零时置位的手动重置 Win32 Event，用于零轮询唤醒 STA 消息泵
    done_event: Option<OwnedEventHandle>,
}

impl ShellProcessRefState {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            tracking_armed: AtomicBool::new(false),
            external_addref_seen: AtomicBool::new(false),
            completed: AtomicBool::new(false),
            done_event: OwnedEventHandle::new_manual_reset(),
        })
    }

    fn mark_completed(&self) {
        self.completed.store(true, Ordering::Release);
        if let Some(ref evt) = self.done_event {
            evt.signal();
        }
    }
}

/// 标准 COM ABI 兼容的极简 `IUnknown` 进程引用对象（专供 `SHSetInstanceExplorer` 接收 `CTF_PROCESS_REF` 引用计数）
#[repr(C)]
struct ShellProcessRefObject {
    vtbl: *const IUnknown_Vtbl,
    ref_count: AtomicU32,
    state: Arc<ShellProcessRefState>,
}

static SHELL_PROCESS_REF_VTBL: IUnknown_Vtbl = IUnknown_Vtbl {
    QueryInterface: shell_process_ref_query_interface,
    AddRef: shell_process_ref_add_ref,
    Release: shell_process_ref_release,
};

unsafe extern "system" fn shell_process_ref_query_interface(
    this: *mut c_void,
    iid: *const GUID,
    interface: *mut *mut c_void,
) -> HRESULT { unsafe {
    if interface.is_null() {
        return E_POINTER;
    }
    *interface = std::ptr::null_mut();
    if !iid.is_null() && *iid == IUnknown::IID {
        *interface = this;
        shell_process_ref_add_ref(this);
        S_OK
    } else {
        E_NOINTERFACE
    }
}}

unsafe extern "system" fn shell_process_ref_add_ref(this: *mut c_void) -> u32 { unsafe {
    let obj = &*(this as *const ShellProcessRefObject);
    let next = obj.ref_count.fetch_add(1, Ordering::Relaxed) + 1;
    if obj.state.tracking_armed.load(Ordering::Acquire) {
        obj.state.external_addref_seen.store(true, Ordering::Release);
    }
    next
}}

unsafe extern "system" fn shell_process_ref_release(this: *mut c_void) -> u32 { unsafe {
    let prev = (*this.cast::<ShellProcessRefObject>())
        .ref_count
        .fetch_sub(1, Ordering::AcqRel);
    let next = prev.saturating_sub(1);
    if next == 0 {
        // 严格内存序：与最后一次 Release 同步后安全接管并彻底释放 Box，再唤醒等待线程（数学级零 UAF 与零别名）
        std::sync::atomic::fence(Ordering::Acquire);
        let state = {
            let boxed = Box::from_raw(this.cast::<ShellProcessRefObject>());
            Arc::clone(&boxed.state)
        };
        state.mark_completed();
    }
    next
}}

/// 创建一对 `(IUnknown, Arc<ShellProcessRefState>)` 用于注册 `SHSetInstanceExplorer`
fn create_shell_process_ref() -> (IUnknown, Arc<ShellProcessRefState>) {
    let state = ShellProcessRefState::new();
    let raw = Box::into_raw(Box::new(ShellProcessRefObject {
        vtbl: &SHELL_PROCESS_REF_VTBL,
        ref_count: AtomicU32::new(1),
        state: Arc::clone(&state),
    }));
    let unk = unsafe { IUnknown::from_raw(raw as *mut c_void) };
    (unk, state)
}

/// `SHSetInstanceExplorer` 进程级注册 RAII 守卫（保证任何正常/异常路径 100% 撤销注册）
struct InstanceExplorerGuard {
    active: bool,
}

impl InstanceExplorerGuard {
    unsafe fn register(unk: &IUnknown) -> Self { unsafe {
        SHSetInstanceExplorer(Some(unk));
        Self { active: true }
    }}

    fn clear(&mut self) {
        if self.active {
            self.active = false;
            unsafe {
                SHSetInstanceExplorer(None::<&IUnknown>);
            }
        }
    }
}

impl Drop for InstanceExplorerGuard {
    fn drop(&mut self) {
        self.clear();
    }
}

/// 排空当前 STA 线程消息队列，及时分发所有跨线程 COM 封送 RPC 消息（防止 `IDataObject` 调用挂起或断开）
fn drain_sta_messages() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// 在当前 STA 线程中运行消息循环，直至 `state.completed` 置位（向导线程彻底退出释放进程引用）
fn pump_sta_messages_until_completed(state: &ShellProcessRefState) {
    loop {
        drain_sta_messages();
        if state.completed.load(Ordering::Acquire) {
            break;
        }
        unsafe {
            let wait_res = if let Some(ref evt) = state.done_event {
                let handles = [evt.as_handle()];
                MsgWaitForMultipleObjects(Some(&handles), false, STA_PUMP_POLL_MS, QS_ALLINPUT)
            } else {
                MsgWaitForMultipleObjects(None, false, STA_PUMP_POLL_MS, QS_ALLINPUT)
            };
            if wait_res == WAIT_OBJECT_0 || state.completed.load(Ordering::Acquire) {
                break;
            }
        }
    }
    // 向导线程退出前可能刚投递跨 STA `IDataObject::Release` RPC，最后再排空一次确保零残留
    drain_sta_messages();
}

/// 在极罕见未同步观测到 `external_addref_seen` 时，短暂泵送 STA 消息观测异步附着窗口
fn pump_sta_attach_grace_window(state: &ShellProcessRefState, max_wait: Duration) {
    let deadline = Instant::now() + max_wait;
    while Instant::now() < deadline {
        drain_sta_messages();
        if state.external_addref_seen.load(Ordering::Acquire) {
            return;
        }
        let remain_ms = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .clamp(1, 25) as u32;
        unsafe {
            let _ = MsgWaitForMultipleObjects(None, false, remain_ms, QS_ALLINPUT);
        }
    }
    drain_sta_messages();
}

/// 纯函数：判断系统为指定图片扩展名关联的 `print` 处理程序是否意外指向当前看图器自身（防止 `ShellExecuteExW` 无限回环）
pub fn is_shell_print_target_self(target_exe: &Path, current_exe: &Path) -> bool {
    let norm_target = normalize_path_for_shell(target_exe);
    let norm_current = normalize_path_for_shell(current_exe);
    let t_str = norm_target.to_string_lossy().trim().trim_matches('"').to_string();
    let c_str = norm_current.to_string_lossy().trim().trim_matches('"').to_string();
    if t_str.is_empty() || c_str.is_empty() {
        return false;
    }
    if t_str.eq_ignore_ascii_case(&c_str) {
        return true;
    }
    match (
        Path::new(&t_str).file_name().and_then(|n| n.to_str()),
        Path::new(&c_str).file_name().and_then(|n| n.to_str()),
    ) {
        (Some(tn), Some(cn)) => tn.eq_ignore_ascii_case(cn),
        _ => false,
    }
}

/// 查询系统注册表中某文件扩展名针对 `print` verb 关联的可执行程序路径
fn query_shell_print_executable(image_path: &Path) -> Option<PathBuf> {
    let ext = image_path.extension().and_then(|e| e.to_str())?;
    let dot_ext = format!(".{ext}");
    let ext_w = to_wide_str(&dot_ext);
    let verb_w = to_wide_str("print");
    unsafe {
        let mut len: u32 = 0;
        let hr = AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            PCWSTR(ext_w.as_ptr()),
            PCWSTR(verb_w.as_ptr()),
            None,
            &mut len,
        );
        if !hr.is_ok() || len <= 1 || len > 32768 {
            return None;
        }
        let mut buf = vec![0u16; len as usize];
        let hr2 = AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            PCWSTR(ext_w.as_ptr()),
            PCWSTR(verb_w.as_ptr()),
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
        );
        if !hr2.is_ok() {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        if end == 0 {
            return None;
        }
        Some(PathBuf::from(OsString::from_wide(&buf[..end])))
    }
}

/// 后台 STA 线程核心打印管线：
/// 惰性清理 -> 魔数/路径/变换智能物化 -> 主通道 COM 照片打印向导（含 STA 生命周期托管） -> 安全受控 Shell print -> GDI 原生打印兜底
fn execute_print_pipeline(req: PrintJobRequest) -> PrintOutcome {
    let _ole = OleStaGuard::init();
    let _ = cleanup_stale_temp_print_files();

    // `source_for_io` 保留完整 Win32 读写路径（兼容 longPathAware > 260 字符）；
    // `shell_source` 剥离短路径 `\\?\` 并规整斜杠供 `photowiz.dll` 评估与直通。
    let source_for_io = normalize_full_path(&req.source_path);
    let shell_source = normalize_path_for_shell(&source_for_io);
    let mat_reason = assess_materialization_for_file(
        &source_for_io,
        &shell_source,
        req.rotation,
        req.flip_h,
        req.flip_v,
        req.is_animated,
    );

    let mut cached_oriented_frame: Option<ImageFrame> = None;

    let wizard_path = if mat_reason != MaterializationReason::None {
        let raw_frame = match resolve_request_frame(&req, &source_for_io) {
            Ok(f) => f,
            Err(err) => {
                return PrintOutcome::Failed(format!(
                    "[ERROR] print materialization ({mat_reason:?}) decode failed: {err}"
                ));
            }
        };
        let oriented =
            apply_pixel_transforms(&raw_frame, req.rotation, req.flip_h, req.flip_v).into_owned();
        let temp_png = match materialize_safe_temp_print_png(&oriented) {
            Ok(p) => p,
            Err(err) => {
                // 即使临时目录不可写，也直接带着内存像素走 GDI 原生打印兜底！
                return print_via_gdi_fallback(&oriented, &shell_source)
                    .unwrap_or_else(|gdi_err| PrintOutcome::Failed(format!("{err}; {gdi_err}")));
            }
        };
        cached_oriented_frame = Some(oriented);
        normalize_path_for_shell(&normalize_full_path(&temp_png))
    } else {
        shell_source.clone()
    };

    // 主通道 1A：Windows 原生「打印图片向导」(CLSID_PhotoPrintingWizard / photowiz.dll)
    // 通过进程内优先激活 + SHSetInstanceExplorer 追踪 + STA 消息泵完整托管异步向导生命周期
    let start = Instant::now();
    let com_err = match launch_photo_printing_wizard_com(&wizard_path) {
        Ok(()) => {
            return PrintOutcome::WizardCompleted {
                elapsed_ms: start.elapsed().as_millis() as u64,
            };
        }
        Err(e) => e,
    };

    // 主通道 1B：仅在 COM 失败时尝试系统 Shell "print" verb（先自检防回环自身 EXE，SEE_MASK_FLAG_NO_UI 防止弹出丑陋系统报错框）
    let shell_err = match launch_shell_execute_print(&wizard_path) {
        Ok(()) => {
            return PrintOutcome::WizardCompleted {
                elapsed_ms: start.elapsed().as_millis() as u64,
            };
        }
        Err(e) => e,
    };

    // 兜底通道 2：原生 Win32 GDI PrintDlgW + StartDocW + StretchDIBits（100% 兼容精简系统/Server/LTSC）
    let oriented_frame = if let Some(frame) = cached_oriented_frame {
        frame
    } else {
        match resolve_request_frame(&req, &source_for_io) {
            Ok(raw) => {
                apply_pixel_transforms(&raw, req.rotation, req.flip_h, req.flip_v).into_owned()
            }
            Err(decode_err) => {
                return PrintOutcome::Failed(format!(
                    "[ERROR] all print channels failed ({mat_reason:?}): com={com_err}; shell={shell_err}; decode={decode_err}"
                ));
            }
        }
    };

    match print_via_gdi_fallback(&oriented_frame, &shell_source) {
        Ok(outcome) => outcome,
        Err(gdi_err) => PrintOutcome::Failed(format!(
            "[ERROR] GDI fallback failed ({mat_reason:?}): com={com_err}; shell={shell_err}; gdi={gdi_err}"
        )),
    }
}

/// 获取请求对应的原始图像帧（优先使用预缓存像素，否则在后台线程按需从磁盘解码）
fn resolve_request_frame(req: &PrintJobRequest, abs_source: &Path) -> Result<ImageFrame, String> {
    if let Some(ref f) = req.frame {
        let expected = (f.width as usize)
            .saturating_mul(f.height as usize)
            .saturating_mul(4);
        if expected > 0 && f.bgra_premul.len() >= expected {
            return Ok(f.clone());
        }
    }
    let decoded = decode_image_file(abs_source).map_err(|e| format!("{e}"))?;
    let idx = req.frame_index.min(decoded.frames.len().saturating_sub(1));
    decoded
        .frames
        .into_iter()
        .nth(idx)
        .ok_or_else(|| "no valid image frames to print".to_string())
}

/// 为单个本地图片构造标准 Shell `IDataObject`（支持 `CF_HDROP` 与 `Shell IDList Array`）
unsafe fn create_shell_data_object_for_file(path: &Path) -> Result<IDataObject, String> { unsafe {
    let norm_path = normalize_path_for_shell(path);
    let wide = to_wide_os(norm_path.as_os_str());
    let pidl_raw = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
    if pidl_raw.is_null() {
        return Err(format!(
            "ILCreateFromPathW returned null for {}",
            norm_path.display()
        ));
    }
    let _pidl_guard = PidlGuard(pidl_raw);

    let mut child_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    let folder: IShellFolder = SHBindToParent(pidl_raw as *const _, Some(&mut child_pidl))
        .map_err(|e| format!("SHBindToParent failed: {e}"))?;
    if child_pidl.is_null() {
        return Err("SHBindToParent returned null child pidl".to_string());
    }

    let child_slice = [child_pidl as *const ITEMIDLIST];
    if let Ok(data_obj) =
        folder.GetUIObjectOf::<IDataObject>(HWND::default(), &child_slice, None)
    {
        return Ok(data_obj);
    }

    // 二级备选：使用 SHCreateDataObject 直接基于父路径 PIDL 与相对子 PIDL 构造 IDataObject
    let parent_wide = norm_path
        .parent()
        .map(|p| to_wide_os(p.as_os_str()))
        .ok_or_else(|| "file has no parent directory".to_string())?;
    let parent_pidl = ILCreateFromPathW(PCWSTR(parent_wide.as_ptr()));
    if parent_pidl.is_null() {
        return Err("ILCreateFromPathW(parent) returned null".to_string());
    }
    let _parent_guard = PidlGuard(parent_pidl);
    SHCreateDataObject(
        Some(parent_pidl as *const _),
        Some(&child_slice),
        None::<&IDataObject>,
    )
    .map_err(|e| format!("SHCreateDataObject failed: {e}"))
}}

/// 主通道 1A：通过进程内优先 COM `CLSID_PhotoPrintingWizard` (`photowiz.dll`) + `IDropTarget::Drop`
/// 呼出 Windows 系统「打印图片」向导，并在当前 STA 线程持续泵送 COM RPC 消息直至向导线程彻底退出。
fn launch_photo_printing_wizard_com(image_path: &Path) -> Result<(), String> {
    if !image_path.is_file() {
        return Err(format!("print target file missing: {}", image_path.display()));
    }

    unsafe {
        let data_obj = create_shell_data_object_for_file(image_path)?;
        // 优先 CLSCTX_INPROC_SERVER：在当前进程内加载 photowiz.dll，确保管理员提权与标准用户下拥有 100% 一致的
        // 访问令牌、映射盘符与临时目录权限，避免跨进程 COM 代理降权丢失文件可见性。
        let drop_target: IDropTarget =
            CoCreateInstance(&CLSID_PHOTO_PRINTING_WIZARD, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| {
                    CoCreateInstance(&CLSID_PHOTO_PRINTING_WIZARD, None, CLSCTX_LOCAL_SERVER)
                })
                .map_err(|e| format!("CoCreateInstance(PhotoPrintingWizard) failed: {e}"))?;

        let (process_ref_unk, process_ref_state) = create_shell_process_ref();
        let mut explorer_guard = InstanceExplorerGuard::register(&process_ref_unk);
        process_ref_state
            .tracking_armed
            .store(true, Ordering::Release);

        let mut effect = DROPEFFECT_COPY;
        let pt = POINTL { x: 0, y: 0 };
        drop_target
            .DragEnter(&data_obj, MODIFIERKEYS_FLAGS(0), pt, &mut effect)
            .map_err(|e| format!("PhotoPrintingWizard::DragEnter failed: {e}"))?;

        effect = DROPEFFECT_COPY;
        drop_target
            .Drop(&data_obj, MODIFIERKEYS_FLAGS(0), pt, &mut effect)
            .map_err(|e| format!("PhotoPrintingWizard::Drop failed: {e}"))?;

        // `photowiz.dll::Drop` 会同步通过 `SHCreateThread(CTF_COINIT_STA | CTF_PROCESS_REF)` 持有
        // `process_ref_unk` 引用后立即返回；若尚未观测到外部附着，先在保持注册态下短暂泵送 STA 消息。
        if !process_ref_state.external_addref_seen.load(Ordering::Acquire) {
            pump_sta_attach_grace_window(
                &process_ref_state,
                Duration::from_millis(ASYNC_WIZARD_ATTACH_GRACE_MS),
            );
        }

        // 撤销全局注册并释放本地引用：
        // - 若向导线程仍存活，此时 `ShellProcessRefObject` 仅由向导线程持有，泵送 STA 消息直至向导关闭归零唤醒；
        // - 若向导已同步完成或已关闭，此处归零立刻置位 `completed`，循环立即安全退场。
        explorer_guard.clear();
        drop(process_ref_unk);

        pump_sta_messages_until_completed(&process_ref_state);

        // 显式在向导完全退出且排空全部 RPC 消息后再销毁 `data_obj` 与 `drop_target`
        drop(data_obj);
        drop(drop_target);
        Ok(())
    }
}

/// 主通道 1B：通过 `ShellExecuteExW(lpVerb = "print")` 尝试触发系统关联的打印命令（先防自身回环，静默错误不弹窗）
fn launch_shell_execute_print(image_path: &Path) -> Result<(), String> {
    if let (Some(target_exe), Ok(current_exe)) = (
        query_shell_print_executable(image_path),
        std::env::current_exe(),
    )
        && is_shell_print_target_self(&target_exe, &current_exe) {
            return Err(format!(
                "blocked self-loop shell print verb pointing to {}",
                target_exe.display()
            ));
        }

    let norm_path = normalize_path_for_shell(image_path);
    let verb = to_wide_str("print");
    let file = to_wide_os(norm_path.as_os_str());
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI,
        hwnd: HWND::default(),
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR::null(),
        lpDirectory: PCWSTR::null(),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut sei).map_err(|e| format!("ShellExecuteExW(print) failed: {e}"))
    }
}

/// 兜底通道 2：原生 Win32 GDI `PrintDlgW` + `StartDocW` + `StretchDIBits` 等比居中高质量打印
fn print_via_gdi_fallback(frame: &ImageFrame, source_path: &Path) -> Result<PrintOutcome, String> {
    if frame.width == 0 || frame.height == 0 {
        return Err("image has zero dimensions".to_string());
    }

    unsafe {
        let mut pd = PRINTDLGW {
            lStructSize: std::mem::size_of::<PRINTDLGW>() as u32,
            hwndOwner: HWND::default(),
            nCopies: 1,
            ..Default::default()
        };

        // 1. 先静默查询默认打印机 DEVMODE，并按图像实际横纵比预设纸张方向（横图横向 / 竖图纵向）
        pd.Flags = PD_RETURNDEFAULT;
        if PrintDlgW(&mut pd).as_bool() && !pd.hDevMode.is_invalid() {
            let dm_ptr = GlobalLock(pd.hDevMode) as *mut DEVMODEW;
            if !dm_ptr.is_null() {
                (*dm_ptr).dmFields |= DM_ORIENTATION;
                (*dm_ptr).Anonymous1.Anonymous1.dmOrientation =
                    preferred_paper_orientation(frame.width, frame.height);
                let _ = GlobalUnlock(pd.hDevMode);
            }
        }

        // 2. 弹出 Win32 原生打印对话框供用户选择打印机、纸张、方向与份数
        pd.Flags =
            PD_RETURNDC | PD_NOPAGENUMS | PD_NOSELECTION | PD_USEDEVMODECOPIESANDCOLLATE;
        pd.hDC = HDC::default();

        let dialog_ok = PrintDlgW(&mut pd).as_bool();
        let res_guard = PrintDialogResources {
            hdc: pd.hDC,
            h_dev_mode: pd.hDevMode,
            h_dev_names: pd.hDevNames,
        };

        if !dialog_ok {
            let err_code = CommDlgExtendedError().0;
            if err_code == 0 {
                return Ok(PrintOutcome::Cancelled);
            }
            return Err(format!("PrintDlgW failed (0x{err_code:04X})"));
        }

        let hdc = res_guard.hdc;
        if hdc.is_invalid() {
            return Err("PrintDlgW returned invalid printer DC".to_string());
        }

        // 3. 查询打印机可打印区域与物理 DPI，并精确计算等比自适应居中矩形
        let page_w = GetDeviceCaps(Some(hdc), GET_DEVICE_CAPS_INDEX(HORZRES.0));
        let page_h = GetDeviceCaps(Some(hdc), GET_DEVICE_CAPS_INDEX(VERTRES.0));
        let dpi_x = GetDeviceCaps(Some(hdc), GET_DEVICE_CAPS_INDEX(LOGPIXELSX.0));
        let dpi_y = GetDeviceCaps(Some(hdc), GET_DEVICE_CAPS_INDEX(LOGPIXELSY.0));
        let dest = compute_gdi_fit_rect(frame.width, frame.height, page_w, page_h, dpi_x, dpi_y, 0)
            .ok_or_else(|| {
                format!("invalid printer surface geometry ({page_w}x{page_h})")
            })?;

        // 4. 将预乘 Alpha BGRA8 像素合成至纯白纸底色，生成 top-down 32bpp DIB 缓冲
        let dib_pixels = composite_premul_bgra_on_white(&frame.bgra_premul);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: frame.width as i32,
                biHeight: -(frame.height as i32), // top-down DIB，与内存行序一致
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: dib_pixels.len() as u32,
                ..Default::default()
            },
            ..Default::default()
        };

        let doc_title = source_path
            .file_name()
            .map(|n| format!("{} - Tools3000 Picasa Viewer", n.to_string_lossy()))
            .unwrap_or_else(|| "Tools3000 Picasa Viewer".to_string());
        let doc_title_w = to_wide_str(&doc_title);
        let doc_info = DOCINFOW {
            cbSize: std::mem::size_of::<DOCINFOW>() as i32,
            lpszDocName: PCWSTR(doc_title_w.as_ptr()),
            lpszOutput: PCWSTR::null(),
            lpszDatatype: PCWSTR::null(),
            fwType: 0,
        };

        if StartDocW(hdc, &doc_info) <= 0 {
            return Err("StartDocW failed".to_string());
        }
        if StartPage(hdc) <= 0 {
            let _ = AbortDoc(hdc);
            return Err("StartPage failed".to_string());
        }

        let _ = SetStretchBltMode(hdc, HALFTONE);
        let _ = SetBrushOrgEx(hdc, 0, 0, None);

        let lines = StretchDIBits(
            hdc,
            dest.x,
            dest.y,
            dest.width,
            dest.height,
            0,
            0,
            frame.width as i32,
            frame.height as i32,
            Some(dib_pixels.as_ptr() as *const _),
            &bmi,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        if lines <= 0 {
            let _ = AbortDoc(hdc);
            return Err("StretchDIBits failed".to_string());
        }
        if EndPage(hdc) <= 0 {
            let _ = AbortDoc(hdc);
            return Err("EndPage failed".to_string());
        }
        if EndDoc(hdc) <= 0 {
            let _ = AbortDoc(hdc);
            return Err("EndDoc failed".to_string());
        }

        Ok(PrintOutcome::GdiPrinted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::BufReader;

    fn make_2x2_marker_frame() -> ImageFrame {
        // 四个不同颜色像素：左上(TL), 右上(TR), 左下(BL), 右下(BR)
        // BGRA8 预乘不透明
        ImageFrame {
            width: 2,
            height: 2,
            delay_ms: 0,
            bgra_premul: vec![
                10, 20, 30, 255,   // TL (0,0)
                40, 50, 60, 255,   // TR (1,0)
                70, 80, 90, 255,   // BL (0,1)
                100, 110, 120, 255, // BR (1,1)
            ],
        }
    }

    #[test]
    fn materialization_detects_transforms_animations_and_modern_formats() {
        // 1. `photowiz.dll` 稳妥直通的静态无变换传统光栅格式直接直通，无需物化临时 PNG
        for direct in [
            "photo.jpg",
            "PHOTO.JPEG",
            "diagram.png",
            "bitmap.bmp",
            "scan.tif",
            "scan.TIFF",
        ] {
            assert!(
                !needs_temp_png_materialization(
                    Path::new(direct),
                    RotationQuarter::Deg0,
                    false,
                    false,
                    false
                ),
                "静态无变换传统光栅格式 {direct} 应允许直通打印向导"
            );
        }

        // 2. 旋转或翻转时（即使是 JPG/PNG）必须物化当前变换后的帧
        assert!(needs_temp_png_materialization(
            Path::new("photo.jpg"),
            RotationQuarter::Deg90,
            false,
            false,
            false
        ));
        assert!(needs_temp_png_materialization(
            Path::new("photo.png"),
            RotationQuarter::Deg180,
            false,
            false,
            false
        ));
        assert!(needs_temp_png_materialization(
            Path::new("photo.png"),
            RotationQuarter::Deg270,
            false,
            false,
            false
        ));
        assert!(needs_temp_png_materialization(
            Path::new("photo.jpg"),
            RotationQuarter::Deg0,
            true,
            false,
            false
        ));
        assert!(needs_temp_png_materialization(
            Path::new("photo.jpg"),
            RotationQuarter::Deg0,
            false,
            true,
            false
        ));

        // 3. 动图（GIF/WebP/APNG）必须物化当前停驻帧
        assert!(needs_temp_png_materialization(
            Path::new("anim.gif"),
            RotationQuarter::Deg0,
            false,
            false,
            true
        ));
        assert!(needs_temp_png_materialization(
            Path::new("anim.png"),
            RotationQuarter::Deg0,
            false,
            false,
            true
        ));

        // 4. 现代格式、矢量格式、`photowiz.dll` 过滤/非常规后缀（gif/jfif/jpe）、RAW、无扩展名等必须物化临时 PNG
        for modern in [
            "static.gif",
            "pic.jpe",
            "shot.jfif",
            "pic.webp",
            "pic.AVIF",
            "logo.svg",
            "logo.svgz",
            "iphone.heic",
            "iphone.heif",
            "app.ico",
            "design.psd",
            "tex.tga",
            "fast.qoi",
            "next.jxl",
            "game.dds",
            "light.exr",
            "env.hdr",
            "camera.raw",
            "camera.dng",
            "camera.cr3",
            "camera.nef",
            "no_extension_file",
        ] {
            assert!(
                needs_temp_png_materialization(
                    Path::new(modern),
                    RotationQuarter::Deg0,
                    false,
                    false,
                    false
                ),
                "现代/非稳妥直通格式 {modern} 必须先物化为临时 PNG"
            );
        }
    }

    #[test]
    fn compute_gdi_fit_rect_preserves_aspect_ratio_centers_and_respects_margins() {
        // 1. 横图 (2000x1000, 2:1) 打印到 3000x4000 纵向页面（同 DPI 300x300，0 边距）
        // 宽受限：dst_w = 3000, dst_h = 1500, x = 0, y = (4000 - 1500) / 2 = 1250
        let r1 = compute_gdi_fit_rect(2000, 1000, 3000, 4000, 300, 300, 0).unwrap();
        assert_eq!(
            r1,
            PrintDestRect {
                x: 0,
                y: 1250,
                width: 3000,
                height: 1500,
            }
        );

        // 2. 竖图 (1000x2000, 1:2) 打印到 4000x3000 横向页面（同 DPI 300x300，0 边距）
        // 高受限：dst_h = 3000, dst_w = 1500, y = 0, x = (4000 - 1500) / 2 = 1250
        let r2 = compute_gdi_fit_rect(1000, 2000, 4000, 3000, 300, 300, 0).unwrap();
        assert_eq!(
            r2,
            PrintDestRect {
                x: 1250,
                y: 0,
                width: 1500,
                height: 3000,
            }
        );

        // 3. 带 200px 边距的正方形图 (500x500) 打印到 2400x3400 页面：
        // 可用区域 2000x3000 -> dst = 2000x2000, x = 200, y = 200 + (3000 - 2000)/2 = 700
        let r3 = compute_gdi_fit_rect(500, 500, 2400, 3400, 300, 300, 200).unwrap();
        assert_eq!(
            r3,
            PrintDestRect {
                x: 200,
                y: 700,
                width: 2000,
                height: 2000,
            }
        );

        // 4. 各向异性 DPI（600x300）打印机打印正方形 (1000x1000) 到 6000x3000 像素纸面（物理 10x10 英寸）：
        // 物理正方形在设备像素中必须是 6000x3000（绝不失真成 3000x3000 竖扁长方形！）
        let r4 = compute_gdi_fit_rect(1000, 1000, 6000, 3000, 600, 300, 0).unwrap();
        assert_eq!(
            r4,
            PrintDestRect {
                x: 0,
                y: 0,
                width: 6000,
                height: 3000,
            }
        );

        // 5. 非法零尺寸安全返回 None
        assert!(compute_gdi_fit_rect(0, 100, 1000, 1000, 300, 300, 0).is_none());
        assert!(compute_gdi_fit_rect(100, 0, 1000, 1000, 300, 300, 0).is_none());
        assert!(compute_gdi_fit_rect(100, 100, 0, 1000, 300, 300, 0).is_none());
    }

    #[test]
    fn preferred_orientation_matches_image_aspect_ratio() {
        assert_eq!(preferred_paper_orientation(1920, 1080), DMORIENT_LANDSCAPE as i16);
        assert_eq!(preferred_paper_orientation(1080, 1920), DMORIENT_PORTRAIT as i16);
        assert_eq!(preferred_paper_orientation(1024, 1024), DMORIENT_PORTRAIT as i16);
    }

    #[test]
    fn apply_pixel_transforms_covers_all_rotations_and_flips() {
        let f = make_2x2_marker_frame();
        // 恒等变换应零拷贝借用
        let id = apply_pixel_transforms(&f, RotationQuarter::Deg0, false, false);
        assert!(matches!(id, Cow::Borrowed(_)));
        assert_eq!(id.bgra_premul, f.bgra_premul);

        // 顺时针 90°:
        // 原 [TL, TR] / [BL, BR] -> 旋转后 [BL, TL] / [BR, TR]
        let r90 = apply_pixel_transforms(&f, RotationQuarter::Deg90, false, false);
        assert_eq!(&r90.bgra_premul[0..4], &[70, 80, 90, 255]);    // BL -> (0,0)
        assert_eq!(&r90.bgra_premul[4..8], &[10, 20, 30, 255]);    // TL -> (1,0)
        assert_eq!(&r90.bgra_premul[8..12], &[100, 110, 120, 255]); // BR -> (0,1)
        assert_eq!(&r90.bgra_premul[12..16], &[40, 50, 60, 255]);   // TR -> (1,1)

        // 顺时针 180°: [BR, BL] / [TR, TL]
        let r180 = apply_pixel_transforms(&f, RotationQuarter::Deg180, false, false);
        assert_eq!(&r180.bgra_premul[0..4], &[100, 110, 120, 255]);
        assert_eq!(&r180.bgra_premul[12..16], &[10, 20, 30, 255]);

        // 顺时针 270°: [TR, BR] / [TL, BL]
        let r270 = apply_pixel_transforms(&f, RotationQuarter::Deg270, false, false);
        assert_eq!(&r270.bgra_premul[0..4], &[40, 50, 60, 255]);
        assert_eq!(&r270.bgra_premul[12..16], &[70, 80, 90, 255]);

        // 水平 + 垂直双向翻转等效于 180° 旋转
        let flip_hv = apply_pixel_transforms(&f, RotationQuarter::Deg0, true, true);
        assert_eq!(flip_hv.bgra_premul, r180.bgra_premul);

        // 非正方形 (3x1) 旋转 90° 后宽高交换为 (1x3)
        let rect = ImageFrame {
            width: 3,
            height: 1,
            delay_ms: 0,
            bgra_premul: vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255],
        };
        let rect90 = apply_pixel_transforms(&rect, RotationQuarter::Deg90, false, false);
        assert_eq!((rect90.width, rect90.height), (1, 3));
    }

    #[test]
    fn composite_premul_bgra_on_white_eliminates_black_halos_for_transparent_pixels() {
        let src = vec![
            0, 0, 0, 0,         // 全透明 -> 纯白 (255, 255, 255, 255)
            10, 20, 30, 255,    // 全不透明 -> 原色不变
            0, 0, 128, 128,     // 半透明纯红 (premul R=128, A=128) -> B=127, G=127, R=255
        ];
        let out = composite_premul_bgra_on_white(&src);
        assert_eq!(&out[0..4], &[255, 255, 255, 255]);
        assert_eq!(&out[4..8], &[10, 20, 30, 255]);
        assert_eq!(&out[8..12], &[127, 127, 255, 255]);
    }

    #[test]
    fn temp_png_materialization_and_stale_cleanup_preserve_fresh_files() {
        let dir = std::env::temp_dir().join(format!(
            "t3k_picasa_print_unit_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create unit test temp dir");

        let frame = make_2x2_marker_frame();
        let fresh_png = materialize_temp_print_png_in_dir(&frame, &dir)
            .expect("物化临时打印 PNG 必须成功");
        assert!(fresh_png.is_file());
        let fname = fresh_png.file_name().unwrap().to_string_lossy();
        assert!(fname.starts_with(PRINT_TEMP_FILE_PREFIX));
        assert!(fname.ends_with(".png"));

        // 验证输出文件为合法可解码 PNG 且像素宽高精确一致
        let dec = png::Decoder::new(BufReader::new(File::open(&fresh_png).unwrap()));
        let reader = dec.read_info().expect("临时 PNG 文件头应有效");
        assert_eq!(reader.info().width, 2);
        assert_eq!(reader.info().height, 2);
        drop(reader);

        // 放一个无关文件确保清理不会误删
        let unrelated = dir.join("user_keep.png");
        std::fs::write(&unrelated, b"keep").unwrap();

        // 当前时间调用清理（1 小时宽限）：刚创建的打印文件绝不被删除
        let now = SystemTime::now();
        let removed_now = cleanup_stale_print_files_in_dir(&dir, STALE_TEMP_PRINT_MAX_AGE, now);
        assert_eq!(removed_now, 0);
        assert!(fresh_png.exists(), "活跃临时打印文件严禁在 1 小时内被误删");
        assert!(unrelated.exists());

        // 模拟 2 小时后的未来时间点调用清理：仅清理超时的 print_*.png，保留无关文件
        let future = now + Duration::from_secs(7200);
        let removed_future =
            cleanup_stale_print_files_in_dir(&dir, STALE_TEMP_PRINT_MAX_AGE, future);
        assert_eq!(removed_future, 1);
        assert!(!fresh_png.exists(), "超过 1 小时的陈旧打印 PNG 应被惰性清扫");
        assert!(unrelated.exists(), "非 print_*.png 文件绝不能被误删");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn strip_verbatim_prefix_handles_drive_and_unc_paths() {
        assert_eq!(
            normalize_path_for_shell(Path::new(r"\\?\C:\Photos\cat.jpg")),
            PathBuf::from(r"C:\Photos\cat.jpg")
        );
        assert_eq!(
            normalize_path_for_shell(Path::new(r"\\?\UNC\nas\share\dog.png")),
            PathBuf::from(r"\\nas\share\dog.png")
        );
        assert_eq!(
            normalize_path_for_shell(Path::new(r"D:\Images\a.webp")),
            PathBuf::from(r"D:\Images\a.webp")
        );
        // 正斜杠与冗余斜杠规整
        assert_eq!(
            normalize_path_for_shell(Path::new("C:/Photos//sub/cat.jpg")),
            PathBuf::from(r"C:\Photos\sub\cat.jpg")
        );
        assert_eq!(
            normalize_path_for_shell(Path::new(r"\\?\C:/Photos/cat.jpg")),
            PathBuf::from(r"C:\Photos\cat.jpg")
        );
        // 超长 verbatim 路径（>= 256 字符）保留 `\\?\` 并会被安全审查触发短路径物化
        let long_ver = format!(r"\\?\C:\{}\photo.jpg", "a".repeat(260));
        let norm_long = normalize_path_for_shell(Path::new(&long_ver));
        assert!(norm_long.to_string_lossy().starts_with(r"\\?\"));
        assert!(path_needs_temp_png_for_wizard(&norm_long));
    }

    #[test]
    fn wizard_path_safety_rejects_long_paths_unc_and_special_chars() {
        // 正常本地短路径（含中文与空格）安全直通
        assert!(!path_needs_temp_png_for_wizard(Path::new(
            r"C:\Users\Alice\Pictures\家庭 合照 2026.jpg"
        )));
        assert!(!path_needs_temp_png_for_wizard(Path::new(
            r"D:\work\diagram_01.png"
        )));

        // 超长路径（>= 240 UTF-16 码元，逼近 photowiz.dll WCHAR[260] 上限）必须物化
        let long_path = format!(r"C:\{}\pic.jpg", "dir_".repeat(65));
        assert!(path_needs_temp_png_for_wizard(Path::new(&long_path)));

        // UNC 网络路径、verbatim/device 前缀与相对路径必须物化
        assert!(path_needs_temp_png_for_wizard(Path::new(
            r"\\nas\share\photo.jpg"
        )));
        assert!(path_needs_temp_png_for_wizard(Path::new(
            r"\\?\C:\Photos\a.jpg"
        )));
        assert!(path_needs_temp_png_for_wizard(Path::new(
            r"\\.\C:\Photos\a.jpg"
        )));
        assert!(path_needs_temp_png_for_wizard(Path::new(
            r"relative\photo.jpg"
        )));

        // 含 `#`、`%`、`?`、`;`、`,` 或正斜杠 `/` 的路径必须物化
        for risky in [
            r"C:\Photos\trip #1\a.jpg",
            r"C:\Photos\100%pure\a.jpg",
            r"C:\Photos\a,b\c.png",
            r"C:\Photos\a;b\c.png",
            "C:/Photos/a.jpg",
        ] {
            assert!(
                path_needs_temp_png_for_wizard(Path::new(risky)),
                "含敏感字符的路径 {risky} 必须触发安全短路径 PNG 物化"
            );
        }
    }

    #[test]
    fn magic_detection_catches_disguised_extensions_like_webp_named_jpg() {
        let jpeg_hdr = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        let png_hdr = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00];
        let bmp_hdr = [b'B', b'M', 0x36, 0x00];
        let tiff_le_hdr = [b'I', b'I', b'*', 0x00, 0x08, 0x00];
        let tiff_be_hdr = [b'M', b'M', 0x00, b'*', 0x00, 0x08];
        let gif_hdr = b"GIF89a\x01\x00";
        let webp_hdr = b"RIFF\x24\x00\x00\x00WEBPVP8 ";
        let avif_hdr = b"\x00\x00\x00\x1Cftypavif";

        assert_eq!(detect_image_magic(&jpeg_hdr), DetectedImageMagic::Jpeg);
        assert_eq!(detect_image_magic(&png_hdr), DetectedImageMagic::Png);
        assert_eq!(detect_image_magic(&bmp_hdr), DetectedImageMagic::Bmp);
        assert_eq!(detect_image_magic(&tiff_le_hdr), DetectedImageMagic::Tiff);
        assert_eq!(detect_image_magic(&tiff_be_hdr), DetectedImageMagic::Tiff);
        assert_eq!(detect_image_magic(gif_hdr), DetectedImageMagic::Gif);
        assert_eq!(detect_image_magic(webp_hdr), DetectedImageMagic::WebP);
        assert_eq!(detect_image_magic(avif_hdr), DetectedImageMagic::IsoBmff);
        assert_eq!(detect_image_magic(b"not_an_image"), DetectedImageMagic::Unknown);

        // 真后缀匹配放行，伪装后缀（如 `.jpg` 实为 WebP / AVIF / PNG）坚决拦截
        assert!(magic_matches_wizard_direct_extension("jpg", DetectedImageMagic::Jpeg));
        assert!(magic_matches_wizard_direct_extension("JPEG", DetectedImageMagic::Jpeg));
        assert!(magic_matches_wizard_direct_extension("png", DetectedImageMagic::Png));
        assert!(magic_matches_wizard_direct_extension("bmp", DetectedImageMagic::Bmp));
        assert!(magic_matches_wizard_direct_extension("tiff", DetectedImageMagic::Tiff));

        assert!(!magic_matches_wizard_direct_extension("jpg", DetectedImageMagic::WebP));
        assert!(!magic_matches_wizard_direct_extension("jpg", DetectedImageMagic::IsoBmff));
        assert!(!magic_matches_wizard_direct_extension("jpg", DetectedImageMagic::Png));
        assert!(!magic_matches_wizard_direct_extension("png", DetectedImageMagic::WebP));
        assert!(!magic_matches_wizard_direct_extension("png", DetectedImageMagic::Jpeg));
        assert!(!magic_matches_wizard_direct_extension("gif", DetectedImageMagic::Gif));

        // 端到端落盘测试：伪装为 `.jpg` 的 WebP 文件触发 MagicMismatch，真实合法 PNG 返回 None
        let dir = std::env::temp_dir().join(format!(
            "t3k_print_magic_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create magic test dir");

        let fake_jpg = dir.join("disguised.jpg");
        std::fs::write(&fake_jpg, webp_hdr).expect("write disguised jpg");
        let fake_norm = normalize_path_for_shell(&normalize_full_path(&fake_jpg));
        if !path_needs_temp_png_for_wizard(&fake_norm) {
            assert_eq!(
                assess_materialization_for_file(
                    &fake_jpg,
                    &fake_norm,
                    RotationQuarter::Deg0,
                    false,
                    false,
                    false
                ),
                MaterializationReason::MagicMismatch
            );
        }

        let real_png = dir.join("valid.png");
        let frame = make_2x2_marker_frame();
        save_premul_bgra_as_png(&frame, &real_png).expect("write valid png");
        let real_norm = normalize_path_for_shell(&normalize_full_path(&real_png));
        if !path_needs_temp_png_for_wizard(&real_norm) {
            assert_eq!(
                assess_materialization_for_file(
                    &real_png,
                    &real_norm,
                    RotationQuarter::Deg0,
                    false,
                    false,
                    false
                ),
                MaterializationReason::None
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shell_print_self_loop_guard_blocks_self_invocation() {
        let cur = Path::new(r"C:\Program Files\Tools3000\Tools3000_Picasa_Viewer.exe");
        assert!(is_shell_print_target_self(
            Path::new(r"c:/program files/tools3000/tools3000_picasa_viewer.exe"),
            cur
        ));
        assert!(is_shell_print_target_self(
            Path::new(r"\\?\C:\Program Files\Tools3000\Tools3000_Picasa_Viewer.exe"),
            cur
        ));
        assert!(is_shell_print_target_self(
            Path::new(r"D:\Other\Tools3000_Picasa_Viewer.exe"),
            cur
        ));
        assert!(!is_shell_print_target_self(
            Path::new(r"C:\Windows\System32\rundll32.exe"),
            cur
        ));
        assert!(!is_shell_print_target_self(
            Path::new(r"C:\Windows\System32\mspaint.exe"),
            cur
        ));
    }

    #[test]
    fn shell_process_ref_tracks_async_com_lifetime_and_pumps_sta_messages() {
        use windows::Win32::UI::Shell::SHGetInstanceExplorer;

        let _ole = OleStaGuard::init();
        let (unk, state) = create_shell_process_ref();
        let mut guard = unsafe { InstanceExplorerGuard::register(&unk) };
        state.tracking_armed.store(true, Ordering::Release);

        // 模拟 `photowiz.dll` 内 `SHCreateThread(CTF_PROCESS_REF)` 同步调用 `SHGetInstanceExplorer` 拿取进程引用
        let held_by_wizard =
            unsafe { SHGetInstanceExplorer() }.expect("SHGetInstanceExplorer 应拿到已注册的进程引用");
        assert!(
            state.external_addref_seen.load(Ordering::Acquire),
            "外部取得引用后必须观测到 external_addref_seen"
        );

        // 撤销全局注册并释放本地持有引用：此时对象仍由模拟向导线程存活持有，`completed` 必须为 false
        guard.clear();
        drop(unk);
        assert!(
            !state.completed.load(Ordering::Acquire),
            "向导线程尚未释放引用前绝不能提前完成"
        );

        // 将 COM 指针转为裸地址交给后台线程 45ms 后释放，验证主 STA 消息泵精准阻塞等待并被 Event 瞬间唤醒
        let raw_held = held_by_wizard.into_raw() as usize;
        let t0 = Instant::now();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(45));
            unsafe {
                let reclaimed = IUnknown::from_raw(raw_held as *mut c_void);
                drop(reclaimed);
            }
        });

        pump_sta_messages_until_completed(&state);
        let elapsed = t0.elapsed();
        worker.join().expect("join mock wizard thread");

        assert!(state.completed.load(Ordering::Acquire));
        assert!(
            elapsed >= Duration::from_millis(30) && elapsed < Duration::from_secs(3),
            "STA 消息泵应精确等待向导释放而非提前退出或超时: elapsed={elapsed:?}"
        );
    }

    #[test]
    fn create_shell_data_object_succeeds_for_real_temp_png() {
        let _ole = OleStaGuard::init();
        let dir = std::env::temp_dir().join(format!(
            "t3k_print_dataobj_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create dataobj test dir");

        let frame = make_2x2_marker_frame();
        let png_path = materialize_temp_print_png_in_dir(&frame, &dir).expect("materialize png");
        let data_obj = unsafe { create_shell_data_object_for_file(&png_path) };
        assert!(
            data_obj.is_ok(),
            "标准本地 PNG 必须能成功构造 Shell IDataObject: {:?}",
            data_obj.err()
        );
        drop(data_obj);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_frame_for_export_redecodes_from_disk_after_cpu_pixels_released() {
        let dir = std::env::temp_dir().join("t3k_picasa_redecode_export_test");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("tiny_export.png");
        let src_frame = ImageFrame {
            width: 4,
            height: 4,
            delay_ms: 0,
            bgra_premul: [120, 80, 200, 255].repeat(16),
        };
        crate::integration::save_premul_bgra_as_png(&src_frame, &file).expect("保存测试 PNG");

        let decoded = crate::decode::decode_image_file(&file).expect("首次解码成功");
        assert!(decoded.has_cpu_pixels(0));
        assert!(decoded.memory_bytes() == 4 * 4 * 4);

        // 模拟静态图上传 GPU 后释放 CPU 像素缓冲
        let gpu_only = decoded.clone_metadata_without_pixels();
        assert!(!gpu_only.has_cpu_pixels(0));
        assert_eq!(gpu_only.memory_bytes(), 0);
        assert_eq!(gpu_only.width, 4);
        assert_eq!(gpu_only.height, 4);

        // 剪贴板复制 / PNG 导出无缝按需重解，像素 100% 一致
        let resolved = resolve_frame_for_export(&gpu_only, 0).expect("按需重解成功");
        assert_eq!(resolved.width, 4);
        assert_eq!(resolved.height, 4);
        assert_eq!(resolved.bgra_premul.len(), 64);
        assert_eq!(&resolved.bgra_premul[0..4], &[120, 80, 200, 255]);

        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn print_shortcut_respects_modifiers_and_preserves_pin() {
        // Ctrl+P (无 Shift/Alt) 精准触发原生打印
        assert_eq!(
            resolve_print_or_pin_shortcut(b'P' as u16, true, false, false),
            Some(ToolbarAction::PrintImage)
        );
        // Ctrl+Shift+P 与 Ctrl+Alt+P 绝不误触发打印或贴图
        assert_eq!(
            resolve_print_or_pin_shortcut(b'P' as u16, true, true, false),
            None
        );
        assert_eq!(
            resolve_print_or_pin_shortcut(b'P' as u16, true, false, true),
            None
        );
        assert_eq!(
            resolve_print_or_pin_shortcut(b'P' as u16, false, false, true),
            None
        );
        // 单键 P 保持原贴图到屏幕功能
        assert_eq!(
            resolve_print_or_pin_shortcut(b'P' as u16, false, false, false),
            Some(ToolbarAction::PinToScreen)
        );
        // 其他按键返回 None
        assert_eq!(
            resolve_print_or_pin_shortcut(b'S' as u16, true, false, false),
            None
        );
    }
}
