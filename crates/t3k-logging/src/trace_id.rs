//! 分布式追踪 ID 生成器、线程局部作用域守卫与跨线程显式透传载体。
//!
//! 规范格式：`YYYYMMDD-HHmmss-XXXX`（本地日期-时间-4位大写十六进制唯一后缀）。

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::constants::TRACE_ID_FIXED_LEN;

static GLOBAL_TRACE_SEQ: AtomicU32 = AtomicU32::new(1);

thread_local! {
    static CURRENT_TRACE_ID: RefCell<String> = const { RefCell::new(String::new()) };
    static THREAD_RNG_STATE: Cell<u64> = const { Cell::new(0) };
}

/// 本地日期时间快照（专供 TraceId 与日志时间戳格式化，零第三方时间 crate 依赖）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTimestamp {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub millisecond: u16,
}

impl LocalTimestamp {
    /// 获取当前操作系统本地时间（Windows 下直接调用 `GetLocalTime`，零时区环境变量竞态）。
    pub fn now_local() -> Self {
        #[cfg(windows)]
        {
            use windows::Win32::System::SystemInformation::GetLocalTime;
            // SAFETY: GetLocalTime 为纯值返回标准 Win32 查询。
            let st = unsafe { GetLocalTime() };
            Self {
                year: st.wYear,
                month: st.wMonth,
                day: st.wDay,
                hour: st.wHour,
                minute: st.wMinute,
                second: st.wSecond,
                millisecond: st.wMilliseconds,
            }
        }
        #[cfg(not(windows))]
        {
            let dur = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            let secs = dur.as_secs();
            let days = (secs / 86_400) as i64;
            let (year, month, day) = civil_from_days(days);
            let rem = secs % 86_400;
            Self {
                year: year as u16,
                month: month as u16,
                day: day as u16,
                hour: (rem / 3_600) as u16,
                minute: ((rem % 3_600) / 60) as u16,
                second: (rem % 60) as u16,
                millisecond: dur.subsec_millis() as u16,
            }
        }
    }

    /// 格式化为自然日键 `YYYY-MM-DD`。
    pub fn format_day(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// 格式化为日志行首时间戳 `YYYY-MM-DD HH:mm:ss.SSS`。
    pub fn format_log_stamp(self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            self.year,
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.second,
            self.millisecond
        )
    }
}

#[cfg(not(windows))]
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m, d)
}

fn next_thread_random_u16() -> u16 {
    THREAD_RNG_STATE.with(|cell| {
        let mut x = cell.get();
        if x == 0 {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0x9E37_79B9_7F4A_7C15);
            let tid_mix = (&x as *const u64 as usize) as u64;
            x = nanos ^ tid_mix.rotate_left(17) ^ 0xA076_1D64_78BD_642F;
            if x == 0 {
                x = 0x9E37_79B9_7F4A_7C15;
            }
        }
        // SplitMix64 步进，确保跨线程与同线程连续调用均匀散列
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        cell.set(x);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z & 0xFFFF) as u16
    })
}

/// 分布式追踪 ID 工具集（严格对齐原 C++ `TraceId` 契约）。
pub struct TraceId;

impl TraceId {
    /// 生成一个新的唯一 `TraceId`（格式：`YYYYMMDD-HHmmss-XXXX`）。
    pub fn generate() -> String {
        let ts = LocalTimestamp::now_local();
        let seq = GLOBAL_TRACE_SEQ.fetch_add(1, Ordering::Relaxed) as u16;
        let rnd = next_thread_random_u16();
        let suffix = rnd ^ seq;
        format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}-{:04X}",
            ts.year, ts.month, ts.day, ts.hour, ts.minute, ts.second, suffix
        )
    }

    /// 获取当前线程活跃 `TraceId`（若尚未初始化则自动惰性生成并绑定）。
    pub fn current() -> String {
        CURRENT_TRACE_ID.with(|cell| {
            let mut slot = cell.borrow_mut();
            if slot.is_empty() {
                *slot = Self::generate();
            }
            slot.clone()
        })
    }

    /// 显式设置当前线程的活跃 `TraceId`（用于跨线程透传或外部 IPC 请求接入）。
    pub fn set_current(trace_id: impl Into<String>) {
        let next = trace_id.into();
        CURRENT_TRACE_ID.with(|cell| {
            *cell.borrow_mut() = next;
        });
    }

    /// 开启一次全新用户操作对应的 `TraceId`，写入当前线程并返回其值。
    pub fn begin() -> String {
        let next = Self::generate();
        Self::set_current(next.clone());
        next
    }

    /// 校验字符串是否严格符合 `YYYYMMDD-HHmmss-XXXX` 规范格式。
    pub fn is_valid_format(candidate: &str) -> bool {
        let bytes = candidate.as_bytes();
        if bytes.len() != TRACE_ID_FIXED_LEN {
            return false;
        }
        if bytes[8] != b'-' || bytes[15] != b'-' {
            return false;
        }
        let date_ok = bytes[0..8].iter().all(u8::is_ascii_digit);
        let time_ok = bytes[9..15].iter().all(u8::is_ascii_digit);
        let hex_ok = bytes[16..20]
            .iter()
            .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(b));
        date_ok && time_ok && hex_ok
    }
}

/// RAII 作用域守卫：构造时将指定（或新建）`TraceId` 压入当前线程，析构时无损恢复旧值。
pub struct TraceScope {
    previous: String,
    active: String,
}

impl TraceScope {
    /// 生成新的 `TraceId` 并进入作用域。
    pub fn new() -> Self {
        Self::with_id(TraceId::generate())
    }

    /// 使用既有 `TraceId` 进入作用域（常用于跨线程透传与嵌套调用链）。
    pub fn with_id(trace_id: impl Into<String>) -> Self {
        let previous = CURRENT_TRACE_ID.with(|cell| cell.borrow().clone());
        let next = trace_id.into();
        let active = if next.is_empty() {
            TraceId::generate()
        } else {
            next
        };
        TraceId::set_current(active.clone());
        Self { previous, active }
    }

    /// 获取本作用域内活跃的 `TraceId`。
    #[inline]
    pub fn id(&self) -> &str {
        &self.active
    }
}

impl Default for TraceScope {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for TraceScope {
    fn drop(&mut self) {
        TraceId::set_current(std::mem::take(&mut self.previous));
    }
}

/// 跨线程显式透传载体（`Send + Sync + Clone`），避免子线程丢失父操作调用链。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TraceContext {
    trace_id: String,
}

impl TraceContext {
    /// 捕获当前线程活跃 `TraceId` 生成可跨线程传递的上下文。
    pub fn capture() -> Self {
        Self {
            trace_id: TraceId::current(),
        }
    }

    /// 从外部显式字符串构造透传上下文（空串自动回退为新生成 TraceId）。
    pub fn from_id(trace_id: impl Into<String>) -> Self {
        let id = trace_id.into();
        if id.is_empty() {
            Self {
                trace_id: TraceId::generate(),
            }
        } else {
            Self { trace_id: id }
        }
    }

    /// 返回携带的 `TraceId` 字符串切片。
    #[inline]
    pub fn id(&self) -> &str {
        &self.trace_id
    }

    /// 在目标线程进入对应的 RAII 追踪作用域。
    pub fn enter(&self) -> TraceScope {
        TraceScope::with_id(self.trace_id.clone())
    }

    /// 在携带本 `TraceId` 的作用域内执行闭包并自动还原线程原状态。
    pub fn run<F, R>(&self, f: F) -> R
    where
        F: FnOnce() -> R,
    {
        let _guard = self.enter();
        f()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_trace_id_matches_canonical_format() {
        let id1 = TraceId::generate();
        let id2 = TraceId::generate();
        assert!(TraceId::is_valid_format(&id1), "invalid format: {id1}");
        assert!(TraceId::is_valid_format(&id2), "invalid format: {id2}");
        assert!(!TraceId::is_valid_format("20261226-102030-abcd"));
        assert!(!TraceId::is_valid_format("short"));
    }

    #[test]
    fn trace_scope_restores_previous_id_on_drop() {
        let outer = TraceId::begin();
        assert_eq!(TraceId::current(), outer);
        {
            let scope = TraceScope::with_id("20261226-102030-BEEF");
            assert_eq!(scope.id(), "20261226-102030-BEEF");
            assert_eq!(TraceId::current(), "20261226-102030-BEEF");
        }
        assert_eq!(TraceId::current(), outer);
    }

    #[test]
    fn trace_context_propagates_explicitly_across_threads() {
        let _root = TraceScope::with_id("20261226-112233-CAFE");
        let ctx = TraceContext::capture();
        assert_eq!(ctx.id(), "20261226-112233-CAFE");

        let observed = std::thread::spawn(move || {
            let before = TraceId::current();
            let inside = ctx.run(TraceId::current);
            let after = TraceId::current();
            (before, inside, after)
        })
        .join()
        .expect("worker thread should succeed");

        assert_ne!(observed.0, "20261226-112233-CAFE");
        assert_eq!(observed.1, "20261226-112233-CAFE");
        assert_eq!(observed.2, observed.0);
    }
}
