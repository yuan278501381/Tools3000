//! Lua 5.4 安全沙箱运行时 (`LuaSandboxEngine`) 与 64 条 FNV-1a 字节码 LRU 缓存 (`BytecodeLruCache`)。
//!
//! 架构与安全不变量：
//! 1. 精简安全标准库：开放 `base/string/math/table/coroutine/utf8/os`，严禁 `io`/`debug`/`package`；
//!    并从 `os` 表彻底移除 `execute`/`remove`/`rename`/`exit`/`tmpname`/`setlocale`；
//! 2. 64 条 FNV-1a 64-bit 哈希字节码 LRU 缓存：高频手势脚本直接命中已编译字节码，零重复语法解析；
//! 3. 每 16384 条指令触发钩子检查超时（默认 5000ms）与 `AtomicBool` 取消令牌，确保 `while true do end`
//!    死循环确定性超时中止；
//! 4. 通过依赖倒置 `LuaHostBridge` 注入全部 11 组 `t3k.*` API + `t3k.toast` + `tools3000`/`easy` 别名，
//!    每次宿主调用严格执行 11 维权限位图拦截。

use std::collections::{HashMap, VecDeque};

use crate::constants::{CHUNK_CACHE_CAPACITY, FNV1A_OFFSET_BASIS_64, FNV1A_PRIME_64};

/// 纯 Rust 64-bit FNV-1a 哈希函数（跨 x64 / ARM64 确定性一致）。
#[inline]
pub fn compute_fnv1a_64(text: &str) -> u64 {
    let mut hash = FNV1A_OFFSET_BASIS_64;
    for &b in text.as_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV1A_PRIME_64);
    }
    hash
}

#[derive(Debug, Clone)]
struct CachedBytecodeEntry {
    source: String,
    bytecode: Vec<u8>,
}

/// 固定容量（默认 64 条）FNV-1a 字节码 LRU 缓存（纯 Rust，100% 跨架构兼容）。
pub struct BytecodeLruCache {
    capacity: usize,
    order: VecDeque<u64>,
    entries: HashMap<u64, CachedBytecodeEntry>,
    hits: u64,
}

impl Default for BytecodeLruCache {
    fn default() -> Self {
        Self::new(CHUNK_CACHE_CAPACITY)
    }
}

impl BytecodeLruCache {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            order: VecDeque::with_capacity(cap),
            entries: HashMap::with_capacity(cap),
            hits: 0,
        }
    }

    pub fn get(&mut self, source: &str) -> Option<&[u8]> {
        let hash = compute_fnv1a_64(source);
        let matches = self
            .entries
            .get(&hash)
            .is_some_and(|entry| entry.source == source);
        if !matches {
            return None;
        }
        if let Some(pos) = self.order.iter().position(|&h| h == hash) {
            self.order.remove(pos);
        }
        self.order.push_front(hash);
        self.hits += 1;
        self.entries.get(&hash).map(|e| e.bytecode.as_slice())
    }

    pub fn insert(&mut self, source: &str, bytecode: Vec<u8>) {
        let hash = compute_fnv1a_64(source);
        if self.entries.contains_key(&hash) {
            if let Some(pos) = self.order.iter().position(|&h| h == hash) {
                self.order.remove(pos);
            }
        } else if self.entries.len() >= self.capacity
            && let Some(evicted) = self.order.pop_back()
        {
            self.entries.remove(&evicted);
        }
        self.order.push_front(hash);
        self.entries.insert(
            hash,
            CachedBytecodeEntry {
                source: source.to_string(),
                bytecode,
            },
        );
    }

    pub fn clear(&mut self) {
        self.order.clear();
        self.entries.clear();
        self.hits = 0;
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    #[inline]
    pub fn hits(&self) -> u64 {
        self.hits
    }
}

/// 脚本执行错误分类。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LuaExecutionError {
    CompileError(String),
    RuntimeError(String),
    TimedOut { timeout_ms: u64 },
    Cancelled,
    PermissionDenied { module: String },
    AuthorizationDenied,
    FileReadError(String),
    EngineUnavailable(String),
}

impl std::fmt::Display for LuaExecutionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CompileError(m) => write!(f, "Lua compile error: {m}"),
            Self::RuntimeError(m) => write!(f, "Lua runtime error: {m}"),
            Self::TimedOut { timeout_ms } => {
                write!(f, "Lua script execution timed out after {timeout_ms}ms")
            }
            Self::Cancelled => write!(f, "Lua script execution cancelled"),
            Self::PermissionDenied { module } => {
                write!(f, "permission denied: script lacks authorization for {module}")
            }
            Self::AuthorizationDenied => write!(f, "user denied script permission request"),
            Self::FileReadError(m) => write!(f, "failed to read Lua script file: {m}"),
            Self::EngineUnavailable(m) => write!(f, "Lua runtime unavailable: {m}"),
        }
    }
}

impl std::error::Error for LuaExecutionError {}

#[cfg(feature = "lua-runtime")]
mod runtime {
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use mlua::chunk::ChunkMode;
    use mlua::{Error as MluaError, HookTriggers, Lua, LuaOptions, StdLib, Table, Value, VmState};

    use crate::constants::{
        CHUNK_CACHE_CAPACITY, DEFAULT_SCRIPT_TIMEOUT_MS, DISALLOWED_OS_FUNCTIONS,
        TIMEOUT_HOOK_INSTRUCTION_STEP,
    };
    use crate::host_api::{LuaHostBridge, classify_script_path_media};
    use crate::permissions::{
        AuthorizationDecision, AuthorizationStore, LuaPermission, ScriptContext,
    };

    use super::{BytecodeLruCache, LuaExecutionError};

    const TIMEOUT_SENTINEL: &str = "T3K_LUA_TIMEOUT";
    const CANCEL_SENTINEL: &str = "T3K_LUA_CANCELLED";
    const PERM_SENTINEL_PREFIX: &str = "T3K_LUA_PERM_DENIED:";

    struct ExecutionState {
        active_perms: AtomicU32,
        paused_nanos: Mutex<Duration>,
    }

    impl ExecutionState {
        fn new() -> Self {
            Self {
                active_perms: AtomicU32::new(LuaPermission::SAFE.bits()),
                paused_nanos: Mutex::new(Duration::ZERO),
            }
        }

        fn set_permissions(&self, perms: LuaPermission) {
            self.active_perms.store(perms.bits(), Ordering::Release);
            *self.paused_nanos.lock().unwrap_or_else(|p| p.into_inner()) = Duration::ZERO;
        }

        fn require(&self, perm: LuaPermission, module: &str) -> mlua::Result<()> {
            let current = LuaPermission(self.active_perms.load(Ordering::Acquire));
            if current.has(perm) {
                Ok(())
            } else {
                Err(MluaError::RuntimeError(format!(
                    "{PERM_SENTINEL_PREFIX}{module}: 权限不足，该脚本未获得使用 {module} 模块的授权"
                )))
            }
        }
    }

    struct VmHolder {
        lua: Lua,
        cache: BytecodeLruCache,
    }

    /// 本地可信 Lua 5.4 沙箱执行引擎（线程安全串行化、64 条 FNV-1a 字节码缓存、11 维权限阻断与超时熔断）。
    pub struct LuaSandboxEngine {
        bridge: Arc<dyn LuaHostBridge>,
        exec_state: Arc<ExecutionState>,
        auth_store: AuthorizationStore,
        vm: Mutex<VmHolder>,
    }

    impl LuaSandboxEngine {
        /// 初始化精简安全标准库 VM 并注入全部 11 组 `t3k.*` 主机 API 与别名。
        pub fn new(bridge: Arc<dyn LuaHostBridge>) -> Result<Self, LuaExecutionError> {
            let exec_state = Arc::new(ExecutionState::new());
            let lua = build_sandboxed_vm(Arc::clone(&bridge), Arc::clone(&exec_state))?;
            Ok(Self {
                bridge,
                exec_state,
                auth_store: AuthorizationStore::new(),
                vm: Mutex::new(VmHolder {
                    lua,
                    cache: BytecodeLruCache::new(CHUNK_CACHE_CAPACITY),
                }),
            })
        }

        /// 重建干净虚拟机并清空字节码缓存。
        pub fn reset(&self) -> Result<(), LuaExecutionError> {
            let mut guard = self.vm.lock().unwrap_or_else(|p| p.into_inner());
            let fresh = build_sandboxed_vm(Arc::clone(&self.bridge), Arc::clone(&self.exec_state))?;
            guard.cache.clear();
            guard.lua = fresh;
            Ok(())
        }

        pub fn authorization_store(&self) -> &AuthorizationStore {
            &self.auth_store
        }

        pub fn chunk_cache_len(&self) -> usize {
            self.vm
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .cache
                .len()
        }

        pub fn chunk_cache_hits(&self) -> u64 {
            self.vm
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .cache
                .hits()
        }

        /// 执行 Lua 源码（带细粒度权限位图、单调超时与外部取消令牌）。
        pub fn execute_script(
            &self,
            script: &str,
            permissions: LuaPermission,
            timeout: Duration,
            cancel_token: Option<Arc<AtomicBool>>,
        ) -> Result<(), LuaExecutionError> {
            let mut guard = self.vm.lock().unwrap_or_else(|p| p.into_inner());
            let VmHolder { lua, cache } = &mut *guard;

            let func = if let Some(cached_bc) = cache.get(script) {
                lua.load(cached_bc)
                    .set_mode(ChunkMode::Binary)
                    .into_function()
                    .map_err(|e| LuaExecutionError::CompileError(e.to_string()))?
            } else {
                let compiled = lua
                    .load(script)
                    .set_mode(ChunkMode::Text)
                    .into_function()
                    .map_err(|e| LuaExecutionError::CompileError(e.to_string()))?;
                let dumped = compiled.dump(false);
                cache.insert(script, dumped);
                compiled
            };

            self.exec_state.set_permissions(permissions);

            let start = Instant::now();
            let timeout_ms = timeout.as_millis() as u64;
            let cancel_for_hook = cancel_token;
            let paused_for_hook = Arc::clone(&self.exec_state);

            lua.set_hook(
                HookTriggers {
                    every_nth_instruction: Some(TIMEOUT_HOOK_INSTRUCTION_STEP),
                    ..Default::default()
                },
                move |_lua, _debug| {
                    if let Some(ref flag) = cancel_for_hook
                        && flag.load(Ordering::Relaxed)
                    {
                        return Err(MluaError::RuntimeError(CANCEL_SENTINEL.to_string()));
                    }
                    if !timeout.is_zero() {
                        let paused = *paused_for_hook
                            .paused_nanos
                            .lock()
                            .unwrap_or_else(|p| p.into_inner());
                        let active_elapsed = start.elapsed().saturating_sub(paused);
                        if active_elapsed > timeout {
                            return Err(MluaError::RuntimeError(TIMEOUT_SENTINEL.to_string()));
                        }
                    }
                    Ok(VmState::Continue)
                },
            )
            .map_err(|e| LuaExecutionError::RuntimeError(e.to_string()))?;

            let call_res = func.call::<()>(());
            lua.remove_hook();
            self.exec_state.set_permissions(LuaPermission::SAFE);

            match call_res {
                Ok(()) => Ok(()),
                Err(err) => Err(classify_mlua_error(&err, timeout_ms)),
            }
        }

        /// 使用默认 5000ms 超时执行脚本。
        pub fn execute_script_default(
            &self,
            script: &str,
            permissions: LuaPermission,
        ) -> Result<(), LuaExecutionError> {
            self.execute_script(
                script,
                permissions,
                Duration::from_millis(DEFAULT_SCRIPT_TIMEOUT_MS),
                None,
            )
        }

        /// 带完整用户授权决策流执行脚本。
        pub fn authorize_and_execute<F>(
            &self,
            script: &str,
            context: &ScriptContext,
            timeout: Duration,
            cancel_token: Option<Arc<AtomicBool>>,
            prompt_user: F,
        ) -> Result<(), LuaExecutionError>
        where
            F: FnMut(&ScriptContext) -> bool,
        {
            let effective = match self.auth_store.decide(context, prompt_user) {
                AuthorizationDecision::Granted(perms) => perms,
                AuthorizationDecision::DeniedByUser => {
                    return Err(LuaExecutionError::AuthorizationDenied);
                }
            };
            self.execute_script(script, effective, timeout, cancel_token)
        }

        /// 执行本地 Lua 脚本文件（自动使用 `t3k-system` 路径介质分类日志追踪）。
        pub fn execute_file(
            &self,
            path: &Path,
            permissions: LuaPermission,
            timeout: Duration,
            cancel_token: Option<Arc<AtomicBool>>,
        ) -> Result<(), LuaExecutionError> {
            let media = classify_script_path_media(&path.to_string_lossy());
            t3k_logging::t3k_debug!(
                "[Lua] Executing script file {:?} (media={:?})",
                path,
                media
            );
            let source = std::fs::read_to_string(path)
                .map_err(|e| LuaExecutionError::FileReadError(e.to_string()))?;
            self.execute_script(&source, permissions, timeout, cancel_token)
        }
    }

    fn classify_mlua_error(err: &MluaError, timeout_ms: u64) -> LuaExecutionError {
        let msg = err.to_string();
        if msg.contains(TIMEOUT_SENTINEL) {
            return LuaExecutionError::TimedOut { timeout_ms };
        }
        if msg.contains(CANCEL_SENTINEL) {
            return LuaExecutionError::Cancelled;
        }
        if let Some(pos) = msg.find(PERM_SENTINEL_PREFIX) {
            let rest = &msg[pos + PERM_SENTINEL_PREFIX.len()..];
            let module = rest.split(':').next().unwrap_or("unknown").to_string();
            return LuaExecutionError::PermissionDenied { module };
        }
        LuaExecutionError::RuntimeError(msg)
    }

    fn build_sandboxed_vm(
        bridge: Arc<dyn LuaHostBridge>,
        exec_state: Arc<ExecutionState>,
    ) -> Result<Lua, LuaExecutionError> {
        // 沙箱标准库：仅开放 base + string + math + table + coroutine + utf8 + os；
        // 严格禁用 io / debug / package（彻底杜绝 loadlib / C-DLL 载入与裸文件访问）
        let safe_libs = StdLib::STRING
            | StdLib::MATH
            | StdLib::TABLE
            | StdLib::COROUTINE
            | StdLib::UTF8
            | StdLib::OS;
        let lua = Lua::new_with(safe_libs, LuaOptions::default())
            .map_err(|e| LuaExecutionError::EngineUnavailable(e.to_string()))?;

        // 从 os 表彻底清除可改动系统状态的危险函数，仅保留 time/date/clock/difftime 等只读函数
        let globals = lua.globals();
        if let Ok(os_table) = globals.get::<Table>("os") {
            for &fn_name in DISALLOWED_OS_FUNCTIONS {
                os_table
                    .set(fn_name, Value::Nil)
                    .map_err(|e| LuaExecutionError::EngineUnavailable(e.to_string()))?;
            }
        }
        // 双重保险：确保 io / debug / package / dofile / loadfile 全局均为 nil
        for &blocked_global in &["io", "debug", "package", "dofile", "loadfile"] {
            globals
                .set(blocked_global, Value::Nil)
                .map_err(|e| LuaExecutionError::EngineUnavailable(e.to_string()))?;
        }

        bind_t3k_api(&lua, bridge, exec_state)
            .map_err(|e| LuaExecutionError::EngineUnavailable(e.to_string()))?;
        Ok(lua)
    }

    fn bind_t3k_api(
        lua: &Lua,
        bridge: Arc<dyn LuaHostBridge>,
        state: Arc<ExecutionState>,
    ) -> mlua::Result<()> {
        let t3k = lua.create_table()?;

        // 1. t3k.log
        {
            let log_tbl = lua.create_table()?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            log_tbl.set(
                "info",
                lua.create_function(move |_, msg: String| {
                    s.require(LuaPermission::LOG, "t3k.log")?;
                    b.log_info(&msg);
                    Ok(())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            log_tbl.set(
                "warn",
                lua.create_function(move |_, msg: String| {
                    s.require(LuaPermission::LOG, "t3k.log")?;
                    b.log_warn(&msg);
                    Ok(())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            log_tbl.set(
                "error",
                lua.create_function(move |_, msg: String| {
                    s.require(LuaPermission::LOG, "t3k.log")?;
                    b.log_error(&msg);
                    Ok(())
                })?,
            )?;
            t3k.set("log", log_tbl)?;
        }

        // 2. t3k.url
        {
            let url_tbl = lua.create_table()?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            url_tbl.set(
                "encode",
                lua.create_function(move |_, input: String| {
                    s.require(LuaPermission::URL, "t3k.url")?;
                    Ok(b.url_encode(&input))
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            url_tbl.set(
                "decode",
                lua.create_function(move |_, input: String| {
                    s.require(LuaPermission::URL, "t3k.url")?;
                    Ok(b.url_decode(&input))
                })?,
            )?;
            t3k.set("url", url_tbl)?;
        }

        // 3. t3k.keyboard
        {
            let kb_tbl = lua.create_table()?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            kb_tbl.set(
                "sendKeys",
                lua.create_function(move |_, combo: String| {
                    s.require(LuaPermission::KEYBOARD, "t3k.keyboard")?;
                    b.keyboard_send_keys(&combo);
                    Ok(())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            kb_tbl.set(
                "keyDown",
                lua.create_function(move |_, vk: u32| {
                    s.require(LuaPermission::KEYBOARD, "t3k.keyboard")?;
                    b.keyboard_key_down(vk);
                    Ok(())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            kb_tbl.set(
                "keyUp",
                lua.create_function(move |_, vk: u32| {
                    s.require(LuaPermission::KEYBOARD, "t3k.keyboard")?;
                    b.keyboard_key_up(vk);
                    Ok(())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            kb_tbl.set(
                "typeText",
                lua.create_function(move |_, text: String| {
                    s.require(LuaPermission::KEYBOARD, "t3k.keyboard")?;
                    Ok(b.keyboard_type_text(&text))
                })?,
            )?;
            t3k.set("keyboard", kb_tbl)?;
        }

        // 4. t3k.mouse
        {
            let mouse_tbl = lua.create_table()?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            mouse_tbl.set(
                "moveTo",
                lua.create_function(move |_, (x, y): (i32, i32)| {
                    s.require(LuaPermission::MOUSE, "t3k.mouse")?;
                    b.mouse_move_to(x, y);
                    Ok(())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            mouse_tbl.set(
                "click",
                lua.create_function(move |_, button: Option<i32>| {
                    s.require(LuaPermission::MOUSE, "t3k.mouse")?;
                    b.mouse_click(button.unwrap_or(1));
                    Ok(())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            mouse_tbl.set(
                "scroll",
                lua.create_function(move |_, amount: i32| {
                    s.require(LuaPermission::MOUSE, "t3k.mouse")?;
                    b.mouse_scroll(amount);
                    Ok(())
                })?,
            )?;
            t3k.set("mouse", mouse_tbl)?;
        }

        // 5. t3k.clipboard
        {
            let cb_tbl = lua.create_table()?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            cb_tbl.set(
                "getText",
                lua.create_function(move |_, ()| {
                    s.require(LuaPermission::CLIPBOARD, "t3k.clipboard")?;
                    Ok(b.clipboard_get_text())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            cb_tbl.set(
                "setText",
                lua.create_function(move |_, text: String| {
                    s.require(LuaPermission::CLIPBOARD, "t3k.clipboard")?;
                    Ok(b.clipboard_set_text(&text))
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            cb_tbl.set(
                "captureSelected",
                lua.create_function(move |_, ()| {
                    s.require(LuaPermission::CLIPBOARD, "t3k.clipboard")?;
                    s.require(LuaPermission::KEYBOARD, "t3k.keyboard")?;
                    let paused_at = Instant::now();
                    let res = b.clipboard_capture_selected();
                    *s.paused_nanos.lock().unwrap_or_else(|p| p.into_inner()) +=
                        paused_at.elapsed();
                    Ok(res)
                })?,
            )?;
            t3k.set("clipboard", cb_tbl)?;
        }

        // 6. t3k.window
        {
            let win_tbl = lua.create_table()?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            win_tbl.set(
                "getForeground",
                lua.create_function(move |_, ()| {
                    s.require(LuaPermission::WINDOW, "t3k.window")?;
                    Ok(b.window_get_foreground())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            win_tbl.set(
                "getTitle",
                lua.create_function(move |_, hwnd: Option<i64>| {
                    s.require(LuaPermission::WINDOW, "t3k.window")?;
                    Ok(b.window_get_title(hwnd))
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            win_tbl.set(
                "getClass",
                lua.create_function(move |_, hwnd: Option<i64>| {
                    s.require(LuaPermission::WINDOW, "t3k.window")?;
                    Ok(b.window_get_class(hwnd))
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            win_tbl.set(
                "getProcess",
                lua.create_function(move |_, hwnd: Option<i64>| {
                    s.require(LuaPermission::WINDOW, "t3k.window")?;
                    Ok(b.window_get_process(hwnd))
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            win_tbl.set(
                "minimize",
                lua.create_function(move |_, hwnd: Option<i64>| {
                    s.require(LuaPermission::WINDOW, "t3k.window")?;
                    b.window_minimize(hwnd);
                    Ok(())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            win_tbl.set(
                "maximize",
                lua.create_function(move |_, hwnd: Option<i64>| {
                    s.require(LuaPermission::WINDOW, "t3k.window")?;
                    b.window_maximize(hwnd);
                    Ok(())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            win_tbl.set(
                "restore",
                lua.create_function(move |_, hwnd: Option<i64>| {
                    s.require(LuaPermission::WINDOW, "t3k.window")?;
                    b.window_restore(hwnd);
                    Ok(())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            win_tbl.set(
                "close",
                lua.create_function(move |_, hwnd: Option<i64>| {
                    s.require(LuaPermission::WINDOW, "t3k.window")?;
                    b.window_close(hwnd);
                    Ok(())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            win_tbl.set(
                "setTopmost",
                lua.create_function(move |_, (topmost, hwnd): (bool, Option<i64>)| {
                    s.require(LuaPermission::WINDOW, "t3k.window")?;
                    b.window_set_topmost(topmost, hwnd);
                    Ok(())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            win_tbl.set(
                "activateByExe",
                lua.create_function(move |_, (exe, cmd): (String, Option<String>)| {
                    s.require(LuaPermission::WINDOW, "t3k.window")?;
                    Ok(b.window_activate_by_exe(&exe, cmd.as_deref()))
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            win_tbl.set(
                "toggleByExe",
                lua.create_function(move |_, (exe, cmd): (String, Option<String>)| {
                    s.require(LuaPermission::WINDOW, "t3k.window")?;
                    Ok(b.window_toggle_by_exe(&exe, cmd.as_deref()).as_str().to_string())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            win_tbl.set(
                "focusByTitle",
                lua.create_function(move |_, (title, exe): (String, Option<String>)| {
                    s.require(LuaPermission::WINDOW, "t3k.window")?;
                    Ok(b.window_focus_by_title(&title, exe.as_deref()))
                })?,
            )?;
            t3k.set("window", win_tbl)?;
        }

        // 7. t3k.screen
        {
            let screen_tbl = lua.create_table()?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            screen_tbl.set(
                "getPixelColor",
                lua.create_function(move |lua_ctx, (x, y): (i32, i32)| {
                    s.require(LuaPermission::SCREEN, "t3k.screen")?;
                    let rgb = b.screen_get_pixel_color(x, y);
                    let tbl = lua_ctx.create_table()?;
                    tbl.set("r", rgb.r)?;
                    tbl.set("g", rgb.g)?;
                    tbl.set("b", rgb.b)?;
                    Ok(tbl)
                })?,
            )?;
            t3k.set("screen", screen_tbl)?;
        }

        // 8. t3k.ui (+ 顶层便捷别名 t3k.toast)
        {
            let ui_tbl = lua.create_table()?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            let toast_fn = lua.create_function(move |_, msg: String| {
                s.require(LuaPermission::UI, "t3k.ui")?;
                b.ui_toast(&msg);
                Ok(())
            })?;
            ui_tbl.set("toast", toast_fn.clone())?;
            t3k.set("toast", toast_fn)?;

            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            ui_tbl.set(
                "notify",
                lua.create_function(move |_, (title, msg): (String, String)| {
                    s.require(LuaPermission::UI, "t3k.ui")?;
                    b.ui_notify(&title, &msg);
                    Ok(())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            ui_tbl.set(
                "confirm",
                lua.create_function(move |_, msg: String| {
                    s.require(LuaPermission::UI, "t3k.ui")?;
                    let paused_at = Instant::now();
                    let ok = b.ui_confirm(&msg);
                    *s.paused_nanos.lock().unwrap_or_else(|p| p.into_inner()) +=
                        paused_at.elapsed();
                    Ok(ok)
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            ui_tbl.set(
                "inputBox",
                lua.create_function(move |_, prompt: Option<String>| {
                    s.require(LuaPermission::UI, "t3k.ui")?;
                    let paused_at = Instant::now();
                    let text = b.ui_input_box(prompt.as_deref().unwrap_or(""));
                    *s.paused_nanos.lock().unwrap_or_else(|p| p.into_inner()) +=
                        paused_at.elapsed();
                    Ok(text)
                })?,
            )?;
            t3k.set("ui", ui_tbl)?;
        }

        // 9. t3k.shell
        {
            let shell_tbl = lua.create_table()?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            shell_tbl.set(
                "open",
                lua.create_function(move |_, target: String| {
                    s.require(LuaPermission::SHELL, "t3k.shell")?;
                    b.shell_open(&target);
                    Ok(())
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            shell_tbl.set(
                "run",
                lua.create_function(move |_, cmd: String| {
                    s.require(LuaPermission::SHELL, "t3k.shell")?;
                    let paused_at = Instant::now();
                    let ok = b.shell_run(&cmd);
                    *s.paused_nanos.lock().unwrap_or_else(|p| p.into_inner()) +=
                        paused_at.elapsed();
                    Ok(ok)
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            shell_tbl.set(
                "runAsync",
                lua.create_function(move |_, cmd: String| {
                    s.require(LuaPermission::SHELL, "t3k.shell")?;
                    Ok(b.shell_run_async(&cmd))
                })?,
            )?;
            t3k.set("shell", shell_tbl)?;
        }

        // 10. t3k.fs
        {
            let fs_tbl = lua.create_table()?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            fs_tbl.set(
                "exists",
                lua.create_function(move |_, path: String| {
                    s.require(LuaPermission::FS, "t3k.fs")?;
                    if path.contains('\0') {
                        return Ok(false);
                    }
                    Ok(b.fs_exists(&path))
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            fs_tbl.set(
                "readFile",
                lua.create_function(move |_, path: String| {
                    s.require(LuaPermission::FS, "t3k.fs")?;
                    Ok(b.fs_read_file(&path))
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            fs_tbl.set(
                "writeFile",
                lua.create_function(move |_, (path, content): (String, String)| {
                    s.require(LuaPermission::FS, "t3k.fs")?;
                    Ok(b.fs_write_file(&path, &content))
                })?,
            )?;
            t3k.set("fs", fs_tbl)?;
        }

        // 11. t3k.http
        {
            let http_tbl = lua.create_table()?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            http_tbl.set(
                "get",
                lua.create_function(move |lua_ctx, url: String| {
                    s.require(LuaPermission::HTTP, "t3k.http")?;
                    let resp = b.http_get(&url);
                    let tbl = lua_ctx.create_table()?;
                    tbl.set("status", resp.status)?;
                    tbl.set("body", resp.body)?;
                    Ok(tbl)
                })?,
            )?;
            let (b, s) = (Arc::clone(&bridge), Arc::clone(&state));
            http_tbl.set(
                "post",
                lua.create_function(move |lua_ctx, (url, body): (String, Option<String>)| {
                    s.require(LuaPermission::HTTP, "t3k.http")?;
                    let resp = b.http_post(&url, body.as_deref().unwrap_or(""));
                    let tbl = lua_ctx.create_table()?;
                    tbl.set("status", resp.status)?;
                    tbl.set("body", resp.body)?;
                    Ok(tbl)
                })?,
            )?;
            t3k.set("http", http_tbl)?;
        }

        let globals = lua.globals();
        globals.set("t3k", t3k.clone())?;
        // 零开销向后兼容别名：tools3000.* 与 easy.* 与 t3k.* 共享同一张表
        globals.set("tools3000", t3k.clone())?;
        globals.set("easy", t3k)?;
        Ok(())
    }
}

#[cfg(feature = "lua-runtime")]
pub use runtime::LuaSandboxEngine;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytecode_lru_cache_evicts_least_recently_used_at_capacity_64() {
        let mut cache = BytecodeLruCache::default();
        assert_eq!(cache.capacity(), 64);
        for i in 0..64usize {
            cache.insert(&format!("script_{i}"), vec![i as u8]);
        }
        assert_eq!(cache.len(), 64);
        // 访问 script_0 使其刷新为最新
        assert_eq!(cache.get("script_0"), Some([0u8].as_slice()));
        assert_eq!(cache.hits(), 1);
        // 再插入第 65 条应淘汰 script_1 而保留 script_0
        cache.insert("script_64", vec![64]);
        assert_eq!(cache.len(), 64);
        assert!(cache.get("script_0").is_some());
        assert!(cache.get("script_1").is_none());
    }

    #[cfg(feature = "lua-runtime")]
    mod runtime_tests {
        use std::collections::HashMap;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::Duration;

        use crate::host_api::{HttpResponse, LuaHostBridge, RgbColor, WindowToggleOutcome};
        use crate::permissions::{LuaPermission, ScriptContext};
        use crate::sandbox::{LuaExecutionError, LuaSandboxEngine};

        #[derive(Default)]
        struct MockHostBridge {
            logs: Mutex<Vec<String>>,
            events: Mutex<Vec<String>>,
            clipboard: Mutex<String>,
            files: Mutex<HashMap<String, String>>,
        }

        impl LuaHostBridge for MockHostBridge {
            fn log_info(&self, message: &str) {
                self.logs.lock().unwrap().push(format!("INFO:{message}"));
            }
            fn log_warn(&self, message: &str) {
                self.logs.lock().unwrap().push(format!("WARN:{message}"));
            }
            fn log_error(&self, message: &str) {
                self.logs.lock().unwrap().push(format!("ERROR:{message}"));
            }
            fn keyboard_send_keys(&self, combo: &str) {
                self.events.lock().unwrap().push(format!("sendKeys:{combo}"));
            }
            fn keyboard_type_text(&self, text: &str) -> bool {
                self.events.lock().unwrap().push(format!("typeText:{text}"));
                true
            }
            fn mouse_move_to(&self, x: i32, y: i32) {
                self.events.lock().unwrap().push(format!("moveTo:{x},{y}"));
            }
            fn mouse_click(&self, button: i32) {
                self.events.lock().unwrap().push(format!("click:{button}"));
            }
            fn mouse_scroll(&self, amount: i32) {
                self.events.lock().unwrap().push(format!("scroll:{amount}"));
            }
            fn clipboard_get_text(&self) -> String {
                self.clipboard.lock().unwrap().clone()
            }
            fn clipboard_set_text(&self, text: &str) -> bool {
                *self.clipboard.lock().unwrap() = text.to_string();
                true
            }
            fn clipboard_capture_selected(&self) -> String {
                "selected_snippet".to_string()
            }
            fn window_get_foreground(&self) -> i64 {
                0x1234
            }
            fn window_get_title(&self, hwnd: Option<i64>) -> String {
                format!("Title({:?})", hwnd)
            }
            fn window_toggle_by_exe(
                &self,
                _exe_name: &str,
                _cmd_line_contains: Option<&str>,
            ) -> WindowToggleOutcome {
                WindowToggleOutcome::Activated
            }
            fn screen_get_pixel_color(&self, _x: i32, _y: i32) -> RgbColor {
                RgbColor {
                    r: 12,
                    g: 34,
                    b: 56,
                }
            }
            fn ui_toast(&self, message: &str) {
                self.events.lock().unwrap().push(format!("toast:{message}"));
            }
            fn ui_confirm(&self, _message: &str) -> bool {
                true
            }
            fn ui_input_box(&self, prompt: &str) -> String {
                format!("reply:{prompt}")
            }
            fn shell_run(&self, command: &str) -> bool {
                self.events.lock().unwrap().push(format!("shell:{command}"));
                true
            }
            fn fs_exists(&self, path: &str) -> bool {
                self.files.lock().unwrap().contains_key(path)
            }
            fn fs_read_file(&self, path: &str) -> String {
                self.files
                    .lock()
                    .unwrap()
                    .get(path)
                    .cloned()
                    .unwrap_or_default()
            }
            fn fs_write_file(&self, path: &str, content: &str) -> bool {
                self.files
                    .lock()
                    .unwrap()
                    .insert(path.to_string(), content.to_string());
                true
            }
            fn http_get(&self, url: &str) -> HttpResponse {
                HttpResponse {
                    status: 200,
                    body: format!("GET:{url}"),
                }
            }
            fn http_post(&self, url: &str, body: &str) -> HttpResponse {
                HttpResponse {
                    status: 201,
                    body: format!("POST:{url}:{body}"),
                }
            }
        }

        #[test]
        fn sandbox_blocks_dangerous_stdlibs_and_os_functions() {
            let bridge = Arc::new(MockHostBridge::default());
            let engine = LuaSandboxEngine::new(bridge).unwrap();

            let script = r#"
                assert(io == nil, "io must be disabled")
                assert(debug == nil, "debug must be disabled")
                assert(package == nil, "package must be disabled")
                assert(os.execute == nil, "os.execute must be removed")
                assert(os.remove == nil, "os.remove must be removed")
                assert(os.rename == nil, "os.rename must be removed")
                assert(os.exit == nil, "os.exit must be removed")
                assert(os.tmpname == nil, "os.tmpname must be removed")
                assert(os.setlocale == nil, "os.setlocale must be removed")
                -- 只读安全函数 os.time / os.clock 仍应可用
                assert(type(os.time()) == "number")
                assert(type(os.clock()) == "number")
            "#;
            engine
                .execute_script_default(script, LuaPermission::SAFE)
                .expect("sandbox assertions should pass");
        }

        #[test]
        fn enforces_11_dimension_permissions_and_executes_full_t3k_api_with_aliases() {
            let bridge = Arc::new(MockHostBridge::default());
            let bridge_dyn: Arc<dyn LuaHostBridge> = bridge.clone();
            let engine = LuaSandboxEngine::new(bridge_dyn).unwrap();

            // 1. 仅有 Safe (Log | Url) 权限时，调用 keyboard / shell / fs / http 必须严格阻断
            let denied = engine.execute_script_default(
                r#"t3k.shell.run("calc.exe")"#,
                LuaPermission::SAFE,
            );
            assert!(matches!(
                denied,
                Err(LuaExecutionError::PermissionDenied { ref module }) if module == "t3k.shell"
            ));

            let denied_capture = engine.execute_script_default(
                r#"local _ = t3k.clipboard.captureSelected()"#,
                LuaPermission::CLIPBOARD, // 缺少 Keyboard 权限必须阻断
            );
            assert!(matches!(
                denied_capture,
                Err(LuaExecutionError::PermissionDenied { ref module }) if module == "t3k.keyboard"
            ));

            // 2. 全权限端到端调用全部 11 组 t3k.* API + t3k.toast + tools3000 / easy 别名
            let full_script = r#"
                t3k.log.info("start")
                local enc = tools3000.url.encode("a b")
                assert(enc == "a%20b")
                assert(easy.url.decode(enc) == "a b")

                t3k.keyboard.sendKeys("Ctrl+Shift+T")
                assert(t3k.keyboard.typeText("hello"))
                t3k.mouse.moveTo(100, 200)
                t3k.mouse.click(1)
                t3k.mouse.scroll(3)

                assert(t3k.clipboard.setText("clip_v1"))
                assert(t3k.clipboard.getText() == "clip_v1")
                assert(t3k.clipboard.captureSelected() == "selected_snippet")

                assert(t3k.window.getForeground() == 0x1234)
                assert(t3k.window.toggleByExe("notepad.exe") == "activated")

                local c = t3k.screen.getPixelColor(10, 20)
                assert(c.r == 12 and c.g == 34 and c.b == 56)

                t3k.toast("top_alias")
                tools3000.ui.toast("ui_toast")
                assert(t3k.ui.confirm("ok?"))
                assert(t3k.ui.inputBox("name") == "reply:name")

                assert(t3k.shell.run("echo ok"))
                assert(t3k.fs.writeFile("/mem/a.txt", "data123"))
                assert(t3k.fs.exists("/mem/a.txt"))
                assert(t3k.fs.readFile("/mem/a.txt") == "data123")

                local g = t3k.http.get("https://example.test")
                assert(g.status == 200 and g.body == "GET:https://example.test")
                local p = t3k.http.post("https://example.test", "k=v")
                assert(p.status == 201)
            "#;
            engine
                .execute_script_default(full_script, LuaPermission::ALL)
                .expect("full t3k API script must succeed");

            // 验证字节码缓存命中：再次执行相同脚本命中率递增
            let hits_before = engine.chunk_cache_hits();
            engine
                .execute_script_default(full_script, LuaPermission::ALL)
                .expect("second execution hits bytecode cache");
            assert_eq!(engine.chunk_cache_hits(), hits_before + 1);

            let events = bridge.events.lock().unwrap();
            assert!(events.iter().any(|e| e == "toast:top_alias"));
            assert!(events.iter().any(|e| e == "toast:ui_toast"));
            assert!(events.iter().any(|e| e == "sendKeys:Ctrl+Shift+T"));
        }

        #[test]
        fn infinite_loop_is_deterministically_terminated_by_timeout_and_cancel_token() {
            let bridge = Arc::new(MockHostBridge::default());
            let engine = LuaSandboxEngine::new(bridge).unwrap();

            // 1. 死循环确定性超时熔断（80ms 超时预算，每 16384 条指令检查）
            let res = engine.execute_script(
                "while true do end",
                LuaPermission::SAFE,
                Duration::from_millis(80),
                None,
            );
            assert!(matches!(
                res,
                Err(LuaExecutionError::TimedOut { timeout_ms: 80 })
            ));

            // 2. 取消令牌立即中止脚本
            let cancel = Arc::new(AtomicBool::new(true));
            let res_cancel = engine.execute_script(
                "local s = 0; for i = 1, 10000000 do s = s + i end",
                LuaPermission::SAFE,
                Duration::from_secs(5),
                Some(cancel),
            );
            assert_eq!(res_cancel, Err(LuaExecutionError::Cancelled));

            // 3. 授权工作流端到端校验（拒绝 -> 拦截，同意 -> 记忆并成功）
            let ctx = ScriptContext {
                script_id: "gesture:toast_demo".to_string(),
                script_name: "Toast Demo".to_string(),
                requested_perms: LuaPermission::UI,
                interactive: true,
            };
            let denied = engine.authorize_and_execute(
                r#"t3k.toast("hello")"#,
                &ctx,
                Duration::from_secs(2),
                None,
                |_| false,
            );
            assert_eq!(denied, Err(LuaExecutionError::AuthorizationDenied));

            let ok = engine.authorize_and_execute(
                r#"t3k.toast("hello")"#,
                &ctx,
                Duration::from_secs(2),
                None,
                |_| true,
            );
            assert!(ok.is_ok());
            assert!(
                engine
                    .authorization_store()
                    .is_authorized("gesture:toast_demo", LuaPermission::UI)
            );
            // 取消令牌仍保持未被错误复用
            let active = Arc::new(AtomicBool::new(false));
            active.store(false, Ordering::Relaxed);
            assert!(
                engine
                    .execute_script("local x = 1 + 1", LuaPermission::SAFE, Duration::from_secs(1), Some(active))
                    .is_ok()
            );
        }
    }
}
