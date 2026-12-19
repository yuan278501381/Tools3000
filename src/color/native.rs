//! Synchronous batch adapter. Called by the capture worker, never by the paint loop.
#[allow(dead_code)]
mod accents;
#[allow(dead_code)]
mod display;

/// # Safety
/// id points to len bytes of a UTF-8 accent ID. Unknown IDs use the default blue.
#[no_mangle]
pub unsafe extern "C" fn tools3000_ui_accent(id: *const u8, len: usize, dark: u8) -> u32 {
    let id = if id.is_null() || len > 64 {
        ""
    } else {
        std::str::from_utf8(std::slice::from_raw_parts(id, len)).unwrap_or_default()
    };
    let spec = accents::find_accent_spec(id);
    if dark != 0 {
        spec.dark_hex
    } else {
        spec.hex
    }
}

fn map_palette(transform: &display::DisplayColorTransform, colors: &mut [[f32; 3]]) {
    if !transform.is_identity {
        for [r, g, b] in colors {
            (*r, *g, *b) = transform.map_srgb_f32(*r, *g, *b);
        }
    }
}

/// # Safety
/// device points to device_len UTF-16 units from MONITORINFOEXW. colors points
/// to count writable, contiguous RGB triples. Neither buffer is retained.
#[no_mangle]
pub unsafe extern "C" fn tools3000_map_ui_palette(
    device: *const u16,
    device_len: usize,
    colors: *mut [f32; 3],
    count: usize,
) {
    if device.is_null()
        || colors.is_null()
        || !(1..32).contains(&device_len)
        || !(1..=256).contains(&count)
    {
        return;
    }
    let device = std::slice::from_raw_parts(device, device_len);
    let Ok(name) = String::from_utf16(device) else {
        return;
    };
    let transform = display::resolve_transform_for_device(&name);
    map_palette(&transform, std::slice::from_raw_parts_mut(colors, count));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_accent_matches_gpui_for_both_appearances() {
        for id in [
            "blue", "cyan", "mint", "coral", "violet", "amber", "emerald", "rose", "unknown",
        ] {
            let spec = accents::find_accent_spec(id);
            unsafe {
                assert_eq!(tools3000_ui_accent(id.as_ptr(), id.len(), 0), spec.hex);
                assert_eq!(tools3000_ui_accent(id.as_ptr(), id.len(), 1), spec.dark_hex);
            }
        }
    }

    #[test]
    fn native_batch_matches_gpui_float_and_hex_paths() {
        let mut transform = display::DisplayColorTransform::identity("test");
        transform.is_identity = false;
        transform.srgb_to_monitor_linear[0] = [0.8, 0.2, 0.0];
        let mut colors = [[5.0 / 255.0, 150.0 / 255.0, 105.0 / 255.0], [1.0; 3]];
        let original = colors;
        map_palette(&transform, &mut colors);
        let [r, g, b] = original[0];
        assert_eq!(colors[0], <[f32; 3]>::from(transform.map_srgb_f32(r, g, b)));
        assert_eq!(
            colors[0].map(|v| (v * 255.0).round() as u8),
            <[u8; 3]>::from(transform.map_srgb_u8(5, 150, 105))
        );
        assert_ne!(colors[0], original[0]);
        assert_eq!(colors[1], original[1]);
        let mapped = colors;
        map_palette(
            &display::DisplayColorTransform::identity("os-managed"),
            &mut colors,
        );
        unsafe { tools3000_map_ui_palette(std::ptr::null(), 0, colors.as_mut_ptr(), colors.len()) };
        assert_eq!(colors, mapped);
    }
}
