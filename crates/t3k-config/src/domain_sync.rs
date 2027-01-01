//! 配置层自动脏域合并同步桥 (SSOT)。
//!
//! 100% 对照原 C++ `ConfigDomainSyncBridge.cpp`：
//! 1. 38 个配置前缀精准收敛至 31 个标准同步域；
//! 2. `*` 通配吸收全部具体脏域，避免重复派发；
//! 3. 严格静默忽略高频内部非设置路径（`onboarding` / `windowPlacement` / `history` / `app/*`）；
//! 4. 消费者未连接时 0 开销静默跳过，绝不唤醒隐藏 UI 宿主进程。

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use crate::constants::WILDCARD_NOTIFICATION_KEY;

/// 全仓 38 配置前缀 -> 31 标准同步域映射单一事实源。
pub const DOMAIN_PREFIX_TABLE: &[(&str, &str)] = &[
    ("capture", "capture"),
    ("screenshot", "capture"),
    ("recording", "recording"),
    ("ocr", "ocr"),
    ("translate", "translate"),
    ("search", "search"),
    ("dialog", "dialog"),
    ("clipboard", "clipboard"),
    ("keycast", "keycast"),
    ("spotlight", "spotlight"),
    ("screenAnnotator", "screenAnnotator"),
    ("picasa", "picasa"),
    ("picasa_viewer", "picasa"),
    ("quickLook", "quicklook"),
    ("quicklook", "quicklook"),
    ("hotkeys", "hotkeys"),
    ("general", "general"),
    ("fileLocksmith", "file_locksmith"),
    ("keyboardRemapper", "keyboard_remapper"),
    ("capsLayer", "keyboard_remapper"),
    ("mouseRemapper", "mouse_remapper"),
    ("windowManager", "window_manager"),
    ("textExpander", "text_expander"),
    ("gesture", "gesture"),
    ("hotCorner", "hotcorner"),
    ("hotcorner", "hotcorner"),
    ("remote", "remote"),
    ("remote_boost", "remote"),
    ("plugins", "plugins"),
    ("backup", "backup"),
    ("workflows", "workflows"),
    ("superPanel", "workflows"),
    ("todo", "todo"),
    ("update", "update"),
    ("autoTheme", "autoTheme"),
    ("network", "network"),
    ("features", "features"),
    ("stats", "stats"),
];

fn is_ignored_internal_prefix(first_segment: &str, normalized: &str) -> bool {
    matches!(
        first_segment,
        "onboarding" | "windowPlacement" | "history" | "app"
    ) || normalized == "app/onboardingCompleted"
}

/// 纯函数映射：将任意 JSON Pointer 配置键（支持 `"/capture/..."` 或 `"capture/..."`）映射至标准同步域；
/// `"*"` 或 `"/*"` 返回 `Some("*")`；高频内部路径或未识别前缀静默返回 `None`。
pub fn map_config_key_to_sync_domain(key: &str) -> Option<&'static str> {
    if key.is_empty() {
        return None;
    }
    if key == WILDCARD_NOTIFICATION_KEY {
        return Some(WILDCARD_NOTIFICATION_KEY);
    }

    let normalized = key.trim_start_matches('/');
    if normalized.is_empty() {
        return None;
    }
    if normalized == WILDCARD_NOTIFICATION_KEY {
        return Some(WILDCARD_NOTIFICATION_KEY);
    }

    let first_segment = normalized.split('/').next().unwrap_or("");
    if first_segment.is_empty() || is_ignored_internal_prefix(first_segment, normalized) {
        return None;
    }

    for &(prefix, domain) in DOMAIN_PREFIX_TABLE {
        if first_segment == prefix {
            return Some(domain);
        }
    }
    None
}

type ScheduleFlushFn = Arc<dyn Fn() + Send + Sync>;
type IsConsumerActiveFn = Arc<dyn Fn() -> bool + Send + Sync>;
type EmitDomainsFn = Arc<dyn Fn(&[String]) + Send + Sync>;

struct BridgeState {
    active: bool,
    flush_scheduled: bool,
    wildcard_pending: bool,
    pending_domains: BTreeSet<String>,
    schedule_flush: Option<ScheduleFlushFn>,
    is_consumer_active: Option<IsConsumerActiveFn>,
    emit_domains: Option<EmitDomainsFn>,
}

/// 线程安全配置脏域合并同步桥（零裸线程，防抖调度由宿主定时器注入）。
pub struct ConfigDomainSyncBridge {
    state: Mutex<BridgeState>,
}

impl Default for ConfigDomainSyncBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl ConfigDomainSyncBridge {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(BridgeState {
                active: false,
                flush_scheduled: false,
                wildcard_pending: false,
                pending_domains: BTreeSet::new(),
                schedule_flush: None,
                is_consumer_active: None,
                emit_domains: None,
            }),
        }
    }

    /// 启动同步桥并注入宿主防抖调度、消费者活跃探测与脏域派发回调。
    pub fn start<S, A, E>(&self, schedule_flush: S, is_consumer_active: A, emit_domains: E)
    where
        S: Fn() + Send + Sync + 'static,
        A: Fn() -> bool + Send + Sync + 'static,
        E: Fn(&[String]) + Send + Sync + 'static,
    {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        st.pending_domains.clear();
        st.flush_scheduled = false;
        st.wildcard_pending = false;
        st.schedule_flush = Some(Arc::new(schedule_flush));
        st.is_consumer_active = Some(Arc::new(is_consumer_active));
        st.emit_domains = Some(Arc::new(emit_domains));
        st.active = true;
    }

    /// 停止同步桥并释放所有宿主闭包引用。
    pub fn stop(&self) {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        st.active = false;
        st.flush_scheduled = false;
        st.wildcard_pending = false;
        st.pending_domains.clear();
        st.schedule_flush = None;
        st.is_consumer_active = None;
        st.emit_domains = None;
    }

    /// 处理单次配置键变更：映射 -> 活跃校验 -> 合并去重（`*` 吸收具体域）-> 首次触发宿主防抖调度。
    pub fn on_config_key_changed(&self, key: &str) {
        let Some(domain) = map_config_key_to_sync_domain(key) else {
            return;
        };

        let active_probe = {
            let st = match self.state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if !st.active {
                return;
            }
            st.is_consumer_active.clone()
        };

        if let Some(probe) = active_probe
            && !probe()
        {
            return;
        }

        let schedule_fn = {
            let mut st = match self.state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if !st.active {
                return;
            }
            if domain == WILDCARD_NOTIFICATION_KEY {
                st.wildcard_pending = true;
                st.pending_domains.clear();
            } else if !st.wildcard_pending {
                st.pending_domains.insert(domain.to_string());
            }
            if !st.flush_scheduled {
                st.flush_scheduled = true;
                st.schedule_flush.clone()
            } else {
                None
            }
        };

        if let Some(schedule) = schedule_fn {
            schedule();
        }
    }

    /// 宿主防抖定时器到期回调：原子取出排序去重后的脏域列表并派发（消费者离线时静默跳过）。
    pub fn flush_pending(&self) {
        let (domains, consumer_probe, emit_fn) = {
            let mut st = match self.state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            st.flush_scheduled = false;
            if !st.active {
                st.pending_domains.clear();
                st.wildcard_pending = false;
                return;
            }
            let domains = if st.wildcard_pending {
                st.wildcard_pending = false;
                st.pending_domains.clear();
                vec![WILDCARD_NOTIFICATION_KEY.to_string()]
            } else {
                std::mem::take(&mut st.pending_domains)
                    .into_iter()
                    .collect()
            };
            (domains, st.is_consumer_active.clone(), st.emit_domains.clone())
        };

        if domains.is_empty() {
            return;
        }
        if let Some(probe) = consumer_probe
            && !probe()
        {
            return;
        }
        if let Some(emit) = emit_fn {
            emit(&domains);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn mapping_table_has_exact_38_prefixes_converging_to_31_domains() {
        assert_eq!(DOMAIN_PREFIX_TABLE.len(), 38);
        let unique_domains: BTreeSet<&str> = DOMAIN_PREFIX_TABLE.iter().map(|(_, d)| *d).collect();
        assert_eq!(unique_domains.len(), 31);

        // 别名收敛校验与新增 6 域校验
        assert_eq!(map_config_key_to_sync_domain("/screenshot/format"), Some("capture"));
        assert_eq!(map_config_key_to_sync_domain("picasa_viewer/zoom"), Some("picasa"));
        assert_eq!(map_config_key_to_sync_domain("/capsLayer/enabled"), Some("keyboard_remapper"));
        assert_eq!(map_config_key_to_sync_domain("/superPanel/items"), Some("workflows"));
        assert_eq!(map_config_key_to_sync_domain("/remote_boost/fps"), Some("remote"));
        assert_eq!(map_config_key_to_sync_domain("/todo/defaultList"), Some("todo"));
        assert_eq!(map_config_key_to_sync_domain("/update/channel"), Some("update"));
        assert_eq!(map_config_key_to_sync_domain("/autoTheme/mode"), Some("autoTheme"));
        assert_eq!(map_config_key_to_sync_domain("/network/airgapMode"), Some("network"));
        assert_eq!(map_config_key_to_sync_domain("/features/pin/enabled"), Some("features"));
        assert_eq!(map_config_key_to_sync_domain("/stats/today"), Some("stats"));
        assert_eq!(map_config_key_to_sync_domain("*"), Some("*"));

        // 高频内部路径必须 100% 静默忽略
        for ignored in [
            "/onboarding/microGuides/tip1",
            "/windowPlacement/main",
            "/history/recent",
            "/app/onboardingCompleted",
            "/app/lastLaunch",
            "/unknownDomain/key",
        ] {
            assert_eq!(
                map_config_key_to_sync_domain(ignored),
                None,
                "internal/unknown key must be ignored: {ignored}"
            );
        }
    }

    #[test]
    fn bridge_coalesces_domains_absorbs_wildcard_and_skips_inactive_consumer() {
        let bridge = ConfigDomainSyncBridge::new();
        let consumer_active = Arc::new(AtomicBool::new(false));
        let schedule_count = Arc::new(AtomicUsize::new(0));
        let emitted = Arc::new(Mutex::new(Vec::<Vec<String>>::new()));

        let a_c = Arc::clone(&consumer_active);
        let s_c = Arc::clone(&schedule_count);
        let e_c = Arc::clone(&emitted);
        bridge.start(
            move || {
                s_c.fetch_add(1, Ordering::SeqCst);
            },
            move || a_c.load(Ordering::Acquire),
            move |domains| {
                e_c.lock().unwrap().push(domains.to_vec());
            },
        );

        // 消费者未连接：0 调度 0 派发
        bridge.on_config_key_changed("/capture/format");
        assert_eq!(schedule_count.load(Ordering::SeqCst), 0);

        // 消费者上线：多键合并排序去重，仅调度 1 次；新增 6 域均可正常收集
        consumer_active.store(true, Ordering::Release);
        bridge.on_config_key_changed("/screenshot/format");
        bridge.on_config_key_changed("/capture/quality");
        bridge.on_config_key_changed("/general/theme");
        bridge.on_config_key_changed("/todo/showCompleted");
        bridge.on_config_key_changed("/update/channel");
        bridge.on_config_key_changed("/autoTheme/mode");
        bridge.on_config_key_changed("/network/airgapMode");
        bridge.on_config_key_changed("/features/screenshot/enabled");
        bridge.on_config_key_changed("/stats/clicks");
        bridge.on_config_key_changed("/history/recent"); // 静默忽略
        assert_eq!(schedule_count.load(Ordering::SeqCst), 1);

        bridge.flush_pending();
        assert_eq!(
            emitted.lock().unwrap().as_slice(),
            &[vec![
                "autoTheme".to_string(),
                "capture".to_string(),
                "features".to_string(),
                "general".to_string(),
                "network".to_string(),
                "stats".to_string(),
                "todo".to_string(),
                "update".to_string(),
            ]]
        );

        // 通配 "*" 必须吸收此前和后续所有具体域
        bridge.on_config_key_changed("/ocr/lang");
        bridge.on_config_key_changed("*");
        bridge.on_config_key_changed("/translate/provider");
        bridge.flush_pending();
        assert_eq!(
            emitted.lock().unwrap().last().unwrap(),
            &vec!["*".to_string()]
        );
    }
}
