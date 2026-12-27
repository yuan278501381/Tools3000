#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// QuickLookSelectionProvider.h — 空格快速预览可扩展文件选中策略分发引擎 (OCP)
//
// 架构特性:
//   1. 严格分层热冷路径：1000Hz WH_KEYBOARD_LL 钩子仅调用微秒级 canHandleFast()
//      （零 COM / 零 UIA / 零剪贴板，原子位掩码门控），路径解析下沉至主线程/异步调度；
//   2. 开放封闭原则 (OCP)：首批内置 Windows Explorer / 原生桌面、Total Commander、
//      Coodesker (酷呆桌面) 三大 Provider；后续适配任意新文件管理器或桌面整理工具
//      只需新增 IQuickLookSelectionProvider 策略类并注册，零侵入现有代码；
//   3. 100% 导出纯解析函数供离线单测回归验证。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_QUICKLOOKSELECTIONPROVIDER_H
#define TOOLS3000_CORE_UTILS_QUICKLOOKSELECTIONPROVIDER_H

#include "core/utils/Export.h"

#include <windows.h>

#include <atomic>
#include <cstdint>
#include <memory>
#include <mutex>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::core {

/// 第三方适配器无锁原子开关位掩码
struct QuickLookAdapterMask {
    static constexpr uint32_t kTotalCommander = 1u << 0;
    static constexpr uint32_t kCoodesker      = 1u << 1;
    static constexpr uint32_t kOneCommander   = 1u << 2;
    static constexpr uint32_t kArke           = 1u << 3;
    static constexpr uint32_t kDirectoryOpus  = 1u << 4;
    static constexpr uint32_t kDesktop360     = 1u << 5;
    static constexpr uint32_t kFileDialog     = 1u << 6;
    static constexpr uint32_t kXyplorer       = 1u << 7;
    static constexpr uint32_t kDefaultAll     =
        kTotalCommander | kCoodesker | kOneCommander | kArke |
        kDirectoryOpus | kDesktop360 | kFileDialog | kXyplorer;
};

struct QuickLookAdapterSettings {
    bool totalCommander = true;
    bool coodesker = true;
    bool oneCommander = true;
    bool arke = true;
    bool directoryOpus = true;
    bool desktop360 = true;
    bool fileDialog = true;
    bool xyplorer = true;

    constexpr QuickLookAdapterSettings() noexcept = default;
    constexpr QuickLookAdapterSettings(
        bool tc,
        bool cd,
        bool oc,
        bool ak,
        bool dopus = false,
        bool d360 = false,
        bool fd = false,
        bool xyp = false) noexcept
        : totalCommander(tc),
          coodesker(cd),
          oneCommander(oc),
          arke(ak),
          directoryOpus(dopus),
          desktop360(d360),
          fileDialog(fd),
          xyplorer(xyp) {}
};

enum class QuickLookResolveStatus : uint8_t {
    NoSelection = 0,       // 未命中可预览文件
    MatchedFile = 1,       // 成功命中本地文件/目录
    TextInputFocused = 2,  // UIA 焦点处于 WPF/现代输入框（重命名/搜索过滤/路径栏），应安全透传空格
};

struct QuickLookResolveResult {
    QuickLookResolveStatus status = QuickLookResolveStatus::NoSelection;
    std::wstring filePath;
};

/// 空格快速预览文件选中策略抽象接口
class TOOLS3000CORE_API IQuickLookSelectionProvider {
public:
    virtual ~IQuickLookSelectionProvider() = default;

    /// 唯一标识（如 "explorer_desktop" / "total_commander" / "coodesker"）
    virtual const char* id() const noexcept = 0;

    /// 检查当前策略是否在原子掩码下启用
    virtual bool isEnabled(uint32_t adapterMask) const noexcept = 0;

    /// 微秒级热路径快速过滤（运行于 WH_KEYBOARD_LL，严禁执行 COM / UIA / 阻塞 IPC）
    virtual bool canHandleFast(
        HWND fgRoot,
        std::wstring_view rootClass,
        std::wstring_view processNameLower,
        HWND focusHwnd,
        std::wstring_view focusClass,
        bool hasCaret,
        bool inMenuMode) const noexcept = 0;

    /// 慢路径精确解析选中文件/目录绝对路径（运行于非钩子线程）
    virtual std::optional<std::wstring> resolveSelectedFile(HWND fgRoot) const = 0;

    /// 慢路径结构化解析（可区分「命中文件」「未选中」「现代 UIA 输入框获焦应透传空格」）
    virtual QuickLookResolveResult resolveSelectedFileEx(HWND fgRoot) const;
};

/// 空格快速预览策略分发注册表单例（驻留 Tools3000Core.dll，杜绝跨 DLL 双单例）
class TOOLS3000CORE_API QuickLookSelectionRegistry {
public:
    static QuickLookSelectionRegistry& instance();

    /// 注册外部/扩展策略提供者（按注册顺序优先级匹配）
    void registerProvider(std::shared_ptr<IQuickLookSelectionProvider> provider);

    /// 从配置同步适配器开关（无锁更新原子位掩码，1000Hz 热路径即时生效）
    void reloadFromConfig();
    void setAdapterSettings(const QuickLookAdapterSettings& settings);
    QuickLookAdapterSettings getAdapterSettings() const noexcept;
    uint32_t adapterMask() const noexcept;

    /// 1000Hz 钩子热路径入口：微秒级判定当前前台窗口是否具备可拦截空格预览的就绪上下文
    bool canHandleForegroundFast() const noexcept;

    /// 慢路径入口：按匹配策略解析前台窗口当前选中的文件/目录真实路径
    std::optional<std::wstring> resolveSelectedFileForForeground() const;
    std::optional<std::wstring> resolveSelectedFileForWindow(HWND fgHwnd) const;
    QuickLookResolveResult resolveSelectedFileExForForeground() const;
    QuickLookResolveResult resolveSelectedFileExForWindow(HWND fgHwnd) const;

    // ── 纯静态判定与文本解析辅助（100% 离线可测，零 HWND 依赖） ─────────────

    /// 判断焦点控件类名是否属于文本输入/搜索/重命名/编辑控件（必须放行空格键）
    static bool isTextInputControlClass(std::wstring_view focusClass) noexcept;

    /// 纯静态判定：GUI 线程上报的 Caret 句柄是否真正代表当前焦点控件处于文本输入态
    /// （过滤 VB6/XYplorer 等传统多控件窗口中隐藏或失焦文本框残留的 hwndCaret 误杀）
    static bool isBlockingCaretWindow(
        bool hasCaretHandle,
        bool caretWindowVisible,
        bool hasFocusHandle,
        bool caretBelongsToFocus) noexcept {
        return hasCaretHandle && caretWindowVisible && (!hasFocusHandle || caretBelongsToFocus);
    }

    /// 判断 UIA ControlType / 可编辑 ValuePattern 是否代表文本输入焦点（覆盖 WPF/现代自绘重命名与过滤框）
    static bool isUiaTextInputControl(int controlTypeId, bool hasEditableValuePattern) noexcept;

    /// 判断焦点控件类名是否属于 Total Commander 文件列表控件
    static bool isTotalCommanderListClass(std::wstring_view focusClass) noexcept;

    /// 判断窗口类名与进程名是否属于 Coodesker（酷呆桌面）
    static bool isCoodeskerWindow(std::wstring_view rootClass, std::wstring_view processNameLower) noexcept;

    /// 判断当前前台窗口是否处于酷呆桌面接管态（_cls_desk_ 自绘桌面层或 _cls_shellbrowser_ 映射盒）
    /// 供 WH_KEYBOARD_LL 钩子微秒级判断是否放行 VK_SPACE 由酷呆桌面通过兼容管道推送真实选中项
    static bool isCoodeskerDesktopTakeover(HWND fgHwnd) noexcept;

    /// 判断进程名是否属于 OneCommander 文件管理器
    static bool isOneCommanderWindow(std::wstring_view processNameLower) noexcept;

    /// 判断窗口类名与进程名是否属于 Arke 文件管理器主窗口（排除弹窗）
    static bool isArkeWindow(std::wstring_view rootClass, std::wstring_view processNameLower) noexcept;

    /// 判断窗口类名与进程名是否属于 Directory Opus 12/13 Lister 主窗口
    static bool isDirectoryOpusWindow(std::wstring_view rootClass, std::wstring_view processNameLower) noexcept;

    /// 判断焦点控件类名是否属于 Directory Opus 文件列表区（排除地址栏/搜索框/内联重命名/目录树）
    static bool isDirectoryOpusFileListClass(std::wstring_view focusClass) noexcept;

    /// 纯静态判定：Directory Opus 1000Hz 热路径是否应放行空格快速预览（100% 离线可测）
    static bool evaluateDirectoryOpusFastPath(
        std::wstring_view rootClass,
        std::wstring_view processNameLower,
        std::wstring_view focusClass,
        bool hasCaret,
        bool inMenuMode) noexcept;

    /// 判断窗口类名与进程名是否属于 XYplorer 文件管理器主窗口（强绑定 xyplorer.exe 防误伤其它 VB6 应用）
    static bool isXyplorerWindow(std::wstring_view rootClass, std::wstring_view processNameLower) noexcept;

    /// 判断焦点控件类名是否属于 XYplorer 文件列表区（排除地址栏/过滤框/目录树/按钮/输入法）
    static bool isXyplorerFileListClass(std::wstring_view focusClass) noexcept;

    /// 纯静态判定：XYplorer 1000Hz 热路径是否应放行空格快速预览（100% 离线可测）
    static bool evaluateXyplorerFastPath(
        std::wstring_view rootClass,
        std::wstring_view processNameLower,
        std::wstring_view focusClass,
        bool hasCaret,
        bool inMenuMode) noexcept;

    /// 判断窗口类名与进程名是否属于 360 桌面助手（独立分区盒或托管桌面层，零误伤浏览器/编辑器）
    static bool isDesktop360Window(std::wstring_view rootClass, std::wstring_view processNameLower) noexcept;

    /// 纯静态判定：360 桌面助手 1000Hz 热路径是否应放行空格快速预览（支持独立盒子与 Progman/WorkerW 托管层）
    static bool evaluateDesktop360FastPath(
        std::wstring_view rootClass,
        std::wstring_view processNameLower,
        std::wstring_view focusClass,
        std::wstring_view focusProcessNameLower,
        bool hasCaret,
        bool inMenuMode) noexcept;

    /// 安全有界读取标准 SysListView32 当前焦点/选中项文本（同进程直读 + 跨进程 RAII VirtualAllocEx 兼容 32/64 位）
    static std::wstring readListViewFocusedTextBounded(HWND listViewHwnd);

    /// 清洗 Total Commander 列表项显示文本（剥离多列 Tab、目录方括号，拒绝 ".." / "."）
    static std::wstring parseTotalCommanderItemName(std::wstring_view rawItemText);

    /// 清洗 OneCommander 列表/网格项显示文本（剥离列分隔、前后空白，拒绝 "." / ".."）
    static std::wstring parseOneCommanderItemName(std::wstring_view rawItemText);

    /// 根据选中项名称在候选目录列表中解析真实存在的本地文件路径（支持隐藏扩展名及 .lnk/.url 匹配）
    static std::optional<std::wstring> resolveItemInCandidateDirectories(
        std::wstring_view itemName,
        const std::vector<std::wstring>& candidateDirs);

    /// 解析 Windows 文件对话框面包屑中的系统特殊目录显示名（支持全语言 SHGFI_DISPLAYNAME 与中英文别名兜底）
    static std::wstring resolveDialogKnownFolderDirectory(std::wstring_view specialFolderName);

private:
    QuickLookSelectionRegistry();
    ~QuickLookSelectionRegistry() = default;
    QuickLookSelectionRegistry(const QuickLookSelectionRegistry&) = delete;
    QuickLookSelectionRegistry& operator=(const QuickLookSelectionRegistry&) = delete;

    std::atomic<uint32_t> m_adapterMask{QuickLookAdapterMask::kDefaultAll};
    mutable std::mutex m_providersMutex;
    std::vector<std::shared_ptr<IQuickLookSelectionProvider>> m_providers;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_QUICKLOOKSELECTIONPROVIDER_H
