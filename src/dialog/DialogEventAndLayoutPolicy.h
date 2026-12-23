/**
 * Tools3000 - High Performance Windows Productivity Suite
 *
 * Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors
 *
 * Licensed under the GPL-3.0 License.
 */

#pragma once

#include <windows.h>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cwctype>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::dialog {

/// 文件对话框架构 MECE 分类
enum class DialogArchitecture : uint8_t {
    Unknown = 0,
    ModernIFileDialog = 1,       // Vista+ COM IFileOpenDialog / IFileSaveDialog (DUIViewWndClassName / DirectUIHWND / Address Band Root)
    LegacyExplorer = 2,          // OFN_EXPLORER: 含 SHELLDLL_DefView 但无 DirectUIHWND / Address Band
    ClassicOpenFileName = 3,     // 经典 OPENFILENAME: 含 edt1 (1152) / cmb13 (1148) 但无 SHELLDLL_DefView
    BrowseForFolder = 4,         // SHBrowseForFolder (SysTreeView32 / NamespaceTreeControl)
    CustomExtractPathDialog = 5, // 第三方解压/压缩路径对话框（如 WinRAR #32770，可零侵入扩展 7-Zip/Bandizip）
};

/// 第三方自定义解压/压缩路径对话框适配策略描述符（开放封闭：新增压缩工具仅需追加条目）
struct CustomExtractDialogPolicy {
    std::wstring_view processNameLower;
    bool allowTabControl{true};
    bool requireTreeView{true};
};

/// 判断进程名是否命中受支持的自定义解压/压缩路径对话框策略（大小写不敏感，零 I/O）
inline bool isCustomExtractPathDialogProcess(std::wstring_view processName) noexcept {
    if (processName.empty()) return false;
    static constexpr CustomExtractDialogPolicy kPolicies[] = {
        {L"winrar.exe", true, true},
    };
    auto ieq = [](std::wstring_view a, std::wstring_view b) noexcept -> bool {
        if (a.size() != b.size()) return false;
        for (size_t i = 0; i < a.size(); ++i) {
            const wchar_t ca = (a[i] >= L'A' && a[i] <= L'Z') ? static_cast<wchar_t>(a[i] + (L'a' - L'A')) : a[i];
            const wchar_t cb = (b[i] >= L'A' && b[i] <= L'Z') ? static_cast<wchar_t>(b[i] + (L'a' - L'A')) : b[i];
            if (ca != cb) return false;
        }
        return true;
    };
    for (const auto& policy : kPolicies) {
        if (ieq(processName, policy.processNameLower)) {
            return true;
        }
    }
    return false;
}

/// 文件对话框业务模式 3 类分类（无法明确时保持 Unknown，按最安全模式处理）
enum class DialogMode : uint8_t {
    Unknown = 0,
    OpenFile = 1,
    SaveFile = 2,
    PickFolder = 3,
};

/// 对话框子控件结构信号（由单次 EnumChildWindows 采集，供纯函数分类与单元测试复用）
struct DialogStructureSignals {
    bool hasDefView{false};
    bool hasDirectUI{false};           // DUIViewWndClassName / DirectUIHWND
    bool hasAddressBand{false};        // Address Band Root / Breadcrumb Parent
    bool hasFileTypeCombo1136{false};  // ComboBox ID 1136 (cmb1 文件类型下拉框)
    bool hasFileNameEdit1152{false};   // Edit ID 1152 (edt1)
    bool hasFileNameCombo1148{false};  // ComboBoxEx32 / ComboBox ID 1148 (cmb13)
    bool hasAnyComboBox{false};
    bool hasTreeView{false};           // SysTreeView32 / NamespaceTreeControl
    bool hasOkButton{false};
    bool hasCancelButton{false};
    bool hasBackButton{false};
    bool hasApplyButton{false};
    bool hasTabControl{false};
    bool hasProgressIndicator{false};
    bool hasEditablePathInput{false};     // 存在可编辑单行路径输入框（ComboBox -> Edit 或独立 Edit）
    bool isCustomExtractPathHost{false};  // 进程命中 CustomExtractDialogPolicy（如 winrar.exe）
    int totalControls{0};
};

/// 对话框模式判定信号
struct DialogModeSignals {
    DialogArchitecture architecture{DialogArchitecture::Unknown};
    bool hasDirectUI{false};
    bool hasDefView{false};
    bool hasFileTypeCombo1136{false};
    bool hasFileNameEdit1152{false};
    bool fileNameEditHasInitialText{false};
    std::wstring okButtonText;
    std::wstring dialogTitle;
    std::wstring systemOpenButtonText;  // 来自 comdlg32.dll MUI 的系统"打开"按钮文本
    std::wstring systemSaveButtonText;  // 来自 comdlg32.dll MUI 的系统"保存"按钮文本
};

/// 内嵌搜索选中结果的安全动作决策
enum class SearchActionKind : uint8_t {
    NavigateFolderOnly = 0,          // 仅跳转目录（绝不修改底部文件名、绝不提交）
    NavigateAndFillFileName = 1,     // 跳转父目录并填入文件名（不自动提交）
    NavigateFillAndConfirmOpen = 2,  // 跳转父目录、填入文件名并触发打开（仅 OpenFile + Shift+Enter）
};

struct SearchActionDecision {
    SearchActionKind kind{SearchActionKind::NavigateFolderOnly};
    bool useParentDirectory{false};
};

inline bool shouldProcessDialogWinEvent(
    DWORD event,
    HWND hwnd,
    LONG idObject,
    LONG idChild
) noexcept {
    if (!hwnd) return false;
    // INVOKED 事件可能来自确认/取消按钮子窗口或无障碍子项，必须保留；
    // 其余事件只接收窗口自身，避免地址栏 Edit 隐藏时被误判为整个对话框关闭。
    if (event != EVENT_OBJECT_INVOKED && (idObject > 0 || idChild != CHILDID_SELF)) {
        return false;
    }
    return true;
}

/// 无 C-locale 依赖的 Unicode 小写折叠（覆盖 ASCII、拉丁扩展与西里尔字母，杜绝 "C" locale 下俄语大写无法匹配）
inline wchar_t foldUnicodeLowerInvariant(wchar_t ch) noexcept {
    if (ch >= L'A' && ch <= L'Z') {
        return static_cast<wchar_t>(ch + (L'a' - L'A'));
    }
    // Latin-1 Supplement 大写 (À..Ö, Ø..Þ)
    if ((ch >= 0x00C0 && ch <= 0x00D6) || (ch >= 0x00D8 && ch <= 0x00DE)) {
        return static_cast<wchar_t>(ch + 0x20);
    }
    // Cyrillic 基本大写 (А..Я -> а..я) 与 Ё -> ё
    if (ch >= 0x0410 && ch <= 0x042F) {
        return static_cast<wchar_t>(ch + 0x20);
    }
    if (ch == 0x0401) {
        return static_cast<wchar_t>(0x0451);
    }
    return ch;
}

/// 标准化按钮/标题文本：移除 '&' 助记符、括号快捷键（如 (&O)/(&S)）与首尾空白，并转为小写
inline std::wstring normalizeDialogUiLabel(std::wstring_view raw) {
    std::wstring cleaned;
    cleaned.reserve(raw.size());
    for (size_t i = 0; i < raw.size(); ++i) {
        const wchar_t ch = raw[i];
        if (ch == L'&') continue;
        // 剥离尾部如 "(&O)" / "(O)" / "（O）" 类助记括号
        if ((ch == L'(' || ch == L'\xFF08') && i + 2 < raw.size()) {
            const size_t closeParen = raw.find_first_of(L")\xFF09", i + 1);
            if (closeParen != std::wstring_view::npos && closeParen - i <= 4) {
                i = closeParen;
                continue;
            }
        }
        cleaned.push_back(foldUnicodeLowerInvariant(ch));
    }
    while (!cleaned.empty() && (std::iswspace(cleaned.front()) || cleaned.front() == L'.' || cleaned.front() == L'\x2026')) {
        cleaned.erase(cleaned.begin());
    }
    while (!cleaned.empty() && (std::iswspace(cleaned.back()) || cleaned.back() == L'.' || cleaned.back() == L'\x2026')) {
        cleaned.pop_back();
    }
    return cleaned;
}

/// MECE 文件对话框架构纯函数分类器
inline DialogArchitecture classifyDialogArchitecture(const DialogStructureSignals& s) noexcept {
    // 优先匹配受支持的自定义解压/压缩路径对话框（如 WinRAR #32770）：
    // 明确豁免 SysTabControl32 引发的属性页误杀，同时仍受向导后退按钮与进度框约束保护。
    if (s.isCustomExtractPathHost && s.hasTreeView && s.hasEditablePathInput && s.hasOkButton &&
        !s.hasBackButton && !s.hasProgressIndicator) {
        return DialogArchitecture::CustomExtractPathDialog;
    }

    if (s.hasBackButton || s.hasApplyButton || s.hasTabControl || s.hasProgressIndicator) {
        return DialogArchitecture::Unknown;
    }
    if (!s.hasOkButton) {
        return DialogArchitecture::Unknown;
    }

    // 1. ModernIFileDialog: 具备 DUIViewWndClassName / DirectUIHWND 或 Address Band Root / Breadcrumb Parent
    if ((s.hasDirectUI || s.hasAddressBand) && (s.hasDefView || (s.hasDirectUI && s.hasAddressBand))) {
        return DialogArchitecture::ModernIFileDialog;
    }

    // 2. LegacyExplorer (OFN_EXPLORER): 含 SHELLDLL_DefView 但无 DirectUIHWND 且无 Address Band
    if (s.hasDefView) {
        return DialogArchitecture::LegacyExplorer;
    }

    // 3. BrowseForFolder: 含 SysTreeView32 / NamespaceTreeControl + 确认 + 取消，且控件数在合理范围内
    if (s.hasTreeView && s.hasCancelButton && s.totalControls <= 18 &&
        !s.hasFileNameEdit1152 && !s.hasFileNameCombo1148) {
        return DialogArchitecture::BrowseForFolder;
    }

    // 4. ClassicOpenFileName: 经典 OPENFILENAME（具备 edt1:1152 或 cmb13:1148）
    if (s.hasFileNameEdit1152 || s.hasFileNameCombo1148) {
        return DialogArchitecture::ClassicOpenFileName;
    }

    return DialogArchitecture::Unknown;
}

/// 文件对话框 3 模式精确分类器（结合结构指纹 + comdlg32.dll MUI + 8 语种词表 + 预填保守安全兜底）
inline DialogMode classifyDialogMode(const DialogModeSignals& s) {
    if (s.architecture == DialogArchitecture::Unknown) {
        return DialogMode::Unknown;
    }
    if (s.architecture == DialogArchitecture::BrowseForFolder ||
        s.architecture == DialogArchitecture::CustomExtractPathDialog) {
        return DialogMode::PickFolder;
    }

    const std::wstring okNorm = normalizeDialogUiLabel(s.okButtonText);
    const std::wstring titleNorm = normalizeDialogUiLabel(s.dialogTitle);
    const std::wstring sysOpenNorm = normalizeDialogUiLabel(s.systemOpenButtonText);
    const std::wstring sysSaveNorm = normalizeDialogUiLabel(s.systemSaveButtonText);

    auto containsAny = [](const std::wstring& hay, std::initializer_list<std::wstring_view> needles) -> bool {
        if (hay.empty()) return false;
        for (const auto& n : needles) {
            if (!n.empty() && hay.find(n) != std::wstring::npos) return true;
        }
        return false;
    };

    // 1. 优先检查全 8 语种明确的“选择文件夹”按钮/标题词表
    //    注意：Win11 现代 IFileOpenDialog / IFileSaveDialog 在未调用 SetFileTypes 时可能不含
    //    Win32 ComboBox 1136，因此绝不能在检查确定按钮文案前凭 !hasFileTypeCombo1136 提前误判为 PickFolder！
    static constexpr std::initializer_list<std::wstring_view> kPickFolderKeywords = {
        L"选择文件夹", L"选择目录", L"選擇資料夾", L"選擇目錄",
        L"select folder", L"choose folder", L"pick folder", L"browse for folder",
        L"フォルダーの選択", L"フォルダの選択", L"フォルダーを選択",
        L"폴더 선택",
        L"выбор папки", L"выбрать папку",
        L"selecionar pasta", L"escolher pasta",
        L"seleccionar carpeta", L"elegir carpeta"
    };
    if (containsAny(okNorm, kPickFolderKeywords)) {
        return DialogMode::PickFolder;
    }

    // 2. 按钮文本精确匹配 comdlg32.dll 系统 MUI 标准按钮文本
    if (!sysSaveNorm.empty() && okNorm == sysSaveNorm) {
        return DialogMode::SaveFile;
    }
    if (!sysOpenNorm.empty() && okNorm == sysOpenNorm) {
        // 二次防御：如果标题显式包含“另存为/Save As”，绝不误判为 OpenFile
        static constexpr std::initializer_list<std::wstring_view> kSaveTitleGuards = {
            L"另存为", L"另存新檔", L"另存新档", L"save as", L"名前を付けて保存",
            L"다른 이름으로 저장", L"сохранить как", L"salvar como", L"guardar como"
        };
        if (containsAny(titleNorm, kSaveTitleGuards)) {
            return DialogMode::SaveFile;
        }
        return DialogMode::OpenFile;
    }

    // 3. 全 8 语种 Save / Open 按钮兜底词表（优先检查 Save，宁可保守绝不误覆盖保存文件名）
    static constexpr std::initializer_list<std::wstring_view> kSaveKeywords = {
        L"保存", L"另存", L"导出", L"儲存", L"匯出",
        L"save", L"export",
        L"書き出し", L"エクスポート",
        L"저장", L"내보내기",
        L"сохранить", L"экспорт",
        L"salvar", L"exportar",
        L"guardar"
    };
    static constexpr std::initializer_list<std::wstring_view> kOpenKeywords = {
        L"打开", L"导入", L"開啟", L"匯入",
        L"open", L"import", L"choose file", L"select file",
        L"開く", L"インポート",
        L"열기", L"가져오기",
        L"открыть", L"импорт",
        L"abrir", L"importar"
    };

    if (containsAny(okNorm, kSaveKeywords)) {
        return DialogMode::SaveFile;
    }
    if (containsAny(titleNorm, kSaveKeywords)) {
        return DialogMode::SaveFile;
    }
    if (containsAny(okNorm, kOpenKeywords)) {
        return DialogMode::OpenFile;
    }
    if (containsAny(titleNorm, kOpenKeywords)) {
        // 如果文件名输入框初始已预填默认名称且按钮不是明确的“打开”（如“确定/OK”），按保守策略归类为 SaveFile/Unknown
        if (s.fileNameEditHasInitialText && okNorm != L"open" && okNorm != L"打开" && okNorm != L"開啟") {
            return DialogMode::SaveFile;
        }
        return DialogMode::OpenFile;
    }

    // 4. 按钮与标题均未命中明确词表时，再结合 Modern PickFolder 结构指纹与预填文件名兜底
    if (s.architecture == DialogArchitecture::ModernIFileDialog &&
        s.hasDirectUI && s.hasDefView && !s.hasFileTypeCombo1136 &&
        !s.fileNameEditHasInitialText) {
        return DialogMode::PickFolder;
    }
    if (!s.hasFileTypeCombo1136 && !s.hasFileNameEdit1152 && containsAny(titleNorm, kPickFolderKeywords)) {
        return DialogMode::PickFolder;
    }
    if (s.fileNameEditHasInitialText) {
        return DialogMode::SaveFile;
    }
    return DialogMode::Unknown;
}

/// 内嵌搜索确认跳转安全策略（Save As / Unknown 铁壁保护）
inline SearchActionDecision decideInlineSearchAction(
    DialogMode mode,
    bool itemIsDirectory,
    bool ctrlPressed,
    bool shiftPressed
) noexcept {
    if (itemIsDirectory) {
        return {SearchActionKind::NavigateFolderOnly, false};
    }
    if (ctrlPressed) {
        return {SearchActionKind::NavigateFolderOnly, true};
    }
    if (mode == DialogMode::OpenFile) {
        return {
            shiftPressed ? SearchActionKind::NavigateFillAndConfirmOpen
                         : SearchActionKind::NavigateAndFillFileName,
            true
        };
    }
    // SaveFile / PickFolder / Unknown: 强制只跳父目录，绝不覆写文件名、绝不提交！
    return {SearchActionKind::NavigateFolderOnly, true};
}

/// 现代 IFileDialog 零 SendInput 回退护栏：
/// 仅在明确为 OpenFile 或 SaveFile 且非安装向导时，才允许回退使用底部 Edit 1152（带尾斜杠目录 + 原文件名无损恢复）切目录；
/// 严格禁止 PickFolder (FOS_PICKFOLDERS) 与 Unknown 模式触发 IDOK 回退，彻底杜绝误提交关闭文件夹选择器。
inline constexpr bool canUseModernFileNameBoxFallback(
    DialogArchitecture architecture,
    DialogMode mode,
    bool isInstallerOrWizard
) noexcept {
    if (isInstallerOrWizard || architecture != DialogArchitecture::ModernIFileDialog) {
        return false;
    }
    return mode == DialogMode::OpenFile || mode == DialogMode::SaveFile;
}

/// 根据面包屑工具栏屏幕左右边界与最右侧可见子项右边界，计算可安全点击激活地址栏的客户区空白 X 坐标。
/// 若剩余空白宽度不足 minGapPx（如超深层路径已撑满工具栏），返回 -1 交由外层改走边缘/前导图标兜底点。
inline constexpr int computeBreadcrumbBlankClickX(
    LONG barLeft,
    LONG barRight,
    LONG maxVisibleItemRight,
    int minGapPx = 8
) noexcept {
    const LONG barWidth = barRight - barLeft;
    if (barWidth < 24) return -1;
    const LONG safeMinGap = minGapPx > 2 ? minGapPx : 2;
    const LONG itemRightClamped = (std::max)(barLeft, (std::min)(maxVisibleItemRight, barRight));
    const LONG trailingGap = barRight - itemRightClamped;
    if (trailingGap < safeMinGap) return -1;
    const LONG targetScreenX = itemRightClamped + trailingGap / 2;
    const LONG clientX = targetScreenX - barLeft;
    return static_cast<int>(std::clamp<LONG>(clientX, 4, barWidth - 4));
}

/// 纯函数解析快速跳转候选路径：当文件管理器返回普通文件（例如在资源管理器中浏览 .zip 压缩文件夹）时，
/// 自动安全降级为其父目录路径，避免快速跳转因非目录属性被拒绝。
inline std::wstring resolveQuickJumpDirectoryCandidate(
    std::wstring_view rawPath,
    bool pathIsDirectory,
    bool pathIsRegularFile
) {
    if (rawPath.empty()) return {};
    if (pathIsDirectory) {
        return std::wstring(rawPath);
    }
    if (!pathIsRegularFile) {
        return {};
    }
    std::wstring normalized(rawPath);
    while (normalized.size() > 3 && (normalized.back() == L'\\' || normalized.back() == L'/')) {
        normalized.pop_back();
    }
    const size_t sep = normalized.find_last_of(L"\\/");
    if (sep == std::wstring::npos || sep == 0) {
        return {};
    }
    // 保留盘符根目录尾斜杠（例如 "D:\\"）
    if (sep == 2 && std::iswalpha(normalized[0]) && normalized[1] == L':') {
        return normalized.substr(0, 3);
    }
    return normalized.substr(0, sep);
}

/// 高分屏混合 DPI 缩放计算：对 DPI-Unaware 老程序使用 max(scaleForWindow, scaleForMonitor) 防止胶囊过小
inline float computeEffectiveDialogDpiScale(float windowScale, float monitorScale) noexcept {
    const float safeWin = std::clamp(windowScale, 0.75f, 4.0f);
    const float safeMon = std::clamp(monitorScale, 0.75f, 4.0f);
    return (std::max)(safeWin, safeMon);
}

inline bool isBottomDockPosition(std::string_view posConfig) noexcept {
    return posConfig == "bottom" || posConfig == "bottom-right" || posConfig == "bottom-center";
}

inline bool isCenterDockPosition(std::string_view posConfig) noexcept {
    return posConfig == "top-center" || posConfig == "bottom-center";
}

/// 兼容旧签名的水平安全定位计算（支持 top-right / top-center / bottom-right / bottom-center / top / bottom）
inline bool computeSafeRibbonHorizontalPlacement(
    const RECT& dlgRect,
    float dpiScale,
    int ribbonWidth,
    std::string_view posConfig,
    int& outPosX,
    int& outMaxAvailableWidth
) noexcept {
    const float safeScale = dpiScale > 0.1f ? dpiScale : 1.0f;
    const bool isBottom = isBottomDockPosition(posConfig);
    // 顶部停靠预留左上角图标+标题(112px*scale)与右上角三键(145px*scale)；
    // 底部停靠位于对话框外下缘，左右只需留 10px*scale 视觉边距。
    const int leftBound = dlgRect.left + static_cast<int>((isBottom ? 10.0f : 112.0f) * safeScale);
    const int rightBound = dlgRect.right - static_cast<int>((isBottom ? 10.0f : 145.0f) * safeScale);
    outMaxAvailableWidth = rightBound - leftBound;
    if (outMaxAvailableWidth < static_cast<int>(64.0f * safeScale)) {
        outPosX = leftBound;
        return false;
    }
    if (ribbonWidth <= 0 || ribbonWidth > outMaxAvailableWidth) {
        outPosX = leftBound;
        return false;
    }

    int posX = 0;
    if (isCenterDockPosition(posConfig)) {
        posX = dlgRect.left + ((dlgRect.right - dlgRect.left) - ribbonWidth) / 2;
    } else {
        posX = rightBound - ribbonWidth;
    }
    posX = (std::min)(posX, rightBound - ribbonWidth);
    posX = (std::max)(posX, leftBound);
    outPosX = posX;
    return true;
}

/// 计算包含垂直停靠（顶部标题栏内 vs 底部外缘，并自动钳制在屏幕工作区内）的完整定位
inline bool computeSafeRibbonPlacement(
    const RECT& frameRect,
    const RECT& monitorWorkArea,
    float dpiScale,
    int ribbonWidth,
    int ribbonHeight,
    std::string_view posConfig,
    int& outPosX,
    int& outPosY,
    int& outMaxAvailableWidth
) noexcept {
    if (!computeSafeRibbonHorizontalPlacement(
            frameRect, dpiScale, ribbonWidth, posConfig, outPosX, outMaxAvailableWidth)) {
        outPosY = frameRect.top;
        return false;
    }

    const float safeScale = dpiScale > 0.1f ? dpiScale : 1.0f;
    if (isBottomDockPosition(posConfig)) {
        const int gap = static_cast<int>(std::lround(4.0f * safeScale));
        int desiredY = frameRect.bottom + gap;
        // 如果贴在外下缘会超出工作区底边（例如对话框紧贴任务栏），则优雅内收至对话框底边内侧
        if (monitorWorkArea.bottom > monitorWorkArea.top &&
            desiredY + ribbonHeight > monitorWorkArea.bottom) {
            desiredY = (std::max)(
                static_cast<int>(monitorWorkArea.top),
                static_cast<int>(frameRect.bottom) - ribbonHeight - gap);
        }
        outPosY = desiredY;
    } else {
        outPosY = frameRect.top + static_cast<int>(std::lround(3.0f * safeScale));
    }
    return true;
}

/// 支持读取当前目录的文件管理器类型（按策略模式路由，Windows 资源管理器 + 主流第三方管理器）
enum class FileManagerKind : uint8_t {
    None = 0,
    WindowsExplorer = 1,   // CabinetWClass / ExploreWClass (Win10/Win11 多标签)
    TotalCommander = 2,    // TTOTAL_CMD
    DirectoryOpus = 3,     // dopus.lister
    Xyplorer = 4,          // XYplorer.exe
    QDir = 5,              // Q-Dir*.exe
    ModernThirdParty = 6,  // Files.exe / RustyFiles.exe / DoubleCmd.exe / FreeCommander.exe / MultiCommander.exe
    Arke = 7,              // ArkeWindow (官方 v1 命名管道 + WM_COPYDATA 集成协议)
    OneCommander = 8,      // OneCommander.exe (UIA AutomationId="CurrentPathGet" 直取)
    WinRar = 9,            // WinRarWindow / winrar.exe (支持浏览目录与压缩包自动降级父目录)
};

/// 可安全通过 UIA 导航的非标准文件对话框类型（纯 GPU 黑盒如 Blender 严禁匹配）
enum class NonStandardDialogKind : uint8_t {
    None = 0,
    QtFileDialog = 1,         // Qt5QWindow* / Qt6QWindow* (如 OBS / qBittorrent / WPS 部分弹窗)
    JetBrainsFileDialog = 2,  // SunAwtDialog (IDEA / PyCharm / WebStorm / CLion / GoLand / Rider 等)
};

/// 非标准对话框内可编辑输入框的语义角色 (Issue #66)
enum class NonStandardEditRole : uint8_t {
    None = 0,
    AddressBar = 1,    // 顶部地址/路径栏：直接填目录路径回车（不触碰底部文件名）
    FileNameEdit = 2,  // 底部文件名框：填目录路径 + 尾斜杠回车，随后恢复原文件名
};

/// 非标准对话框 UIA Edit 候选特征快照（纯值对象，零 Win32/UIA 依赖，100% 离线可单测）
struct NonStandardEditCandidate {
    int index = -1;
    std::wstring name;
    std::wstring automationId;
    std::wstring helpText;
    std::wstring className;
    std::wstring currentValue;
    // 相对对话框矩形的归一化坐标 [0, 1]（无有效矩形时 < 0）
    float relCenterX = -1.0f;
    float relCenterY = -1.0f;
    float relWidth = -1.0f;
    bool hasKeyboardFocus = false;
};

/// 非标准对话框目标输入框决策结果
struct NonStandardEditSelection {
    int index = -1;
    NonStandardEditRole role = NonStandardEditRole::None;
    int score = -10000;
};

inline std::wstring toLowerAsciiW(std::wstring_view raw) {
    std::wstring out;
    out.reserve(raw.size());
    for (wchar_t ch : raw) {
        out.push_back(foldUnicodeLowerInvariant(ch));
    }
    return out;
}

/// 纯函数识别支持的文件管理器窗口类型（结合 Win32 类名与可执行文件名，零磁盘 I/O）
inline FileManagerKind classifyFileManagerWindow(
    std::wstring_view className,
    std::wstring_view processName) noexcept {
    if (className == L"CabinetWClass" || className == L"ExploreWClass") {
        return FileManagerKind::WindowsExplorer;
    }
    if (className == L"TTOTAL_CMD") {
        return FileManagerKind::TotalCommander;
    }
    if (className == L"dopus.lister") {
        return FileManagerKind::DirectoryOpus;
    }
    if (className == L"ArkeWindow") {
        return FileManagerKind::Arke;
    }
    if (className == L"ArkeWindow.Popup") {
        return FileManagerKind::None;
    }
    if (className == L"WinRarWindow") {
        return FileManagerKind::WinRar;
    }

    auto ieq = [](std::wstring_view a, std::wstring_view b) noexcept -> bool {
        if (a.size() != b.size()) return false;
        for (size_t i = 0; i < a.size(); ++i) {
            if (foldUnicodeLowerInvariant(a[i]) != foldUnicodeLowerInvariant(b[i])) return false;
        }
        return true;
    };

    if (ieq(processName, L"winrar.exe") && className != L"#32770") {
        return FileManagerKind::WinRar;
    }

    if (ieq(processName, L"arke.exe")) {
        return FileManagerKind::Arke;
    }
    if (ieq(processName, L"onecommander.exe") || ieq(processName, L"onecommanderv3.exe")) {
        return FileManagerKind::OneCommander;
    }
    if (ieq(processName, L"xyplorer.exe")) {
        return FileManagerKind::Xyplorer;
    }
    if (ieq(processName, L"q-dir.exe") || ieq(processName, L"q-dir_x64.exe") || ieq(processName, L"q-dir_x86.exe")) {
        return FileManagerKind::QDir;
    }
    if (ieq(processName, L"totalcmd.exe") || ieq(processName, L"totalcmd64.exe")) {
        return FileManagerKind::TotalCommander;
    }
    if (ieq(processName, L"dopus.exe") && className.find(L"dopus") != std::wstring_view::npos) {
        return FileManagerKind::DirectoryOpus;
    }
    if (ieq(processName, L"rustyfiles.exe") && className != L"#32770") {
        return FileManagerKind::ModernThirdParty;
    }
    if (ieq(processName, L"files.exe") ||
        ieq(processName, L"files-dev.exe") ||
        ieq(processName, L"doublecmd.exe") ||
        ieq(processName, L"freecommander.exe") ||
        ieq(processName, L"multicommander.exe") ||
        ieq(processName, L"explorer++.exe") ||
        ieq(processName, L"fpilot.exe")) {
        return FileManagerKind::ModernThirdParty;
    }
    return FileManagerKind::None;
}

/// 纯函数识别可安全按需导航的非标准文件对话框候选（仅在用户显式按快捷键时做 UIA 二次校验）
inline NonStandardDialogKind classifyNonStandardDialogCandidate(
    std::wstring_view className,
    std::wstring_view processName,
    bool hasOwnerOrPopupStyle) noexcept {
    if (className.empty() || className == L"#32770") {
        return NonStandardDialogKind::None;
    }

    auto ieq = [](std::wstring_view a, std::wstring_view b) noexcept -> bool {
        if (a.size() != b.size()) return false;
        for (size_t i = 0; i < a.size(); ++i) {
            if (foldUnicodeLowerInvariant(a[i]) != foldUnicodeLowerInvariant(b[i])) return false;
        }
        return true;
    };

    if (className == L"SunAwtDialog") {
        if (ieq(processName, L"idea64.exe") || ieq(processName, L"idea.exe") ||
            ieq(processName, L"pycharm64.exe") || ieq(processName, L"pycharm.exe") ||
            ieq(processName, L"webstorm64.exe") || ieq(processName, L"webstorm.exe") ||
            ieq(processName, L"clion64.exe") || ieq(processName, L"clion.exe") ||
            ieq(processName, L"goland64.exe") || ieq(processName, L"goland.exe") ||
            ieq(processName, L"rider64.exe") || ieq(processName, L"rider.exe") ||
            ieq(processName, L"phpstorm64.exe") || ieq(processName, L"rubymine64.exe") ||
            ieq(processName, L"datagrip64.exe") || ieq(processName, L"studio64.exe")) {
            return NonStandardDialogKind::JetBrainsFileDialog;
        }
    }

    if (hasOwnerOrPopupStyle &&
        (className.rfind(L"Qt5QWindow", 0) == 0 || className.rfind(L"Qt6QWindow", 0) == 0)) {
        return NonStandardDialogKind::QtFileDialog;
    }

    return NonStandardDialogKind::None;
}

/// 判断进程名是否属于 WPS Office 套件（其定制 Qt 另存为窗顶部常驻右上角搜索框与可折叠面包屑地址栏）
inline bool isWpsOfficeProcessName(std::wstring_view processName) noexcept {
    if (processName.empty()) return false;
    const size_t slash = processName.find_last_of(L"\\/");
    if (slash != std::wstring_view::npos) {
        processName = processName.substr(slash + 1);
    }
    auto ieq = [](std::wstring_view a, std::wstring_view b) noexcept -> bool {
        if (a.size() != b.size()) return false;
        for (size_t i = 0; i < a.size(); ++i) {
            if (foldUnicodeLowerInvariant(a[i]) != foldUnicodeLowerInvariant(b[i])) return false;
        }
        return true;
    };
    return ieq(processName, L"wps.exe") ||
           ieq(processName, L"et.exe") ||
           ieq(processName, L"wpp.exe") ||
           ieq(processName, L"wpspdf.exe") ||
           ieq(processName, L"ksolaunch.exe");
}

/// 文件对话框宿主分类策略抽象（彻底解耦全链路 #32770 硬编码，支持标准窗与可挂助手非标窗统一编排）
enum class DialogHostKind : uint8_t {
    None = 0,
    StandardWin32 = 1,       // 标准 Win32 #32770 文件对话框
    NonStandardOverlay = 2,  // 支持挂载可视化胶囊条与内嵌搜索的非标准文件对话框（WPS 定制 Qt / Qt5/Qt6 / JetBrains）
};

/// 宿主候选快筛输入信号（纯值对象，零 Win32/UIA 依赖，100% 离线可单测）
struct DialogHostCandidateSignals {
    std::wstring_view className;
    std::wstring_view processName;
    std::wstring_view windowTitle;
    bool isVisible{false};
    bool isMinimized{false};
    bool hasOwnerOrPopupStyle{false};
    int widthPx{0};
    int heightPx{0};
    float dpiScale{1.0f};
};

/// 统一文件对话框宿主策略描述符（SSOT）
struct DialogHostDescriptor {
    DialogHostKind hostKind{DialogHostKind::None};
    NonStandardDialogKind nonStandardKind{NonStandardDialogKind::None};
    DialogMode inferredMode{DialogMode::Unknown};
    bool isWpsOffice{false};
    bool supportsRibbonOverlay{false};
    bool supportsInlineSearch{false};
    bool requiresAsyncUiaVerification{false};
};

inline constexpr float kNonStandardDialogMinLogicalWidthDp  = 460.0f;
inline constexpr float kNonStandardDialogMinLogicalHeightDp = 300.0f;

/// 大小写不敏感子串检查（零堆分配，专供快筛层使用）
inline bool containsAsciiIgnoreCaseW(std::wstring_view haystack, std::wstring_view needle) noexcept {
    if (needle.empty() || haystack.size() < needle.size()) return false;
    for (size_t i = 0; i + needle.size() <= haystack.size(); ++i) {
        bool match = true;
        for (size_t j = 0; j < needle.size(); ++j) {
            if (foldUnicodeLowerInvariant(haystack[i + j]) != foldUnicodeLowerInvariant(needle[j])) {
                match = false;
                break;
            }
        }
        if (match) return true;
    }
    return false;
}

/// 判断类名是否命中 WPS Office 定制 Qt / 自绘文件对话框类名（显式排除主文档框架与系统浮层噪音）
inline bool isWpsCustomFileDialogClass(std::wstring_view className) noexcept {
    if (className.empty() || className == L"#32770") return false;

    auto ieq = [](std::wstring_view a, std::wstring_view b) noexcept -> bool {
        if (a.size() != b.size()) return false;
        for (size_t i = 0; i < a.size(); ++i) {
            if (foldUnicodeLowerInvariant(a[i]) != foldUnicodeLowerInvariant(b[i])) return false;
        }
        return true;
    };

    // 显式排除已知的 WPS 主编辑框架、阴影、右键菜单与提示浮层类名
    static constexpr std::wstring_view kExcludedClasses[] = {
        L"OpusApp", L"XLMAIN", L"PP12FrameClass", L"ksolaunch",
        L"Tooltips_class32", L"SysShadow", L"#32768", L"ComboLBox",
        L"IME", L"MSCTFIME UI", L"GHOST_WindowClass"
    };
    for (const auto ex : kExcludedClasses) {
        if (ieq(className, ex)) return false;
    }

    if (className.rfind(L"Qt5QWindow", 0) == 0 ||
        className.rfind(L"Qt6QWindow", 0) == 0 ||
        ieq(className, L"QWidget") ||
        containsAsciiIgnoreCaseW(className, L"QWindow")) {
        return true;
    }

    static constexpr std::wstring_view kWpsDialogClassTokens[] = {
        L"FileDialog", L"SaveAs", L"OpenDialog", L"KFile", L"KxFile",
        L"KWpsFile", L"WPSFile", L"KSave", L"KOpen"
    };
    for (const auto tok : kWpsDialogClassTokens) {
        if (containsAsciiIgnoreCaseW(className, tok)) {
            return true;
        }
    }
    return false;
}

/// WinEvent 热路径 0ms 类名快滤：无跨进程调用，直接挡掉 99.9% 的普通桌面应用窗口
inline bool isPotentialNonStandardDialogClassFast(std::wstring_view className) noexcept {
    if (className.empty() || className == L"#32770") return false;
    return className == L"SunAwtDialog" || isWpsCustomFileDialogClass(className);
}

/// 纯函数校验非标准文件对话框窗口标题语义（支持简/繁/英正向匹配 + 严格噪音与主文档窗排除）
inline DialogMode classifyNonStandardDialogTitleMode(std::wstring_view windowTitle) {
    const std::wstring norm = normalizeDialogUiLabel(windowTitle);
    if (norm.empty() || norm.size() > 64) {
        return DialogMode::Unknown;
    }
    // 问句/提示句标点（如“是否保存对文档的更改？”）绝非文件选择/另存为对话框
    if (norm.find_first_of(L"?\xFF1F!\xFF01\x3002") != std::wstring::npos) {
        return DialogMode::Unknown;
    }

    // 1. 强排除应用主窗后缀、文档扩展名与常见干扰弹窗标题（字体/设置/打印/查找/关于/模板/广告/提示）
    static constexpr std::wstring_view kNoiseKeywords[] = {
        // 应用主窗口后缀
        L"wps office", L"wps 文字", L"wps 表格", L"wps 演示", L"wps pdf",
        L"金山文档", L"金山办公", L"- wps", L"\u2014 wps",
        L"microsoft word", L"microsoft excel", L"powerpoint",
        // 文档文件名扩展名（防主编辑窗标题含“打开/保存”字样误命中）
        L".docx", L".doc", L".xlsx", L".xls", L".pptx", L".ppt",
        L".wps", L".et", L".dps", L".pdf", L".txt", L".rtf", L".csv",
        // 设置 / 选项 / 偏好
        L"设置", L"設定", L"选项", L"選項", L"偏好", L"首选项",
        L"settings", L"preferences", L"options", L"config",
        // 字体 / 排版 / 页面 / 打印
        L"字体", L"字型", L"字體", L"font",
        L"打印", L"列印", L"print",
        L"页面", L"頁面", L"page setup",
        L"段落", L"样式", L"樣式", L"页眉", L"页脚", L"水印", L"边框", L"超链接", L"批注", L"书签",
        L"paragraph", L"hyperlink", L"watermark", L"bookmark",
        L"预览", L"預覽", L"preview",
        // 查找 / 替换
        L"查找", L"替换", L"替換", L"取代", L"find", L"replace", L"search",
        // 关于 / 帮助 / 登录 / 会员 / 模板 / 广告 / 更新
        L"关于", L"關於", L"about", L"帮助", L"幫助", L"help",
        L"模板", L"範本", L"template",
        L"会员", L"會員", L"vip", L"广告", L"登录", L"登入", L"注册",
        L"login", L"sign in", L"account", L"upgrade", L"更新", L"升级",
        // 提示 / 确认 / 属性 / 向导 / 进度 / 安全
        L"提示", L"警告", L"错误", L"錯誤", L"确认", L"確認", L"通知", L"消息",
        L"notice", L"warning", L"error", L"alert", L"confirm", L"prompt", L"message",
        L"属性", L"屬性", L"properties",
        L"向导", L"精靈", L"wizard", L"安装", L"安裝", L"install", L"uninstall", L"setup",
        L"进度", L"進度", L"正在", L"progress", L"copying", L"moving", L"deleting",
        L"密码", L"密碼", L"password", L"加密", L"解密", L"encrypt",
        L"历史版本", L"版本历史", L"回收站", L"备份", L"共享", L"分享", L"协作",
        // WPS 非文件类插入弹窗
        L"插入表格", L"插入函数", L"插入图表", L"插入页码", L"插入公式", L"插入符号",
        L"insert table", L"insert function", L"insert chart", L"insert symbol"
    };
    auto isAsciiAlphaNum = [](wchar_t ch) noexcept -> bool {
        return (ch >= L'a' && ch <= L'z') || (ch >= L'A' && ch <= L'Z') || (ch >= L'0' && ch <= L'9');
    };
    auto isAsciiPhrase = [](std::wstring_view kw) noexcept -> bool {
        for (wchar_t ch : kw) {
            if (ch > 0x7F) return false;
        }
        return !kw.empty();
    };
    auto matchToken = [&](std::wstring_view kw) noexcept -> bool {
        if (kw.empty()) return false;
        const bool asciiWord = isAsciiPhrase(kw) && isAsciiAlphaNum(kw.front()) && isAsciiAlphaNum(kw.back());
        size_t pos = norm.find(kw);
        while (pos != std::wstring::npos) {
            if (!asciiWord) return true;
            const bool leftOk = (pos == 0) || !isAsciiAlphaNum(norm[pos - 1]);
            const size_t endPos = pos + kw.size();
            const bool rightOk = (endPos >= norm.size()) || !isAsciiAlphaNum(norm[endPos]);
            if (leftOk && rightOk) return true;
            pos = norm.find(kw, pos + 1);
        }
        return false;
    };

    for (const auto kw : kNoiseKeywords) {
        if (matchToken(kw)) {
            return DialogMode::Unknown;
        }
    }

    // 2. 正向文件对话框语义词表（PickFolder -> SaveFile -> OpenFile）
    static constexpr std::wstring_view kPickFolderTitles[] = {
        L"选择文件夹", L"选择目录", L"选择路径", L"選擇資料夾", L"選擇目錄",
        L"select folder", L"choose folder", L"pick folder",
        L"select directory", L"choose directory", L"browse for folder"
    };
    for (const auto kw : kPickFolderTitles) {
        if (matchToken(kw)) return DialogMode::PickFolder;
    }

    static constexpr std::wstring_view kSaveTitles[] = {
        L"另存为", L"另存新檔", L"另存新档", L"保存为", L"保存副本", L"保存文件", L"保存",
        L"儲存為", L"儲存檔案", L"儲存",
        L"导出为", L"导出", L"匯出為", L"匯出", L"輸出",
        L"save as", L"save copy", L"save file", L"save to", L"save",
        L"export as", L"export to", L"export"
    };
    for (const auto kw : kSaveTitles) {
        if (matchToken(kw)) return DialogMode::SaveFile;
    }

    static constexpr std::wstring_view kOpenTitles[] = {
        L"打开文件", L"打开本地文件", L"打开", L"開啟檔案", L"開啟", L"打開",
        L"插入图片", L"插入文件", L"插入对象", L"插入附件", L"插入视频", L"插入音频", L"插入",
        L"导入文件", L"导入数据", L"导入", L"匯入檔案", L"匯入",
        L"选择文件", L"选取文件", L"選擇檔案", L"選取檔案",
        L"浏览文件", L"浏览", L"瀏覽檔案", L"瀏覽",
        L"open file", L"open local", L"open",
        L"insert picture", L"insert image", L"insert file", L"insert",
        L"import file", L"import",
        L"select file", L"choose file", L"browse"
    };
    for (const auto kw : kOpenTitles) {
        if (matchToken(kw)) return DialogMode::OpenFile;
    }

    return DialogMode::Unknown;
}

/// 统一宿主候选快筛分类器（标准 #32770 零阻塞直通；非标对话框执行进程+类名+可见+DPI 尺寸+标题语义快筛）
inline DialogHostDescriptor classifyDialogHostCandidate(const DialogHostCandidateSignals& s) {
    DialogHostDescriptor desc{};
    if (s.className.empty()) return desc;

    const bool isWps = isWpsOfficeProcessName(s.processName);
    if (s.className == L"#32770") {
        desc.hostKind = DialogHostKind::StandardWin32;
        desc.nonStandardKind = NonStandardDialogKind::None;
        desc.isWpsOffice = isWps;
        desc.supportsRibbonOverlay = true;
        desc.supportsInlineSearch = true;
        desc.requiresAsyncUiaVerification = false;
        return desc;
    }

    // 非标窗口快筛防误挂门禁 1：必须可见且未最小化
    if (!s.isVisible || s.isMinimized) {
        return desc;
    }

    // 非标窗口快筛防误挂门禁 2：DPI 归一化尺寸必须达到文件对话框合理阈值（>= 460dp x 300dp）
    const float safeDpi = std::clamp(s.dpiScale > 0.1f ? s.dpiScale : 1.0f, 0.75f, 4.0f);
    const float logicalW = static_cast<float>(s.widthPx) / safeDpi;
    const float logicalH = static_cast<float>(s.heightPx) / safeDpi;
    if (logicalW < kNonStandardDialogMinLogicalWidthDp ||
        logicalH < kNonStandardDialogMinLogicalHeightDp) {
        return desc;
    }

    // 非标窗口快筛防误挂门禁 3：窗口标题必须命中明确文件对话框语义且不含干扰词
    const DialogMode titleMode = classifyNonStandardDialogTitleMode(s.windowTitle);
    if (titleMode == DialogMode::Unknown) {
        return desc;
    }

    // 通道 A：WPS Office 定制文件对话框（兼容无 GW_OWNER / 非 WS_POPUP 的独立顶级另存为/打开窗）
    if (isWps && isWpsCustomFileDialogClass(s.className)) {
        desc.hostKind = DialogHostKind::NonStandardOverlay;
        desc.nonStandardKind = NonStandardDialogKind::QtFileDialog;
        desc.inferredMode = titleMode;
        desc.isWpsOffice = true;
        desc.supportsRibbonOverlay = true;
        desc.supportsInlineSearch = true;
        desc.requiresAsyncUiaVerification = true;
        return desc;
    }

    // 通道 B：通用 Qt5/Qt6 与 JetBrains SunAwtDialog 文件对话框
    const NonStandardDialogKind nsKind =
        classifyNonStandardDialogCandidate(s.className, s.processName, s.hasOwnerOrPopupStyle);
    if (nsKind != NonStandardDialogKind::None) {
        desc.hostKind = DialogHostKind::NonStandardOverlay;
        desc.nonStandardKind = nsKind;
        desc.inferredMode = titleMode;
        desc.isWpsOffice = false;
        desc.supportsRibbonOverlay = true;
        desc.supportsInlineSearch = true;
        desc.requiresAsyncUiaVerification = true;
        return desc;
    }

    return desc;
}

/// 异步 UIA 二次确认输入信号（纯值对象，供离线单测与 DialogNavigator 共享）
struct NonStandardUiaVerificationSignals {
    NonStandardDialogKind kind{NonStandardDialogKind::None};
    bool isWpsOffice{false};
    bool hasButton{false};
    bool hasFileListOrTree{false};
    bool hasBreadcrumbAddressContainer{false};
    bool hasLocalPathIndicator{false};
    bool hasCloudOnlyIndicator{false};
    NonStandardEditSelection bestEdit{};
};

/// 纯函数验证异步 UIA 采集的非标窗口特征是否确认为本地可导航文件对话框（排除纯云端/设置/表单误挂）
inline bool verifyNonStandardDialogUiaSignals(const NonStandardUiaVerificationSignals& s) noexcept {
    if (s.kind == NonStandardDialogKind::None || !s.hasButton || !s.hasFileListOrTree) {
        return false;
    }

    const bool hasQualifiedEdit =
        (s.bestEdit.index >= 0 && s.bestEdit.role != NonStandardEditRole::None);
    if (s.kind == NonStandardDialogKind::JetBrainsFileDialog) {
        return hasQualifiedEdit && s.bestEdit.role == NonStandardEditRole::AddressBar;
    }

    // Qt / WPS 文件对话框：至少具备有效可写地址栏/文件名框，或 WPS 顶部折叠面包屑地址容器
    if (!hasQualifiedEdit && !(s.isWpsOffice && s.hasBreadcrumbAddressContainer)) {
        return false;
    }

    // 明确排除纯云端无任何本地路径/地址栏/面包屑特征的弹窗
    if (s.hasCloudOnlyIndicator &&
        s.bestEdit.role != NonStandardEditRole::AddressBar &&
        !s.hasLocalPathIndicator &&
        !s.hasBreadcrumbAddressContainer) {
        return false;
    }

    // WPS 进程若未见顶部地址栏、未见折叠面包屑、也未见本地路径线索，则底部文件名框必须达到高置信度门槛（>= 85）
    if (s.isWpsOffice &&
        s.bestEdit.role != NonStandardEditRole::AddressBar &&
        !s.hasBreadcrumbAddressContainer &&
        !s.hasLocalPathIndicator &&
        s.bestEdit.score < 85) {
        return false;
    }

    return true;
}

/// 校验浮层目标窗口句柄的类别一致性（标准窗严格校验 #32770；非标窗校验类名一致性）
inline bool validateOverlayTargetWindowClass(
    NonStandardDialogKind targetNonStandardKind,
    std::wstring_view actualClassName,
    std::wstring_view expectedClassName) noexcept {
    if (actualClassName.empty()) return false;
    if (targetNonStandardKind == NonStandardDialogKind::None) {
        return actualClassName == L"#32770";
    }
    return expectedClassName.empty() || actualClassName == expectedClassName;
}

/// 判断字符串是否形如本地盘符路径（如 C:\... / D:/...）或 UNC 共享路径（\\server\share）
inline bool looksLikeLocalOrUncPathText(std::wstring_view raw) noexcept {
    size_t start = 0;
    size_t end = raw.size();
    while (start < end && std::iswspace(raw[start])) ++start;
    while (end > start && std::iswspace(raw[end - 1])) --end;
    const std::wstring_view s = raw.substr(start, end - start);
    if (s.size() >= 3 && std::iswalpha(s[0]) && s[1] == L':' && (s[2] == L'\\' || s[2] == L'/')) {
        return true;
    }
    if (s.size() >= 2 && s[0] == L'\\' && s[1] == L'\\') {
        return true;
    }
    return false;
}

/// 严格识别非标准文件对话框中的「搜索/过滤/检索框」（Issue #66 根治）：
/// 只要名称、AutomationId、HelpText(placeholder) 或类名带搜索语义（哪怕同时包含「文件」如「搜索文件」），
/// 或无路径/文件名语义却位于典型的右上角搜索框热区，一律硬排除，严禁向搜索框写入跳转路径。
inline bool isLikelySearchOrFilterEdit(const NonStandardEditCandidate& c) {
    const std::wstring meta = toLowerAsciiW(c.name) + L" " +
                              toLowerAsciiW(c.automationId) + L" " +
                              toLowerAsciiW(c.helpText) + L" " +
                              toLowerAsciiW(c.className);

    static constexpr std::wstring_view kSearchKeywords[] = {
        L"search", L"find", L"filter", L"query", L"quicksearch",
        L"搜索", L"查找", L"筛选", L"检索", L"过滤",
        L"検索", L"검색", L"поиск", L"buscar", L"pesquisar"
    };
    for (const auto kw : kSearchKeywords) {
        if (meta.find(kw) != std::wstring::npos) {
            return true;
        }
    }

    // 即使 Qt 控件未暴露任何 AccessibleName / HelpText，若当前值不是路径且不具明确文件名/地址语义，
    // 但几何位置明确落在右上角典型搜索栏热区（上半区右侧偏窄），同样判定为疑似搜索框并硬排除
    const bool hasPathVal = looksLikeLocalOrUncPathText(c.currentValue);
    const bool hasExplicitFileOrAddrSemantic =
        meta.find(L"filename") != std::wstring::npos ||
        meta.find(L"file name") != std::wstring::npos ||
        meta.find(L"file_name") != std::wstring::npos ||
        meta.find(L"文件名") != std::wstring::npos ||
        meta.find(L"address") != std::wstring::npos ||
        meta.find(L"location") != std::wstring::npos ||
        meta.find(L"地址") != std::wstring::npos ||
        meta.find(L"路径") != std::wstring::npos;
    if (!hasPathVal && !hasExplicitFileOrAddrSemantic &&
        c.relCenterY >= 0.0f && c.relCenterY < 0.34f &&
        c.relCenterX > 0.58f &&
        c.relWidth > 0.0f && c.relWidth < 0.42f) {
        return true;
    }

    return false;
}

/// 纯函数多维打分引擎：从非标准对话框的所有可见可写 Edit 候选中精准挑选「地址栏」或「底部文件名框」
/// 1. 强排除一切搜索/筛选框（彻底杜绝「搜索文件」误命中「文件」子串导致 Ctrl+G 变成搜索）；
/// 2. 永远优先挑选顶部可编辑地址/路径栏（零触碰另存为原文件名）；
/// 3. 其次按语义 + 底部空间几何 + 预填文件名打分锁定底部文件名框；
/// 4. 若无任何合格候选则安全返回 index=-1（宁拒勿误）。
inline NonStandardEditSelection selectBestNonStandardEditCandidate(
    NonStandardDialogKind kind,
    const std::vector<NonStandardEditCandidate>& candidates) {
    NonStandardEditSelection bestAddress{};
    NonStandardEditSelection bestFileName{};

    for (const auto& c : candidates) {
        if (c.index < 0) continue;
        if (isLikelySearchOrFilterEdit(c)) continue;

        const std::wstring meta = toLowerAsciiW(c.name) + L" " +
                                  toLowerAsciiW(c.automationId) + L" " +
                                  toLowerAsciiW(c.helpText) + L" " +
                                  toLowerAsciiW(c.className);

        const bool hasPathVal = looksLikeLocalOrUncPathText(c.currentValue);
        const bool isFileNameSemantic =
            meta.find(L"filename") != std::wstring::npos ||
            meta.find(L"file name") != std::wstring::npos ||
            meta.find(L"file_name") != std::wstring::npos ||
            meta.find(L"fileedit") != std::wstring::npos ||
            meta.find(L"文件名") != std::wstring::npos ||
            meta.find(L"保存为") != std::wstring::npos ||
            meta.find(L"save as") != std::wstring::npos;
        const bool isAddressSemantic =
            !isFileNameSemantic &&
            (meta.find(L"address") != std::wstring::npos ||
             meta.find(L"location") != std::wstring::npos ||
             meta.find(L"look in") != std::wstring::npos ||
             meta.find(L"lookin") != std::wstring::npos ||
             meta.find(L"path") != std::wstring::npos ||
             meta.find(L"地址") != std::wstring::npos ||
             meta.find(L"路径") != std::wstring::npos ||
             meta.find(L"位置") != std::wstring::npos ||
             meta.find(L"当前目录") != std::wstring::npos);

        const bool hasGeom = (c.relCenterY >= 0.0f && c.relCenterX >= 0.0f);
        const bool inTopHalf = hasGeom && c.relCenterY < 0.48f;
        const bool inTopAddressZone = hasGeom && c.relCenterY < 0.38f && c.relCenterX < 0.68f;
        const bool inBottomZone = hasGeom && c.relCenterY >= 0.55f;
        const bool inDeepBottomZone = hasGeom && c.relCenterY >= 0.70f;

        if (kind == NonStandardDialogKind::JetBrainsFileDialog) {
            int score = 20;
            if (hasPathVal) score += 120;
            if (isAddressSemantic) score += 60;
            if (inTopAddressZone) score += 25;
            else if (inTopHalf) score += 10;
            if (c.relWidth >= 0.30f) score += 10;
            if (score > bestAddress.score) {
                bestAddress = {c.index, NonStandardEditRole::AddressBar, score};
            }
            continue;
        }

        // QtFileDialog (含 WPS 定制 Qt 另存为、OBS、qBittorrent 等)
        // A. 评估作为「地址/路径栏」的得分
        if ((hasPathVal && (!hasGeom || inTopHalf)) || isAddressSemantic) {
            int addrScore = 0;
            if (hasPathVal) addrScore += 140;
            if (isAddressSemantic) addrScore += 115;
            if (inTopAddressZone) addrScore += 25;
            else if (inTopHalf) addrScore += 10;
            if (inBottomZone && !hasPathVal) addrScore -= 60;
            if (c.relWidth >= 0.30f) addrScore += 10;
            if (c.hasKeyboardFocus) addrScore += 15;
            if (addrScore > bestAddress.score) {
                bestAddress = {c.index, NonStandardEditRole::AddressBar, addrScore};
            }
        }

        // B. 评估作为「底部文件名输入框」的得分
        {
            int fileScore = 0;
            if (isFileNameSemantic) fileScore += 95;
            else if (meta.find(L"file") != std::wstring::npos ||
                     meta.find(L"name") != std::wstring::npos ||
                     meta.find(L"文件") != std::wstring::npos ||
                     meta.find(L"名称") != std::wstring::npos) {
                fileScore += 45;
            }
            if (inBottomZone) fileScore += 70;
            if (inDeepBottomZone) fileScore += 20;
            if (hasGeom && c.relCenterY < 0.40f && !isFileNameSemantic) {
                fileScore -= 65;
            }
            if (c.relWidth >= 0.25f) fileScore += 15;
            if (!c.currentValue.empty() && !hasPathVal &&
                c.currentValue.find(L'\\') == std::wstring::npos &&
                c.currentValue.find(L'/') == std::wstring::npos) {
                fileScore += 25;
            }
            if (fileScore > bestFileName.score) {
                bestFileName = {c.index, NonStandardEditRole::FileNameEdit, fileScore};
            }
        }
    }

    if (kind == NonStandardDialogKind::JetBrainsFileDialog) {
        return (bestAddress.index >= 0 && bestAddress.score >= 20)
            ? bestAddress
            : NonStandardEditSelection{};
    }

    // Qt / WPS 对话框：优先命中明确地址栏（零触碰底部文件名），否则选得分达标的底部文件名框
    if (bestAddress.index >= 0 && bestAddress.score >= 90) {
        return bestAddress;
    }
    if (bestFileName.index >= 0 && bestFileName.score >= 30) {
        return bestFileName;
    }
    return NonStandardEditSelection{};
}

/// 判断路径是否指向常见压缩包文件扩展名（用于 WinRAR 来源端自动降级提取其父目录）
inline bool isArchiveFileExtensionW(std::wstring_view path) noexcept {
    if (path.empty()) return false;
    const size_t sep = path.find_last_of(L"\\/");
    const std::wstring_view fileName = (sep == std::wstring_view::npos) ? path : path.substr(sep + 1);
    const size_t dot = fileName.rfind(L'.');
    if (dot == std::wstring_view::npos || dot == 0 || dot + 1 >= fileName.size()) {
        return false;
    }
    const std::wstring_view ext = fileName.substr(dot);
    static constexpr std::wstring_view kArchiveExts[] = {
        L".rar", L".zip", L".7z", L".tar", L".gz", L".bz2", L".xz",
        L".tgz", L".tbz2", L".txz", L".zst", L".iso", L".cab", L".jar",
        L".arj", L".lzh", L".ace", L".uue", L".zipx", L".rev", L".001"
    };
    for (const auto& candidate : kArchiveExts) {
        if (ext.size() != candidate.size()) continue;
        bool eq = true;
        for (size_t i = 0; i < ext.size(); ++i) {
            if (foldUnicodeLowerInvariant(ext[i]) != candidate[i]) {
                eq = false;
                break;
            }
        }
        if (eq) return true;
    }
    return false;
}

/// 若路径指向压缩包文件，安全降级返回其父目录路径（保留盘符根目录尾斜杠）
inline std::wstring downgradeArchivePathToParentDir(std::wstring_view candidatePath) {
    if (candidatePath.empty()) return {};
    if (!isArchiveFileExtensionW(candidatePath)) {
        return std::wstring(candidatePath);
    }
    return resolveQuickJumpDirectoryCandidate(candidatePath, /*pathIsDirectory=*/false, /*pathIsRegularFile=*/true);
}

/// 纯函数从第三方文件管理器路径栏/标题栏原始文本中清洗并提取本地盘符或 UNC 目录路径
inline std::wstring extractDirectoryFromFileManagerText(
    FileManagerKind kind,
    std::wstring_view rawText) {
    if (rawText.empty()) return {};

    std::wstring s;
    s.reserve(rawText.size());
    for (wchar_t ch : rawText) {
        if (ch == 0x200E || ch == 0x200F || (ch >= 0x202A && ch <= 0x202E) || (ch >= 0x2066 && ch <= 0x2069)) {
            continue;
        }
        if (ch == L'\r' || ch == L'\n') break;
        s.push_back(ch);
    }

    auto trimSpaces = [](std::wstring& str) {
        while (!str.empty() && std::iswspace(str.front())) str.erase(str.begin());
        while (!str.empty() && std::iswspace(str.back())) str.pop_back();
    };
    trimSpaces(s);
    if (s.empty()) return {};

    // Total Commander TPathPanel 经典格式: "D:\Projects\Demo\*.*" 或 "D:\Projects\Demo\>"
    if (kind == FileManagerKind::TotalCommander) {
        while (!s.empty() && (s.back() == L'>' || std::iswspace(s.back()))) {
            s.pop_back();
        }
        if (s.size() >= 4 && s.compare(s.size() - 4, 4, L"\\*.*") == 0) {
            s.erase(s.size() - 4);
        } else if (s.size() >= 3 && s.compare(s.size() - 3, 3, L"*.*") == 0) {
            s.erase(s.size() - 3);
        } else if (s.size() >= 2 && s.compare(s.size() - 2, 2, L"\\*") == 0) {
            s.erase(s.size() - 2);
        }
    }

    // 剥离外部引号
    if (s.size() >= 2 && s.front() == L'"' && s.back() == L'"') {
        s = s.substr(1, s.size() - 2);
        trimSpaces(s);
    }

    // 若文本带前后装饰（如 "Address: D:\Work" 或 "D:\Work - XYplorer"），定位盘符或 UNC 起点
    size_t startPos = std::wstring::npos;
    for (size_t i = 0; i + 2 < s.size(); ++i) {
        if (std::iswalpha(s[i]) && s[i + 1] == L':' && (s[i + 2] == L'\\' || s[i + 2] == L'/')) {
            if (i == 0 || !std::iswalnum(s[i - 1])) {
                startPos = i;
                break;
            }
        }
    }
    if (startPos == std::wstring::npos) {
        const size_t uncPos = s.find(L"\\\\");
        if (uncPos != std::wstring::npos && uncPos + 3 < s.size() && s[uncPos + 2] != L'\\') {
            startPos = uncPos;
        }
    }
    if (startPos == std::wstring::npos) {
        // 兼容纯根盘符 "C:"
        if (s.size() == 2 && std::iswalpha(s[0]) && s[1] == L':') {
            return s + L"\\";
        }
        return {};
    }

    std::wstring candidate = s.substr(startPos);
    // 剥离常见窗体标题尾缀如 " - XYplorer" / " - Directory Opus" / " - RustyFiles" / " - WinRAR"
    for (const wchar_t* sep : {L" - XYplorer", L" - Directory Opus", L" - Total Commander",
                               L" - OneCommander", L" - Files", L" - RustyFiles",
                               L" \u2014 RustyFiles", L" \u2013 RustyFiles", L" | RustyFiles",
                               L" - FreeCommander", L" - Q-Dir", L" - WinRAR"}) {
        const size_t pos = candidate.find(sep);
        if (pos != std::wstring::npos) {
            candidate.erase(pos);
        }
    }
    trimSpaces(candidate);

    // 若路径被外层括号包裹（如 "Tools3000 (C:\repo\Tools3000) - RustyFiles"），仅剥离多余未配对闭合符，保护 "(x86)"
    if (startPos > 0) {
        const wchar_t prevChar = s[startPos - 1];
        auto trimEnclosing = [&](wchar_t openCh, wchar_t closeCh) {
            if (prevChar != openCh) return;
            while (!candidate.empty() && candidate.back() == closeCh) {
                int balance = 0;
                for (wchar_t ch : candidate) {
                    if (ch == openCh) ++balance;
                    else if (ch == closeCh) --balance;
                }
                if (balance < 0) {
                    candidate.pop_back();
                    trimSpaces(candidate);
                } else {
                    break;
                }
            }
        };
        trimEnclosing(L'(', L')');
        trimEnclosing(L'[', L']');
    }

    for (wchar_t& ch : candidate) {
        if (ch == L'/') ch = L'\\';
    }
    while (candidate.size() > 3 && candidate.back() == L'\\') {
        candidate.pop_back();
    }
    if (candidate.size() == 2 && std::iswalpha(candidate[0]) && candidate[1] == L':') {
        candidate.push_back(L'\\');
    }
    if (kind == FileManagerKind::WinRar && isArchiveFileExtensionW(candidate)) {
        const std::wstring parent = downgradeArchivePathToParentDir(candidate);
        if (!parent.empty()) {
            return parent;
        }
    }
    return candidate;
}

// ── Listary 风格切窗自动同步路径 (Auto-Switch) 严格三明治状态机 ─────────────────

enum class ForegroundWindowRole : uint8_t {
    Other = 0,
    TrackedDialog = 1,
    SupportedFileManager = 2,
    OwnOverlay = 3,
};

struct AutoSwitchDecision {
    bool shouldSync{false};
    HWND targetDialog{nullptr};
    HWND sourceFileManager{nullptr};
};

/// 严格三明治序列状态机：仅在「对话框 D -> 受支持文件管理器 M -> 立即返回对话框 D」时触发自动同步。
/// 途中切去任意其他应用（如微信/浏览器）立即清空三明治态，彻底杜绝意外乱跳。
/// 对模态对话框点击宿主窗口（例如任务栏点击浏览器图标）触发的 250ms 内短暂宿主焦点重定向做平滑宽容。
class AutoSwitchStateMachine {
public:
    static constexpr uint64_t kMaxAutoSwitchWindowMs = 120000;   // 2 分钟内切回有效
    static constexpr uint64_t kOwnerRedirectGraceMs  = 250;      // 模态宿主任务栏点击重定向容差

    AutoSwitchDecision onForegroundChanged(
        HWND hwnd,
        ForegroundWindowRole role,
        uint64_t nowTickMs,
        bool isOwnerOfActiveDialog = false
    ) noexcept {
        if (role == ForegroundWindowRole::OwnOverlay) {
            return {};
        }

        if (role == ForegroundWindowRole::TrackedDialog) {
            const bool ownerGraceExpired =
                m_pendingOwnerRedirect &&
                (nowTickMs < m_ownerRedirectTickMs ||
                 (nowTickMs - m_ownerRedirectTickMs) > kOwnerRedirectGraceMs);
            m_pendingOwnerRedirect = false;

            if (!ownerGraceExpired &&
                m_readyToSync &&
                hwnd != nullptr &&
                hwnd == m_activeDialog &&
                m_visitedFileManager != nullptr &&
                nowTickMs >= m_visitedAtTickMs &&
                (nowTickMs - m_visitedAtTickMs) <= kMaxAutoSwitchWindowMs) {
                const HWND srcFm = m_visitedFileManager;
                m_readyToSync = false;
                m_visitedFileManager = nullptr;
                m_visitedAtTickMs = 0;
                return {true, hwnd, srcFm};
            }

            m_activeDialog = hwnd;
            m_visitedFileManager = nullptr;
            m_visitedAtTickMs = 0;
            m_readyToSync = false;
            return {};
        }

        if (role == ForegroundWindowRole::SupportedFileManager) {
            m_pendingOwnerRedirect = false;
            if (m_activeDialog != nullptr && hwnd != nullptr) {
                m_visitedFileManager = hwnd;
                m_visitedAtTickMs = nowTickMs;
                m_readyToSync = true;
            }
            return {};
        }

        // ForegroundWindowRole::Other
        if (isOwnerOfActiveDialog && m_readyToSync && m_activeDialog != nullptr && m_visitedFileManager != nullptr) {
            m_pendingOwnerRedirect = true;
            m_ownerRedirectTickMs = nowTickMs;
            return {};
        }

        reset();
        return {};
    }

    void onDialogClosed(HWND hwnd) noexcept {
        if (hwnd != nullptr && hwnd == m_activeDialog) {
            reset();
        }
    }

    void reset() noexcept {
        m_activeDialog = nullptr;
        m_visitedFileManager = nullptr;
        m_visitedAtTickMs = 0;
        m_readyToSync = false;
        m_pendingOwnerRedirect = false;
        m_ownerRedirectTickMs = 0;
    }

    HWND activeDialog() const noexcept { return m_activeDialog; }
    bool isReadyToSync() const noexcept { return m_readyToSync; }

private:
    HWND m_activeDialog{nullptr};
    HWND m_visitedFileManager{nullptr};
    uint64_t m_visitedAtTickMs{0};
    bool m_readyToSync{false};
    bool m_pendingOwnerRedirect{false};
    uint64_t m_ownerRedirectTickMs{0};
};

// ── 文件列表区直接打字唤起内嵌搜索安全策略 ───────────────────────────────────

enum class DirectTypeHostKind : uint8_t {
    None = 0,
    FileDialog = 1,
    WindowsExplorer = 2,
};

struct DirectTypeContextInfo {
    DirectTypeHostKind hostKind{DirectTypeHostKind::None};
    bool isTextInputControl{false};      // Edit / RichEdit / ComboBox / 地址栏 / 搜索框 / 重命名框
    bool isFileListControl{false};       // SHELLDLL_DefView 及其内部 DirectUIHWND / SysListView32
    bool hasCtrlOrAltOrWin{false};       // 按下了 Ctrl / Alt / Win 修饰键
    bool shiftPressed{false};            // 是否按下 Shift
    bool isImeComposing{false};          // 输入法组合态 / VK_PROCESSKEY
    bool isPopupMenuOrModalOpen{false};  // 右键菜单或系统菜单模态态
};

/// 纯函数判定焦点控件是否严格位于文件列表区（SHELLDLL_DefView -> DirectUIHWND / SysListView32），
/// 100% 避让 Edit / RichEdit / ComboBox / 地址栏 / 搜索框 / F2 重命名框 / 导航树 / Win11 XAML 栏。
inline bool isFocusedControlInShellDefViewFileList(
    std::wstring_view focusedClass,
    const std::wstring_view* ancestorClasses,
    size_t ancestorCount,
    bool hasActiveCaret,
    bool inMenuMode
) noexcept {
    if (hasActiveCaret || inMenuMode || focusedClass.empty()) {
        return false;
    }

    // 显式拒绝一切输入类、菜单类与 Win11 XAML 顶栏控件
    if (focusedClass == L"Edit" ||
        focusedClass == L"ComboBox" ||
        focusedClass == L"ComboBoxEx32" ||
        focusedClass == L"SysTreeView32" ||
        focusedClass == L"Button" ||
        focusedClass == L"ToolbarWindow32" ||
        focusedClass == L"SearchEditBoxWrapperClass" ||
        focusedClass == L"AutoSuggestBox" ||
        focusedClass == L"DesktopWindowXamlSource" ||
        focusedClass == L"Windows.UI.Input.InputSite.WindowClass" ||
        focusedClass == L"Microsoft.UI.Content.DesktopChildSiteBridge" ||
        focusedClass.rfind(L"RichEdit", 0) == 0 ||
        focusedClass.rfind(L"RICHEDIT", 0) == 0) {
        return false;
    }

    if (focusedClass == L"SHELLDLL_DefView") {
        return true;
    }

    if (focusedClass != L"DirectUIHWND" && focusedClass != L"SysListView32") {
        return false;
    }

    // DirectUIHWND / SysListView32 必须具备直接或近邻祖先 SHELLDLL_DefView，且不能处于搜索栏/地址栏内
    bool underDefView = false;
    for (size_t i = 0; i < ancestorCount; ++i) {
        const std::wstring_view anc = ancestorClasses[i];
        if (anc == L"UniversalSearchBand" ||
            anc == L"SearchBox" ||
            anc == L"Address Band Root" ||
            anc == L"Breadcrumb Parent" ||
            anc == L"TravelBand" ||
            anc == L"ReBarWindow32") {
            return false;
        }
        if (anc == L"SHELLDLL_DefView") {
            underDefView = true;
            break;
        }
    }
    return underDefView;
}

/// 纯函数将直接打字触发键转换为起始 ASCII 搜索字符（不调用 ToUnicodeEx，零死键状态污染）。
/// 严格排除 VK_SPACE（保护 QuickLook）、修饰键、功能键及 Shift+数字 符号键。
inline char resolveDirectTypeStarterChar(
    DWORD vkCode,
    bool shiftDown,
    bool capsLockOn
) noexcept {
    if (vkCode == VK_SPACE || vkCode == VK_PROCESSKEY) {
        return '\0';
    }
    if (vkCode >= 'A' && vkCode <= 'Z') {
        const bool upper = (shiftDown != capsLockOn);
        return upper ? static_cast<char>(vkCode) : static_cast<char>(vkCode + 32);
    }
    if (vkCode >= '0' && vkCode <= '9' && !shiftDown) {
        return static_cast<char>(vkCode);
    }
    return '\0';
}

/// 纯函数判定本次按键是否允许触发直接打字唤起原生内嵌搜索。
inline bool shouldTriggerDirectTypeSearch(
    DWORD vkCode,
    const DirectTypeContextInfo& ctx
) noexcept {
    if (ctx.hostKind == DirectTypeHostKind::None) return false;
    if (ctx.isTextInputControl || !ctx.isFileListControl) return false;
    if (ctx.hasCtrlOrAltOrWin || ctx.isImeComposing || ctx.isPopupMenuOrModalOpen) return false;
    return resolveDirectTypeStarterChar(vkCode, ctx.shiftPressed, false) != '\0';
}

}  // namespace tools3000::dialog
