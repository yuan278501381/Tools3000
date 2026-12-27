// ─────────────────────────────────────────────────────────────────────────────
// build.rs — 为 Tools3000_Worker.exe 嵌入版本资源、官方图标与 PerMonitorV2 清单
// ─────────────────────────────────────────────────────────────────────────────

use std::fs;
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
        let mut versions: Vec<PathBuf> = fs::read_dir(kits_root)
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

fn resolve_version(manifest_dir: &Path) -> (String, String, String) {
    let version_file = manifest_dir.join("..").join("..").join("VERSION");
    let raw_ver = fs::read_to_string(&version_file)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string())
        });

    let core = raw_ver.split('-').next().unwrap_or("0.0.0");
    let mut parts = core.split('.');
    let major: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);

    let quad_comma = format!("{major},{minor},{patch},0");
    let quad_dot = format!("{major}.{minor}.{patch}.0");
    (raw_ver, quad_comma, quad_dot)
}

fn rc_escape_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../VERSION");
    println!("cargo:rerun-if-changed=../../resources/app.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let (product_ver, quad_comma, quad_dot) = resolve_version(&manifest_dir);

    let ico_path = manifest_dir.join("..").join("..").join("resources").join("app.ico");
    assert!(
        ico_path.is_file(),
        "缺少共享主图标 ../../resources/app.ico: {}",
        ico_path.display()
    );

    let manifest_path = out_dir.join("Tools3000_Worker.manifest");
    let manifest_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity version="{quad_dot}" processorArchitecture="*" name="Yy1.Tools3000.Worker" type="win32"/>
  <description>Tools3000 Isolated Media and Shell Worker</description>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
    </application>
  </compatibility>
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </asmv3:windowsSettings>
  </asmv3:application>
</assembly>
"#
    );
    fs::write(&manifest_path, manifest_xml).expect("写入 Tools3000_Worker.manifest 失败");

    let rc_path = out_dir.join("Tools3000_Worker.rc");
    let rc_content = format!(
        r#"#pragma code_page(65001)

1 ICON "{ico}"
1 24 "{manifest}"

1 VERSIONINFO
 FILEVERSION {quad_comma}
 PRODUCTVERSION {quad_comma}
 FILEFLAGSMASK 0x3fL
 FILEFLAGS 0x0L
 FILEOS 0x00040004L
 FILETYPE 0x00000001L
 FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName",      "Yy1 (yuan278501381)"
            VALUE "FileDescription",  "Tools3000 Isolated Media & Shell Worker"
            VALUE "FileVersion",      "{quad_dot}"
            VALUE "InternalName",     "Tools3000_Worker"
            VALUE "LegalCopyright",   "Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors"
            VALUE "OriginalFilename", "Tools3000_Worker.exe"
            VALUE "ProductName",      "Tools3000"
            VALUE "ProductVersion",   "{product_ver}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#,
        ico = rc_escape_path(&ico_path),
        manifest = rc_escape_path(&manifest_path),
    );
    fs::write(&rc_path, rc_content).expect("写入 Tools3000_Worker.rc 失败");

    let rc_exe = find_windows_rc_exe()
        .expect("未找到 Windows SDK 资源编译器 rc.exe，无法嵌入 Tools3000_Worker 版本与图标资源");
    let res_path = out_dir.join("Tools3000_Worker.res");
    let status = Command::new(&rc_exe)
        .current_dir(&out_dir)
        .arg("/nologo")
        .arg("/c65001")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .unwrap_or_else(|e| panic!("无法启动 rc.exe ({}): {e}", rc_exe.display()));
    if !status.success() || !res_path.is_file() {
        panic!(
            "rc.exe ({}) 编译 Tools3000_Worker.rc 失败 (状态: {})",
            rc_exe.display(),
            status
        );
    }
    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}
