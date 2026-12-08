// ─────────────────────────────────────────────────────────────────────────────
// font_loader.rs — 方案 2B：零重复打包思源黑体 500 运行时无损加载器
//
// 策略:
//   1. 优先零成本命中本机已安装的 Source Han Sans SC / Noto Sans SC；
//   2. 否则定位软件安装包已自带的 ui/assets/noto-sans-sc-500*.woff2（或开发态源路径），
//      使用纯 Rust wuff 在内存中将 WOFF2 无损还原为 TTF/OTF 并注册进
//      slint::fontique_012::shared_collection()（保留 system_fonts: true）；
//   3. 任意一步缺失或失败时优雅回退 Microsoft YaHei UI，绝不阻塞或崩溃。
// ─────────────────────────────────────────────────────────────────────────────

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

static NOTO_SC_FAMILY: OnceLock<Option<String>> = OnceLock::new();

/// 在 app_dir 下按发布目录与开发目录候选顺序查找 noto-sans-sc-500*.woff2
pub fn locate_noto_sc_woff2(app_dir: &Path) -> Option<PathBuf> {
    let mut search_dirs = Vec::new();
    // 1. 正式部署目录: <exeDir>/ui/assets/noto-sans-sc-500-*.woff2
    search_dirs.push(app_dir.join("ui").join("assets"));
    // 2. 兼容 build/bin -> ../../ui/dist/assets 与 ../../ui/src/assets/fonts
    if let Some(p1) = app_dir.parent() {
        search_dirs.push(p1.join("ui").join("dist").join("assets"));
        search_dirs.push(p1.join("ui").join("src").join("assets").join("fonts"));
        if let Some(p2) = p1.parent() {
            search_dirs.push(p2.join("ui").join("dist").join("assets"));
            search_dirs.push(p2.join("ui").join("src").join("assets").join("fonts"));
            if let Some(p3) = p2.parent() {
                search_dirs.push(p3.join("ui").join("dist").join("assets"));
                search_dirs.push(p3.join("ui").join("src").join("assets").join("fonts"));
            }
        }
    }

    for dir in search_dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                let lower = name.to_ascii_lowercase();
                if lower.starts_with("noto-sans-sc-500") && lower.ends_with(".woff2") {
                    return Some(path);
                }
            }
        }
    }
    None
}

/// 使用 Windows 原生 DirectWrite IDWriteFactory5::UnpackFontFile(DWRITE_CONTAINER_TYPE_WOFF2)
/// 零第三方依赖、零体积增量地将 WOFF2 内存无损还原为标准 SFNT (TTF/OTF) 字节流。
pub fn decode_woff2_to_sfnt(woff2_bytes: &[u8]) -> Result<Vec<u8>, String> {
    if woff2_bytes.len() < 4 || &woff2_bytes[0..4] != b"wOF2" {
        return Err("invalid woff2 magic header".to_string());
    }
    use windows::Win32::Graphics::DirectWrite::{
        DWriteCreateFactory, IDWriteFactory5, DWRITE_CONTAINER_TYPE_WOFF2,
        DWRITE_FACTORY_TYPE_SHARED,
    };

    unsafe {
        let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
            .map_err(|e| format!("DWriteCreateFactory(IDWriteFactory5) failed: {e}"))?;
        let stream = factory
            .UnpackFontFile(
                DWRITE_CONTAINER_TYPE_WOFF2,
                woff2_bytes.as_ptr() as *const std::ffi::c_void,
                woff2_bytes.len() as u32,
            )
            .map_err(|e| format!("UnpackFontFile(WOFF2) failed: {e}"))?;
        let file_size = stream
            .GetFileSize()
            .map_err(|e| format!("IDWriteFontFileStream::GetFileSize failed: {e}"))?;
        if file_size == 0 || file_size > 64 * 1024 * 1024 {
            return Err(format!("invalid unpacked sfnt size: {file_size}"));
        }
        let mut frag_start: *mut std::ffi::c_void = std::ptr::null_mut();
        let mut frag_ctx: *mut std::ffi::c_void = std::ptr::null_mut();
        stream
            .ReadFileFragment(&mut frag_start, 0, file_size, &mut frag_ctx)
            .map_err(|e| format!("ReadFileFragment failed: {e}"))?;
        if frag_start.is_null() {
            stream.ReleaseFileFragment(frag_ctx);
            return Err("ReadFileFragment returned null pointer".to_string());
        }
        let bytes = std::slice::from_raw_parts(frag_start as *const u8, file_size as usize).to_vec();
        stream.ReleaseFileFragment(frag_ctx);
        Ok(bytes)
    }
}

/// 仅在后台低优先级线程执行磁盘读取 + DirectWrite WOFF2 内存无损解压，绝不触碰 Slint 字体集合，
/// 彻底将 1.10MB 机械盘读盘与解压耗时移出 UI 启动关键路径。
pub fn load_and_decode_noto_sc_sfnt_from_disk(app_dir: &Path) -> Option<Vec<u8>> {
    let woff2_path = locate_noto_sc_woff2(app_dir)?;
    let woff2_bytes = std::fs::read(&woff2_path).ok()?;
    decode_woff2_to_sfnt(&woff2_bytes).ok()
}

/// 将已在后台线程解码完毕的 SFNT 字节流在事件循环线程微秒级注册进 fontique 字体集合（幂等）。
/// 始终优先使用安装包内置的 TrueType 500 思源黑体，彻底杜绝用户本机安装的极细 (Thin/ExtraLight)
/// 或无 96dpi Hinting 的 CFF 思源黑体抢先劫持导致剪贴板文字发虚 (#138)。
pub fn register_decoded_noto_sc_sfnt(sfnt_bytes: Option<Vec<u8>>) -> Option<&'static str> {
    let resolved = NOTO_SC_FAMILY.get_or_init(|| {
        use slint::fontique_012::fontique;

        let mut collection = slint::fontique_012::shared_collection();

        // 仅加载安装包随附经校验的 TrueType 500 思源黑体字节流；
        // 严禁按名字复用未知字重/轮廓的本机 Source Han Sans / Noto Sans SC。
        let bytes = sfnt_bytes?;
        let blob = fontique::Blob::new(Arc::new(bytes));
        let registered = collection.register_fonts(blob, None);
        let (family_id, _) = registered.first()?;
        let family_name = collection.family_name(*family_id)?.to_string();

        // 追加至 Han 脚本回退链末尾（不覆盖其他语种显式指定的原生字族）
        let han_script = fontique::Script::from_bytes(*b"Hani");
        collection.append_fallbacks(
            fontique::FallbackKey::new(han_script, None),
            [*family_id].into_iter(),
        );
        Some(family_name)
    });

    resolved.as_deref()
}

/// 根据用户配置的 `/general/fontFamily` 解析是否应跳过思源黑体而使用系统原生字体
pub fn is_system_font_preferred(font_family_pref: &str) -> bool {
    let normalized = font_family_pref.trim().to_ascii_lowercase();
    normalized == "system" || normalized == "yahei"
}

/// 在 Slint 窗口首次创建前注册思源黑体 500，返回已注册的字族名（幂等，同步快捷入口）
pub fn ensure_noto_sc_registered(app_dir: &Path) -> Option<&'static str> {
    if let Some(existing) = NOTO_SC_FAMILY.get() {
        return existing.as_deref();
    }
    let decoded = load_and_decode_noto_sc_sfnt_from_disk(app_dir);
    register_decoded_noto_sc_sfnt(decoded)
}

/// 供非初始化路径读取已解析的思源字族名（不触发磁盘解码）
pub fn cached_noto_sc_family() -> Option<&'static str> {
    NOTO_SC_FAMILY.get().and_then(|opt| opt.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_repo_bundled_noto_sans_sc_woff2_to_valid_sfnt() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let woff2 = locate_noto_sc_woff2(&manifest_dir)
            .expect("should locate repo ui/src/assets/fonts/noto-sans-sc-500.woff2");
        let raw = std::fs::read(&woff2).expect("read woff2");
        let sfnt = decode_woff2_to_sfnt(&raw).expect("decode woff2 to sfnt");
        assert!(sfnt.len() > 100_000, "decoded font unexpectedly small: {}", sfnt.len());
        // Valid SFNT magic: TrueType (0x00010000) or CFF/OpenType ("OTTO")
        let magic = &sfnt[0..4];
        assert!(
            magic == b"\x00\x01\x00\x00" || magic == b"OTTO" || magic == b"true",
            "unexpected sfnt magic: {:?}",
            magic
        );
        // 回归门禁 (#138): 内嵌字体必须保持 TrueType 轮廓以获得 96dpi ClearType 锐利渲染
        assert_eq!(magic, b"\x00\x01\x00\x00", "bundled Noto Sans SC 500 must be TrueType outlines");
    }

    #[test]
    fn system_font_preference_parser_handles_variants() {
        assert!(is_system_font_preferred("system"));
        assert!(is_system_font_preferred("YAHEI"));
        assert!(!is_system_font_preferred("auto"));
        assert!(!is_system_font_preferred("noto-sans-sc"));
        assert!(!is_system_font_preferred(""));
    }
}
