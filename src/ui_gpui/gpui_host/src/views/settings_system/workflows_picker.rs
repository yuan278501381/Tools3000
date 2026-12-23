// ─────────────────────────────────────────────────────────────────────────────
// settings_system/workflows_picker.rs — 动作流强类型推导引擎、模板配方与渐进式分组选择器
//
// 职责：
//   1. 领域十·强类型组合完整性（WorkflowDataType）：输入源/步骤/输出三段式类型推导与兼容性校验；
//   2. 6 大分组 41 项精选动作积木目录 + 10 项完成输出目录 + 6 套高频一键场景模板配方；
//   3. 领域九·第二步：修饰键 + 鼠标透明直框触发器目录（无暗罩闪动）与草稿状态管理；
//   4. 渐进式可搜分组步骤选择器面板与单步紧凑行（含 regex_replace / wrap_template / 脚本按需参数区）。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AnyElement, AppContext, Entity};

use super::*;
use crate::ui_primitives::micro_tag;

/// 双语静态文案令牌（运行时统一经 `i18n::t_or` / `i18n::t_or_str` 查 16 语种词典并智能回退）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BiText {
    pub key: &'static str,
    pub zh: &'static str,
    pub en: &'static str,
}

impl BiText {
    pub(super) const fn new(key: &'static str, zh: &'static str, en: &'static str) -> Self {
        Self { key, zh, en }
    }

    pub(super) fn resolve(self) -> String {
        i18n::t_or_str(self.key, self.zh, self.en)
    }

    pub(super) fn resolve_shared(self) -> SharedString {
        i18n::t_or(self.key, self.zh, self.en)
    }
}

/// 动作流管道强类型载荷枚举
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum WorkflowDataType {
    Text,
    Image,
    Files,
    Any,
}

impl WorkflowDataType {
    /// 短类型徽标（用于步骤流转标签，如 `图 -> 文` / `Img -> Txt`）
    pub(super) fn short_label(self) -> String {
        match self {
            Self::Text => i18n::t_or_str("workflows.type_short_text", "文", "Txt"),
            Self::Image => i18n::t_or_str("workflows.type_short_image", "图", "Img"),
            Self::Files => i18n::t_or_str("workflows.type_short_files", "文件", "Files"),
            Self::Any => i18n::t_or_str("workflows.type_short_any", "任意", "Any"),
        }
    }

    /// 完整可读类型名（用于提示栏与类型不匹配说明）
    pub(super) fn full_label(self) -> String {
        match self {
            Self::Text => i18n::t_or_str("workflows.type_full_text", "文本", "Text"),
            Self::Image => i18n::t_or_str("workflows.type_full_image", "图像", "Image"),
            Self::Files => i18n::t_or_str("workflows.type_full_files", "文件", "Files"),
            Self::Any => i18n::t_or_str("workflows.type_full_any", "任意内容", "Any"),
        }
    }

    /// 类型语义指示点色调（克制区分文本/图像/文件/任意）
    pub(super) fn dot_color(self, pal: GpuiPalette) -> Hsla {
        match self {
            Self::Text => pal.accent,
            Self::Image => pal.success,
            Self::Files => pal.warning,
            Self::Any => pal.text_muted,
        }
    }

    /// 校验上游产出类型 `actual` 是否满足消费方期望类型 `expected`
    pub(super) const fn accepts(expected: Self, actual: Self) -> bool {
        matches!(
            (expected, actual),
            (Self::Any, _)
                | (_, Self::Any)
                | (Self::Text, Self::Text)
                | (Self::Image, Self::Image)
                | (Self::Files, Self::Files)
        )
    }
}

/// 动作流步骤 6 大分类页签
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum StepCategory {
    Recommended,
    TextClean,
    DevCode,
    Vision,
    Files,
    AiScript,
}

impl StepCategory {
    pub(super) const ALL: [Self; 6] = [
        Self::Recommended,
        Self::TextClean,
        Self::DevCode,
        Self::Vision,
        Self::Files,
        Self::AiScript,
    ];

    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::Recommended => "recommended",
            Self::TextClean => "text_clean",
            Self::DevCode => "dev_code",
            Self::Vision => "vision",
            Self::Files => "files",
            Self::AiScript => "ai_script",
        }
    }

    pub(super) fn from_id(raw: &str) -> Self {
        match raw.trim() {
            "text_clean" => Self::TextClean,
            "dev_code" => Self::DevCode,
            "vision" => Self::Vision,
            "files" => Self::Files,
            "ai_script" => Self::AiScript,
            _ => Self::Recommended,
        }
    }

    pub(super) const fn icon(self) -> &'static str {
        match self {
            Self::Recommended => "sparkles",
            Self::TextClean => "type",
            Self::DevCode => "code",
            Self::Vision => "scan-text",
            Self::Files => "folder",
            Self::AiScript => "globe",
        }
    }

    pub(super) fn label(self) -> String {
        match self {
            Self::Recommended => i18n::t_or_str("workflows.cat_recommended", "智能推荐", "Recommended"),
            Self::TextClean => i18n::t_or_str("workflows.cat_text_clean", "文本净化", "Text Cleanup"),
            Self::DevCode => i18n::t_or_str("workflows.cat_dev_code", "开发编码", "Dev & Code"),
            Self::Vision => i18n::t_or_str("workflows.cat_vision", "视觉识图", "Vision & OCR"),
            Self::Files => i18n::t_or_str("workflows.cat_files", "文件处理", "File Tools"),
            Self::AiScript => i18n::t_or_str("workflows.cat_ai_script", "翻译脚本", "Translate & Script"),
        }
    }
}

/// 单个动作积木元数据（1:1 对齐 C++ ActionPipelineEngine）
#[derive(Clone, Copy, Debug)]
pub(super) struct StepCatalogItem {
    pub id: &'static str,
    pub category: StepCategory,
    pub icon: &'static str,
    pub input_type: WorkflowDataType,
    pub output_type: WorkflowDataType,
    pub title: BiText,
    pub hint: BiText,
    pub keywords: &'static str,
}

const fn step_item(
    id: &'static str,
    category: StepCategory,
    icon: &'static str,
    input_type: WorkflowDataType,
    output_type: WorkflowDataType,
    title: BiText,
    hint: BiText,
    keywords: &'static str,
) -> StepCatalogItem {
    StepCatalogItem { id, category, icon, input_type, output_type, title, hint, keywords }
}

/// 单个输出动作元数据
#[derive(Clone, Copy, Debug)]
pub(super) struct OutputCatalogItem {
    pub id: &'static str,
    pub icon: &'static str,
    pub title: BiText,
    pub hint: BiText,
    pub supports_text: bool,
    pub supports_image: bool,
    pub supports_files: bool,
}

const fn out_item(
    id: &'static str,
    icon: &'static str,
    title: BiText,
    hint: BiText,
    supports_text: bool,
    supports_image: bool,
    supports_files: bool,
) -> OutputCatalogItem {
    OutputCatalogItem { id, icon, title, hint, supports_text, supports_image, supports_files }
}

/// 顶部一键场景模板配方
#[derive(Clone, Copy, Debug)]
pub(super) struct WorkflowTemplate {
    pub id: &'static str,
    pub icon: &'static str,
    pub name: BiText,
    pub summary: BiText,
    pub input_source: &'static str,
    pub steps: &'static [&'static str],
    pub output_action: &'static str,
    pub mouse_drag_trigger: &'static str,
}

/// 修饰键 + 鼠标透明直框触发器配置项（领域九·第二步）
#[derive(Clone, Copy, Debug)]
pub(super) struct MouseDragTriggerOption {
    pub id: &'static str,
    pub title: BiText,
    pub badge: BiText,
    pub recommended: bool,
}

use StepCategory as SC;
use WorkflowDataType as DT;

/// 全部 41 项精选动作积木单一事实源目录
pub(super) const STEP_CATALOG: &[StepCatalogItem] = &[
    // ── 文本净化 (TextClean, 15 项) ──────────────────────────────────────────
    step_item("clean_newlines", SC::TextClean, "wrap-text", DT::Text, DT::Text,
        BiText::new("workflows.tok_clean_newlines", "去乱换行", "Clean Wraps"),
        BiText::new("workflows.step_clean_newlines_desc", "智能合并 PDF 与网页复制产生的硬折行，保留自然段落", "Merge broken PDF or web line wraps while keeping paragraphs"),
        "huanhang duanhang pdf wrap newline join paragraph"),
    step_item("trim_text", SC::TextClean, "scissors", DT::Text, DT::Text,
        BiText::new("workflows.tok_trim_text", "去首尾空格", "Trim Spaces"),
        BiText::new("workflows.step_trim_text_desc", "裁剪文本开头与末尾的空白字符及空行", "Remove leading and trailing spaces or blank lines"),
        "kongge trim strip whitespace space"),
    step_item("normalize_spaces", SC::TextClean, "type", DT::Text, DT::Text,
        BiText::new("workflows.tok_normalize_spaces", "合并多余空格", "Normalize Spaces"),
        BiText::new("workflows.step_normalize_spaces_desc", "将连续空格和制表符折叠为单个标准空格", "Collapse repeated spaces and tabs into single spaces"),
        "hebing kongge tab whitespace collapse"),
    step_item("dedupe_lines", SC::TextClean, "list-filter", DT::Text, DT::Text,
        BiText::new("workflows.step_dedupe_lines", "去除重复行", "Deduplicate Lines"),
        BiText::new("workflows.step_dedupe_lines_desc", "按首次出现顺序保留唯一行，剔除重复条目", "Keep unique lines in original order and drop duplicates"),
        "quchong chongfu unique distinct dedup lines"),
    step_item("sort_lines", SC::TextClean, "arrow-up-down", DT::Text, DT::Text,
        BiText::new("workflows.step_sort_lines", "按行排序", "Sort Lines"),
        BiText::new("workflows.step_sort_lines_desc", "按字母与自然顺序整理多行文本列表", "Sort multi-line text alphabetically"),
        "paixu sort order lines list"),
    step_item("strip_markdown", SC::TextClean, "file-text", DT::Text, DT::Text,
        BiText::new("workflows.step_strip_markdown", "去除 Markdown 格式", "Strip Markdown"),
        BiText::new("workflows.step_strip_markdown_desc", "剥离标题、粗体、链接与代码块符号，输出纯净正文", "Remove Markdown syntax such as headings, bold, links, and fences"),
        "markdown md plain text format strip quchu"),
    step_item("normalize_punctuation", SC::TextClean, "type", DT::Text, DT::Text,
        BiText::new("workflows.step_normalize_punctuation", "规范中英标点", "Normalize Punctuation"),
        BiText::new("workflows.step_normalize_punctuation_desc", "自动整理中英文混排全半角标点与中英间距", "Standardize mixed Chinese/English punctuation and spacing"),
        "biaodian punctuation fullwidth halfwidth zhongying"),
    step_item("zh_toggle", SC::TextClean, "globe", DT::Text, DT::Text,
        BiText::new("workflows.tok_zh_convert", "简繁互转", "Simp/Trad"),
        BiText::new("workflows.step_zh_toggle_desc", "基于离线词库智能识别当前字体并自动互转简繁", "Detect Chinese script offline and toggle Simplified/Traditional"),
        "jianfan fanti jianti opencc zh_convert chinese"),
    step_item("zh_s2t", SC::TextClean, "globe", DT::Text, DT::Text,
        BiText::new("workflows.tok_zh_to_trad", "简体转繁", "To Traditional"),
        BiText::new("workflows.step_zh_s2t_desc", "强制将简体中文转换为标准繁体中文", "Convert Simplified Chinese text to Traditional Chinese"),
        "jianti fanti s2t zh_to_traditional opencc"),
    step_item("zh_t2s", SC::TextClean, "globe", DT::Text, DT::Text,
        BiText::new("workflows.tok_zh_to_simp", "繁体转简", "To Simplified"),
        BiText::new("workflows.step_zh_t2s_desc", "强制将繁体中文转换为标准简体中文", "Convert Traditional Chinese text to Simplified Chinese"),
        "fanti jianti t2s zh_to_simplified opencc"),
    step_item("to_uppercase", SC::TextClean, "type", DT::Text, DT::Text,
        BiText::new("workflows.tok_to_uppercase", "转大写", "UPPERCASE"),
        BiText::new("workflows.step_to_uppercase_desc", "将英文字母全部转换为大写形式", "Convert all ASCII letters to uppercase"),
        "daxie upper uppercase caps"),
    step_item("to_lowercase", SC::TextClean, "type", DT::Text, DT::Text,
        BiText::new("workflows.tok_to_lowercase", "转小写", "lowercase"),
        BiText::new("workflows.step_to_lowercase_desc", "将英文字母全部转换为小写形式", "Convert all ASCII letters to lowercase"),
        "xiaoxie lower lowercase"),
    step_item("word_count", SC::TextClean, "list-ordered", DT::Text, DT::Text,
        BiText::new("workflows.step_word_count", "统计字数行数", "Word & Line Count"),
        BiText::new("workflows.step_word_count_desc", "统计文本字符数、词数、行数与字节长度摘要", "Summarize characters, words, lines, and byte length"),
        "zishu hangshu tongji count length stats"),
    step_item("regex_replace", SC::TextClean, "sliders-horizontal", DT::Text, DT::Text,
        BiText::new("workflows.step_regex_replace", "正则查找替换", "Regex Replace"),
        BiText::new("workflows.step_regex_replace_desc", "使用正则表达式批量匹配并替换为目标格式", "Find and replace text patterns using regular expressions"),
        "zhengze tihuan regex regexp replace pattern match"),
    step_item("wrap_template", SC::TextClean, "layers", DT::Text, DT::Text,
        BiText::new("workflows.step_wrap_template", "模板包裹拼接", "Wrap Template"),
        BiText::new("workflows.step_wrap_template_desc", "为文本套用前缀/后缀或 {{text}} 自定义输出模板", "Wrap text with prefix/suffix or a {{text}} template"),
        "moban baoguo pinjie wrap template prefix suffix quote"),
    // ── 开发编码 (DevCode, 13 项) ────────────────────────────────────────────
    step_item("to_camel_case", SC::DevCode, "code", DT::Text, DT::Text,
        BiText::new("workflows.step_to_camel_case", "转小驼峰 camelCase", "camelCase"),
        BiText::new("workflows.step_to_camel_case_desc", "按行将标识符转为小驼峰命名（如 myVarName）", "Convert identifiers per line into camelCase"),
        "tuofeng camel case naming var"),
    step_item("to_snake_case", SC::DevCode, "code", DT::Text, DT::Text,
        BiText::new("workflows.step_to_snake_case", "转下划线 snake_case", "snake_case"),
        BiText::new("workflows.step_to_snake_case_desc", "按行将标识符转为下划线命名（如 my_var_name）", "Convert identifiers per line into snake_case"),
        "xiahuaxian snake case underscore naming"),
    step_item("to_pascal_case", SC::DevCode, "code", DT::Text, DT::Text,
        BiText::new("workflows.step_to_pascal_case", "转大驼峰 PascalCase", "PascalCase"),
        BiText::new("workflows.step_to_pascal_case_desc", "按行将标识符转为大驼峰类名（如 MyClassName）", "Convert identifiers per line into PascalCase"),
        "datuofeng pascal case class struct naming"),
    step_item("to_kebab_case", SC::DevCode, "code", DT::Text, DT::Text,
        BiText::new("workflows.step_to_kebab_case", "转短横线 kebab-case", "kebab-case"),
        BiText::new("workflows.step_to_kebab_case_desc", "按行将标识符转为短横线命名（如 my-css-class）", "Convert identifiers per line into kebab-case"),
        "duanhengxian kebab dash css slug naming"),
    step_item("to_constant_case", SC::DevCode, "code", DT::Text, DT::Text,
        BiText::new("workflows.step_to_constant_case", "转常量 CONSTANT_CASE", "CONSTANT_CASE"),
        BiText::new("workflows.step_to_constant_case_desc", "按行将标识符转为全大写常量（如 MAX_RETRY_COUNT）", "Convert identifiers per line into CONSTANT_CASE"),
        "changliang constant screaming macro env naming"),
    step_item("json_format", SC::DevCode, "code-2", DT::Text, DT::Text,
        BiText::new("workflows.step_json_format", "JSON 美化缩进", "Format JSON"),
        BiText::new("workflows.step_json_format_desc", "解析并美化 JSON 结构，输出清晰缩进格式", "Parse and pretty-print JSON with clean indentation"),
        "json geshihua meihua pretty beautify indent"),
    step_item("json_minify", SC::DevCode, "code-2", DT::Text, DT::Text,
        BiText::new("workflows.step_json_minify", "JSON 压缩单行", "Minify JSON"),
        BiText::new("workflows.step_json_minify_desc", "剔除 JSON 多余空白与换行，压缩为紧凑单行", "Remove extra whitespace and compact JSON to one line"),
        "json yasuo compact minify singleline"),
    step_item("url_encode", SC::DevCode, "link", DT::Text, DT::Text,
        BiText::new("workflows.tok_url_encode", "URL 编码", "URL Encode"),
        BiText::new("workflows.step_url_encode_desc", "对中文与特殊字符执行 UTF-8 百分号编码", "Percent-encode UTF-8 text for URL query strings"),
        "url bianma encode percent uri"),
    step_item("url_decode", SC::DevCode, "link-2", DT::Text, DT::Text,
        BiText::new("workflows.tok_url_decode", "URL 解码", "URL Decode"),
        BiText::new("workflows.step_url_decode_desc", "将 URL 中的 %XX 百分号编码还原为可读文本", "Decode percent-encoded URL strings back to UTF-8 text"),
        "url jiema decode unescape uri"),
    step_item("base64_encode", SC::DevCode, "binary", DT::Text, DT::Text,
        BiText::new("workflows.tok_base64_encode", "Base64 编码", "Base64 Encode"),
        BiText::new("workflows.step_base64_encode_desc", "将 UTF-8 文本编码为标准 Base64 字符串", "Encode UTF-8 text into standard Base64"),
        "base64 b64 bianma encode"),
    step_item("base64_decode", SC::DevCode, "binary", DT::Text, DT::Text,
        BiText::new("workflows.tok_base64_decode", "Base64 解码", "Base64 Decode"),
        BiText::new("workflows.step_base64_decode_desc", "将 Base64 密文还原为原始 UTF-8 文本", "Decode Base64 payload back into UTF-8 text"),
        "base64 b64 jiema decode"),
    step_item("extract_urls", SC::DevCode, "external-link", DT::Text, DT::Text,
        BiText::new("workflows.tok_extract_urls", "提取网址", "Extract URLs"),
        BiText::new("workflows.step_extract_urls_desc", "从大段文字中自动抽取全部 HTTP/HTTPS 链接", "Extract all HTTP/HTTPS links from text"),
        "wangzhi lianjie tiqu url link http https"),
    step_item("timestamp_convert", SC::DevCode, "clock", DT::Text, DT::Text,
        BiText::new("workflows.step_timestamp_convert", "时间戳日期互转", "Timestamp Convert"),
        BiText::new("workflows.step_timestamp_convert_desc", "在 Unix 秒/毫秒时间戳与标准日期时间之间智能互转", "Convert between Unix timestamps and formatted date/time"),
        "shijianchuo riqi unix epoch timestamp date time"),
    // ── 视觉识图 (Vision, 6 项) ──────────────────────────────────────────────
    step_item("ocr_extract", SC::Vision, "scan-text", DT::Image, DT::Text,
        BiText::new("workflows.tok_ocr", "离线识字", "Offline OCR"),
        BiText::new("workflows.step_ocr_extract_desc", "内置高精度离线引擎提取图像文字，输出纯文本供下游继续加工", "Extract text offline from an image for downstream steps"),
        "shizi ocr text extract scan image tupian wenzi"),
    step_item("ocr_vlm", SC::Vision, "sparkles", DT::Image, DT::Text,
        BiText::new("workflows.step_ocr_vlm", "AI 视觉识图", "Vision AI OCR"),
        BiText::new("workflows.step_ocr_vlm_desc", "调用多模态视觉模型识别公式、复杂表格与手写体", "Use a vision LLM to recognize formulas, tables, and handwriting"),
        "ai vlm vision ocr gongshi biaoge shitu"),
    step_item("image_translate", SC::Vision, "globe", DT::Image, DT::Image,
        BiText::new("workflows.step_image_translate", "原位译图", "Image Translate"),
        BiText::new("workflows.step_image_translate_desc", "识别画面外语并原地排版渲染译文，输出译后图像", "Translate text inside an image and render it back in place"),
        "yitu fanyi image translate overlay tupian"),
    step_item("qr_decode", SC::Vision, "grid-2x2", DT::Image, DT::Text,
        BiText::new("workflows.step_qr_decode", "识别二维码", "Decode QR Code"),
        BiText::new("workflows.step_qr_decode_desc", "离线解析画面中的二维码或条形码内容并输出文本", "Decode QR codes or barcodes from an image into text"),
        "erweima tiaoma qr barcode scan decode"),
    step_item("image_copy", SC::Vision, "copy", DT::Image, DT::Image,
        BiText::new("workflows.step_image_copy", "复制图像", "Copy Image"),
        BiText::new("workflows.step_image_copy_desc", "将当前图像同步写入系统剪贴板并透传给后续步骤", "Copy current image to clipboard and pass it downstream"),
        "fuzhi tupian copy image clipboard"),
    step_item("image_save", SC::Vision, "download", DT::Image, DT::Image,
        BiText::new("workflows.step_image_save", "保存图像", "Save Image"),
        BiText::new("workflows.step_image_save_desc", "将当前图像自动归档保存至默认截图目录并继续透传", "Save current image to the capture folder and pass it downstream"),
        "baocun tupian save image png file"),
    // ── 文件处理 (Files, 4 项) ───────────────────────────────────────────────
    step_item("file_extract_paths", SC::Files, "folder", DT::Files, DT::Text,
        BiText::new("workflows.step_file_extract_paths", "提取完整路径", "Extract Full Paths"),
        BiText::new("workflows.step_file_extract_paths_desc", "将选中文件列表转为逐行绝对路径文本", "Extract absolute file paths one per line"),
        "lujing wenjian path file full absolute"),
    step_item("file_extract_names", SC::Files, "file", DT::Files, DT::Text,
        BiText::new("workflows.step_file_extract_names", "提取文件名", "Extract File Names"),
        BiText::new("workflows.step_file_extract_names_desc", "仅提取选中文件的文件名列表（不含目录前缀）", "Extract file names without parent directory prefixes"),
        "wenjianming filename basename name file"),
    step_item("file_sha256", SC::Files, "shield-check", DT::Files, DT::Text,
        BiText::new("workflows.step_file_sha256", "计算 SHA-256", "Compute SHA-256"),
        BiText::new("workflows.step_file_sha256_desc", "离线校验并输出选中文件的 SHA-256 哈希摘要", "Compute SHA-256 checksums for selected files"),
        "sha256 hash checksum jiaoyan wenjian digest"),
    step_item("file_md5", SC::Files, "shield", DT::Files, DT::Text,
        BiText::new("workflows.step_file_md5", "计算 MD5", "Compute MD5"),
        BiText::new("workflows.step_file_md5_desc", "快速计算并输出选中文件的 MD5 校验值", "Compute MD5 checksums for selected files"),
        "md5 hash checksum jiaoyan wenjian digest"),
    // ── 翻译脚本 (AiScript, 3 项) ────────────────────────────────────────────
    step_item("translate", SC::AiScript, "globe", DT::Text, DT::Text,
        BiText::new("workflows.tok_translate", "智能翻译", "Translate"),
        BiText::new("workflows.step_translate_desc", "自动识别语种并按当前翻译引擎配置完成双语互译", "Detect language and translate with your configured engine"),
        "fanyi translate ai bilingual english chinese"),
    step_item("lua_inline", SC::AiScript, "code", DT::Any, DT::Text,
        BiText::new("workflows.step_lua_inline", "内联 Lua 脚本", "Inline Lua Script"),
        BiText::new("workflows.step_lua_inline_desc", "使用内置 Lua 5.5 沙箱编排任意自定义文本与上下文处理逻辑", "Run custom Lua 5.5 logic with input and ctx inside the built-in sandbox"),
        "lua jiaoben script inline custom automation"),
    step_item("external_script", SC::AiScript, "terminal", DT::Any, DT::Text,
        BiText::new("workflows.step_external_script", "外部脚本", "External Script"),
        BiText::new("workflows.step_external_script_desc", "通过 UTF-8 静默管道调用 PowerShell / Python / Node.js / AutoHotkey", "Invoke PowerShell, Python, Node.js, or AutoHotkey via UTF-8 pipe"),
        "waibu jiaoben external script pwsh python node ahk cli"),
];

/// 全部 10 项完成输出单一事实源目录
pub(super) const OUTPUT_CATALOG: &[OutputCatalogItem] = &[
    out_item("copy_clipboard", "copy",
        BiText::new("workflows.tok_copy_clipboard", "写入剪贴板", "Copy to Clipboard"),
        BiText::new("workflows.out_copy_desc", "静默复制最终文本或图像到剪贴板", "Copy final text or image to clipboard"),
        true, true, false),
    out_item("replace_inplace", "text-cursor-input",
        BiText::new("workflows.tok_replace_inplace", "原位替换", "Replace In-Place"),
        BiText::new("workflows.out_replace_desc", "直接覆盖当前光标选中文本（只读区自动弹出预览）", "Replace selected text in place (falls back to popup on read-only views)"),
        true, false, false),
    out_item("popup_translate", "message-square-text",
        BiText::new("workflows.tok_popup_translate", "弹出译文卡", "Translate Popup"),
        BiText::new("workflows.out_popup_desc", "在光标旁弹出轻量双语对照卡，不打断当前窗口", "Show a lightweight translation popup near the cursor"),
        true, false, false),
    out_item("open_translator", "external-link",
        BiText::new("workflows.out_open_translator", "打开独立翻译窗", "Open Translator"),
        BiText::new("workflows.out_open_translator_desc", "将结果送入独立翻译工作台进行深度对照与朗读", "Send result into the standalone Translator window"),
        true, false, false),
    out_item("pin_clipboard", "pin",
        BiText::new("workflows.tok_pin_clipboard", "桌面贴图", "Pin to Screen"),
        BiText::new("workflows.out_pin_desc", "将图像或文本固定悬浮在桌面顶层，方便随时对照", "Pin image or text floating above other windows"),
        true, true, false),
    out_item("save_file", "download",
        BiText::new("workflows.out_save_file", "保存到文件", "Save to File"),
        BiText::new("workflows.out_save_file_desc", "将输出图像或文本保存为本地文件", "Save resulting image or text to a local file"),
        true, true, false),
    out_item("send_to_todo", "square-check",
        BiText::new("workflows.tok_send_to_todo", "加入待办", "Add to To Do"),
        BiText::new("workflows.out_todo_desc", "一键追加至 Tools3000 待办「我的一天」", "Add straight to Tools3000 To Do (My Day)"),
        true, false, false),
    out_item("web_search", "search",
        BiText::new("workflows.tok_web_search", "网页搜索", "Web Search"),
        BiText::new("workflows.out_web_search_desc", "在默认浏览器中直接检索当前文本结果", "Search the resulting text in your default browser"),
        true, false, false),
    out_item("toast", "bell",
        BiText::new("workflows.tok_toast", "轻提示展示", "Show Toast"),
        BiText::new("workflows.out_toast_desc", "以非侵入桌面轻提示即时反馈处理结果", "Show the result in a brief desktop toast"),
        true, true, true),
    out_item("silent", "eye-off",
        BiText::new("workflows.out_silent", "静默完成", "Finish Silently"),
        BiText::new("workflows.out_silent_desc", "执行完毕后不额外弹窗，保持界面零打扰", "Complete silently with no extra popup"),
        true, true, true),
];

/// 顶部 6 套开箱即用一键场景模板配方（100% 强类型合法）
pub(super) const WORKFLOW_TEMPLATES: &[WorkflowTemplate] = &[
    WorkflowTemplate {
        id: "tpl_ocr_clean_copy",
        icon: "scan-text",
        name: BiText::new("workflows.tpl_ocr_clean_copy", "框选识字并净化复制", "Region OCR, Clean & Copy"),
        summary: BiText::new("workflows.tpl_ocr_clean_copy_desc", "透明直框选区后离线识字、合并断行并写入剪贴板（默认推荐 Alt + 右键拖拽）", "Transparent drag OCR, clean wraps, and copy (Alt + Right Drag)"),
        input_source: "region_capture",
        steps: &["ocr_extract", "clean_newlines"],
        output_action: "copy_clipboard",
        mouse_drag_trigger: "alt+right",
    },
    WorkflowTemplate {
        id: "tpl_image_translate",
        icon: "camera",
        name: BiText::new("workflows.tpl_image_translate", "框选一步原位译图", "Region Image Translate"),
        summary: BiText::new("workflows.tpl_image_translate_desc", "框选屏幕外语画面原地译图，并贴图悬浮对照阅读", "Drag over foreign screen content to translate in place and pin to screen"),
        input_source: "region_capture",
        steps: &["image_translate"],
        output_action: "pin_clipboard",
        mouse_drag_trigger: "",
    },
    WorkflowTemplate {
        id: "tpl_capture_pin",
        icon: "pin",
        name: BiText::new("workflows.tpl_capture_pin", "框选识图直接贴图", "Region Capture to Pin"),
        summary: BiText::new("workflows.tpl_capture_pin_desc", "零中间步骤直通桌面贴图，框完即浮在窗口顶层", "Direct pass-through region capture straight to a floating desktop pin"),
        input_source: "region_capture",
        steps: &[],
        output_action: "pin_clipboard",
        mouse_drag_trigger: "",
    },
    WorkflowTemplate {
        id: "tpl_select_translate_replace",
        icon: "globe",
        name: BiText::new("workflows.tpl_select_translate_replace", "划词净化并翻译替换", "Trim, Translate & Replace"),
        summary: BiText::new("workflows.tpl_select_translate_replace_desc", "选中文本去首尾空格后智能翻译，并静默原位替换", "Trim selected text, translate it, and replace silently in place"),
        input_source: "selected_text",
        steps: &["trim_text", "translate"],
        output_action: "replace_inplace",
        mouse_drag_trigger: "",
    },
    WorkflowTemplate {
        id: "tpl_json_format_copy",
        icon: "code-2",
        name: BiText::new("workflows.tpl_json_format_copy", "JSON 格式化并复制", "Format JSON & Copy"),
        summary: BiText::new("workflows.tpl_json_format_copy_desc", "一键美化选中压缩 JSON 并直接写入剪贴板", "Pretty-print selected JSON and copy straight to clipboard"),
        input_source: "selected_text",
        steps: &["json_format"],
        output_action: "copy_clipboard",
        mouse_drag_trigger: "",
    },
    WorkflowTemplate {
        id: "tpl_files_extract_paths",
        icon: "folder",
        name: BiText::new("workflows.tpl_files_extract_paths", "选中文件提取完整路径", "Extract Selected File Paths"),
        summary: BiText::new("workflows.tpl_files_extract_paths_desc", "将资源管理器选中文件批量提取绝对路径并复制", "Extract full file paths from selected Explorer items and copy"),
        input_source: "selected_files",
        steps: &["file_extract_paths"],
        output_action: "copy_clipboard",
        mouse_drag_trigger: "",
    },
];

/// 修饰键 + 鼠标透明直框触发选项（领域九·第二步，对应 C++ `mouseDragTrigger`）
pub(super) const MOUSE_DRAG_TRIGGER_OPTIONS: &[MouseDragTriggerOption] = &[
    MouseDragTriggerOption {
        id: "",
        title: BiText::new("workflows.drag_opt_none", "未启用", "Disabled"),
        badge: BiText::new("workflows.drag_opt_none", "未启用", "Disabled"),
        recommended: false,
    },
    MouseDragTriggerOption {
        id: "alt+right",
        title: BiText::new("workflows.drag_opt_alt_right", "Alt + 右键拖拽（推荐）", "Alt + Right Drag (Recommended)"),
        badge: BiText::new("workflows.drag_badge_alt_right", "Alt + 右键拖拽", "Alt + Right Drag"),
        recommended: true,
    },
    MouseDragTriggerOption {
        id: "ctrl+right",
        title: BiText::new("workflows.drag_opt_ctrl_right", "Ctrl + 右键拖拽", "Ctrl + Right Drag"),
        badge: BiText::new("workflows.drag_opt_ctrl_right", "Ctrl + 右键拖拽", "Ctrl + Right Drag"),
        recommended: false,
    },
    MouseDragTriggerOption {
        id: "shift+right",
        title: BiText::new("workflows.drag_opt_shift_right", "Shift + 右键拖拽", "Shift + Right Drag"),
        badge: BiText::new("workflows.drag_opt_shift_right", "Shift + 右键拖拽", "Shift + Right Drag"),
        recommended: false,
    },
    MouseDragTriggerOption {
        id: "ctrl+alt+left",
        title: BiText::new("workflows.drag_opt_ctrl_alt_left", "Ctrl + Alt + 左键拖拽", "Ctrl + Alt + Left Drag"),
        badge: BiText::new("workflows.drag_opt_ctrl_alt_left", "Ctrl + Alt + 左键拖拽", "Ctrl + Alt + Left Drag"),
        recommended: false,
    },
    MouseDragTriggerOption {
        id: "x1",
        title: BiText::new("workflows.drag_opt_x1", "侧键 X1 拖拽", "Side Button X1 Drag"),
        badge: BiText::new("workflows.drag_opt_x1", "侧键 X1 拖拽", "Side Button X1 Drag"),
        recommended: false,
    },
    MouseDragTriggerOption {
        id: "x2",
        title: BiText::new("workflows.drag_opt_x2", "侧键 X2 拖拽", "Side Button X2 Drag"),
        badge: BiText::new("workflows.drag_opt_x2", "侧键 X2 拖拽", "Side Button X2 Drag"),
        recommended: false,
    },
];

// ═════════════════════════════════════════════════════════════════════════════
// 纯函数强类型推导、兼容性校验、推荐排序与搜索匹配引擎
// ═════════════════════════════════════════════════════════════════════════════

/// 将历史旧步骤别名规范化为标准步骤 ID（保持老配置与预设 100% 向后兼容）
pub(super) fn canonical_step_id(step_id: &str) -> &str {
    match step_id.trim() {
        "ocr" => "ocr_extract",
        "zh_convert" => "zh_toggle",
        "zh_to_traditional" => "zh_s2t",
        "zh_to_simplified" => "zh_t2s",
        other => other,
    }
}

pub(super) fn find_step_meta(step_id: &str) -> Option<&'static StepCatalogItem> {
    let canon = canonical_step_id(step_id);
    STEP_CATALOG.iter().find(|it| it.id == canon)
}

pub(super) fn find_output_meta(output_id: &str) -> Option<&'static OutputCatalogItem> {
    let key = output_id.trim();
    OUTPUT_CATALOG.iter().find(|it| it.id == key)
}

pub(super) fn find_mouse_drag_option(trigger_id: &str) -> Option<&'static MouseDragTriggerOption> {
    let key = trigger_id.trim().to_ascii_lowercase();
    MOUSE_DRAG_TRIGGER_OPTIONS
        .iter()
        .find(|opt| !opt.id.is_empty() && opt.id == key)
}

pub(super) fn input_source_output_type(input_source: &str) -> WorkflowDataType {
    match input_source.trim() {
        "selected_text" => WorkflowDataType::Text,
        "selected_files" => WorkflowDataType::Files,
        "region_capture" => WorkflowDataType::Image,
        "clipboard" | "smart_auto" => WorkflowDataType::Any,
        _ => WorkflowDataType::Any,
    }
}

pub(super) fn step_io_types(step_id: &str) -> (WorkflowDataType, WorkflowDataType) {
    let trimmed = step_id.trim();
    if let Some(meta) = find_step_meta(trimmed) {
        return (meta.input_type, meta.output_type);
    }
    if trimmed.starts_with("lua:") {
        return (WorkflowDataType::Any, WorkflowDataType::Text);
    }
    (WorkflowDataType::Text, WorkflowDataType::Text)
}

pub(super) fn compute_pipeline_type_at(
    input_source: &str,
    steps: &[String],
    index: usize,
) -> WorkflowDataType {
    let mut cur = input_source_output_type(input_source);
    let limit = index.min(steps.len());
    for step in &steps[..limit] {
        cur = step_io_types(step).1;
    }
    cur
}

pub(super) fn is_step_compatible(upstream_type: WorkflowDataType, step_id: &str) -> bool {
    WorkflowDataType::accepts(step_io_types(step_id).0, upstream_type)
}

pub(super) fn is_output_compatible(final_type: WorkflowDataType, output_id: &str) -> bool {
    let Some(meta) = find_output_meta(output_id) else {
        return true;
    };
    match final_type {
        WorkflowDataType::Any => true,
        WorkflowDataType::Text => meta.supports_text,
        WorkflowDataType::Image => meta.supports_image,
        WorkflowDataType::Files => meta.supports_files,
    }
}

pub(super) fn default_compatible_output(final_type: WorkflowDataType) -> &'static str {
    match final_type {
        WorkflowDataType::Image => "pin_clipboard",
        WorkflowDataType::Files => "toast",
        WorkflowDataType::Text | WorkflowDataType::Any => "copy_clipboard",
    }
}

pub(super) fn recommended_step_ids(upstream_type: WorkflowDataType) -> &'static [&'static str] {
    match upstream_type {
        WorkflowDataType::Image => &[
            "ocr_extract", "ocr_vlm", "image_translate", "qr_decode", "image_copy", "image_save",
        ],
        WorkflowDataType::Files => &[
            "file_extract_paths", "file_extract_names", "file_sha256", "file_md5", "lua_inline", "external_script",
        ],
        WorkflowDataType::Text => &[
            "clean_newlines", "trim_text", "translate", "zh_toggle", "json_format", "regex_replace", "to_snake_case", "lua_inline",
        ],
        WorkflowDataType::Any => &[
            "clean_newlines", "trim_text", "translate", "ocr_extract", "json_format", "file_extract_paths", "regex_replace", "lua_inline",
        ],
    }
}

pub(super) fn step_matches_query(item: &StepCatalogItem, raw_query: &str) -> bool {
    let q = raw_query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    let haystack = format!(
        "{} {} {} {} {} {} {} {}",
        item.id.to_ascii_lowercase(),
        item.title.zh.to_lowercase(),
        item.title.en.to_ascii_lowercase(),
        item.hint.zh.to_lowercase(),
        item.hint.en.to_ascii_lowercase(),
        item.title.resolve().to_lowercase(),
        item.hint.resolve().to_lowercase(),
        item.keywords.to_ascii_lowercase(),
    );
    q.split_whitespace().all(|tok| haystack.contains(tok))
}

pub(super) fn query_picker_steps(
    category: StepCategory,
    upstream_type: WorkflowDataType,
    raw_query: &str,
    show_all: bool,
) -> (Vec<(&'static StepCatalogItem, bool)>, usize) {
    let trimmed_q = raw_query.trim();
    let candidates: Vec<&'static StepCatalogItem> = if !trimmed_q.is_empty() {
        STEP_CATALOG.iter().filter(|it| step_matches_query(it, trimmed_q)).collect()
    } else if category == StepCategory::Recommended {
        recommended_step_ids(upstream_type)
            .iter()
            .filter_map(|id| find_step_meta(id))
            .collect()
    } else {
        STEP_CATALOG.iter().filter(|it| it.category == category).collect()
    };

    let mut compatible_rows = Vec::new();
    let mut incompatible_rows = Vec::new();
    for item in candidates {
        if is_step_compatible(upstream_type, item.id) {
            compatible_rows.push((item, true));
        } else {
            incompatible_rows.push((item, false));
        }
    }
    let hidden_count = if show_all { 0 } else { incompatible_rows.len() };
    if show_all {
        compatible_rows.extend(incompatible_rows);
    }
    (compatible_rows, hidden_count)
}

pub(super) fn workflow_token_label(tok: &str) -> Option<String> {
    let trimmed = tok.trim();
    if let Some(step) = find_step_meta(trimmed) {
        return Some(step.title.resolve());
    }
    if let Some(out) = find_output_meta(trimmed) {
        return Some(out.title.resolve());
    }
    if let Some(lua_name) = trimmed.strip_prefix("lua:").filter(|s| !s.is_empty()) {
        return Some(format!("Lua: {lua_name}"));
    }
    // 兜底兼容历史脚本步骤表，确保与 workflows_script.rs 零符号断层且零 dead_code 警告
    if !matches!(
        trimmed,
        "selected_text" | "selected_files" | "clipboard" | "region_capture" | "smart_auto" | ""
    ) {
        if let Some((_, lbl)) = super::workflows_script::wf_all_step_options()
            .into_iter()
            .find(|(k, _)| *k == trimmed)
        {
            return Some(lbl);
        }
    }
    None
}

pub(super) fn step_has_inline_params(step_id: &str) -> bool {
    matches!(
        canonical_step_id(step_id),
        "regex_replace" | "wrap_template" | "lua_inline" | "external_script"
    )
}

pub(super) fn is_capture_workflow(input_source: &str, steps: &[String]) -> bool {
    input_source.trim() == "region_capture"
        || steps.iter().any(|s| {
            matches!(
                canonical_step_id(s),
                "ocr_extract" | "ocr_vlm" | "image_translate" | "qr_decode" | "image_copy" | "image_save"
            )
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickerMode {
    Closed,
    Append,
    Replace(usize),
}

impl PickerMode {
    pub(super) fn parse(raw: &str) -> Self {
        match raw.trim() {
            "append" => Self::Append,
            s => s
                .strip_prefix("replace:")
                .and_then(|n| n.parse::<usize>().ok())
                .map(Self::Replace)
                .unwrap_or(Self::Closed),
        }
    }

    pub(super) fn encode(self) -> String {
        match self {
            Self::Closed => String::new(),
            Self::Append => "append".to_string(),
            Self::Replace(idx) => format!("replace:{idx}"),
        }
    }
}

fn fmt_tpl(tmpl: &str, args: &[(&str, &str)]) -> String {
    tools3000_settings_model::i18n::format_interpolated(tmpl, args, is_rtl())
}

fn render_io_type_badge(
    in_ty: WorkflowDataType,
    out_ty: WorkflowDataType,
    is_compatible: bool,
    pal: GpuiPalette,
) -> Div {
    let arrow = if is_rtl() { "arrow-left" } else { "arrow-right" };
    let border_col = if is_compatible { pal.border_hairline } else { pal.warning };
    let text_col = if is_compatible { pal.text_muted } else { pal.warning };
    h_dir()
        .flex_shrink_0()
        .px(px(8.0))
        .py(px(1.5))
        .gap(px(3.5))
        .items_center()
        .rounded(px(999.0))
        .bg(pal.control_track)
        .border_1()
        .border_color(border_col)
        .child(div().size(px(5.0)).rounded_full().flex_shrink_0().bg(in_ty.dot_color(pal)))
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(text_col)
                .whitespace_nowrap()
                .child(in_ty.short_label()),
        )
        .child(lucide_svg(arrow, 10.5).text_color(text_col))
        .child(div().size(px(5.0)).rounded_full().flex_shrink_0().bg(out_ty.dot_color(pal)))
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if is_compatible { pal.text_secondary } else { pal.warning })
                .whitespace_nowrap()
                .child(out_ty.short_label()),
        )
}

fn render_single_type_pill(prefix: SharedString, ty: WorkflowDataType, pal: GpuiPalette) -> Div {
    h_dir()
        .flex_shrink_0()
        .px(px(8.5))
        .py(px(2.0))
        .gap(px(5.0))
        .items_center()
        .rounded(px(999.0))
        .bg(pal.control_track)
        .border_1()
        .border_color(pal.border_hairline)
        .child(div().size(px(6.0)).rounded_full().flex_shrink_0().bg(ty.dot_color(pal)))
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_muted)
                .whitespace_nowrap()
                .child(prefix),
        )
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text_primary)
                .whitespace_nowrap()
                .child(ty.full_label()),
        )
}

fn render_regex_inline_params(
    pat_inp: &Entity<InputState>,
    rep_inp: &Entity<InputState>,
    is_narrow: bool,
    pal: GpuiPalette,
) -> AnyElement {
    let lbl_pat = i18n::t_or("workflows.param_regex_pattern", "查找正则 (stepPattern)", "Regex Pattern");
    let lbl_rep = i18n::t_or("workflows.param_regex_replacement", "替换为 (stepReplacement)", "Replacement");
    let field = |label: SharedString, inp: &Entity<InputState>| {
        v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_secondary)
                    .child(label),
            )
            .child(
                div()
                    .w_full()
                    .font_family(cached_mono_font_family())
                    .child(t3k_input(inp, BTN_H_STANDARD).cleanable(true)),
            )
    };
    div()
        .w_full()
        .pt(px(8.0))
        .border_t_1()
        .border_color(pal.border_hairline)
        .flex()
        .when(is_narrow, |d| d.flex_col())
        .when(!is_narrow, |d| d.flex_row_dir())
        .gap(px(8.0))
        .child(field(lbl_pat, pat_inp))
        .child(field(lbl_rep, rep_inp))
        .into_any_element()
}

fn render_wrap_inline_params(
    pat_inp: &Entity<InputState>,
    rep_inp: &Entity<InputState>,
    is_narrow: bool,
    pal: GpuiPalette,
    cx: &mut Context<SettingsAppView>,
) -> AnyElement {
    let (p_q, r_q) = (pat_inp.clone(), rep_inp.clone());
    let (p_c, r_c) = (pat_inp.clone(), rep_inp.clone());
    let hint = i18n::t_or("workflows.param_wrap_hint", "填写前缀与后缀，或在前栏使用 {{text}} 占位模板", "Set prefix & suffix, or use a {{text}} template in the first box");
    let lbl_quote = i18n::t_or("workflows.wrap_preset_quote", "引用格式", "Quote");
    let lbl_code = i18n::t_or("workflows.wrap_preset_code", "代码块", "Code Fence");
    v_flex()
        .w_full()
        .pt(px(8.0))
        .border_t_1()
        .border_color(pal.border_hairline)
        .gap(px(6.0))
        .child(
            h_dir()
                .w_full()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(hint),
                )
                .child(
                    h_dir()
                        .gap(px(5.0))
                        .items_center()
                        .child(
                            std_button("wf-wrap-tpl-quote", lbl_quote, BTN_H_COMPACT)
                                .ghost()
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    p_q.update(cx, |s, cx| s.set_value("> {{text}}".to_string(), window, cx));
                                    r_q.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                                    cx.notify();
                                })),
                        )
                        .child(
                            std_button("wf-wrap-tpl-code", lbl_code, BTN_H_COMPACT)
                                .ghost()
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    p_c.update(cx, |s, cx| s.set_value("```\n".to_string(), window, cx));
                                    r_c.update(cx, |s, cx| s.set_value("\n```".to_string(), window, cx));
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .w_full()
                .when(is_narrow, |d| d.flex_col())
                .when(!is_narrow, |d| d.flex_row_dir())
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().font_family(cached_mono_font_family()).child(t3k_input(pat_inp, BTN_H_STANDARD).cleanable(true)))
                .child(div().flex_1().min_w_0().font_family(cached_mono_font_family()).child(t3k_input(rep_inp, BTN_H_STANDARD).cleanable(true))),
        )
        .into_any_element()
}

impl SettingsAppView {
    pub(super) fn get_or_create_wf_input(
        &mut self,
        key: &str,
        placeholder: BiText,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(existing) = self.text_inputs.get(key) {
            return existing.clone();
        }
        let ph = placeholder.resolve_shared();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
        self.text_inputs.insert(key.to_string(), input.clone());
        input
    }

    pub(super) fn read_workflow_draft_steps(&self) -> Vec<String> {
        if let Some(arr) = self.ui_values.get("wf_draft_steps").and_then(Value::as_array) {
            arr.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(String::from)
                .collect()
        } else {
            vec![self.wf_new_step.to_string()]
        }
    }

    pub(super) fn reconcile_workflow_draft_output(&mut self) {
        let input_src = self
            .ui_strings
            .get("wf_draft_input")
            .cloned()
            .unwrap_or_else(|| self.wf_new_input.to_string());
        let steps = self.read_workflow_draft_steps();
        let cur_out = self
            .ui_strings
            .get("wf_draft_output")
            .cloned()
            .unwrap_or_else(|| self.wf_new_output.to_string());
        let final_ty = compute_pipeline_type_at(&input_src, &steps, steps.len());
        if !is_output_compatible(final_ty, &cur_out) {
            let next_out = default_compatible_output(final_ty);
            self.wf_new_output = next_out;
            self.ui_strings.insert("wf_draft_output".into(), next_out.to_string());
        }
    }

    pub(super) fn load_workflow_extended_draft(
        &mut self,
        wf: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag_trigger = wf
            .and_then(|v| v.get("mouseDragTrigger"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let pattern = wf.and_then(|v| v.get("stepPattern")).and_then(Value::as_str).unwrap_or("").to_string();
        let replacement = wf.and_then(|v| v.get("stepReplacement")).and_then(Value::as_str).unwrap_or("").to_string();
        let icon = wf
            .and_then(|v| v.get("icon"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("zap")
            .to_string();

        self.ui_strings.insert("wf_draft_mouse_drag".into(), drag_trigger);
        self.ui_strings.insert("wf_draft_icon".into(), icon);
        self.ui_strings.insert("wf_picker_mode".into(), String::new());
        self.ui_strings.insert("wf_picker_cat".into(), StepCategory::Recommended.id().to_string());
        self.ui_strings.insert("wf_picker_query".into(), String::new());
        self.ui_flags.insert("wf_picker_show_all".into(), false);

        if let Some(search_inp) = self.text_inputs.get("wf-picker-search").cloned() {
            search_inp.update(cx, |s, cx| s.set_value("", window, cx));
        }
        let pat_inp = self.get_or_create_wf_input(
            "wf-step-pattern",
            BiText::new("workflows.param_pattern_placeholder", "正则查找表达式或模板前缀（如 \\s+ 或 > {{text}}）", "Regex pattern or template prefix (e.g. \\s+ or > {{text}})"),
            window,
            cx,
        );
        pat_inp.update(cx, |s, cx| s.set_value(pattern, window, cx));
        let rep_inp = self.get_or_create_wf_input(
            "wf-step-replacement",
            BiText::new("workflows.param_replacement_placeholder", "替换为内容或模板后缀（支持 $1 捕获组）", "Replacement text or template suffix (supports $1)"),
            window,
            cx,
        );
        rep_inp.update(cx, |s, cx| s.set_value(replacement, window, cx));
    }

    pub(super) fn collect_workflow_extended_payload(
        &self,
        input_source: &str,
        cx: &Context<Self>,
    ) -> (String, String, String, String) {
        let drag_trigger = if input_source.trim() == "region_capture" {
            self.ui_strings.get("wf_draft_mouse_drag").cloned().unwrap_or_default()
        } else {
            String::new()
        };
        let step_pattern = self
            .text_inputs
            .get("wf-step-pattern")
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        let step_replacement = self
            .text_inputs
            .get("wf-step-replacement")
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        let icon = self
            .ui_strings
            .get("wf_draft_icon")
            .cloned()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "zap".to_string());
        (drag_trigger, step_pattern, step_replacement, icon)
    }

    pub(super) fn apply_workflow_template(
        &mut self,
        tpl: &'static WorkflowTemplate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ui_strings.insert("wf_draft_input".into(), tpl.input_source.to_string());
        self.wf_new_input = tpl.input_source;
        let steps_vec: Vec<String> = tpl.steps.iter().map(|s| (*s).to_string()).collect();
        if let Some(first) = tpl.steps.first().copied() {
            self.wf_new_step = first;
        }
        self.ui_values.insert("wf_draft_steps".into(), json!(steps_vec));
        self.ui_strings.insert("wf_draft_output".into(), tpl.output_action.to_string());
        self.wf_new_output = tpl.output_action;
        self.ui_strings.insert("wf_draft_mouse_drag".into(), tpl.mouse_drag_trigger.to_string());
        self.ui_strings.insert("wf_draft_icon".into(), tpl.icon.to_string());
        self.ui_strings.insert("wf_picker_mode".into(), String::new());
        self.ui_strings.insert("wf_picker_query".into(), String::new());
        self.ui_flags.insert("wf_picker_show_all".into(), false);

        for key in ["wf-picker-search", "wf-step-pattern", "wf-step-replacement"] {
            if let Some(inp) = self.text_inputs.get(key).cloned() {
                inp.update(cx, |s, cx| s.set_value("", window, cx));
            }
        }
        let tpl_name = tpl.name.resolve();
        let tpl_desc = tpl.summary.resolve();
        self.lazy_input(super::LazyInputSlot::WfName)
            .update(cx, |s, cx| s.set_value(tpl_name.clone(), window, cx));
        self.lazy_input(super::LazyInputSlot::WfDesc)
            .update(cx, |s, cx| s.set_value(tpl_desc, window, cx));
        self.load_workflow_script_draft(None, window, cx);

        let tmpl_toast = i18n::t_or_str(
            "workflows.template_applied_toast",
            "已套用模板「{{name}}」，可直接保存或按需微调步骤",
            "Applied template '{{name}}'. Save directly or customize steps.",
        );
        self.toast_text = Some((fmt_tpl(&tmpl_toast, &[("name", tpl_name.as_str())]), false));
        cx.notify();
    }

    fn render_wf_templates_bar(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> Div {
        let heading = i18n::t_or("workflows.templates_heading", "快捷模板一键填好", "Quick Start Templates");
        let hint = i18n::t_or("workflows.templates_hint", "点击即自动填入触发源、步骤链与兼容输出，再按需微调", "One click fills trigger, steps, and compatible output");
        v_flex()
            .w_full()
            .p(px(10.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.border_hairline)
            .gap(px(7.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(
                        h_dir()
                            .gap(px(5.5))
                            .items_center()
                            .child(lucide_svg("sparkles", 13.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(heading),
                            ),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(hint),
                    ),
            )
            .child(
                h_dir()
                    .w_full()
                    .gap(px(6.0))
                    .flex_wrap()
                    .items_center()
                    .children(WORKFLOW_TEMPLATES.iter().map(|tpl| {
                        let name_s = tpl.name.resolve();
                        let tip_s = tpl.summary.resolve();
                        h_dir()
                            .id(SharedString::from(format!("wf-tpl-{}", tpl.id)))
                            .h(crate::typography::spx(BTN_H_COMPACT))
                            .px(px(9.5))
                            .rounded(px(R_CONTROL))
                            .gap(px(5.5))
                            .items_center()
                            .cursor_pointer()
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                            .tooltip(move |w, cx| Tooltip::new(tip_s.clone()).build(w, cx))
                            .child(lucide_svg(tpl.icon, 12.5).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .whitespace_nowrap()
                                    .child(name_s),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.apply_workflow_template(tpl, window, cx);
                            }))
                    })),
            )
    }

    fn render_wf_picker_drawer(
        &self,
        picker_mode: PickerMode,
        picker_cat: StepCategory,
        picker_query: &str,
        picker_show_all: bool,
        draft_input: &str,
        draft_steps: &[String],
        search_inp: &Entity<InputState>,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if picker_mode == PickerMode::Closed {
            return None;
        }
        let steps_len = draft_steps.len();
        let target_idx = match picker_mode {
            PickerMode::Replace(idx) => idx.min(steps_len.saturating_sub(1)),
            _ => steps_len,
        };
        let upstream_ty = compute_pipeline_type_at(draft_input, draft_steps, target_idx);
        let (filtered_steps, hidden_count) =
            query_picker_steps(picker_cat, upstream_ty, picker_query, picker_show_all);
        let picker_title = match picker_mode {
            PickerMode::Append => {
                let n = (steps_len + 1).to_string();
                let tmpl = i18n::t_or_str("workflows.picker_title_add", "选择第 {{index}} 步处理积木", "Choose Step {{index}}");
                fmt_tpl(&tmpl, &[("index", n.as_str())])
            }
            PickerMode::Replace(idx) => {
                let n = (idx + 1).to_string();
                let tmpl = i18n::t_or_str("workflows.picker_title_replace", "更换第 {{index}} 步处理积木", "Replace Step {{index}}");
                fmt_tpl(&tmpl, &[("index", n.as_str())])
            }
            PickerMode::Closed => String::new(),
        };
        let search_active = !picker_query.trim().is_empty();
        let match_count_s = filtered_steps.len().to_string();
        let match_count_lbl = fmt_tpl(
            &i18n::t_or_str("workflows.picker_match_count", "{{count}} 项可选", "{{count}} available"),
            &[("count", match_count_s.as_str())],
        );
        let hidden_count_s = hidden_count.to_string();
        let upstream_full = upstream_ty.full_label();
        let hidden_hint_lbl = fmt_tpl(
            &i18n::t_or_str(
                "workflows.picker_hidden_incompatible",
                "已自动过滤 {{count}} 项与当前上游（{{type}}）不兼容的步骤",
                "Filtered {{count}} steps incompatible with upstream ({{type}})",
            ),
            &[("count", hidden_count_s.as_str()), ("type", upstream_full.as_str())],
        );

        let grid_el: AnyElement = if filtered_steps.is_empty() {
            let empty_hint = i18n::t_or(
                "workflows.picker_empty_hint",
                "当前筛选下暂无兼容步骤，可切换分类或点击「显示全部步骤」查看",
                "No compatible steps match this filter. Switch category or show all steps.",
            );
            let show_all_lbl = i18n::t_or("workflows.picker_show_all_btn", "显示全部步骤", "Show All Steps");
            h_dir()
                .w_full()
                .p(px(12.0))
                .rounded(px(R_CONTROL))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(pal.border_hairline)
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(empty_hint),
                )
                .when(!picker_show_all, |row| {
                    row.child(
                        std_button("wf-picker-empty-show-all", show_all_lbl, BTN_H_COMPACT)
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_flags.insert("wf_picker_show_all".into(), true);
                                cx.notify();
                            })),
                    )
                })
                .into_any_element()
        } else {
            let cols = if is_narrow { 1usize } else { 2usize };
            let needs_tmpl = i18n::t_or_str("workflows.picker_needs_type", "需 {{type}}", "Needs {{type}}");
            let mut grid = v_flex().w_full().gap(px(6.0));
            for chunk in filtered_steps.chunks(cols) {
                let mut row = h_dir().w_full().gap(px(6.0)).items_stretch();
                for &(item, compat) in chunk {
                    let step_id = item.id;
                    let exp = item.input_type.full_label();
                    let needs_lbl = fmt_tpl(&needs_tmpl, &[("type", exp.as_str())]);
                    row = row.child(
                        v_flex()
                            .id(SharedString::from(format!("wf-pick-item-{}", item.id)))
                            .flex_1()
                            .min_w_0()
                            .px(px(10.0))
                            .py(px(8.0))
                            .gap(px(3.5))
                            .rounded(px(R_CONTROL))
                            .cursor_pointer()
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(if compat { pal.border_hairline } else { pal.divider })
                            .when(!compat, |el| el.opacity(0.68))
                            .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border).opacity(1.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(lucide_svg(item.icon, 13.5).flex_shrink_0().text_color(
                                                if compat { pal.accent_text } else { pal.text_muted },
                                            ))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(item.title.resolve()),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(4.0))
                                            .items_center()
                                            .when(!compat, |r| {
                                                r.child(
                                                    div()
                                                        .px(px(7.5))
                                                        .py(px(1.5))
                                                        .rounded(px(999.0))
                                                        .bg(pal.control_track)
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .whitespace_nowrap()
                                                        .text_color(pal.warning)
                                                        .child(needs_lbl),
                                                )
                                            })
                                            .child(render_io_type_badge(item.input_type, item.output_type, compat, pal)),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(item.hint.resolve()),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let mut steps = this.read_workflow_draft_steps();
                                match picker_mode {
                                    PickerMode::Append if steps.len() < 8 => {
                                        steps.push(step_id.to_string());
                                        if steps.len() == 1 {
                                            this.wf_new_step = step_id;
                                        }
                                    }
                                    PickerMode::Replace(idx) if idx < steps.len() => {
                                        steps[idx] = step_id.to_string();
                                        if idx == 0 {
                                            this.wf_new_step = step_id;
                                        }
                                    }
                                    _ => {}
                                }
                                this.ui_values.insert("wf_draft_steps".into(), json!(steps));
                                this.reconcile_workflow_draft_output();
                                this.ui_strings.insert("wf_picker_mode".into(), String::new());
                                this.ui_strings.insert("wf_picker_query".into(), String::new());
                                if let Some(inp) = this.text_inputs.get("wf-picker-search").cloned() {
                                    inp.update(cx, |s, cx| s.set_value("", window, cx));
                                }
                                cx.notify();
                            })),
                    );
                }
                if chunk.len() < cols {
                    row = row.child(div().flex_1().min_w_0());
                }
                grid = grid.child(row);
            }
            grid.into_any_element()
        };

        let close_lbl = i18n::t_or("workflows.picker_close", "收起", "Close");
        let up_prefix = i18n::t_or("workflows.picker_upstream_prefix", "上游：", "Upstream:");
        let footer_msg = if picker_show_all {
            i18n::t_or_str("workflows.picker_showing_all_hint", "正在显示全部步骤（不兼容步骤已标注所需输入类型）", "Showing all steps (incompatible items show required input type)")
        } else {
            hidden_hint_lbl
        };
        let toggle_lbl = if picker_show_all {
            i18n::t_or("workflows.picker_only_compat_btn", "仅显示兼容", "Compatible Only")
        } else {
            i18n::t_or("workflows.picker_show_all_btn", "显示全部步骤", "Show All Steps")
        };

        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .p(px(12.0))
                .rounded(px(R_CARD))
                .bg(pal.surface_bg)
                .border_1()
                .border_color(pal.accent_border)
                .gap(px(10.0))
                .child(
                    h_dir()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .gap(px(7.0))
                                .items_center()
                                .flex_wrap()
                                .child(lucide_svg("layers", 14.0).text_color(pal.accent_text))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(picker_title),
                                )
                                .child(render_single_type_pill(up_prefix, upstream_ty, pal)),
                        )
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .items_center()
                                .child(micro_tag(match_count_lbl, false, pal))
                                .child(
                                    std_button("wf-picker-close", close_lbl, BTN_H_COMPACT)
                                        .ghost()
                                        .icon(t3k_btn_icon("x"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.ui_strings.insert("wf_picker_mode".into(), String::new());
                                            this.ui_strings.insert("wf_picker_query".into(), String::new());
                                            if let Some(inp) = this.text_inputs.get("wf-picker-search").cloned() {
                                                inp.update(cx, |s, cx| s.set_value("", window, cx));
                                            }
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .child(
                    h_dir()
                        .w_full()
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_svg("search", 14.0).text_color(pal.text_muted))
                        .child(div().flex_1().min_w_0().child(t3k_input(search_inp, BTN_H_STANDARD).cleanable(true))),
                )
                .child(
                    h_dir()
                        .w_full()
                        .gap(px(5.0))
                        .flex_wrap()
                        .items_center()
                        .children(StepCategory::ALL.iter().map(|&cat| {
                            let active = !search_active && picker_cat == cat;
                            let cat_id = cat.id().to_string();
                            h_dir()
                                .id(SharedString::from(format!("wf-pcat-{}", cat.id())))
                                .h(crate::typography::spx(BTN_H_COMPACT))
                                .px(px(9.5))
                                .rounded(px(R_CONTROL))
                                .gap(px(5.0))
                                .items_center()
                                .cursor_pointer()
                                .bg(if active { pal.control_active } else { pal.control_track })
                                .border_1()
                                .border_color(if active { pal.accent_border } else { pal.border_hairline })
                                .hover(move |s| s.bg(pal.surface_elevated))
                                .child(lucide_svg(cat.icon(), 12.5).text_color(if active {
                                    pal.accent_text
                                } else {
                                    pal.text_muted
                                }))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                        .text_color(if active { pal.text_primary } else { pal.text_secondary })
                                        .whitespace_nowrap()
                                        .child(cat.label()),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.ui_strings.insert("wf_picker_cat".into(), cat_id.clone());
                                    if !this.ui_strings.get("wf_picker_query").map(|s| s.is_empty()).unwrap_or(true) {
                                        this.ui_strings.insert("wf_picker_query".into(), String::new());
                                        if let Some(inp) = this.text_inputs.get("wf-picker-search").cloned() {
                                            inp.update(cx, |s, cx| s.set_value("", window, cx));
                                        }
                                    }
                                    cx.notify();
                                }))
                        })),
                )
                .child(grid_el)
                .when(hidden_count > 0 || picker_show_all, |box_c| {
                    box_c.child(
                        h_dir()
                            .w_full()
                            .pt(px(4.0))
                            .border_t_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(footer_msg),
                            )
                            .child(
                                std_button("wf-picker-toggle-all", toggle_lbl, BTN_H_COMPACT)
                                    .ghost()
                                    .icon(t3k_btn_icon("list-filter"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui_flags.insert("wf_picker_show_all".into(), !picker_show_all);
                                        cx.notify();
                                    })),
                            ),
                    )
                })
                .into_any_element(),
        )
    }

    fn render_wf_drag_trigger_box(
        &self,
        draft_mouse_drag: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let heading = i18n::t_or(
            "workflows.drag_trigger_heading",
            "4. 修饰键 + 鼠标透明直框触发（无暗罩闪动）",
            "4. Modifier + Transparent Mouse Drag Trigger (No Dim Overlay)",
        );
        let tag = i18n::t_or("workflows.drag_trigger_tag", "免切全屏暗罩 · 松手即执行", "No Dim Flash · Runs on Release");
        let desc = i18n::t_or(
            "workflows.drag_trigger_desc",
            "按住组合键并拖拽鼠标即可在桌面直接拉出透明选框，松开鼠标瞬间执行本动作流",
            "Hold the selected trigger and drag directly on screen to draw a transparent box; releases straight into this workflow",
        );
        v_flex()
            .w_full()
            .p(px(11.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(if !draft_mouse_drag.is_empty() { pal.accent_border } else { pal.border_hairline })
            .gap(px(8.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(lucide_svg("crosshair", 14.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(heading),
                            ),
                    )
                    .child(micro_tag(tag, !draft_mouse_drag.is_empty(), pal)),
            )
            .child(
                div()
                    .w_full()
                    .text_start_dir()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_muted)
                    .child(desc),
            )
            .child(
                h_dir()
                    .w_full()
                    .gap(px(5.5))
                    .flex_wrap()
                    .items_center()
                    .children(MOUSE_DRAG_TRIGGER_OPTIONS.iter().map(|opt| {
                        let opt_id = opt.id;
                        let active = draft_mouse_drag == opt_id;
                        let v_s = opt_id.to_string();
                        let chip_id = if opt_id.is_empty() {
                            "wf-drag-none".to_string()
                        } else {
                            format!("wf-drag-{}", opt_id.replace('+', "-"))
                        };
                        selectable_chip(SharedString::from(chip_id), opt.title.resolve(), active, pal)
                            .when(opt.recommended && !active, |chip| chip.border_color(pal.accent_border))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ui_strings.insert("wf_draft_mouse_drag".into(), v_s.clone());
                                cx.notify();
                            }))
                    })),
            )
    }

    /// 渲染动作流可视化编排器主体（模板速建 + 触发源 + 紧凑步骤流水线 + 分组选择器 + 兼容输出 + 透明直框）
    pub(super) fn render_workflow_composer_body(
        &mut self,
        draft_input: &str,
        draft_steps: &[String],
        draft_output: &str,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let picker_search_inp = self.get_or_create_wf_input(
            "wf-picker-search",
            BiText::new("workflows.picker_search_placeholder", "搜索积木（支持中英文 / 拼音 / 步骤 ID，如 换行、json、qr）...", "Search steps (name, keyword, or ID, e.g. wrap, json, qr)..."),
            window,
            cx,
        );
        if !self.ui_flags.contains_key("wf_picker_search_sub") {
            let sub = cx.subscribe_in(&picker_search_inp, window, |this, state, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.ui_strings.insert("wf_picker_query".into(), state.read(cx).value().to_string());
                    cx.notify();
                }
            });
            self._subscriptions.push(sub);
            self.ui_flags.insert("wf_picker_search_sub".into(), true);
        }

        let pat_inp = self.get_or_create_wf_input(
            "wf-step-pattern",
            BiText::new("workflows.param_pattern_placeholder", "正则查找表达式或模板前缀（如 \\s+ 或 > {{text}}）", "Regex pattern or template prefix (e.g. \\s+ or > {{text}})"),
            window,
            cx,
        );
        let rep_inp = self.get_or_create_wf_input(
            "wf-step-replacement",
            BiText::new("workflows.param_replacement_placeholder", "替换为内容或模板后缀（支持 $1 捕获组）", "Replacement text or template suffix (supports $1)"),
            window,
            cx,
        );

        let mut lua_editor_slot = if draft_steps.iter().any(|s| s == "lua_inline") {
            self.render_workflow_script_editors(&["lua_inline".to_string()], pal, is_narrow, window, cx)
        } else {
            None
        };
        let mut ext_editor_slot = if draft_steps.iter().any(|s| s == "external_script") {
            self.render_workflow_script_editors(&["external_script".to_string()], pal, is_narrow, window, cx)
        } else {
            None
        };
        let mut regex_params_rendered = false;
        let mut wrap_params_rendered = false;

        let picker_mode = PickerMode::parse(self.ui_strings.get("wf_picker_mode").map(String::as_str).unwrap_or(""));
        let picker_cat = StepCategory::from_id(self.ui_strings.get("wf_picker_cat").map(String::as_str).unwrap_or("recommended"));
        let picker_query = self.ui_strings.get("wf_picker_query").cloned().unwrap_or_default();
        let picker_show_all = self.ui_flags.get("wf_picker_show_all").copied().unwrap_or(false);
        let draft_mouse_drag = self.ui_strings.get("wf_draft_mouse_drag").cloned().unwrap_or_default();

        let templates_bar = self.render_wf_templates_bar(pal, cx);
        let picker_drawer_el = self.render_wf_picker_drawer(
            picker_mode,
            picker_cat,
            &picker_query,
            picker_show_all,
            draft_input,
            draft_steps,
            &picker_search_inp,
            pal,
            is_narrow,
            cx,
        );
        let drag_box_el = if draft_input == "region_capture" {
            Some(self.render_wf_drag_trigger_box(&draft_mouse_drag, pal, cx))
        } else {
            None
        };

        let input_opts: [(&'static str, &'static str, String); 5] = [
            ("selected_text", "type", super::workflows::workflow_token_zh("selected_text")),
            ("selected_files", "folder", super::workflows::workflow_token_zh("selected_files")),
            ("clipboard", "clipboard-list", super::workflows::workflow_token_zh("clipboard")),
            ("region_capture", "scan-text", super::workflows::workflow_token_zh("region_capture")),
            ("smart_auto", "sparkles", super::workflows::workflow_token_zh("smart_auto")),
        ];
        let steps_len = draft_steps.len();
        let steps_len_s = steps_len.to_string();
        let final_type = compute_pipeline_type_at(draft_input, draft_steps, steps_len);
        let compatible_outputs: Vec<&'static OutputCatalogItem> = OUTPUT_CATALOG
            .iter()
            .filter(|out| is_output_compatible(final_type, out.id))
            .collect();

        let steps_heading = fmt_tpl(
            &i18n::t_or_str("workflows.form_steps_label", "2. 处理步骤（共 {{count}} 步）", "2. Processing Steps ({{count}})"),
            &[("count", steps_len_s.as_str())],
        );
        let mismatch_tmpl = i18n::t_or_str(
            "workflows.step_type_mismatch_badge",
            "类型不匹配：需要 {{need}}（当前上游为 {{got}}）",
            "Type mismatch: expects {{need}} (upstream is {{got}})",
        );
        let params_tag_lbl = i18n::t_or("workflows.step_configurable_tag", "可配参数", "Params");
        let swap_lbl = i18n::t_or("workflows.step_btn_swap", "更换", "Change");
        let swapping_lbl = i18n::t_or("workflows.step_btn_swapping", "选择中", "Picking");
        let up_tip = i18n::t_or("workflows.step_move_up", "上移", "Move Up");
        let down_tip = i18n::t_or("workflows.step_move_down", "下移", "Move Down");
        let rm_tip = i18n::t_or("workflows.step_remove_tip", "移除此步骤", "Remove Step");
        let zero_steps_hint = i18n::t_or(
            "workflows.form_zero_steps_hint",
            "直通模式：当前无中间处理步骤，捕获内容将直接送往完成输出",
            "Direct pass-through: captured content goes straight to the output action",
        );

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(12.0))
            .child(templates_bar)
            // 1. 触发场景
            .child(
                h_dir()
                    .w_full()
                    .gap(px(8.0))
                    .flex_wrap()
                    .items_center()
                    .child(
                        div()
                            .min_w(px(80.0))
                            .flex_shrink_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or("workflows.form_input_label", "1. 触发场景", "1. Trigger Context")),
                    )
                    .child(
                        h_dir().gap(px(5.5)).flex_wrap().items_center().children(
                            input_opts.iter().map(|(val, ico, lbl)| {
                                let val = *val;
                                let active = draft_input == val;
                                let v_s = val.to_string();
                                h_dir()
                                    .id(SharedString::from(format!("wf-in-{val}")))
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .px(px(9.5))
                                    .rounded(px(R_CONTROL))
                                    .gap(px(5.5))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if active { pal.surface_bg } else { pal.control_track })
                                    .border_1()
                                    .border_color(if active { pal.accent_border } else { pal.border_hairline })
                                    .hover(move |s| s.bg(pal.surface_elevated))
                                    .child(lucide_svg(ico, 12.5).text_color(if active { pal.accent_text } else { pal.text_muted }))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                            .text_color(if active { pal.text_primary } else { pal.text_secondary })
                                            .whitespace_nowrap()
                                            .child(lbl.clone()),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.5))
                                            .py(px(1.0))
                                            .rounded(px(999.0))
                                            .bg(pal.surface_elevated)
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .whitespace_nowrap()
                                            .text_color(pal.text_muted)
                                            .child(input_source_output_type(val).short_label()),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.wf_new_input = val;
                                        this.ui_strings.insert("wf_draft_input".into(), v_s.clone());
                                        this.reconcile_workflow_draft_output();
                                        cx.notify();
                                    }))
                            }),
                        ),
                    ),
            )
            // 2. 紧凑步骤流水线 + 渐进式分组选择器
            .child(
                v_flex()
                    .w_full()
                    .gap(px(7.0))
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .child(steps_heading),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "workflows.form_steps_compact_hint",
                                                "每步自动推导上下游数据类型，支持 0 步直通或串联最多 8 步",
                                                "Types flow step-to-step; supports 0-step pass-through or up to 8 steps",
                                            )),
                                    ),
                            )
                            .child(
                                std_button(
                                    "wf-add-step-btn",
                                    if picker_mode == PickerMode::Append {
                                        i18n::t_or("workflows.picker_close_add", "收起选择器", "Hide Picker")
                                    } else {
                                        i18n::t_or("workflows.form_add_step", "添加步骤", "Add Step")
                                    },
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .flex_shrink_0()
                                .disabled(steps_len >= 8 && picker_mode != PickerMode::Append)
                                .icon(t3k_btn_icon(if picker_mode == PickerMode::Append { "x" } else { "plus" }))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let cur_m = PickerMode::parse(this.ui_strings.get("wf_picker_mode").map(String::as_str).unwrap_or(""));
                                    let next_m = if cur_m == PickerMode::Append { PickerMode::Closed } else { PickerMode::Append };
                                    this.ui_strings.insert("wf_picker_mode".into(), next_m.encode());
                                    this.ui_strings.insert("wf_picker_cat".into(), StepCategory::Recommended.id().to_string());
                                    this.ui_strings.insert("wf_picker_query".into(), String::new());
                                    this.ui_flags.insert("wf_picker_show_all".into(), false);
                                    if let Some(inp) = this.text_inputs.get("wf-picker-search").cloned() {
                                        inp.update(cx, |s, cx| s.set_value("", window, cx));
                                    }
                                    cx.notify();
                                })),
                            ),
                    )
                    .when(draft_steps.is_empty(), |col| {
                        col.child(
                            h_dir()
                                .w_full()
                                .px(px(11.0))
                                .py(px(8.5))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .gap(px(6.5))
                                .child(lucide_svg("zap", 13.5).text_color(pal.accent_text))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(zero_steps_hint),
                                ),
                        )
                    })
                    .children(draft_steps.iter().enumerate().map(|(s_idx, cur_step)| {
                        let canon = canonical_step_id(cur_step);
                        let (in_ty, out_ty) = step_io_types(cur_step);
                        let upstream_ty = compute_pipeline_type_at(draft_input, draft_steps, s_idx);
                        let step_compat = WorkflowDataType::accepts(in_ty, upstream_ty);
                        let step_icon = find_step_meta(canon).map(|m| m.icon).unwrap_or("zap");
                        let is_replacing_this = picker_mode == PickerMode::Replace(s_idx);
                        let need_s = in_ty.full_label();
                        let got_s = upstream_ty.full_label();
                        let mismatch_tip = fmt_tpl(&mismatch_tmpl, &[("need", need_s.as_str()), ("got", got_s.as_str())]);

                        let inline_param_el: Option<AnyElement> = match canon {
                            "regex_replace" if !regex_params_rendered => {
                                regex_params_rendered = true;
                                Some(render_regex_inline_params(&pat_inp, &rep_inp, is_narrow, pal))
                            }
                            "wrap_template" if !wrap_params_rendered => {
                                wrap_params_rendered = true;
                                Some(render_wrap_inline_params(&pat_inp, &rep_inp, is_narrow, pal, cx))
                            }
                            "lua_inline" => lua_editor_slot.take(),
                            "external_script" => ext_editor_slot.take(),
                            _ => None,
                        };

                        v_flex()
                            .w_full()
                            .px(px(11.0))
                            .py(px(8.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(if is_replacing_this {
                                pal.accent_border
                            } else if !step_compat {
                                pal.warning
                            } else {
                                pal.border_hairline
                            })
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w(px(180.0))
                                            .gap(px(7.5))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .size(px(20.0))
                                                    .rounded_full()
                                                    .flex_shrink_0()
                                                    .bg(pal.accent_soft)
                                                    .border_1()
                                                    .border_color(pal.accent_border)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.accent_text)
                                                    .tabular_nums()
                                                    .child((s_idx + 1).to_string()),
                                            )
                                            .child(lucide_svg(step_icon, 13.5).flex_shrink_0().text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(super::workflows::workflow_token_zh(cur_step)),
                                            )
                                            .child(render_io_type_badge(in_ty, out_ty, step_compat, pal))
                                            .when(step_has_inline_params(cur_step), |r| {
                                                r.child(micro_tag(params_tag_lbl.clone(), false, pal))
                                            })
                                            .when(!step_compat, |r| {
                                                r.child(
                                                    div()
                                                        .px(px(8.0))
                                                        .py(px(1.5))
                                                        .rounded(px(999.0))
                                                        .bg(pal.control_track)
                                                        .border_1()
                                                        .border_color(pal.warning)
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .whitespace_nowrap()
                                                        .text_color(pal.warning)
                                                        .child(mismatch_tip),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(4.0))
                                            .items_center()
                                            .child(
                                                std_button(
                                                    SharedString::from(format!("wf-st-swap-{s_idx}")),
                                                    if is_replacing_this { swapping_lbl.clone() } else { swap_lbl.clone() },
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .icon(t3k_btn_icon("repeat"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let cur_m = PickerMode::parse(this.ui_strings.get("wf_picker_mode").map(String::as_str).unwrap_or(""));
                                                    let next_m = if cur_m == PickerMode::Replace(s_idx) { PickerMode::Closed } else { PickerMode::Replace(s_idx) };
                                                    this.ui_strings.insert("wf_picker_mode".into(), next_m.encode());
                                                    this.ui_strings.insert("wf_picker_cat".into(), StepCategory::Recommended.id().to_string());
                                                    this.ui_strings.insert("wf_picker_query".into(), String::new());
                                                    this.ui_flags.insert("wf_picker_show_all".into(), false);
                                                    if let Some(inp) = this.text_inputs.get("wf-picker-search").cloned() {
                                                        inp.update(cx, |s, cx| s.set_value("", window, cx));
                                                    }
                                                    cx.notify();
                                                })),
                                            )
                                            .when(s_idx > 0, |r| {
                                                r.child(
                                                    icon_button(SharedString::from(format!("wf-st-up-{s_idx}")), "arrow-up", up_tip.clone(), 26.0)
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let mut steps = this.read_workflow_draft_steps();
                                                            if s_idx > 0 && s_idx < steps.len() {
                                                                steps.swap(s_idx - 1, s_idx);
                                                                this.ui_values.insert("wf_draft_steps".into(), json!(steps));
                                                                this.ui_strings.insert("wf_picker_mode".into(), String::new());
                                                                this.reconcile_workflow_draft_output();
                                                                cx.notify();
                                                            }
                                                        })),
                                                )
                                            })
                                            .when(s_idx + 1 < steps_len, |r| {
                                                r.child(
                                                    icon_button(SharedString::from(format!("wf-st-dn-{s_idx}")), "arrow-down", down_tip.clone(), 26.0)
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            let mut steps = this.read_workflow_draft_steps();
                                                            if s_idx + 1 < steps.len() {
                                                                steps.swap(s_idx, s_idx + 1);
                                                                this.ui_values.insert("wf_draft_steps".into(), json!(steps));
                                                                this.ui_strings.insert("wf_picker_mode".into(), String::new());
                                                                this.reconcile_workflow_draft_output();
                                                                cx.notify();
                                                            }
                                                        })),
                                                )
                                            })
                                            .child(
                                                sys_flat_trash_button(SharedString::from(format!("wf-st-rm-{s_idx}")), rm_tip.clone(), pal)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut steps = this.read_workflow_draft_steps();
                                                        if s_idx < steps.len() {
                                                            steps.remove(s_idx);
                                                            this.ui_values.insert("wf_draft_steps".into(), json!(steps));
                                                            this.ui_strings.insert("wf_picker_mode".into(), String::new());
                                                            this.reconcile_workflow_draft_output();
                                                            cx.notify();
                                                        }
                                                    })),
                                            ),
                                    ),
                            )
                            .when_some(inline_param_el, |card, param_ui| card.child(param_ui))
                    }))
                    .when_some(picker_drawer_el, |col, drawer| col.child(drawer)),
            )
            // 3. 智能兼容完成输出
            .child(
                v_flex()
                    .w_full()
                    .gap(px(7.0))
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or("workflows.form_output_label", "3. 完成输出", "3. Output Action")),
                                    )
                                    .child(render_single_type_pill(
                                        i18n::t_or("workflows.output_final_type_prefix", "末端产出：", "Output Type:"),
                                        final_type,
                                        pal,
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or("workflows.output_auto_filtered_hint", "已自动筛选与当前输出类型兼容的落点", "Automatically filtered to compatible outputs")),
                            ),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .gap(px(6.0))
                            .flex_wrap()
                            .items_center()
                            .children(compatible_outputs.into_iter().map(|out| {
                                let val = out.id;
                                let active = draft_output == val;
                                let v_s = val.to_string();
                                let tip_s = out.hint.resolve();
                                h_dir()
                                    .id(SharedString::from(format!("wf-out-{val}")))
                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                    .px(px(9.5))
                                    .rounded(px(R_CONTROL))
                                    .gap(px(5.5))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if active { pal.surface_bg } else { pal.control_track })
                                    .border_1()
                                    .border_color(if active { pal.accent_border } else { pal.border_hairline })
                                    .hover(move |s| s.bg(pal.surface_elevated))
                                    .tooltip(move |w, cx| Tooltip::new(tip_s.clone()).build(w, cx))
                                    .child(lucide_svg(out.icon, 12.5).text_color(if active { pal.accent_text } else { pal.text_muted }))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                            .text_color(if active { pal.text_primary } else { pal.text_secondary })
                                            .whitespace_nowrap()
                                            .child(out.title.resolve()),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.wf_new_output = val;
                                        this.ui_strings.insert("wf_draft_output".into(), v_s.clone());
                                        cx.notify();
                                    }))
                            })),
                    ),
            )
            // 4. 修饰键 + 鼠标透明直框触发器（仅 region_capture 场景展示）
            .when_some(drag_box_el, |col, box_ui| col.child(box_ui))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets_icons::{t3k_icon_path, Tools3000Assets};
    use gpui_kit::AssetSource;

    #[test]
    fn pipeline_type_inference_tracks_multimodal_chain_accurately() {
        let steps = vec!["ocr_extract".to_string(), "translate".to_string()];
        assert_eq!(compute_pipeline_type_at("region_capture", &steps, 0), WorkflowDataType::Image);
        assert_eq!(compute_pipeline_type_at("region_capture", &steps, 1), WorkflowDataType::Text);
        assert_eq!(compute_pipeline_type_at("region_capture", &steps, 2), WorkflowDataType::Text);
        assert!(is_step_compatible(WorkflowDataType::Image, "ocr_extract"));
        assert!(is_step_compatible(WorkflowDataType::Text, "translate"));
        assert!(is_output_compatible(WorkflowDataType::Text, "popup_translate"));
        assert!(is_output_compatible(WorkflowDataType::Text, "replace_inplace"));

        // 历史别名 ocr / zh_convert 保持 100% 兼容
        let legacy_steps = vec!["ocr".to_string(), "zh_convert".to_string()];
        assert_eq!(compute_pipeline_type_at("region_capture", &legacy_steps, 1), WorkflowDataType::Text);
        assert_eq!(compute_pipeline_type_at("region_capture", &legacy_steps, 2), WorkflowDataType::Text);

        let file_steps = vec!["file_sha256".to_string()];
        assert_eq!(compute_pipeline_type_at("selected_files", &file_steps, 0), WorkflowDataType::Files);
        assert_eq!(compute_pipeline_type_at("selected_files", &file_steps, 1), WorkflowDataType::Text);
        assert!(is_output_compatible(WorkflowDataType::Text, "copy_clipboard"));
    }

    #[test]
    fn incompatible_steps_and_outputs_are_strictly_filtered() {
        let text_ty = input_source_output_type("selected_text");
        assert_eq!(text_ty, WorkflowDataType::Text);
        assert!(!is_step_compatible(text_ty, "ocr_extract"));
        assert!(!is_step_compatible(text_ty, "image_translate"));
        assert!(!is_step_compatible(text_ty, "file_extract_paths"));
        assert!(!recommended_step_ids(text_ty).contains(&"ocr_extract"));

        let (vision_for_text, hidden_vision) = query_picker_steps(StepCategory::Vision, text_ty, "", false);
        assert!(vision_for_text.is_empty());
        assert_eq!(hidden_vision, 6);

        let img_ty = compute_pipeline_type_at("region_capture", &[], 0);
        assert_eq!(img_ty, WorkflowDataType::Image);
        assert!(!is_output_compatible(img_ty, "replace_inplace"));
        assert!(!is_output_compatible(img_ty, "popup_translate"));
        assert!(!is_output_compatible(img_ty, "open_translator"));
        assert!(!is_output_compatible(img_ty, "send_to_todo"));
        assert!(!is_output_compatible(img_ty, "web_search"));
        assert!(is_output_compatible(img_ty, "pin_clipboard"));
        assert!(is_output_compatible(img_ty, "copy_clipboard"));
        assert!(is_output_compatible(img_ty, "save_file"));
        assert!(is_output_compatible(img_ty, "toast"));
        assert!(is_output_compatible(img_ty, "silent"));
        assert_eq!(default_compatible_output(img_ty), "pin_clipboard");
    }

    #[test]
    fn grouped_picker_supports_chinese_english_pinyin_and_id_search() {
        let (zh_hits, _) = query_picker_steps(StepCategory::Recommended, WorkflowDataType::Text, "换行", false);
        assert!(zh_hits.iter().any(|(it, ok)| it.id == "clean_newlines" && *ok));

        let (en_hits, _) = query_picker_steps(StepCategory::Recommended, WorkflowDataType::Text, "json", false);
        assert!(en_hits.iter().any(|(it, ok)| it.id == "json_format" && *ok));
        assert!(en_hits.iter().any(|(it, ok)| it.id == "json_minify" && *ok));

        let (py_hits, _) = query_picker_steps(StepCategory::TextClean, WorkflowDataType::Image, "erweima", false);
        assert!(py_hits.iter().any(|(it, ok)| it.id == "qr_decode" && *ok));

        let (id_hidden, hidden_n) = query_picker_steps(StepCategory::Recommended, WorkflowDataType::Text, "file_sha256", false);
        assert!(id_hidden.is_empty());
        assert_eq!(hidden_n, 1);

        let (id_all, hidden_all) = query_picker_steps(StepCategory::Recommended, WorkflowDataType::Text, "file_sha256", true);
        assert_eq!(hidden_all, 0);
        assert_eq!(id_all.len(), 1);
        assert_eq!(id_all[0].0.id, "file_sha256");
        assert!(!id_all[0].1);
    }

    #[test]
    fn all_six_scenario_templates_are_100_percent_type_valid() {
        assert_eq!(WORKFLOW_TEMPLATES.len(), 6);
        for tpl in WORKFLOW_TEMPLATES {
            let mut cur_ty = input_source_output_type(tpl.input_source);
            for &step_id in tpl.steps {
                assert!(find_step_meta(step_id).is_some(), "Template {} unknown step {}", tpl.id, step_id);
                assert!(is_step_compatible(cur_ty, step_id), "Template {} step {} incompatible with {:?}", tpl.id, step_id, cur_ty);
                cur_ty = step_io_types(step_id).1;
            }
            assert!(find_output_meta(tpl.output_action).is_some(), "Template {} unknown output {}", tpl.id, tpl.output_action);
            assert!(is_output_compatible(cur_ty, tpl.output_action), "Template {} output {} incompatible with {:?}", tpl.id, tpl.output_action, cur_ty);
            if !tpl.mouse_drag_trigger.is_empty() {
                assert_eq!(tpl.input_source, "region_capture");
                assert!(find_mouse_drag_option(tpl.mouse_drag_trigger).is_some());
            }
        }
    }

    #[test]
    fn all_catalog_icons_and_legacy_steps_resolve_cleanly() {
        for cat in StepCategory::ALL {
            let p = t3k_icon_path(cat.icon());
            assert!(Tools3000Assets.load(p.as_ref()).expect("load ok").is_some(), "Missing icon for {:?}", cat);
        }
        for step in STEP_CATALOG {
            let p = t3k_icon_path(step.icon);
            assert!(Tools3000Assets.load(p.as_ref()).expect("load ok").is_some(), "Missing icon for {}", step.id);
        }
        for out in OUTPUT_CATALOG {
            let p = t3k_icon_path(out.icon);
            assert!(Tools3000Assets.load(p.as_ref()).expect("load ok").is_some(), "Missing icon for {}", out.id);
        }
        for tpl in WORKFLOW_TEMPLATES {
            let p = t3k_icon_path(tpl.icon);
            assert!(Tools3000Assets.load(p.as_ref()).expect("load ok").is_some(), "Missing icon for {}", tpl.id);
        }
        for (legacy_id, _) in super::workflows_script::wf_all_step_options() {
            assert!(find_step_meta(legacy_id).is_some(), "Legacy step `{legacy_id}` missing");
        }
        assert_eq!(workflow_token_label("unknown_nonexistent_step"), None);
        assert_eq!(workflow_token_label("lua:my_helper").as_deref(), Some("Lua: my_helper"));
        for ty in [WorkflowDataType::Text, WorkflowDataType::Image, WorkflowDataType::Files, WorkflowDataType::Any] {
            let recs = recommended_step_ids(ty);
            assert!((6..=8).contains(&recs.len()));
            for &rid in recs {
                assert!(find_step_meta(rid).is_some());
                assert!(is_step_compatible(ty, rid));
            }
        }
    }
}
