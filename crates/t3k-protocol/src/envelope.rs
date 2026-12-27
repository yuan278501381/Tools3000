//! 统一命令/查询信封与纯 `std` JSON 序列化辅助。

use crate::error::{ProtocolError, ProtocolErrorCode};
use crate::security::SecurityTier;

/// 统一控制信封类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ControlEnvelopeKind {
    Hello,
    Ping,
    Pong,
    Command,
    Query,
    Response,
    Event,
    Shutdown,
}

impl ControlEnvelopeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hello => "hello",
            Self::Ping => "ping",
            Self::Pong => "pong",
            Self::Command => "cmd",
            Self::Query => "query",
            Self::Response => "rpc_resp",
            Self::Event => "event",
            Self::Shutdown => "shutdown",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "hello" => Some(Self::Hello),
            "ping" => Some(Self::Ping),
            "pong" => Some(Self::Pong),
            "cmd" | "command" | "rpc" => Some(Self::Command),
            "query" => Some(Self::Query),
            "rpc_resp" | "response" => Some(Self::Response),
            "event" => Some(Self::Event),
            "shutdown" => Some(Self::Shutdown),
            _ => None,
        }
    }
}

/// 统一控制请求信封（兼容 HostEnvelope 5 核心字段 + 可选 `traceId`）。
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ControlRequest {
    pub id: u64,
    pub kind: ControlEnvelopeKind,
    pub target: String,
    pub method: String,
    pub trace_id: Option<String>,
    pub tier: SecurityTier,
    pub dry_run: bool,
    pub caller_pid: Option<u32>,
    /// JSON 对象字符串载荷（默认 `"{}"`）。
    pub payload_json: String,
}

impl ControlRequest {
    pub fn query(
        id: u64,
        target: impl Into<String>,
        method: impl Into<String>,
        payload_json: impl Into<String>,
    ) -> Self {
        Self {
            id,
            kind: ControlEnvelopeKind::Query,
            target: target.into(),
            method: method.into(),
            trace_id: None,
            tier: SecurityTier::L0,
            dry_run: false,
            caller_pid: None,
            payload_json: normalize_json_object(payload_json.into()),
        }
    }

    pub fn command(
        id: u64,
        target: impl Into<String>,
        method: impl Into<String>,
        tier: SecurityTier,
        payload_json: impl Into<String>,
    ) -> Self {
        Self {
            id,
            kind: ControlEnvelopeKind::Command,
            target: target.into(),
            method: method.into(),
            trace_id: None,
            tier,
            dry_run: false,
            caller_pid: None,
            payload_json: normalize_json_object(payload_json.into()),
        }
    }

    pub fn with_trace_id(mut self, trace_id: impl Into<String>) -> Self {
        let tid = trace_id.into();
        if !tid.trim().is_empty() {
            self.trace_id = Some(tid);
        }
        self
    }

    pub fn with_dry_run(mut self, dry_run: bool) -> Self {
        self.dry_run = dry_run;
        self
    }

    pub fn with_caller_pid(mut self, pid: u32) -> Self {
        self.caller_pid = Some(pid);
        self
    }

    /// 序列化为与宿主 `HostEnvelope` 兼容的 JSON 字符串（无外部 `serde` 依赖）。
    pub fn to_wire_json(&self) -> String {
        let mut out = String::with_capacity(self.payload_json.len() + 160);
        out.push_str("{\"kind\":");
        push_json_str(&mut out, self.kind.as_str());
        out.push_str(",\"id\":");
        out.push_str(&self.id.to_string());
        out.push_str(",\"target\":");
        push_json_str(&mut out, &self.target);
        out.push_str(",\"method\":");
        push_json_str(&mut out, &self.method);
        if let Some(ref tid) = self.trace_id {
            out.push_str(",\"traceId\":");
            push_json_str(&mut out, tid);
        }
        out.push_str(",\"tier\":");
        push_json_str(&mut out, self.tier.as_str());
        if self.dry_run {
            out.push_str(",\"dryRun\":true");
        }
        if let Some(pid) = self.caller_pid {
            out.push_str(",\"callerPid\":");
            out.push_str(&pid.to_string());
        }
        out.push_str(",\"payload\":");
        out.push_str(&self.payload_json);
        out.push('}');
        out
    }
}

/// 统一控制响应信封。
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ControlResponse {
    pub id: u64,
    pub ok: bool,
    pub trace_id: Option<String>,
    pub error: Option<ProtocolError>,
    /// JSON 字符串结果载荷。
    pub data_json: String,
    /// `--dry-run` 变更预览 diff JSON（仅 L2 预览返回）。
    pub dry_run_diff_json: Option<String>,
}

impl ControlResponse {
    pub fn ok(id: u64, data_json: impl Into<String>) -> Self {
        Self {
            id,
            ok: true,
            trace_id: None,
            error: None,
            data_json: normalize_json_value(data_json.into()),
            dry_run_diff_json: None,
        }
    }

    pub fn err(id: u64, error: ProtocolError) -> Self {
        Self {
            id,
            ok: false,
            trace_id: None,
            error: Some(error),
            data_json: "null".to_string(),
            dry_run_diff_json: None,
        }
    }

    pub fn with_trace_id(mut self, trace_id: Option<String>) -> Self {
        self.trace_id = trace_id;
        self
    }

    pub fn with_dry_run_diff(mut self, diff_json: impl Into<String>) -> Self {
        self.dry_run_diff_json = Some(normalize_json_value(diff_json.into()));
        self
    }

    pub fn error_code(&self) -> Option<ProtocolErrorCode> {
        self.error.as_ref().map(|e| e.code)
    }

    /// 序列化为标准 JSON 响应文本（零外部依赖）。
    pub fn to_wire_json(&self) -> String {
        let mut out = String::with_capacity(self.data_json.len() + 128);
        out.push_str("{\"id\":");
        out.push_str(&self.id.to_string());
        out.push_str(",\"ok\":");
        out.push_str(if self.ok { "true" } else { "false" });
        if let Some(ref tid) = self.trace_id {
            out.push_str(",\"traceId\":");
            push_json_str(&mut out, tid);
        }
        if let Some(ref err) = self.error {
            out.push_str(",\"errorCode\":");
            push_json_str(&mut out, err.code.as_str());
            out.push_str(",\"error\":");
            push_json_str(&mut out, &err.message);
            if let Some(ref detail) = err.detail {
                out.push_str(",\"detail\":");
                push_json_str(&mut out, detail);
            }
        } else {
            out.push_str(",\"data\":");
            out.push_str(&self.data_json);
        }
        if let Some(ref diff) = self.dry_run_diff_json {
            out.push_str(",\"dryRunDiff\":");
            out.push_str(diff);
        }
        out.push('}');
        out
    }
}

fn normalize_json_object(raw: String) -> String {
    let t = raw.trim();
    if t.is_empty() {
        "{}".to_string()
    } else {
        t.to_string()
    }
}

fn normalize_json_value(raw: String) -> String {
    let t = raw.trim();
    if t.is_empty() {
        "null".to_string()
    } else {
        t.to_string()
    }
}

/// 纯 `std` RFC 8259 字符串转义辅助。
pub fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
