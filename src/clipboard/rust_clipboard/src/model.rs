// ─────────────────────────────────────────────────────────────────────────────
// model.rs — 剪贴板历史条目/收藏分组模型、颜色识别与零依赖安全 JSON 序列化
// ─────────────────────────────────────────────────────────────────────────────

use std::borrow::Cow;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_PREVIEW_CHARS: usize = 320;
pub const MAX_TEXT_BYTES: usize = 512 * 1024; // 单条文本持久化上限 512 KB
pub const MAX_GROUP_NAME_CHARS: usize = 32;
pub const MAX_NOTE_CHARS: usize = 120;
pub const MAX_GROUPS: usize = 40;

/// 归一化自定义备注：折叠换行为单空格、去除首尾空白与控制字符，按字符数安全限长
pub fn normalize_note(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_NOTE_CHARS * 4));
    let mut prev_space = true;
    let mut chars = 0usize;
    for ch in raw.chars() {
        if ch == '\r' || ch == '\n' || ch == '\t' || ch == ' ' {
            if !prev_space && chars < MAX_NOTE_CHARS {
                out.push(' ');
                chars += 1;
                prev_space = true;
            }
            continue;
        }
        if ch.is_control() {
            continue;
        }
        if chars >= MAX_NOTE_CHARS {
            break;
        }
        out.push(ch);
        chars += 1;
        prev_space = false;
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ClipKind {
    Text = 0,
    Image = 1,
    Files = 2,
    Color = 3,
}

impl ClipKind {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => ClipKind::Image,
            2 => ClipKind::Files,
            3 => ClipKind::Color,
            _ => ClipKind::Text,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            ClipKind::Text => "text",
            ClipKind::Image => "image",
            ClipKind::Files => "files",
            ClipKind::Color => "color",
        }
    }

    pub fn from_str_loose(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "text" => Some(ClipKind::Text),
            "image" => Some(ClipKind::Image),
            "files" | "file" => Some(ClipKind::Files),
            "color" => Some(ClipKind::Color),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ClipboardGroup {
    pub id: String,
    pub name: String,
    pub created_ms: u64,
}

impl ClipboardGroup {
    pub fn to_json(&self, item_count: usize) -> String {
        let mut out = String::with_capacity(96 + self.name.len());
        out.push_str("{\"id\":");
        push_json_str(&self.id, &mut out);
        out.push_str(",\"name\":");
        push_json_str(&self.name, &mut out);
        out.push_str(",\"count\":");
        out.push_str(&item_count.to_string());
        out.push_str(",\"createdAt\":");
        out.push_str(&self.created_ms.to_string());
        out.push('}');
        out
    }
}

#[derive(Debug, Clone)]
pub struct ClipboardEntry {
    pub id: u64,
    pub kind: ClipKind,
    pub text: String,
    pub preview: String,
    pub image_rel_path: String, // 相对 blobs/ 的安全文件名（如 "a1b2c3d4.png"）
    pub image_width: u32,
    pub image_height: u32,
    pub content_hash: String,
    pub source_app: String,
    pub color_hex: String, // 归一化 #RRGGBB 或 #RRGGBBAA（仅 Color 类型非空）
    pub byte_size: u64,
    pub created_ms: u64,
    pub updated_ms: u64,
    pub pinned: bool,
    pub pin_order: i64,
    pub copy_count: u32,
    pub group_id: String,      // 所属收藏分组 ID（空串表示未分组）
    pub html_rel_path: String, // 相对 blobs/ 的富文本 HTML 文件（惰性按需读取）
    pub rtf_rel_path: String,  // 相对 blobs/ 的富文本 RTF 文件（惰性按需读取）
    pub note: String,          // 用户自定义备注（仅用于展示、检索提权与图片保存命名，绝不混入粘贴原载荷）
    pub deleted_at_ms: i64,    // 0 表示活跃历史，> 0 表示进入回收站时的 Unix 毫秒时间戳
    pub source_group_key: String, // 可选同底图分组键（纯净底图像素 SHA-256），供原位覆盖同源再标注图片
    // 预计算小写检索索引，避免每次按键搜索重复分配转换
    pub search_blob_lower: String,
}

impl ClipboardEntry {
    #[inline]
    pub fn is_trashed(&self) -> bool {
        self.deleted_at_ms > 0
    }

    pub fn has_rich_text(&self) -> bool {
        !self.html_rel_path.is_empty() || !self.rtf_rel_path.is_empty()
    }

    pub fn rebuild_derived_fields(&mut self) {
        self.preview = build_preview(
            &self.text,
            self.kind,
            &self.image_rel_path,
            self.image_width,
            self.image_height,
        );
        let mut blob = String::with_capacity(
            self.note.len() + self.text.len().min(4096) + self.source_app.len() + 32,
        );
        if !self.note.is_empty() {
            blob.push_str(&self.note.to_lowercase());
            blob.push('\n');
        }
        blob.push_str(&self.text.to_lowercase());
        if !self.source_app.is_empty() {
            blob.push('\n');
            blob.push_str(&self.source_app.to_lowercase());
        }
        if !self.color_hex.is_empty() {
            blob.push('\n');
            blob.push_str(&self.color_hex.to_lowercase());
        }
        self.search_blob_lower = blob;
    }

    pub fn to_json(&self, include_full_text: bool) -> String {
        let mut out = String::with_capacity(
            320 + if include_full_text {
                self.text.len()
            } else {
                self.preview.len()
            },
        );
        out.push('{');
        out.push_str("\"id\":");
        out.push_str(&self.id.to_string());
        out.push_str(",\"kind\":");
        push_json_str(self.kind.as_str(), &mut out);
        out.push_str(",\"preview\":");
        push_json_str(&self.preview, &mut out);
        if include_full_text {
            out.push_str(",\"text\":");
            push_json_str(&self.text, &mut out);
            out.push_str(",\"htmlFile\":");
            push_json_str(&self.html_rel_path, &mut out);
            out.push_str(",\"rtfFile\":");
            push_json_str(&self.rtf_rel_path, &mut out);
            out.push_str(",\"contentHash\":");
            push_json_str(&self.content_hash, &mut out);
        }
        out.push_str(",\"hasRichText\":");
        out.push_str(if self.has_rich_text() { "true" } else { "false" });
        out.push_str(",\"groupId\":");
        push_json_str(&self.group_id, &mut out);
        out.push_str(",\"note\":");
        push_json_str(&self.note, &mut out);
        out.push_str(",\"charCount\":");
        out.push_str(&self.text.chars().count().to_string());
        out.push_str(",\"lineCount\":");
        let lines = if self.text.is_empty() {
            0
        } else {
            self.text.lines().count().max(1)
        };
        out.push_str(&lines.to_string());
        out.push_str(",\"imageFile\":");
        push_json_str(&self.image_rel_path, &mut out);
        out.push_str(",\"imageWidth\":");
        out.push_str(&self.image_width.to_string());
        out.push_str(",\"imageHeight\":");
        out.push_str(&self.image_height.to_string());
        out.push_str(",\"sourceApp\":");
        push_json_str(&self.source_app, &mut out);
        out.push_str(",\"colorHex\":");
        push_json_str(&self.color_hex, &mut out);
        out.push_str(",\"byteSize\":");
        out.push_str(&self.byte_size.to_string());
        out.push_str(",\"createdAt\":");
        out.push_str(&self.created_ms.to_string());
        out.push_str(",\"updatedAt\":");
        out.push_str(&self.updated_ms.to_string());
        out.push_str(",\"pinned\":");
        out.push_str(if self.pinned { "true" } else { "false" });
        out.push_str(",\"pinOrder\":");
        out.push_str(&self.pin_order.to_string());
        out.push_str(",\"copyCount\":");
        out.push_str(&self.copy_count.to_string());
        out.push_str(",\"deletedAtMs\":");
        out.push_str(&self.deleted_at_ms.to_string());
        if !self.source_group_key.is_empty() {
            out.push_str(",\"sourceGroupKey\":");
            push_json_str(&self.source_group_key, &mut out);
        }
        out.push('}');
        out
    }
}

pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// FNV-1a 128-bit 极速内容指纹（用于文本/文件去重，零外部依赖）
pub fn fnv1a_128_hex(data: &[u8]) -> String {
    const OFFSET_BASIS: u128 = 0x6c62272e07bb0142_62b821756295c58d;
    const PRIME: u128 = 0x0000000001000000_000000000000013b;
    let mut hash = OFFSET_BASIS;
    for &b in data {
        hash ^= b as u128;
        hash = hash.wrapping_mul(PRIME);
    }
    format!("{:032x}", hash)
}

/// 统一归一化文本换行符（\r\n / \r -> \n），无 \r 时零拷贝借用
pub fn normalize_text_newlines(text: &str) -> Cow<'_, str> {
    if !text.as_bytes().contains(&b'\r') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if matches!(chars.peek(), Some('\n')) {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(ch);
        }
    }
    Cow::Owned(out)
}

/// 计算纯内容指纹（仅依赖类型与归一化纯文本：统一换行并忽略首尾空白/BOM/零宽字符，彻底排除 HTML/RTF 路径与尾随空格干扰）
pub fn compute_text_content_hash(kind: ClipKind, text: &str) -> String {
    let normalized = crate::dedup::normalize_text_for_fingerprint(text);
    let mut key_bytes = Vec::with_capacity(normalized.len() + 1);
    key_bytes.push(kind as u8);
    key_bytes.extend_from_slice(normalized.as_bytes());
    fnv1a_128_hex(&key_bytes)
}

/// 检测文本是否为标准颜色色值（支持 #RGB / #RRGGBB / #RRGGBBAA / rgb(r,g,b)），返回规范化 #RRGGBB(AA)
pub fn detect_color_hex(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() > 40 || trimmed.contains('\n') {
        return None;
    }

    if let Some(hex) = trimmed.strip_prefix('#')
        && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            match hex.len() {
                3 => {
                    let b = hex.as_bytes();
                    return Some(format!(
                        "#{}{}{}{}{}{}",
                        (b[0] as char).to_ascii_uppercase(),
                        (b[0] as char).to_ascii_uppercase(),
                        (b[1] as char).to_ascii_uppercase(),
                        (b[1] as char).to_ascii_uppercase(),
                        (b[2] as char).to_ascii_uppercase(),
                        (b[2] as char).to_ascii_uppercase()
                    ));
                }
                6 | 8 => {
                    return Some(format!("#{}", hex.to_ascii_uppercase()));
                }
                _ => return None,
            }
        }

    let low = trimmed.to_ascii_lowercase();
    if let Some(inner) = low.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        let nums: Vec<u8> = inner
            .split(',')
            .filter_map(|p| p.trim().parse::<u16>().ok())
            .filter(|&v| v <= 255)
            .map(|v| v as u8)
            .collect();
        if nums.len() == 3 {
            return Some(format!("#{:02X}{:02X}{:02X}", nums[0], nums[1], nums[2]));
        }
    }

    None
}

pub fn build_preview(text: &str, kind: ClipKind, image_rel_path: &str, w: u32, h: u32) -> String {
    if kind == ClipKind::Image {
        if w > 0 && h > 0 {
            return format!("Image {}x{}", w, h);
        }
        return image_rel_path.to_string();
    }
    let trimmed = text.trim();
    let mut out = String::new();
    let mut count = 0usize;
    let mut truncated = false;
    for ch in trimmed.chars() {
        if count >= MAX_PREVIEW_CHARS {
            truncated = true;
            break;
        }
        if ch == '\r' {
            continue;
        }
        out.push(ch);
        count += 1;
    }
    if truncated {
        out.push_str("...");
    }
    out
}

pub fn sanitize_group_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let mut out = String::new();
    let mut chars = 0usize;
    for ch in trimmed.chars() {
        if ch.is_control() {
            continue;
        }
        if chars >= MAX_GROUP_NAME_CHARS {
            break;
        }
        out.push(ch);
        chars += 1;
    }
    out.trim().to_string()
}

pub fn push_json_str(s: &str, out: &mut String) {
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
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

pub fn sanitize_blob_filename(raw: &str) -> String {
    let base = raw
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .trim();
    if base.is_empty()
        || base == "."
        || base == ".."
        || base.len() > 128
        || !base
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return String::new();
    }
    base.to_string()
}

/// 严格白名单校验图片扩展名（彻底杜绝路径穿越与可执行后缀伪造）
pub fn sanitize_image_ext(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return None;
    }
    let clean = trimmed.strip_prefix('.').unwrap_or(trimmed);
    if clean.contains('.') || !clean.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    match clean.to_ascii_lowercase().as_str() {
        "png" => Some("png"),
        "jpg" => Some("jpg"),
        "jpeg" => Some("jpeg"),
        "webp" => Some("webp"),
        "bmp" => Some("bmp"),
        "gif" => Some("gif"),
        _ => None,
    }
}

/// 从安全 blob 文件名提取受支持的图片扩展名（失败默认回退 "png"）
pub fn extract_safe_image_ext_from_filename(filename: &str) -> &'static str {
    let safe = sanitize_blob_filename(filename);
    if let Some((_, ext)) = safe.rsplit_once('.')
        && let Some(valid) = sanitize_image_ext(ext) {
            return valid;
        }
    "png"
}

/// 判断原始文件名是否存在路径穿越或非法字符（严格用于导入态安全拦截）
pub fn has_path_traversal_or_invalid_blob_name(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains(':')
    {
        return true;
    }
    sanitize_blob_filename(trimmed) != trimmed
}

/// 零外部依赖标准 RFC 4648 Base64 编码器
pub fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    if data.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let mut i = 0usize;
    while i + 2 < data.len() {
        let v = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | (data[i + 2] as u32);
        out.push(TABLE[((v >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((v >> 12) & 0x3F) as usize] as char);
        out.push(TABLE[((v >> 6) & 0x3F) as usize] as char);
        out.push(TABLE[(v & 0x3F) as usize] as char);
        i += 3;
    }
    let rem = data.len() - i;
    if rem == 1 {
        let b0 = data[i] as u32;
        out.push(TABLE[((b0 >> 2) & 0x3F) as usize] as char);
        out.push(TABLE[((b0 & 0x03) << 4) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rem == 2 {
        let b0 = data[i] as u32;
        let b1 = data[i + 1] as u32;
        out.push(TABLE[((b0 >> 2) & 0x3F) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | ((b1 >> 4) & 0x0F)) as usize] as char);
        out.push(TABLE[((b1 & 0x0F) << 2) as usize] as char);
        out.push('=');
    }
    out
}

/// 零外部依赖严格 Base64 解码器（拒绝非法字符、畸形填充与超限输出）
pub fn base64_decode(input: &str, max_decoded_bytes: usize) -> Result<Vec<u8>, String> {
    let mut filtered = Vec::with_capacity(input.len());
    for b in input.bytes() {
        if matches!(b, b' ' | b'\r' | b'\n' | b'\t') {
            continue;
        }
        filtered.push(b);
    }
    if filtered.is_empty() {
        return Ok(Vec::new());
    }
    if filtered.len() % 4 == 1 {
        return Err("invalid_base64_length".to_string());
    }

    let estimated = (filtered.len() / 4 + 1) * 3;
    if estimated > max_decoded_bytes.saturating_add(4) {
        return Err("base64_payload_too_large".to_string());
    }

    let decode_val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };

    let mut out = Vec::with_capacity(estimated.min(max_decoded_bytes));
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    let mut saw_pad = false;
    for &b in &filtered {
        if b == b'=' {
            saw_pad = true;
            continue;
        }
        if saw_pad {
            return Err("invalid_base64_padding".to_string());
        }
        let Some(val) = decode_val(b) else {
            return Err("invalid_base64_char".to_string());
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            if out.len() >= max_decoded_bytes {
                return Err("base64_payload_too_large".to_string());
            }
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

/// 零外部依赖轻量 RFC 8259 JSON AST（专供剪贴板备份安全反序列化，带最大嵌套深度护栏）
#[derive(Debug, Clone)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
    pub fn as_object(&self) -> Option<&[(String, JsonValue)]> {
        match self {
            JsonValue::Object(pairs) => Some(pairs),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            JsonValue::Number(n) if n.is_finite() && *n >= 0.0 => Some(*n as u64),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            JsonValue::Number(n) if n.is_finite() => Some(*n as i64),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        let pairs = self.as_object()?;
        pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    const MAX_DEPTH: usize = 64;

    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonValue, String> {
        if depth > Self::MAX_DEPTH {
            return Err("json_depth_exceeded".to_string());
        }
        self.skip_ws();
        let Some(b) = self.peek() else {
            return Err("json_unexpected_eof".to_string());
        };
        match b {
            b'{' => self.parse_object(depth + 1),
            b'[' => self.parse_array(depth + 1),
            b'"' => self.parse_string().map(JsonValue::String),
            b't' => self.parse_literal(b"true", JsonValue::Bool(true)),
            b'f' => self.parse_literal(b"false", JsonValue::Bool(false)),
            b'n' => self.parse_literal(b"null", JsonValue::Null),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err("json_unexpected_token".to_string()),
        }
    }

    fn parse_literal(&mut self, expected: &[u8], val: JsonValue) -> Result<JsonValue, String> {
        if self.bytes.get(self.pos..self.pos + expected.len()) == Some(expected) {
            self.pos += expected.len();
            Ok(val)
        } else {
            Err("json_invalid_literal".to_string())
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonValue, String> {
        self.pos += 1; // '{'
        self.skip_ws();
        let mut pairs = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(pairs));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err("json_expected_key".to_string());
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err("json_expected_colon".to_string());
            }
            self.pos += 1;
            let val = self.parse_value(depth)?;
            pairs.push((key, val));
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(pairs));
                }
                _ => return Err("json_expected_comma_or_rbrace".to_string()),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonValue, String> {
        self.pos += 1; // '['
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            let val = self.parse_value(depth)?;
            items.push(val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => return Err("json_expected_comma_or_rbracket".to_string()),
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let Some(slice) = self.bytes.get(self.pos..self.pos + 4) else {
            return Err("json_invalid_unicode_escape".to_string());
        };
        let mut val: u16 = 0;
        for &b in slice {
            let digit = match b {
                b'0'..=b'9' => (b - b'0') as u16,
                b'a'..=b'f' => (b - b'a' + 10) as u16,
                b'A'..=b'F' => (b - b'A' + 10) as u16,
                _ => return Err("json_invalid_unicode_escape".to_string()),
            };
            val = (val << 4) | digit;
        }
        self.pos += 4;
        Ok(val)
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.pos += 1; // '"'
        let mut out = String::new();
        let mut chunk_start = self.pos;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                if self.pos > chunk_start {
                    let s = std::str::from_utf8(&self.bytes[chunk_start..self.pos])
                        .map_err(|_| "json_invalid_utf8".to_string())?;
                    out.push_str(s);
                }
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                if self.pos > chunk_start {
                    let s = std::str::from_utf8(&self.bytes[chunk_start..self.pos])
                        .map_err(|_| "json_invalid_utf8".to_string())?;
                    out.push_str(s);
                }
                self.pos += 1;
                let Some(esc) = self.peek() else {
                    return Err("json_unterminated_escape".to_string());
                };
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\x08'),
                    b'f' => out.push('\x0C'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                return Err("json_invalid_surrogate".to_string());
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err("json_invalid_surrogate".to_string());
                            }
                            let cp = 0x10000
                                + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                            let ch = char::from_u32(cp)
                                .ok_or_else(|| "json_invalid_codepoint".to_string())?;
                            out.push(ch);
                        } else {
                            let ch = char::from_u32(code as u32)
                                .ok_or_else(|| "json_invalid_codepoint".to_string())?;
                            out.push(ch);
                        }
                    }
                    _ => return Err("json_invalid_escape".to_string()),
                }
                chunk_start = self.pos;
                continue;
            }
            if b < 0x20 {
                return Err("json_unescaped_control".to_string());
            }
            self.pos += 1;
        }
        Err("json_unterminated_string".to_string())
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let digits_start = self.pos;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        if self.pos == digits_start {
            return Err("json_invalid_number".to_string());
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let frac_start = self.pos;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            if self.pos == frac_start {
                return Err("json_invalid_number".to_string());
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return Err("json_invalid_number".to_string());
            }
        }
        let num_str = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "json_invalid_number".to_string())?;
        let num = num_str
            .parse::<f64>()
            .map_err(|_| "json_invalid_number".to_string())?;
        if !num.is_finite() {
            return Err("json_non_finite_number".to_string());
        }
        Ok(JsonValue::Number(num))
    }
}

pub fn parse_json(input: &str) -> Result<JsonValue, String> {
    let mut parser = JsonParser::new(input);
    let val = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err("json_trailing_tokens".to_string());
    }
    Ok(val)
}
