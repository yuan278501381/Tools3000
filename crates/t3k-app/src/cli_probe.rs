//! `--probe-startup` 极速无副作用启动自检与 PE 静态导入表 0 重型 DLL 校验 (`cli_probe.rs`)。
//!
//! 职责：
//! 1. 在完全不接触生产单实例互斥锁、不拉起任何子进程、不写入生产配置目录的前提下，
//!    完整校验组合根装配、会话/OS 能力快照、5 隔离域全量 `Dormant` 状态与 RPC 路由总数；
//! 2. 纯 Rust 解析当前可执行文件 PE32+/PE32 静态导入表（DataDirectory[1]）与延迟导入表
//!    （DataDirectory[13]），同时枚举进程当前已加载 DLL，双重实锤 0 重型 DLL 违规预载！

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use t3k_isolation::{
    HostOsSnapshot, RuntimeNamespace, probe_current_process_privilege,
    probe_current_session_identity,
};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::ProcessStatus::{K32EnumProcessModules, K32GetModuleBaseNameW};
use windows::Win32::System::Threading::GetCurrentProcess;

use crate::composition::{HostBootConfig, HostCompositionRoot, RegisteredModuleAudit};
use crate::constants::{APP_VERSION, FORBIDDEN_PRELOAD_DLL_PREFIXES};

/// PE 导入表与运行时已加载 DLL 的 0 重型 DLL 校验报告。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeavyDllAuditReport {
    pub executable_path: String,
    pub pe_static_imports: Vec<String>,
    pub pe_delay_imports: Vec<String>,
    pub loaded_modules_count: usize,
    pub forbidden_static_violations: Vec<String>,
    pub forbidden_loaded_violations: Vec<String>,
    pub zero_heavy_dll_passed: bool,
}

/// `--probe-startup` 输出的完整 JSON 诊断报告。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupProbeReport {
    pub ok: bool,
    pub version: String,
    pub arch: String,
    pub pid: u32,
    pub session_id: u32,
    pub user_sid_valid: bool,
    pub namespace: String,
    pub single_instance_mutex: String,
    pub message_window_class: String,
    pub allow_scm_service: bool,
    pub lua_runtime_compiled: bool,
    pub privilege_level: String,
    pub ui_access: bool,
    pub os_major: u32,
    pub os_minor: u32,
    pub os_build: u32,
    pub module_count: usize,
    pub modules: Vec<RegisteredModuleAudit>,
    pub host_rpc_count: usize,
    pub total_rpc_routes: usize,
    pub active_domains: usize,
    pub capabilities: Value,
    pub heavy_dll_audit: HeavyDllAuditReport,
}

/// 纯函数：判断给定 DLL 文件名是否命中严禁冷启预载的重型 DLL 红线。
pub fn is_forbidden_heavy_dll(dll_name: &str) -> bool {
    let base = dll_name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(dll_name)
        .trim()
        .to_ascii_lowercase();
    let stem = base.strip_suffix(".dll").unwrap_or(&base);
    FORBIDDEN_PRELOAD_DLL_PREFIXES
        .iter()
        .any(|prefix| stem == *prefix || stem.starts_with(prefix))
}

/// 解析 PE 文件静态导入表 (DataDirectory[1]) 与延迟导入表 (DataDirectory[13]) 中的全部 DLL 名称。
pub fn parse_pe_imported_dlls(bytes: &[u8]) -> Result<(Vec<String>, Vec<String>), String> {
    if bytes.len() < 0x40 || &bytes[0..2] != b"MZ" {
        return Err("无效 PE 文件头（缺少 MZ 签名）".to_string());
    }
    let e_lfanew = read_u32_le(bytes, 0x3C)? as usize;
    if e_lfanew + 24 > bytes.len() || &bytes[e_lfanew..e_lfanew + 4] != b"PE\0\0" {
        return Err("无效 PE NT 头部（缺少 PE\\0\\0 签名）".to_string());
    }

    let coff_off = e_lfanew + 4;
    let num_sections = read_u16_le(bytes, coff_off + 2)? as usize;
    let opt_hdr_size = read_u16_le(bytes, coff_off + 16)? as usize;
    let opt_off = coff_off + 20;
    if opt_off + opt_hdr_size > bytes.len() || opt_hdr_size < 0x70 {
        return Err("PE OptionalHeader 长度越界".to_string());
    }

    let magic = read_u16_le(bytes, opt_off)?;
    let data_dir_off = match magic {
        0x010B => opt_off + 96,  // PE32
        0x020B => opt_off + 112, // PE32+ (x64 / ARM64)
        other => return Err(format!("未知 PE OptionalHeader 魔数: 0x{other:04X}")),
    };
    let num_rva_and_sizes = read_u32_le(bytes, data_dir_off - 4)? as usize;

    let sections_off = opt_off + opt_hdr_size;
    let mut sections = Vec::with_capacity(num_sections);
    for idx in 0..num_sections {
        let s_off = sections_off + idx * 40;
        if s_off + 40 > bytes.len() {
            return Err("PE 节表越界".to_string());
        }
        let virtual_size = read_u32_le(bytes, s_off + 8)?;
        let virtual_address = read_u32_le(bytes, s_off + 12)?;
        let raw_size = read_u32_le(bytes, s_off + 16)?;
        let raw_ptr = read_u32_le(bytes, s_off + 20)?;
        sections.push(PeSection {
            virtual_address,
            virtual_size,
            raw_ptr,
            raw_size,
        });
    }

    let mut static_imports = BTreeSet::new();
    if num_rva_and_sizes > 1 {
        let import_rva = read_u32_le(bytes, data_dir_off + 8)?;
        if import_rva != 0
            && let Some(mut desc_off) = rva_to_file_offset(import_rva, &sections)
        {
            while desc_off + 20 <= bytes.len() {
                let original_first_thunk = read_u32_le(bytes, desc_off)?;
                let name_rva = read_u32_le(bytes, desc_off + 12)?;
                let first_thunk = read_u32_le(bytes, desc_off + 16)?;
                if original_first_thunk == 0 && name_rva == 0 && first_thunk == 0 {
                    break;
                }
                if name_rva != 0
                    && let Some(name_off) = rva_to_file_offset(name_rva, &sections)
                    && let Some(name) = read_cstr_ascii(bytes, name_off)
                {
                    static_imports.insert(name);
                }
                desc_off += 20;
            }
        }
    }

    let mut delay_imports = BTreeSet::new();
    if num_rva_and_sizes > 13 {
        let delay_rva = read_u32_le(bytes, data_dir_off + 13 * 8)?;
        if delay_rva != 0
            && let Some(mut desc_off) = rva_to_file_offset(delay_rva, &sections)
        {
            while desc_off + 32 <= bytes.len() {
                let attrs = read_u32_le(bytes, desc_off)?;
                let dll_name_rva = read_u32_le(bytes, desc_off + 4)?;
                let module_handle_rva = read_u32_le(bytes, desc_off + 8)?;
                if attrs == 0 && dll_name_rva == 0 && module_handle_rva == 0 {
                    break;
                }
                if dll_name_rva != 0
                    && let Some(name_off) = rva_to_file_offset(dll_name_rva, &sections)
                    && let Some(name) = read_cstr_ascii(bytes, name_off)
                {
                    delay_imports.insert(name);
                }
                desc_off += 32;
            }
        }
    }

    Ok((
        static_imports.into_iter().collect(),
        delay_imports.into_iter().collect(),
    ))
}

#[derive(Debug, Clone, Copy)]
struct PeSection {
    virtual_address: u32,
    virtual_size: u32,
    raw_ptr: u32,
    raw_size: u32,
}

fn rva_to_file_offset(rva: u32, sections: &[PeSection]) -> Option<usize> {
    for sec in sections {
        let span = sec.virtual_size.max(sec.raw_size);
        if rva >= sec.virtual_address && rva < sec.virtual_address.saturating_add(span) {
            let delta = rva - sec.virtual_address;
            if delta < sec.raw_size {
                return Some((sec.raw_ptr as usize) + (delta as usize));
            }
        }
    }
    None
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| format!("PE 读取 u16 越界: offset={offset}"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| format!("PE 读取 u32 越界: offset={offset}"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_cstr_ascii(bytes: &[u8], start: usize) -> Option<String> {
    let tail = bytes.get(start..)?;
    let nul_pos = tail.iter().position(|&b| b == 0).unwrap_or(tail.len()).min(260);
    if nul_pos == 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&tail[..nul_pos]).into_owned())
}

/// 枚举当前进程已加载的全部 DLL 基础文件名。
pub fn enumerate_loaded_module_names() -> Vec<String> {
    let proc_handle = unsafe { GetCurrentProcess() };
    let mut modules = vec![HMODULE::default(); 256];
    let mut needed: u32 = 0;

    let ok = unsafe {
        K32EnumProcessModules(
            proc_handle,
            modules.as_mut_ptr(),
            (modules.len() * std::mem::size_of::<HMODULE>()) as u32,
            &mut needed,
        )
        .as_bool()
    };
    if !ok {
        return Vec::new();
    }

    let count = (needed as usize / std::mem::size_of::<HMODULE>()).min(modules.len());
    let mut names = BTreeSet::new();
    let mut buf = [0u16; 260];
    for &hmod in &modules[..count] {
        let len = unsafe { K32GetModuleBaseNameW(proc_handle, Some(hmod), &mut buf) };
        if len > 0 {
            names.insert(String::from_utf16_lossy(&buf[..len as usize]));
        }
    }
    names.into_iter().collect()
}

/// 对指定可执行文件路径执行静态 PE 导入表 + 当前进程已加载 DLL 双重审计。
pub fn audit_heavy_dll_preload(exe_path: &Path) -> Result<HeavyDllAuditReport, String> {
    let raw = std::fs::read(exe_path)
        .map_err(|e| format!("读取可执行文件 '{}' 失败: {e}", exe_path.display()))?;
    let (pe_static_imports, pe_delay_imports) = parse_pe_imported_dlls(&raw)?;
    let loaded = enumerate_loaded_module_names();

    let forbidden_static_violations: Vec<String> = pe_static_imports
        .iter()
        .filter(|dll| is_forbidden_heavy_dll(dll))
        .cloned()
        .collect();
    let forbidden_loaded_violations: Vec<String> = loaded
        .iter()
        .filter(|dll| is_forbidden_heavy_dll(dll))
        .cloned()
        .collect();

    let zero_heavy_dll_passed =
        forbidden_static_violations.is_empty() && forbidden_loaded_violations.is_empty();

    Ok(HeavyDllAuditReport {
        executable_path: exe_path.display().to_string(),
        pe_static_imports,
        pe_delay_imports,
        loaded_modules_count: loaded.len(),
        forbidden_static_violations,
        forbidden_loaded_violations,
        zero_heavy_dll_passed,
    })
}

/// 执行完整的 `--probe-startup` 无副作用启动诊断并返回结构化 JSON 报告。
pub fn run_startup_probe(
    namespace: RuntimeNamespace,
    role: &str,
    data_dir: std::path::PathBuf,
) -> Result<StartupProbeReport, String> {
    let session = probe_current_session_identity()?;
    let privilege = probe_current_process_privilege().ok();
    let privilege_level = privilege
        .map(|p| format!("{:?}", p.recommended_tier))
        .unwrap_or_else(|| "Level1StandardMediumIl".to_string());
    let ui_access = privilege.is_some_and(|p| p.ui_access);
    let os = HostOsSnapshot::probe_current();
    let exe_path =
        std::env::current_exe().map_err(|e| format!("获取当前进程路径失败: {e}"))?;

    let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(
        namespace.clone(),
        data_dir,
    ))?;
    let heavy_dll_audit = audit_heavy_dll_preload(&exe_path)?;

    let modules = root.registered_modules();
    let host_rpc_count = root.host_rpc_methods().len();
    let total_rpc_routes = root.total_rpc_route_count();
    let active_domains = root.supervisor().active_domain_count();
    let capabilities = root.capabilities().snapshot().to_json();

    let ok = heavy_dll_audit.zero_heavy_dll_passed
        && active_domains == 0
        && modules.len() >= 20
        && !session.user_sid.is_empty();

    Ok(StartupProbeReport {
        ok,
        version: APP_VERSION.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        pid: session.pid,
        session_id: session.session_id,
        user_sid_valid: t3k_isolation::is_valid_windows_sid(&session.user_sid),
        namespace: namespace.prefix.clone(),
        single_instance_mutex: namespace.single_instance_mutex(role),
        message_window_class: namespace.message_window_class(role),
        allow_scm_service: namespace.allow_scm_service,
        lua_runtime_compiled: cfg!(feature = "lua-runtime"),
        privilege_level,
        ui_access,
        os_major: os.major,
        os_minor: os.minor,
        os_build: os.build,
        module_count: modules.len(),
        modules,
        host_rpc_count,
        total_rpc_routes,
        active_domains,
        capabilities,
        heavy_dll_audit,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_forbidden_heavy_dll_names_accurately() {
        for forbidden in [
            "d3d11.dll",
            "DXGI.DLL",
            "d2d1.dll",
            "dcomp.dll",
            "onnxruntime.dll",
            "avcodec-61.dll",
            "opencv_world4100.dll",
            "WebView2Loader.dll",
        ] {
            assert!(
                is_forbidden_heavy_dll(forbidden),
                "应拦截重型 DLL: {forbidden}"
            );
        }

        for allowed in ["KERNEL32.dll", "USER32.dll", "ADVAPI32.dll", "ntdll.dll", "WS2_32.dll"] {
            assert!(
                !is_forbidden_heavy_dll(allowed),
                "基础系统 DLL 不应误判: {allowed}"
            );
        }
    }

    #[test]
    fn startup_probe_succeeds_with_zero_heavy_dll_and_zero_active_domains() {
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("Tools3000RustProbeUnit_{}", std::process::id());
        ns.allow_scm_service = false;
        let data_dir = std::env::temp_dir().join(&ns.prefix);

        let report = run_startup_probe(ns, "Main", data_dir).expect("probe should succeed");
        assert!(report.ok, "probe 报告应全部通过: {report:?}");
        assert!(report.user_sid_valid);
        assert_eq!(report.active_domains, 0);
        assert_eq!(report.module_count, 20);
        assert!(report.total_rpc_routes >= 120);
        assert!(
            report.heavy_dll_audit.zero_heavy_dll_passed,
            "检测到违规重型 DLL: static={:?}, loaded={:?}",
            report.heavy_dll_audit.forbidden_static_violations,
            report.heavy_dll_audit.forbidden_loaded_violations
        );
        assert!(!report.heavy_dll_audit.pe_static_imports.is_empty());
        assert!(report.single_instance_mutex.starts_with(r"Local\"));
    }
}
