//! 双通道更新、SemVer 2.0 含预发布全序比较、本地零隐私 SHA-256 盲分桶与 `halted` 5 秒熔断策略。

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::constants::{
    HALT_CIRCUIT_BREAKER_TIMEOUT_MS, MAX_GATEWAY_RESPONSE_BYTES, MIRROR_PUBLIC_ORIGIN,
};

/// 严格解析后的 SemVer 2.0（含可选 `-(alpha|beta|rc).N` 预发布段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrictSemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
    pub pre_channel: Option<PreReleaseChannel>,
    pub pre_number: u32,
    pub canonical: String,
}

/// 预发布通道等级（全序：`Alpha < Beta < Rc < 正式版`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PreReleaseChannel {
    Alpha = 1,
    Beta = 2,
    Rc = 3,
}

impl PreReleaseChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Alpha => "alpha",
            Self::Beta => "beta",
            Self::Rc => "rc",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.to_ascii_lowercase().as_str() {
            "alpha" => Some(Self::Alpha),
            "beta" => Some(Self::Beta),
            "rc" => Some(Self::Rc),
            _ => None,
        }
    }
}

impl Ord for StrictSemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| match (self.pre_channel, other.pre_channel) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(l), Some(r)) => l
                    .cmp(&r)
                    .then_with(|| self.pre_number.cmp(&other.pre_number)),
            })
    }
}

impl PartialOrd for StrictSemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_non_neg_u32(token: &str) -> Option<u32> {
    if token.is_empty() || token.len() > 6 || !token.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    token.parse::<u32>().ok()
}

/// 严格解析 SemVer 2.0（仅允许 `X.Y.Z` 与 `X.Y.Z-(alpha|beta|rc).N`，允许可选前导 `v`/`V`，严拒路径穿越）。
pub fn parse_strict_semver(raw: &str) -> Option<StrictSemVer> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return None;
    }
    let s = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if s.is_empty() || s.contains("..") {
        return None;
    }
    if !s
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return None;
    }

    let (core_part, pre_part) = match s.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (s, None),
    };

    let core_segments: Vec<&str> = core_part.split('.').collect();
    if core_segments.len() != 3 {
        return None;
    }
    let major = parse_non_neg_u32(core_segments[0])?;
    let minor = parse_non_neg_u32(core_segments[1])?;
    let patch = parse_non_neg_u32(core_segments[2])?;

    let mut canonical = format!("{major}.{minor}.{patch}");
    let (pre_channel, pre_number) = if let Some(pre) = pre_part {
        if pre.is_empty() || pre.contains('-') {
            return None;
        }
        let pre_segments: Vec<&str> = pre.split('.').collect();
        if pre_segments.len() != 2 {
            return None;
        }
        let chan = PreReleaseChannel::parse(pre_segments[0])?;
        let num = parse_non_neg_u32(pre_segments[1])?;
        canonical.push('-');
        canonical.push_str(chan.as_str());
        canonical.push('.');
        canonical.push_str(&num.to_string());
        (Some(chan), num)
    } else {
        (None, 0)
    };

    Some(StrictSemVer {
        major,
        minor,
        patch,
        pre_channel,
        pre_number,
        canonical,
    })
}

/// 严格 SemVer 小写归一化字符串（失败返回空串）。
pub fn parse_strict_release_semver(raw: &str) -> String {
    parse_strict_semver(raw)
        .map(|v| v.canonical)
        .unwrap_or_default()
}

/// 规范化版本标签（成功解析返回 `v<canonical>`，否则空串）。
pub fn normalize_strict_release_tag(raw: &str) -> String {
    match parse_strict_semver(raw) {
        Some(v) => format!("v{}", v.canonical),
        None => String::new(),
    }
}

/// 判断版本是否为合法预发布版本。
pub fn is_strict_prerelease_semver(raw: &str) -> bool {
    parse_strict_semver(raw)
        .map(|v| v.pre_channel.is_some())
        .unwrap_or(false)
}

/// 严格 SemVer 2.0 比较（返回 `-1` / `0` / `+1`；任一无效时返回 `0`）。
pub fn compare_strict_release_semver(lhs: &str, rhs: &str) -> i32 {
    let (Some(l), Some(r)) = (parse_strict_semver(lhs), parse_strict_semver(rhs)) else {
        return 0;
    };
    match l.cmp(&r) {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

/// 判断 `candidate` 是否严格高于 `current`。
pub fn is_newer_strict_release_semver(candidate: &str, current: &str) -> bool {
    compare_strict_release_semver(candidate, current) > 0
}

/// 校验本地持久化 `rolloutSeed` 格式（严格 32 位小写十六进制，种子永不出机）。
pub fn is_valid_local_rollout_seed(seed: &str) -> bool {
    seed.len() == 32
        && seed
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 客户端本地确定性盲分桶（Zero-PII，种子永不出机）：
/// 计算 `SHA256(local_seed + ":" + canonical_target_tag)` 前 4 字节大端 `u32 % 100`，返回 `[0, 99]`。
pub fn compute_rollout_bucket(local_seed: &str, target_tag: &str) -> u32 {
    let canonical_tag = normalize_strict_release_tag(target_tag);
    let tag_part = if canonical_tag.is_empty() {
        target_tag.trim().to_ascii_lowercase()
    } else {
        canonical_tag
    };

    let mut material = String::with_capacity(local_seed.len() + 1 + tag_part.len());
    material.push_str(local_seed);
    material.push(':');
    material.push_str(&tag_part);

    let digest = Sha256::digest(material.as_bytes());
    let prefix = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
    prefix % 100
}

/// 单个通道发布候选元数据（Stable / Staged Rollout / Beta 共用契约）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseCandidateMeta {
    pub tag_name: String,
    pub raw_json: String,
    pub release_url: String,
    pub is_prerelease: bool,
    pub halted: bool,
    pub halt_reason: String,
    pub percent: i32,
}

impl Default for ReleaseCandidateMeta {
    fn default() -> Self {
        Self {
            tag_name: String::new(),
            raw_json: String::new(),
            release_url: String::new(),
            is_prerelease: false,
            halted: false,
            halt_reason: String::new(),
            percent: 100,
        }
    }
}

/// 双通道 + 灰度放量 + 紧急熔断策略输入。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseSelectionInput {
    pub current_version: String,
    pub receive_beta_updates: bool,
    pub is_manual_check: bool,
    pub local_rollout_seed: String,
    pub stable: ReleaseCandidateMeta,
    pub rollout: ReleaseCandidateMeta,
    pub beta: ReleaseCandidateMeta,
    pub extra_halted_tags: Vec<String>,
}

/// 双通道 + 灰度放量 + 紧急熔断裁决结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseSelectionResult {
    pub has_selection: bool,
    pub selected_json: String,
    pub selected_tag: String,
    /// `"stable"` | `"rollout"` | `"beta"` | `""`
    pub selected_source: String,
    pub rollout_active: bool,
    pub rollout_deferred: bool,
    pub rollout_percent: i32,
    pub rollout_halted: bool,
    pub rollout_halt_reason: String,
    pub halted_tags: Vec<String>,
    pub stable_tag: String,
    pub stable_release_url: String,
}

/// 判断版本标签是否命中归一化后的熔断列表。
pub fn is_tag_in_normalized_list(tag: &str, normalized_tags: &[String]) -> bool {
    let norm = normalize_strict_release_tag(tag);
    if norm.is_empty() {
        return false;
    }
    normalized_tags
        .iter()
        .any(|item| normalize_strict_release_tag(item) == norm)
}

/// 双通道 + 分阶段灰度 + `halted` 紧急熔断纯函数裁决器（SSOT）。
pub fn evaluate_release_selection_policy(input: &ReleaseSelectionInput) -> ReleaseSelectionResult {
    let mut result = ReleaseSelectionResult::default();

    let mut push_halted = |raw_tag: &str| {
        let norm = normalize_strict_release_tag(raw_tag);
        if !norm.is_empty() && !is_tag_in_normalized_list(&norm, &result.halted_tags) {
            result.halted_tags.push(norm);
        }
    };

    for tag in &input.extra_halted_tags {
        push_halted(tag);
    }
    if input.stable.halted {
        push_halted(&input.stable.tag_name);
    }
    if input.rollout.halted {
        push_halted(&input.rollout.tag_name);
        result.rollout_halted = true;
        result.rollout_halt_reason = input.rollout.halt_reason.clone();
        result.rollout_percent = input.rollout.percent.clamp(0, 100);
        result.rollout_active = false;
    }
    if input.beta.halted {
        push_halted(&input.beta.tag_name);
    }

    let is_usable = |c: &ReleaseCandidateMeta, halted_tags: &[String]| -> bool {
        if c.halted || c.raw_json.is_empty() {
            return false;
        }
        let norm = normalize_strict_release_tag(&c.tag_name);
        !norm.is_empty() && !is_tag_in_normalized_list(&norm, halted_tags)
    };

    struct ApprovedCandidate {
        source: &'static str,
        norm_tag: String,
        raw_json: String,
    }
    let mut approved: Vec<ApprovedCandidate> = Vec::with_capacity(3);

    // 规则 2：stable 有效且未熔断时始终作为保底候选
    if !input.stable.halted && !input.stable.tag_name.is_empty() {
        let stable_norm = normalize_strict_release_tag(&input.stable.tag_name);
        if !stable_norm.is_empty() && !is_tag_in_normalized_list(&stable_norm, &result.halted_tags)
        {
            result.stable_tag = stable_norm;
            result.stable_release_url = input.stable.release_url.clone();
        }
    }
    if is_usable(&input.stable, &result.halted_tags) {
        approved.push(ApprovedCandidate {
            source: "stable",
            norm_tag: normalize_strict_release_tag(&input.stable.tag_name),
            raw_json: input.stable.raw_json.clone(),
        });
    }

    // 规则 3：rollout 有效且未熔断时的分阶段盲分桶裁决
    if is_usable(&input.rollout, &result.halted_tags) {
        let rollout_norm = normalize_strict_release_tag(&input.rollout.tag_name);
        let pct = input.rollout.percent.clamp(0, 100);
        result.rollout_percent = pct;
        result.rollout_active = pct > 0 && pct < 100;

        let beta_graduation = is_strict_prerelease_semver(&input.current_version)
            && is_newer_strict_release_semver(&rollout_norm, &input.current_version);

        let allow_rollout = beta_graduation
            || pct >= 100
            || (pct > 0
                && (input.is_manual_check
                    || compute_rollout_bucket(&input.local_rollout_seed, &rollout_norm)
                        < pct as u32));

        if allow_rollout {
            approved.push(ApprovedCandidate {
                source: "rollout",
                norm_tag: rollout_norm,
                raw_json: input.rollout.raw_json.clone(),
            });
        } else {
            result.rollout_deferred = true;
        }
    }

    // 规则 4：beta 仅在显式开启 receive_beta_updates 且未熔断时放行
    if input.receive_beta_updates && is_usable(&input.beta, &result.halted_tags) {
        approved.push(ApprovedCandidate {
            source: "beta",
            norm_tag: normalize_strict_release_tag(&input.beta.tag_name),
            raw_json: input.beta.raw_json.clone(),
        });
    }

    // 规则 5：在所有获准候选中按 SemVer 2.0 选最高版本（同版本保持 stable > rollout > beta 优先级）
    let mut best: Option<&ApprovedCandidate> = None;
    for cand in &approved {
        let replace = match best {
            None => true,
            Some(cur) => compare_strict_release_semver(&cand.norm_tag, &cur.norm_tag) > 0,
        };
        if replace {
            best = Some(cand);
        }
    }

    if let Some(chosen) = best {
        result.has_selection = true;
        result.selected_json = chosen.raw_json.clone();
        result.selected_tag = chosen.norm_tag.clone();
        result.selected_source = chosen.source.to_string();
    }
    result
}

/// 5 秒 `halted` 紧急熔断裁决结果（用于在安装前/检查期即时撤销已暂存就绪包）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HaltCircuitBreakerDecision {
    pub halt_check_timeout_ms: u32,
    pub should_revoke_staged: bool,
    pub timed_out_fail_open: bool,
    pub reason: String,
}

/// 评估 5 秒熔断探活结果：若已暂存版本在 `halted_tags` 中则立即撤销；超时 5s 则记录状态。
pub fn evaluate_halt_circuit_breaker(
    staged_version: &str,
    halted_tags: &[String],
    elapsed_ms: u32,
    probe_completed: bool,
) -> HaltCircuitBreakerDecision {
    if is_tag_in_normalized_list(staged_version, halted_tags) {
        return HaltCircuitBreakerDecision {
            halt_check_timeout_ms: HALT_CIRCUIT_BREAKER_TIMEOUT_MS,
            should_revoke_staged: true,
            timed_out_fail_open: false,
            reason: "staged_version_halted".to_string(),
        };
    }
    if !probe_completed && elapsed_ms >= HALT_CIRCUIT_BREAKER_TIMEOUT_MS {
        return HaltCircuitBreakerDecision {
            halt_check_timeout_ms: HALT_CIRCUIT_BREAKER_TIMEOUT_MS,
            should_revoke_staged: false,
            timed_out_fail_open: true,
            reason: "halt_probe_timeout_5s".to_string(),
        };
    }
    HaltCircuitBreakerDecision {
        halt_check_timeout_ms: HALT_CIRCUIT_BREAKER_TIMEOUT_MS,
        should_revoke_staged: false,
        timed_out_fail_open: false,
        reason: "ok".to_string(),
    }
}

/// 严格校验并解析回环测试源 Origin（仅允许 `http://127.0.0.1:<port>` 或 `http://localhost:<port>`）。
pub fn parse_strict_loopback_test_origin(raw_url: &str) -> Option<(String, u16, String)> {
    let trimmed = raw_url.trim().trim_end_matches('/');
    let low = trimmed.to_ascii_lowercase();
    let authority = low.strip_prefix("http://")?;
    if authority.is_empty()
        || authority.contains(['/', '?', '#', '@'])
    {
        return None;
    }
    let (host, port_str) = authority.rsplit_once(':')?;
    if host != "127.0.0.1" && host != "localhost" {
        return None;
    }
    if port_str.is_empty() || port_str.len() > 5 || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port: u16 = port_str.parse().ok()?;
    if port == 0 {
        return None;
    }
    Some((host.to_string(), port, format!("http://{host}:{port}")))
}

/// 从已校验的网关响应 JSON 中提取 Stable / Rollout / Beta 三通道候选与额外熔断标签。
pub fn extract_gateway_policy_candidates(
    doc: &Value,
) -> (
    ReleaseCandidateMeta,
    ReleaseCandidateMeta,
    ReleaseCandidateMeta,
    Vec<String>,
) {
    let mut stable = ReleaseCandidateMeta::default();
    let mut rollout = ReleaseCandidateMeta::default();
    let mut beta = ReleaseCandidateMeta::default();
    let mut extra_halted = Vec::new();

    let fill_from_release = |rel: &Value, dst: &mut ReleaseCandidateMeta| {
        let Some(obj) = rel.as_object() else {
            return;
        };
        let tag = obj
            .get("tag_name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if dst.tag_name.is_empty() && !tag.is_empty() {
            dst.tag_name = tag.to_string();
        }
        if dst.release_url.is_empty() {
            dst.release_url = obj
                .get("html_url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
        }
        dst.is_prerelease = obj
            .get("prerelease")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || is_strict_prerelease_semver(&dst.tag_name);
        dst.raw_json = rel.to_string();
    };

    let parse_branch = |branch: &Value, dst: &mut ReleaseCandidateMeta, default_pre: bool| {
        let Some(obj) = branch.as_object() else {
            return;
        };
        for key in ["targetTag", "target_tag", "tag_name"] {
            if let Some(tag) = obj.get(key).and_then(Value::as_str) {
                dst.tag_name = tag.to_string();
                break;
            }
        }
        dst.halted = obj
            .get("halted")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        for key in ["halt_reason", "haltReason"] {
            if let Some(reason) = obj.get(key).and_then(Value::as_str) {
                dst.halt_reason = reason.to_string();
                break;
            }
        }
        for key in ["percent", "rollout_percent"] {
            if let Some(p) = obj.get(key).and_then(Value::as_i64) {
                dst.percent = p.clamp(0, 100) as i32;
                break;
            }
        }
        dst.is_prerelease = default_pre || is_strict_prerelease_semver(&dst.tag_name);
        if let Some(rel) = obj.get("release") {
            fill_from_release(rel, dst);
        }
    };

    let mut top_release = doc.clone();
    if let Some(map) = top_release.as_object_mut() {
        map.remove("t3k_policy");
    }
    let top_tag = top_release
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let top_is_pre = top_release
        .get("prerelease")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || is_strict_prerelease_semver(top_tag);

    let Some(policy) = doc.get("t3k_policy").and_then(Value::as_object) else {
        if top_is_pre {
            fill_from_release(&top_release, &mut beta);
        } else {
            fill_from_release(&top_release, &mut stable);
        }
        return (stable, rollout, beta, extra_halted);
    };

    if let Some(st) = policy.get("stable") {
        parse_branch(st, &mut stable, false);
        if stable.raw_json.is_empty() && !top_is_pre {
            fill_from_release(&top_release, &mut stable);
        }
    } else if !top_is_pre {
        fill_from_release(&top_release, &mut stable);
    }

    if let Some(ro) = policy.get("rollout") {
        parse_branch(ro, &mut rollout, false);
    }
    if let Some(be) = policy.get("beta") {
        parse_branch(be, &mut beta, true);
    }

    for key in ["halted_tags", "haltedTags"] {
        if let Some(arr) = policy.get(key).and_then(Value::as_array) {
            for item in arr {
                if let Some(raw) = item.as_str() {
                    let norm = normalize_strict_release_tag(raw);
                    if !norm.is_empty() {
                        extra_halted.push(norm);
                    }
                }
            }
        }
    }

    (stable, rollout, beta, extra_halted)
}

/// 校验网关响应文档白名单结构（防域名劫持与非法重定向下载源）。
pub fn validate_gateway_payload_json(json_body: &str) -> bool {
    if json_body.is_empty() || json_body.len() > MAX_GATEWAY_RESPONSE_BYTES {
        return false;
    }
    let Ok(doc) = serde_json::from_str::<Value>(json_body) else {
        return false;
    };
    validate_gateway_release_obj(&doc, true)
        && match doc.get("t3k_policy") {
            None | Some(Value::Null) => true,
            Some(Value::Object(policy)) => ["stable", "rollout", "beta"].iter().all(|key| {
                match policy.get(*key) {
                    None | Some(Value::Null) => true,
                    Some(Value::Object(branch)) => {
                        let target_tag = branch
                            .get("targetTag")
                            .or_else(|| branch.get("target_tag"))
                            .or_else(|| branch.get("tag_name"))
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if !target_tag.is_empty() && parse_strict_semver(target_tag).is_none() {
                            return false;
                        }
                        match branch.get("release") {
                            None | Some(Value::Null) => true,
                            Some(rel) => {
                                if !validate_gateway_release_obj(rel, false) {
                                    return false;
                                }
                                if !target_tag.is_empty() {
                                    let rel_tag = rel
                                        .get("tag_name")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default();
                                    normalize_strict_release_tag(target_tag)
                                        == normalize_strict_release_tag(rel_tag)
                                } else {
                                    true
                                }
                            }
                        }
                    }
                    _ => false,
                }
            }),
            _ => false,
        }
}

fn validate_gateway_release_obj(obj: &Value, require_gateway_field: bool) -> bool {
    let Some(map) = obj.as_object() else {
        return false;
    };
    match map.get("gateway") {
        Some(Value::String(g)) if g == "tools3000-api" => {}
        Some(_) => return false,
        None if require_gateway_field => return false,
        None => {}
    }
    let tag = map
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if parse_strict_semver(tag).is_none() {
        return false;
    }
    let html_url = map
        .get("html_url")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !html_url.starts_with(crate::constants::GITHUB_RELEASES_HTML_PREFIX) {
        return false;
    }
    if let Some(origin) = map.get("mirror_origin").and_then(Value::as_str) {
        let low = origin.trim().to_ascii_lowercase();
        if !low.is_empty() && low != MIRROR_PUBLIC_ORIGIN {
            return false;
        }
    }
    true
}

/// 下载速度监控器（连续两个 4 秒慢速窗口且备源快 2 倍以上才切源，防瞬态抖动误切换）。
#[derive(Debug, Clone, Default)]
pub struct DownloadSpeedMonitor {
    window_start_ms: i64,
    window_start_bytes: u64,
    slow_windows: u32,
}

impl DownloadSpeedMonitor {
    pub fn should_switch(
        &mut self,
        elapsed_ms: i64,
        received: u64,
        remaining: u64,
        alternate_bytes_per_sec: u64,
    ) -> bool {
        const KIB: u64 = 1024;
        let interval = elapsed_ms - self.window_start_ms;
        if interval < 4_000 {
            return false;
        }
        let delta = received.saturating_sub(self.window_start_bytes);
        let rate = delta.saturating_mul(1_000) / (interval as u64);
        self.window_start_ms = elapsed_ms;
        self.window_start_bytes = received;
        self.slow_windows = if rate < 128 * KIB && alternate_bytes_per_sec > rate.saturating_mul(2)
        {
            self.slow_windows.saturating_add(1)
        } else {
            0
        };
        self.slow_windows >= 2 && remaining > 512 * KIB
    }
}

/// 判断是否可以跨镜像安全复用本地 `.part` 续传分片。
pub const fn can_reuse_partial(
    valid_partial: bool,
    has_official_hash: bool,
    expected_size: u64,
    alternate_size: u64,
) -> bool {
    valid_partial && has_official_hash && expected_size != 0 && expected_size == alternate_size
}

/// 校验 HTTP 206 `Content-Range` 与本地偏移及总大小是否严格一致。
pub const fn matches_resume_range(
    offset: u64,
    expected_size: u64,
    start: u64,
    end: u64,
    total: u64,
) -> bool {
    offset != 0
        && offset == start
        && start <= end
        && end < total
        && end == total - 1
        && (expected_size == 0 || total == expected_size)
}
