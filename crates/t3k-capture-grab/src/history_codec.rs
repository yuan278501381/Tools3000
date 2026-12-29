//! 原生 Windows WIC 无损 PNG 编解码器 (`history_codec.rs`)。
//!
//! 设计红线：
//! 1. 零新增第三方 crate 依赖、零 `Cargo.lock` 膨胀，直接复用 Windows 原生 SIMD 加速 WIC；
//! 2. 经由 `CoCreateInstance(&CLSID_WICImagingFactory)` 按需延迟拉起 `windowscodecs.dll`，
//!    严格遵守冷启 0 重型 DLL 预载红线；
//! 3. 兼容 STA/MTA 任意调用线程公寓（`RPC_E_CHANGED_MODE` 优雅复用现有公寓，仅配对释放本函数创建的公寓）。

use std::path::Path;

use t3k_graphics::{ImageBuf, PixelFormat};
use windows::Win32::Foundation::{GlobalFree, RPC_E_CHANGED_MODE};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    IWICBitmapEncoder, IWICBitmapFrameEncode, IWICBitmapSource, IWICFormatConverter,
    IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapEncoderNoCache,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::StructuredStorage::{
    CreateStreamOnHGlobal, GetHGlobalFromStream,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    IStream,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::core::Interface;

/// 最大可接受单图解码字节数（128 MiB，对齐 `main:CaptureHistory.cpp`）。
pub const MAX_DECODE_IMAGE_BYTES: u64 = 128 * 1024 * 1024;
/// 最小合法图像文件字节数（对齐 `main:CaptureHistory.cpp`）。
pub const MIN_VALID_IMAGE_BYTES: u64 = 24;

struct ScopedComInit {
    should_uninit: bool,
}

impl ScopedComInit {
    fn enter() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            Ok(Self {
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self {
                should_uninit: false,
            })
        } else {
            Err(format!("CoInitializeEx failed: {hr:?}"))
        }
    }
}

impl Drop for ScopedComInit {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// 将 `ImageBuf` 无损编码为标准压缩 PNG 字节流（BGRA8 Straight -> WIC `GUID_ContainerFormatPng`）。
pub fn encode_image_buf_to_png(img: &ImageBuf) -> Result<Vec<u8>, String> {
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        return Err("cannot encode empty image".to_string());
    }
    let bgra = img.convert_to(PixelFormat::Bgra8Straight);
    let _com = ScopedComInit::enter()?;

    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| format!("CoCreateInstance(WICImagingFactory) failed: {e}"))?;

    let stream: IStream = unsafe { CreateStreamOnHGlobal(Default::default(), true) }
        .map_err(|e| format!("CreateStreamOnHGlobal failed: {e}"))?;

    let encoder: IWICBitmapEncoder = unsafe { factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()) }
        .map_err(|e| format!("WIC CreateEncoder(PNG) failed: {e}"))?;
    unsafe { encoder.Initialize(&stream, WICBitmapEncoderNoCache) }
        .map_err(|e| format!("WIC encoder Initialize failed: {e}"))?;

    let mut frame: Option<IWICBitmapFrameEncode> = None;
    unsafe { encoder.CreateNewFrame(&mut frame, std::ptr::null_mut()) }
        .map_err(|e| format!("WIC CreateNewFrame failed: {e}"))?;
    let frame = frame.ok_or_else(|| "WIC CreateNewFrame returned null".to_string())?;

    unsafe { frame.Initialize(None) }
        .map_err(|e| format!("WIC frame Initialize failed: {e}"))?;
    unsafe { frame.SetSize(w, h) }.map_err(|e| format!("WIC frame SetSize failed: {e}"))?;

    let mut pixel_fmt = GUID_WICPixelFormat32bppBGRA;
    unsafe { frame.SetPixelFormat(&mut pixel_fmt) }
        .map_err(|e| format!("WIC frame SetPixelFormat failed: {e}"))?;

    let stride = u32::try_from(bgra.stride()).map_err(|_| "image stride overflow".to_string())?;
    unsafe { frame.WritePixels(h, stride, bgra.as_bytes()) }
        .map_err(|e| format!("WIC frame WritePixels failed: {e}"))?;
    unsafe { frame.Commit() }.map_err(|e| format!("WIC frame Commit failed: {e}"))?;
    unsafe { encoder.Commit() }.map_err(|e| format!("WIC encoder Commit failed: {e}"))?;

    let hglobal = unsafe { GetHGlobalFromStream(&stream) }
        .map_err(|e| format!("GetHGlobalFromStream failed: {e}"))?;
    let byte_len = unsafe { GlobalSize(hglobal) };
    if byte_len == 0 {
        return Err("WIC PNG output stream is empty".to_string());
    }
    let ptr = unsafe { GlobalLock(hglobal) } as *const u8;
    if ptr.is_null() {
        return Err("GlobalLock returned null".to_string());
    }
    let out = unsafe { std::slice::from_raw_parts(ptr, byte_len) }.to_vec();
    unsafe {
        let _ = GlobalUnlock(hglobal);
    }
    Ok(out)
}

/// 将标准 PNG（或 WIC 支持的图像）字节流无损解码为 `ImageBuf(Bgra8Straight)`。
pub fn decode_png_bytes_to_image_buf(bytes: &[u8]) -> Result<ImageBuf, String> {
    if (bytes.len() as u64) < MIN_VALID_IMAGE_BYTES || (bytes.len() as u64) > MAX_DECODE_IMAGE_BYTES
    {
        return Err("image bytes length out of valid range".to_string());
    }
    let _com = ScopedComInit::enter()?;

    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| format!("CoCreateInstance(WICImagingFactory) failed: {e}"))?;

    let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }
        .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
    let dst_ptr = unsafe { GlobalLock(hglobal) } as *mut u8;
    if dst_ptr.is_null() {
        unsafe {
            let _ = GlobalFree(Some(hglobal));
        }
        return Err("GlobalLock failed".to_string());
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst_ptr, bytes.len());
        let _ = GlobalUnlock(hglobal);
    }

    let stream = match unsafe { CreateStreamOnHGlobal(hglobal, true) } {
        Ok(s) => s,
        Err(e) => {
            unsafe {
                let _ = GlobalFree(Some(hglobal));
            }
            return Err(format!("CreateStreamOnHGlobal failed: {e}"));
        }
    };

    let decoder = unsafe {
        factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
    }
    .map_err(|e| format!("WIC CreateDecoderFromStream failed: {e}"))?;

    let frame = unsafe { decoder.GetFrame(0) }
        .map_err(|e| format!("WIC decoder GetFrame(0) failed: {e}"))?;
    let mut w = 0u32;
    let mut h = 0u32;
    unsafe { frame.GetSize(&mut w, &mut h) }.map_err(|e| format!("WIC GetSize failed: {e}"))?;
    if w == 0 || h == 0 || w > 32_768 || h > 32_768 {
        return Err(format!("invalid decoded image dimensions {w}x{h}"));
    }

    let converter: IWICFormatConverter = unsafe { factory.CreateFormatConverter() }
        .map_err(|e| format!("WIC CreateFormatConverter failed: {e}"))?;
    let src: IWICBitmapSource = frame
        .cast()
        .map_err(|e| format!("WIC frame cast to IWICBitmapSource failed: {e}"))?;
    unsafe {
        converter.Initialize(
            &src,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
    }
    .map_err(|e| format!("WIC FormatConverter Initialize failed: {e}"))?;

    let mut out = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)
        .ok_or_else(|| "ImageBuf allocation failed".to_string())?;
    let stride = u32::try_from(out.stride()).map_err(|_| "output stride overflow".to_string())?;
    unsafe { converter.CopyPixels(std::ptr::null(), stride, out.as_bytes_mut()) }
        .map_err(|e| format!("WIC CopyPixels failed: {e}"))?;
    Ok(out)
}

/// 从磁盘路径读取并解码图像为 `ImageBuf(Bgra8Straight)`（自动校验体积边界）。
pub fn decode_image_file_to_image_buf(path: &Path) -> Result<ImageBuf, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("stat failed: {e}"))?;
    if !meta.is_file() || meta.len() < MIN_VALID_IMAGE_BYTES || meta.len() > MAX_DECODE_IMAGE_BYTES
    {
        return Err("backing image file missing or size out of range".to_string());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("read failed: {e}"))?;
    decode_png_bytes_to_image_buf(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wic_png_codec_round_trips_losslessly_and_compresses_bgra() {
        let mut img =
            ImageBuf::filled_bgra(128, 96, PixelFormat::Bgra8Straight, [44, 128, 220, 255])
                .unwrap();
        // 写入局部特征像素检验逐像素无损往返
        img.row_mut(10)[20 * 4..20 * 4 + 4].copy_from_slice(&[11, 22, 33, 200]);

        let png = encode_image_buf_to_png(&img).expect("encode png");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        // 128x96x4 = 49,152 字节，压缩 PNG 必须远小于原始裸 BGRA
        assert!(png.len() < img.as_bytes().len() / 8, "png len={}", png.len());

        let decoded = decode_png_bytes_to_image_buf(&png).expect("decode png");
        assert_eq!((decoded.width(), decoded.height()), (128, 96));
        assert_eq!(&decoded.row(0)[0..4], &[44, 128, 220, 255]);
        assert_eq!(&decoded.row(10)[20 * 4..20 * 4 + 4], &[11, 22, 33, 200]);
    }
}
