// ─────────────────────────────────────────────────────────────────────────────
// build.rs — 为 Tools3000_GpuiHost.exe 嵌入官方 app.ico、版本资源与 PerMonitorV2 清单
// ─────────────────────────────────────────────────────────────────────────────

use std::path::{Path, PathBuf};
use std::process::Command;

fn find_windows_rc_exe() -> Option<PathBuf> {
    if let Ok(rc) = std::env::var("RC") {
        let p = PathBuf::from(rc);
        if p.is_file() {
            return Some(p);
        }
    }

    let kits_root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if kits_root.is_dir() {
        let mut versions: Vec<PathBuf> = std::fs::read_dir(kits_root)
            .ok()?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        versions.reverse();
        let host_arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        };
        for ver in &versions {
            for arch in [host_arch, "x64", "x86"] {
                let candidate = ver.join(arch).join("rc.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    Some(PathBuf::from("rc.exe"))
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=gpui_host.rc");
    println!("cargo:rerun-if-changed=../../../resources/app.ico");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    // 注意：官方 gpui (0.3.0) 静态库已自带 PerMonitorV2 RT_MANIFEST(ID=1)，此处仅嵌入官方 app.ico 与版本信息，
    // 避免 CVTRES CVT1100 重复 MANIFEST 冲突。

    let rc_path = manifest_dir.join("gpui_host.rc");
    let ico_path = manifest_dir
        .join("..")
        .join("..")
        .join("..")
        .join("resources")
        .join("app.ico");
    assert!(
        rc_path.is_file(),
        "缺少 Windows 资源脚本 gpui_host.rc: {}",
        rc_path.display()
    );
    assert!(
        ico_path.is_file(),
        "缺少共享主图标 ../../../resources/app.ico: {}",
        ico_path.display()
    );

    let rc_exe = find_windows_rc_exe()
        .expect("未找到 Windows SDK 资源编译器 rc.exe，无法嵌入 Tools3000 官方图标");
    let res_path = out_dir.join("gpui_host.res");
    let status = Command::new(&rc_exe)
        .current_dir(&manifest_dir)
        .arg("/nologo")
        .arg("/c65001")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .unwrap_or_else(|e| panic!("无法启动 rc.exe ({}): {e}", rc_exe.display()));
    if !status.success() || !res_path.is_file() {
        panic!(
            "rc.exe ({}) 编译 gpui_host.rc 失败 (状态: {})",
            rc_exe.display(),
            status
        );
    }
    println!("cargo:rustc-link-arg={}", res_path.display());
}
