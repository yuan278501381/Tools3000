//! `t3k-lua` 沙箱运行期常量单一事实源 (SSOT)。

/// 已编译字节码 Chunk LRU 缓存容量（64 条）。
pub const CHUNK_CACHE_CAPACITY: usize = 64;

/// 默认 Lua 脚本执行超时预算（毫秒）。
pub const DEFAULT_SCRIPT_TIMEOUT_MS: u64 = 5000;

/// 超时与取消令牌指令检查步长（每 16384 条 Lua 字节码指令检查一次）。
pub const TIMEOUT_HOOK_INSTRUCTION_STEP: u32 = 16384;

/// FNV-1a 64-bit 哈希常量。
pub const FNV1A_OFFSET_BASIS_64: u64 = 14_695_981_039_346_656_037;
pub const FNV1A_PRIME_64: u64 = 1_099_511_628_211;

/// 沙箱中必须从 `os` 表移除的危险系统状态修改函数列表。
pub const DISALLOWED_OS_FUNCTIONS: &[&str] = &[
    "execute",
    "remove",
    "rename",
    "exit",
    "tmpname",
    "setlocale",
];
