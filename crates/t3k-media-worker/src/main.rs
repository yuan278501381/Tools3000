//! `Tools3000_Worker.exe` P4 独立高危隔离工作进程入口（9 大隔离模式）。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use t3k_logging::{TraceScope, t3k_error, t3k_info, t3k_warn};
use t3k_media_worker::{
    ParentProcessWatchdog, WATCHDOG_GRACE_MS, WatchdogExitPolicy, WorkerCliArgs,
    build_default_dispatcher, build_worker_context,
};

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match WorkerCliArgs::parse_from_iter(&raw_args) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("[ERROR] Tools3000_Worker: {err}");
            return ExitCode::from(2);
        }
    };

    let _trace_scope = cli
        .trace_id
        .as_ref()
        .filter(|s| !s.is_empty())
        .map(|tid| TraceScope::with_id(tid.clone()));

    let ctx = build_worker_context(cli);
    let cancel_on_parent_death = Arc::clone(&ctx.cancel_flag);
    let mut watchdog = ParentProcessWatchdog::start(
        ctx.args.parent_pid.unwrap_or(0),
        WatchdogExitPolicy::TerminateAfterGrace {
            grace_ms: WATCHDOG_GRACE_MS,
        },
        Some(Arc::new(move || {
            cancel_on_parent_death.store(true, Ordering::SeqCst);
        })),
    );

    t3k_info!(
        "Tools3000_Worker 启动: mode={} ns={} pid={} parent_pid={:?}",
        ctx.args.mode.as_cli_value(),
        ctx.namespace.prefix,
        std::process::id(),
        ctx.args.parent_pid
    );

    let dispatcher = build_default_dispatcher();
    let exit_code = match dispatcher.dispatch(&ctx) {
        Ok(code) => code,
        Err(err) => {
            if matches!(err, t3k_media_worker::WorkerError::Canceled) {
                t3k_warn!("Tools3000_Worker 已取消退场: {}", err);
            } else {
                t3k_error!("Tools3000_Worker 执行失败: {}", err);
                eprintln!("[ERROR] Tools3000_Worker: {err}");
            }
            err.exit_code()
        }
    };

    watchdog.stop();
    ExitCode::from((exit_code & 0xFF) as u8)
}
