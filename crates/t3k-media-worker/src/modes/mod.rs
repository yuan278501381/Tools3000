//! `Tools3000_Worker` 10 大隔离工作模式实现与扩展槽集合。

pub mod archive_preview;
pub mod cad_preview;
pub mod extension_slots;
pub mod font_preview;
#[cfg(windows)]
pub(crate) mod gdi_rasterizer;
pub mod inpaint_worker;
pub mod media_probe;
pub mod ocr_worker;
pub mod office_pdf;
pub mod ole_drag;
pub mod record_encode;
pub(crate) mod record_encode_gif;
pub mod rich_preview;
pub mod shell_dialog;
pub mod shell_menu;
pub(crate) mod studio_annotations_draw;
pub(crate) mod studio_audio_mux;
pub(crate) mod studio_compositor;
pub mod studio_export;
pub(crate) mod studio_media_io;
pub(crate) mod studio_webm_mux;

pub use extension_slots::{
    InpaintJobContract, InpaintWorkerSlot, OcrJobContract, OcrWorkerSlot,
};
pub use inpaint_worker::InpaintWorkerHandler;
pub use media_probe::{MediaProbeHandler, probe_media_file_metadata};
pub use ocr_worker::OcrWorkerHandler;
pub use office_pdf::{OfficePdfAction, OfficePdfHandler, OfficePdfRequest, OfficePdfResult};
pub use ole_drag::{OleDragHandler, OleDragPayloadKind, OleDragRequest, OleDragResult};
pub use record_encode::{
    DualTrackRecordEncoderFactory, EncodedSessionSummary, RecordEncodeHandler,
    RecordEncodeHostClient, RecordEncoderBackend, RecordEncoderFactory, RecordInitOutcome,
    RecordInitParams,
};
pub use rich_preview::{
    RichPreviewAction, RichPreviewHandler, RichPreviewRequest, RichPreviewResponse,
};
pub use shell_dialog::{
    ShellDialogFilter, ShellDialogHandler, ShellDialogMode, ShellDialogRequest, ShellDialogResult,
};
pub use shell_menu::{ShellMenuAction, ShellMenuHandler, ShellMenuRequest, ShellMenuResult};
pub use studio_export::{StudioExportHandler, StudioExportHostReceiver, StudioExportRunOutcome};
