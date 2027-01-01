//! `t3k-ocr` 纯 Rust 识别与解码引擎层（彻底零 OpenCV、零 ZXing-cpp）。

pub mod barcode;
#[cfg(feature = "worker-ort")]
pub mod deep_ocr_session;
pub mod deep_postprocess;
#[cfg(feature = "worker-ort")]
pub mod ort_runtime;
pub mod preprocess;
pub mod tile_detector;
pub mod winrt_ocr;
