#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ActionPipelineEngine.h — 统一多模态触发 × 自由动作流引擎 (驻留 Tools3000Core.dll)
//
// 核心架构:
//   1. 统一动作 ID 命名空间 SSOT：
//      - builtin.*  (兼容全部 57 项 BuiltinCommand)
//      - preset.*   (开箱即用世界级组合流预设)
//      - workflow.* (用户自由编排的 4 段式动作流，持久化在 /workflows/items)
//      - lua.*      (可信本地 Lua 自动化脚本)
//   2. 多态策略分发 (Strategy Dispatch)：文本清洗/编码/正则抽取/翻译/Lua 全部以无状态纯策略注册，
//      彻底消灭冗长 if-else，遵循开放封闭原则 (OCP) 且 100% 可离线单测。
//   3. 智能上下文感知与动作推荐引擎 (Context-Aware Action Recommender)：
//      统一供类 uTools 原生超级面板 (super_panel_ui) 与全局秒搜上下文胶囊复用。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_COMMANDS_ACTIONPIPELINEENGINE_H
#define TOOLS3000_CORE_COMMANDS_ACTIONPIPELINEENGINE_H

#include "core/commands/ActionScriptRunner.h"
#include "core/utils/Export.h"

#include <cstdint>
#include <functional>
#include <mutex>
#include <string>
#include <string_view>
#include <unordered_map>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::core {

enum class ActionContextKind : uint8_t {
    General = 0,
    SelectedText = 1,
    UrlText = 2,
    CodeOrJsonText = 3,
    SelectedFiles = 4,
    ClipboardImage = 5,
};

struct DetectedContextSnapshot {
    ActionContextKind kind = ActionContextKind::General;
    std::string selectedText;
    std::vector<std::string> selectedFiles;
    std::string clipboardText;
    bool hasClipboardImage = false;
    std::string foregroundProcess;
    std::string foregroundTitle;
    bool isEditableFocus = false;
    int cursorX = 0;
    int cursorY = 0;
};

struct WorkflowDefinition {
    std::string id;
    std::string name;
    std::string description;
    std::string icon = "zap";
    bool enabled = true;
    bool builtinPreset = false;
    /// 输入源: "selected_text" | "selected_files" | "clipboard" | "region_capture" | "smart_auto"
    std::string inputSource = "selected_text";
    /// 有序处理步骤列表:
    /// - 文本: "trim_text" | "clean_newlines" | "normalize_spaces" | "to_uppercase" | "to_lowercase" |
    ///   "to_camel_case" | "to_snake_case" | "to_pascal_case" | "to_kebab_case" | "to_constant_case" |
    ///   "url_encode" | "url_decode" | "base64_encode" | "base64_decode" | "extract_urls" |
    ///   "json_format" | "json_minify" | "dedupe_lines" | "sort_lines" | "strip_markdown" |
    ///   "timestamp_convert" | "word_count" | "normalize_punctuation" | "regex_replace" | "wrap_template" |
    ///   "zh_convert" | "zh_to_traditional" | "zh_to_simplified" | "translate"
    /// - 文件: "file_extract_paths" | "file_extract_names" | "file_sha256" | "file_md5"
    /// - 视觉/图像: "ocr" | "ocr_extract" | "ocr_vlm" | "image_translate" | "qr_decode" | "image_copy" | "image_save"
    /// - 脚本: "lua_inline" | "external_script" | "lua:<name>"
    std::vector<std::string> steps;
    /// 输出动作: "replace_inplace" | "popup_translate" | "open_translator" | "copy_clipboard" |
    /// "web_search" | "pin_clipboard" | "send_to_todo" | "save_file" | "toast" | "silent"
    std::string outputAction = "copy_clipboard";
    std::string targetLang = "auto";
    std::string hotkey;
    std::vector<std::string> appWhitelist;
    std::vector<std::string> appBlacklist;
    /// 内联 Lua 脚本代码（当 steps 包含 "lua_inline" 时执行）
    std::string luaScript;
    /// 外部解释器脚本规范（当 steps 包含 "external_script" 时执行）
    ExternalScriptSpec externalScript;
    /// 轻量透明直框鼠标拖拽触发器: "" 或正交组合 "[ctrl+][alt+][shift+]<left|right|middle|x1|x2>"（left/right 必须至少带 1 个修饰键）
    std::string mouseDragTrigger;
    /// 正则匹配模式（供 regex_replace 步骤使用）
    std::string stepPattern;
    /// 正则替换字符串或 wrap_template 模板（缺省为 Markdown 代码块 "```\n{{text}}\n```"）
    std::string stepReplacement;
    /// 自定义解释器本地绝对路径（非空时优先于系统 PATH，与 externalScript.externalInterpreterPath 同步）
    std::string externalInterpreterPath;
    /// 动作流分组标签: "" (默认) | "dev" | "office" | "media" | "system" | 自定义短名称
    std::string category;
};

struct RecommendedActionChip {
    std::string actionId;
    std::string label;
    std::string subtitle;
    std::string icon;
    std::string category;
    int priority = 0;
    std::string builtinId;
    std::string workflowCategory;
};

struct SuperPanelBuiltinItem {
    std::string id;
    std::string title;
    std::string desc;
    std::string group;
    bool visible = true;
    std::string actionId;
    std::string icon;
    std::string triggerScene;
    std::string triggerHintZh;
    std::string triggerHintEn;
};

struct TextTransformResult {
    bool success = false;
    std::string output;
    std::string error;
    std::string providerUsed;
    std::string stderrOutput;
    int exitCode = 0;
    int64_t elapsedMs = 0;
    std::string failedStep;
};

class TOOLS3000CORE_API ActionPipelineEngine final {
public:
    using TextStepFn = std::function<TextTransformResult(const std::string& input, const WorkflowDefinition& wf)>;
    using WorkflowDispatchSink = std::function<bool(const WorkflowDefinition& wf, const DetectedContextSnapshot& ctx)>;
    using WorkflowsChangedCallback = std::function<void()>;

    static ActionPipelineEngine& instance();

    /// 注册/覆盖自定义文本处理步骤（OCP 扩展点）
    void registerTextStep(const std::string& stepName, TextStepFn fn);

    /// 设置宿主端工作流执行落点（将输入采集与输出动作委派给宿主 UI/系统模块，保持 Core 零反向依赖）
    void setWorkflowDispatchSink(WorkflowDispatchSink sink);

    /// 注册工作流增删改变更通知回调（供宿主自动热刷新直框触发器等）
    void setWorkflowsChangedCallback(WorkflowsChangedCallback cb);

    /// 返回内置世界级预设动作流列表
    std::vector<WorkflowDefinition> getBuiltinPresets() const;

    /// 读取持久化用户自定义动作流（与内置预设合并返回）
    std::vector<WorkflowDefinition> listAllWorkflows() const;

    /// 根据 ID 查找工作流（同时匹配 preset.* 与 workflow.*）
    bool findWorkflowById(std::string_view id, WorkflowDefinition& outWorkflow) const;

    /// 保存或更新用户自定义工作流（持久化至 /workflows/items）
    bool saveUserWorkflow(const WorkflowDefinition& wf, std::string& outError);

    /// 删除指定用户自定义工作流（内置预设不允许删除，仅可禁用）
    bool deleteUserWorkflow(std::string_view id);

    /// 更新指定工作流（支持 preset.* 与 workflow.*）的独立全局快捷键并持久化
    bool setWorkflowHotkey(std::string_view workflowId, const std::string& hotkey, std::string& outError);

    /// 序列化工作流列表及可用步骤/输入/输出目录（供设置页与超级面板 IPC）
    nlohmann::json buildCatalogJson() const;

    /// 序列化动作流 2.0 统一强类型能力清单（含步骤分类/I/O 类型/参数及 mouseDragTriggers 合法值）
    nlohmann::json getCapabilitiesJson() const;

    /// 校验工作流是否适用于当前前景进程名（支持白名单/黑名单大小写不敏感匹配）
    static bool isAppAllowedForWorkflow(
        const WorkflowDefinition& wf,
        std::string_view foregroundProcess) noexcept;

    /// 顺序执行一条工作流的全部纯文本处理步骤（支持离线全覆盖单测）
    TextTransformResult runTextSteps(
        const WorkflowDefinition& wf,
        const std::string& initialInput) const;

    /// runTextSteps 管线别名（供跨模块动作流桥接统一调用）
    TextTransformResult runTextPipeline(
        const WorkflowDefinition& wf,
        const std::string& initialInput) const;

    /// 编辑器内联试跑（支持按已保存 id 或未保存草稿字段试跑，返回含 stderr/exitCode/elapsedMs/failedStep 的完整诊断 JSON）
    nlohmann::json dryRunFromJson(const nlohmann::json& params) const;

    /// 读取已隐藏的超级面板内置项稳定 ID 列表（持久化于 /superPanel/hiddenBuiltinIds）
    std::vector<std::string> getSuperPanelHiddenBuiltinIds() const;

    /// 更新并持久化超级面板隐藏内置项 ID 列表（/superPanel/hiddenBuiltinIds）
    bool setSuperPanelHiddenBuiltinIds(const std::vector<std::string>& hiddenIds);

    /// 返回超级面板全部内置项清单及当前显隐状态（单一事实源）
    std::vector<SuperPanelBuiltinItem> listSuperPanelBuiltins(bool isChineseUi) const;

    /// 序列化超级面板内置项清单为 JSON 数组（供 workflow.getAll 与 workflow.setSuperPanelBuiltins）
    nlohmann::json buildSuperPanelBuiltinsJson(bool isChineseUi) const;

    /// 将超级面板稳定内置 ID（sp.tool.* / sp.ctx.*）映射为底层执行动作 ID（builtin.* / preset.*）
    static std::string resolveSuperPanelBuiltinActionId(std::string_view idOrActionId);

    /// 规范化动作流分组标签（去首尾空白、UTF-8 清洗、上限 32 字节）
    static std::string normalizeCategory(std::string_view raw);

    /// 派发执行一条动作流（通过宿主 DispatchSink 完成采集与输出）
    bool dispatchWorkflow(std::string_view workflowId, const DetectedContextSnapshot& ctx) const;

    // ── 智能上下文分类与动作推荐纯策略（SSOT） ─────────────────────────────────

    /// 基于当前选区/文件/剪贴板特征精准分类上下文场景
    static ActionContextKind classifyContext(const DetectedContextSnapshot& ctx) noexcept;

    /// 生成面向当前上下文的排序推荐动作列表（供类 uTools 原生超级面板 & 秒搜上下文胶囊）
    std::vector<RecommendedActionChip> buildRecommendedActions(
        const DetectedContextSnapshot& ctx,
        bool isChineseUi,
        std::string_view filterQuery = {}) const;

    /// 序列化上下文快照与推荐动作列表供原生 UI 进程直接渲染
    nlohmann::json buildSuperPanelPayload(
        const DetectedContextSnapshot& ctx,
        bool isChineseUi,
        std::string_view filterQuery = {}) const;

    // ── 纯静态文本变换原语（供策略表与单元测试共用） ───────────────────────────

    static std::string cleanPdfNewlines(std::string_view input);
    static std::string normalizeSpaces(std::string_view input);
    static std::string toCamelCase(std::string_view input);
    static std::string toSnakeCase(std::string_view input);
    static std::string toPascalCase(std::string_view input);
    static std::string toKebabCase(std::string_view input);
    static std::string toConstantCase(std::string_view input);
    static std::string base64Encode(std::string_view input);
    static bool base64Decode(std::string_view input, std::string& outDecoded);
    static std::string urlDecodeUtf8(std::string_view input);
    static std::string extractUrls(std::string_view input);
    static bool looksLikeUrl(std::string_view text) noexcept;
    static bool looksLikeCodeOrJson(std::string_view text) noexcept;
    static std::string deriveSceneTag(std::string_view inputSource);
    static std::string normalizeMouseDragTrigger(std::string_view raw);
    static std::string dedupeLines(std::string_view input);
    static std::string sortLines(std::string_view input);
    static std::string stripMarkdown(std::string_view input);
    static bool convertTimestampSmart(std::string_view input, std::string& outResult);
    static std::string computeWordCountSummary(std::string_view input);
    static std::string normalizePunctuation(std::string_view input);
    static std::string applyWrapTemplate(std::string_view input, std::string_view templateStr);
    static WorkflowDefinition workflowFromJson(const nlohmann::json& obj);
    static nlohmann::json workflowToJson(const WorkflowDefinition& wf);

private:
    ActionPipelineEngine();
    ~ActionPipelineEngine() = default;
    ActionPipelineEngine(const ActionPipelineEngine&) = delete;
    ActionPipelineEngine& operator=(const ActionPipelineEngine&) = delete;

    void registerDefaultSteps();
    void notifyWorkflowsChanged() const;

    mutable std::mutex m_mutex;
    std::unordered_map<std::string, TextStepFn> m_steps;
    WorkflowDispatchSink m_dispatchSink;
    WorkflowsChangedCallback m_workflowsChangedCb;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_COMMANDS_ACTIONPIPELINEENGINE_H
