// build.rs — 为 Tools3000.exe 嵌入官方 app.ico、VERSIONINFO 与 uiAccess="false" PerMonitorV2 清单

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

fn parse_version_quad(ver: &str) -> (u16, u16, u16, u16) {
    let core = ver.split('-').next().unwrap_or("1.0.0");
    let mut parts = core.split('.').map(|s| s.parse::<u16>().unwrap_or(0));
    let major = parts.next().unwrap_or(1);
    let minor = parts.next().unwrap_or(0);
    let patch = parts.next().unwrap_or(0);
    let build = parts.next().unwrap_or(0);
    (major, minor, patch, build)
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../resources/app.ico");
    println!("cargo:rerun-if-changed=../../resources/tray.ico");
    println!("cargo:rerun-if-changed=../../resources/tray_dark.ico");
    println!("cargo:rerun-if-changed=../../resources/tray_color.ico");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let pkg_version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "1.7.25".to_string());
    let (v1, v2, v3, v4) = parse_version_quad(&pkg_version);
    let file_ver_str = format!("{v1}.{v2}.{v3}.{v4}");
    let file_ver_comma = format!("{v1},{v2},{v3},{v4}");

    let res_dir = manifest_dir.join("..").join("..").join("resources");
    let ico_path = res_dir.join("app.ico");
    assert!(
        ico_path.is_file(),
        "缺少共享主图标 ../../resources/app.ico: {}",
        ico_path.display()
    );
    let resolve_ico_or_fallback = |file_name: &str| -> String {
        let cand = res_dir.join(file_name);
        let chosen = if cand.is_file() { cand } else { ico_path.clone() };
        chosen.display().to_string().replace('\\', "\\\\")
    };
    let ico_app_esc = ico_path.display().to_string().replace('\\', "\\\\");
    let ico_tray_light_esc = resolve_ico_or_fallback("tray.ico");
    let ico_tray_dark_esc = resolve_ico_or_fallback("tray_dark.ico");
    let ico_tray_color_esc = resolve_ico_or_fallback("tray_color.ico");

    // 1. 生成本地 uiAccess="false" + PerMonitorV2 DPI 清单
    let manifest_path = out_dir.join("t3k_app.manifest");
    let manifest_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <assemblyIdentity version="{file_ver_str}" processorArchitecture="*" name="Yy1.Tools3000.CoreHost" type="win32"/>
  <description>Tools3000 Core Host</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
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
    std::fs::write(&manifest_path, manifest_xml).expect("write t3k_app.manifest failed");

    println!("cargo:rustc-link-arg-bin=Tools3000=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bin=Tools3000=/MANIFESTINPUT:{}",
        manifest_path.display()
    );

    // 2. 生成并编译 VERSIONINFO + 官方多主题图标资源 (1 + 101..104，1:1 对齐 main:src/Tools3000.rc)
    let rc_path = out_dir.join("t3k_app.rc");
    let rc_text = format!(
        r#"#pragma code_page(65001)

1   ICON "{ico_app_esc}"
101 ICON "{ico_app_esc}"
102 ICON "{ico_tray_light_esc}"
103 ICON "{ico_tray_dark_esc}"
104 ICON "{ico_tray_color_esc}"

1 VERSIONINFO
 FILEVERSION {file_ver_comma}
 PRODUCTVERSION {file_ver_comma}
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
            VALUE "FileDescription",  "Tools3000 Core Host"
            VALUE "FileVersion",      "{file_ver_str}"
            VALUE "InternalName",     "Tools3000"
            VALUE "LegalCopyright",   "Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors"
            VALUE "OriginalFilename", "Tools3000.exe"
            VALUE "ProductName",      "Tools3000"
            VALUE "ProductVersion",   "{pkg_version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );
    std::fs::write(&rc_path, rc_text).expect("write t3k_app.rc failed");

    let rc_exe = find_windows_rc_exe()
        .expect("未找到 Windows SDK 资源编译器 rc.exe，已阻断构建以防产出无版本 EXE");
    let res_path = out_dir.join("t3k_app.res");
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
            "rc.exe ({}) 编译 t3k_app.rc 失败 (状态: {})",
            rc_exe.display(),
            status
        );
    }
    println!("cargo:rustc-link-arg-bin=Tools3000={}", res_path.display());
}
