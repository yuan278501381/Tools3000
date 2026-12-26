//! `Tools3000_MediaWorker` 5 大隔离工作模式实现与扩展槽集合。

pub mod extension_slots;
pub mod media_probe;
pub mod record_encode;
pub mod studio_export;

pub use extension_slots::{
    InpaintJobContract, InpaintWorkerSlot, OcrJobContract, OcrWorkerSlot,
};
pub use media_probe::{MediaProbeHandler, probe_media_file_metadata};
pub use record_encode::{
    DualTrackRecordEncoderFactory, EncodedSessionSummary, RecordEncodeHandler,
    RecordEncodeHostClient, RecordEncoderBackend, RecordEncoderFactory, RecordInitOutcome,
    RecordInitParams,
};
pub use studio_export::{StudioExportHandler, StudioExportHostReceiver, StudioExportRunOutcome};
