// ─────────────────────────────────────────────────────────────────────────────
// ShellIntegrationManager.cpp — Tools3000 全域统一 Windows 资源管理器右键菜单集成实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/ShellIntegrationManager.h"

#include "core/config/ConfigManager.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <shlobj.h>
#include <nlohmann/json.hpp>

#include <array>
#include <chrono>
#include <cstddef>
#include <filesystem>
#include <fstream>
#include <mutex>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::core {

namespace {

constexpr uint32_t kScopeAllFilesMask = 1u << 0;
constexpr uint32_t kScopeImageFileMask = 1u << 1;
constexpr uint32_t kScopeDirectoryMask = 1u << 2;
constexpr uint32_t kScopeDirectoryBgMask = 1u << 3;
constexpr uint32_t kScopeDriveMask = 1u << 4;

constexpr const char* kFileLocksmithShiftOnlyConfigKey = "/fileLocksmith/contextMenuShiftOnly";
constexpr const char* kLegacyFileLocksmithEnabledKey = "/general/shellMenuLocksmithEnabled";
constexpr const char* kLegacyFileLocksmithShiftOnlyKey = "/general/shellMenuShiftOnly";

constexpr const wchar_t* kPicasaViewerExePrimary = L"Tools3000_Picasa_Viewer.exe";
constexpr const wchar_t* kPicasaViewerExeAlias = L"Tools3000_Viewer.exe";

struct ActionMetadata {
    ShellContextAction action;
    const char* configKey;
    const wchar_t* verbId;
    uint32_t scopeMask;
    const wchar_t* flatLabelZh;
    const wchar_t* flatLabelEn;
    const wchar_t* nestedLabelZh;
    const wchar_t* nestedLabelEn;
    ShellMenuScope probeScope;
};

// 全仓 7 项受管右键动作元数据单一事实源（数组顺序即级联子菜单稳定展示顺序）
constexpr std::array<ActionMetadata, 7> kActionMetadata = {{
    {
        ShellContextAction::SearchFolder,
        "/search/contextMenuFolderSearch",
        L"SearchFolder",
        kScopeDirectoryMask | kScopeDirectoryBgMask | kScopeDriveMask,
        L"使用 Tools3000 搜索",
        L"Search with Tools3000",
        L"使用 Tools3000 搜索",
        L"Search with Tools3000",
        ShellMenuScope::Directory,
    },
    {
        ShellContextAction::PinImage,
        "/capture/contextMenuPinImage",
        L"PinImage",
        kScopeImageFileMask,
        L"贴图到屏幕 (Tools3000)",
        L"Pin Image to Screen (Tools3000)",
        L"贴图到屏幕",
        L"Pin Image to Screen",
        ShellMenuScope::ImageFile,
    },
    {
        ShellContextAction::OcrImage,
        "/ocr/contextMenuOcrImage",
        L"OcrImage",
        kScopeImageFileMask,
        L"OCR 识别图片文字 (Tools3000)",
        L"OCR Extract Text (Tools3000)",
        L"OCR 识别图片文字",
        L"OCR Extract Text",
        ShellMenuScope::ImageFile,
    },
    {
        ShellContextAction::PicasaViewer,
        "/picasa/contextMenuOpenImage",
        L"PicasaViewer",
        kScopeImageFileMask,
        L"用 Picasa 看图器打开 (Tools3000)",
        L"Open with Picasa Viewer (Tools3000)",
        L"用 Picasa 看图器打开",
        L"Open with Picasa Viewer",
        ShellMenuScope::ImageFile,
    },
    {
        ShellContextAction::QuickLookPreview,
        "/quickLook/contextMenuPreview",
        L"QuickLookPreview",
        kScopeAllFilesMask | kScopeDirectoryMask,
        L"QuickLook 快速预览 (Tools3000)",
        L"QuickLook Preview (Tools3000)",
        L"QuickLook 快速预览",
        L"QuickLook Preview",
        ShellMenuScope::AllFiles,
    },
    {
        ShellContextAction::DialogAddFavorite,
        "/dialog/contextMenuAddFavorite",
        L"DialogAddFavorite",
        kScopeDirectoryMask | kScopeDirectoryBgMask,
        L"添加到对话框常用收藏 (Tools3000)",
        L"Add to Dialog Favorites (Tools3000)",
        L"添加到对话框常用收藏",
        L"Add to Dialog Favorites",
        ShellMenuScope::Directory,
    },
    {
        ShellContextAction::FileLocksmith,
        "/fileLocksmith/contextMenuEnabled",
        L"FileLocksmith",
        kScopeAllFilesMask | kScopeDirectoryMask,
        L"检查并解除文件占用 (Tools3000)",
        L"Inspect File Locks (Tools3000)",
        L"检查并解除文件占用",
        L"Inspect File Locks",
        ShellMenuScope::AllFiles,
    },
}};

constexpr std::array<ShellMenuScope, 5> kAllScopes = {
    ShellMenuScope::AllFiles,
    ShellMenuScope::ImageFile,
    ShellMenuScope::Directory,
    ShellMenuScope::DirectoryBackground,
    ShellMenuScope::Drive,
};

const ActionMetadata& metadataFor(ShellContextAction action) noexcept {
    for (const auto& meta : kActionMetadata) {
        if (meta.action == action) {
            return meta;
        }
    }
    return kActionMetadata.front();
}

uint32_t scopeBit(ShellMenuScope scope) noexcept {
    switch (scope) {
        case ShellMenuScope::AllFiles:            return kScopeAllFilesMask;
        case ShellMenuScope::ImageFile:           return kScopeImageFileMask;
        case ShellMenuScope::Directory:           return kScopeDirectoryMask;
        case ShellMenuScope::DirectoryBackground: return kScopeDirectoryBgMask;
        case ShellMenuScope::Drive:               return kScopeDriveMask;
    }
    return 0u;
}

bool isEnabledInConfig(ShellContextAction action, const ShellContextConfig& cfg) noexcept {
    switch (action) {
        case ShellContextAction::SearchFolder:      return cfg.searchFolder;
        case ShellContextAction::PinImage:          return cfg.pinImage;
        case ShellContextAction::OcrImage:          return cfg.ocrImage;
        case ShellContextAction::PicasaViewer:      return cfg.picasaViewer;
        case ShellContextAction::QuickLookPreview:  return cfg.quickLookPreview;
        case ShellContextAction::DialogAddFavorite: return cfg.dialogAddFavorite;
        case ShellContextAction::FileLocksmith:     return cfg.fileLocksmith;
    }
    return false;
}

std::wstring normalizeRegRootPrefix(const std::wstring& regRootPrefixOverride) {
    std::wstring prefix = regRootPrefixOverride.empty()
        ? std::wstring(ShellIntegrationManager::kDefaultRegRootPrefix)
        : regRootPrefixOverride;
    while (!prefix.empty() && (prefix.back() == L'\\' || prefix.back() == L'/')) {
        prefix.pop_back();
    }
    while (!prefix.empty() && (prefix.front() == L'\\' || prefix.front() == L'/')) {
        prefix.erase(prefix.begin());
    }
    if (prefix.empty()) {
        return std::wstring(ShellIntegrationManager::kDefaultRegRootPrefix);
    }
    return prefix;
}

bool isSafeSiblingExecutable(const std::filesystem::path& candidate) noexcept {
    std::error_code ec;
    if (candidate.empty() || !std::filesystem::exists(candidate, ec) ||
        !std::filesystem::is_regular_file(candidate, ec)) {
        return false;
    }
    const DWORD attrs = GetFileAttributesW(candidate.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0;
}

std::wstring buildActionCommand(ShellContextAction action,
                                ShellMenuScope scope,
                                const std::wstring& exePath) {
    if (exePath.empty()) {
        return {};
    }
    const wchar_t* targetArg = (scope == ShellMenuScope::DirectoryBackground) ? L"%V" : L"%1";
    switch (action) {
        case ShellContextAction::SearchFolder:
            return L"\"" + exePath + L"\" --search-folder \"" + targetArg + L"\"";
        case ShellContextAction::PinImage:
            return L"\"" + exePath + L"\" --pin-image \"%1\"";
        case ShellContextAction::OcrImage:
            return L"\"" + exePath + L"\" --ocr-image \"%1\"";
        case ShellContextAction::FileLocksmith:
            return L"\"" + exePath + L"\" --unlock \"%1\"";
        case ShellContextAction::QuickLookPreview:
            return L"\"" + exePath + L"\" --quicklook \"%1\"";
        case ShellContextAction::DialogAddFavorite:
            return L"\"" + exePath + L"\" --dialog-add-favorite \"" + targetArg + L"\"";
        case ShellContextAction::PicasaViewer: {
            const std::filesystem::path exeDir = std::filesystem::path(exePath).parent_path();
            if (!exeDir.empty()) {
                const std::filesystem::path primaryViewer = exeDir / kPicasaViewerExePrimary;
                if (isSafeSiblingExecutable(primaryViewer)) {
                    return L"\"" + primaryViewer.wstring() + L"\" \"%1\"";
                }
                const std::filesystem::path aliasViewer = exeDir / kPicasaViewerExeAlias;
                if (isSafeSiblingExecutable(aliasViewer)) {
                    return L"\"" + aliasViewer.wstring() + L"\" \"%1\"";
                }
            }
            return L"\"" + exePath + L"\" --picasa-open \"%1\"";
        }
    }
    return {};
}

std::wstring formatTwoDigitOrdinal(size_t oneBasedIndex) {
    if (oneBasedIndex < 10u) {
        return L"0" + std::to_wstring(oneBasedIndex);
    }
    return std::to_wstring(oneBasedIndex);
}

bool setRegSzValue(HKEY hKey, const wchar_t* name, const std::wstring& value) noexcept {
    const DWORD bytes = static_cast<DWORD>((value.size() + 1u) * sizeof(wchar_t));
    return RegSetValueExW(hKey, name, 0, REG_SZ,
                          reinterpret_cast<const BYTE*>(value.c_str()), bytes) == ERROR_SUCCESS;
}

bool writeVerbRegistryKey(const std::wstring& fullKeyPath, const ShellPlannedVerb& verb) {
    HKEY hKey = nullptr;
    if (RegCreateKeyExW(HKEY_CURRENT_USER, fullKeyPath.c_str(), 0, nullptr, REG_OPTION_NON_VOLATILE,
                        KEY_SET_VALUE | KEY_CREATE_SUB_KEY, nullptr, &hKey, nullptr) != ERROR_SUCCESS) {
        return false;
    }

    bool ok = setRegSzValue(hKey, L"MUIVerb", verb.label) &&
              setRegSzValue(hKey, L"Icon", verb.icon) &&
              setRegSzValue(hKey, L"MultiSelectModel", L"Single");

    if (verb.extendedShiftOnly) {
        ok = ok && setRegSzValue(hKey, L"Extended", L"");
    } else {
        RegDeleteValueW(hKey, L"Extended");
    }

    HKEY hCmd = nullptr;
    if (ok && RegCreateKeyExW(hKey, L"command", 0, nullptr, REG_OPTION_NON_VOLATILE,
                              KEY_SET_VALUE, nullptr, &hCmd, nullptr) == ERROR_SUCCESS) {
        ok = setRegSzValue(hCmd, nullptr, verb.command);
        RegCloseKey(hCmd);
    } else {
        ok = false;
    }

    RegCloseKey(hKey);
    return ok;
}

bool writeCascadeSubmenuKey(const std::wstring& scopeFullPath, const ShellScopeMenuPlan& plan) {
    const std::wstring parentPath = scopeFullPath + L"\\" + plan.cascadeParentKeyName;
    HKEY hParent = nullptr;
    if (RegCreateKeyExW(HKEY_CURRENT_USER, parentPath.c_str(), 0, nullptr, REG_OPTION_NON_VOLATILE,
                        KEY_SET_VALUE | KEY_CREATE_SUB_KEY, nullptr, &hParent, nullptr) != ERROR_SUCCESS) {
        return false;
    }

    // 静态 HKCU 级联菜单铁律: SubCommands 必须为空字符串 REG_SZ 且父键严禁创建 command 子键
    bool ok = setRegSzValue(hParent, L"MUIVerb", plan.cascadeParentLabel) &&
              setRegSzValue(hParent, L"Icon", plan.cascadeParentIcon) &&
              setRegSzValue(hParent, L"SubCommands", L"");
    RegCloseKey(hParent);
    if (!ok) {
        return false;
    }

    const std::wstring shellRoot = parentPath + L"\\shell";
    for (const auto& subVerb : plan.cascadeVerbs) {
        const std::wstring subKeyPath = shellRoot + L"\\" + subVerb.keyName;
        if (!writeVerbRegistryKey(subKeyPath, subVerb)) {
            ok = false;
        }
    }
    return ok;
}

bool deleteAllManagedKeysLocked(const std::wstring& prefix) {
    bool ok = true;
    const auto paths = ShellIntegrationManager::allManagedRegistryKeyPaths(prefix);
    for (const auto& keyPath : paths) {
        const LSTATUS st = RegDeleteTreeW(HKEY_CURRENT_USER, keyPath.c_str());
        if (st != ERROR_SUCCESS && st != ERROR_FILE_NOT_FOUND) {
            LOG_WARN("ShellIntegrationManager: RegDeleteTreeW failed, status={}", static_cast<unsigned long>(st));
            ok = false;
        }
    }
    return ok;
}

bool isSafeSingleSegmentFileName(const std::wstring& fileName) noexcept {
    if (fileName.empty() || fileName.size() > 128u) {
        return false;
    }
    if (fileName == L"." || fileName == L".." || fileName.find(L"..") != std::wstring::npos) {
        return false;
    }
    for (wchar_t ch : fileName) {
        if (ch == L'\\' || ch == L'/' || ch == L':' || ch == L'*' || ch == L'?' ||
            ch == L'"' || ch == L'<' || ch == L'>' || ch == L'|' || ch == L'\0') {
            return false;
        }
    }
    return true;
}

std::filesystem::path resolveCliRequestDirectory(const std::wstring& overrideDir) {
    if (!overrideDir.empty()) {
        return std::filesystem::path(overrideDir);
    }
    return WinUtils::getConfigDirectory();
}

bool isAsciiAlpha(wchar_t ch) noexcept {
    return (ch >= L'A' && ch <= L'Z') || (ch >= L'a' && ch <= L'z');
}

std::mutex& registrySyncMutex() {
    static std::mutex s_mutex;
    return s_mutex;
}

}  // namespace

const char* ShellIntegrationManager::configKeyForAction(ShellContextAction action) noexcept {
    return metadataFor(action).configKey;
}

const wchar_t* ShellIntegrationManager::verbIdForAction(ShellContextAction action) noexcept {
    return metadataFor(action).verbId;
}

const wchar_t* ShellIntegrationManager::scopeShellRelativePath(ShellMenuScope scope) noexcept {
    switch (scope) {
        case ShellMenuScope::AllFiles:            return L"*\\shell";
        case ShellMenuScope::ImageFile:           return L"SystemFileAssociations\\image\\shell";
        case ShellMenuScope::Directory:           return L"Directory\\shell";
        case ShellMenuScope::DirectoryBackground: return L"Directory\\Background\\shell";
        case ShellMenuScope::Drive:               return L"Drive\\shell";
    }
    return L"*\\shell";
}

ShellContextConfig ShellIntegrationManager::readConfigState() {
    auto& cfg = ConfigManager::instance();
    ShellContextConfig state;
    state.searchFolder = cfg.get<bool>(configKeyForAction(ShellContextAction::SearchFolder), false);
    state.pinImage = cfg.get<bool>(configKeyForAction(ShellContextAction::PinImage), false);
    state.ocrImage = cfg.get<bool>(configKeyForAction(ShellContextAction::OcrImage), false);
    state.picasaViewer = cfg.get<bool>(configKeyForAction(ShellContextAction::PicasaViewer), false);
    state.quickLookPreview = cfg.get<bool>(configKeyForAction(ShellContextAction::QuickLookPreview), false);
    state.dialogAddFavorite = cfg.get<bool>(configKeyForAction(ShellContextAction::DialogAddFavorite), false);

    // 兼容旧版 /general/shellMenuLocksmithEnabled 与 /general/shellMenuShiftOnly 键平滑迁移
    const char* flKey = configKeyForAction(ShellContextAction::FileLocksmith);
    if (cfg.has(flKey)) {
        state.fileLocksmith = cfg.get<bool>(flKey, false);
    } else {
        state.fileLocksmith = cfg.get<bool>(kLegacyFileLocksmithEnabledKey, false);
    }

    if (cfg.has(kFileLocksmithShiftOnlyConfigKey)) {
        state.fileLocksmithShiftOnly = cfg.get<bool>(kFileLocksmithShiftOnlyConfigKey, true);
    } else {
        state.fileLocksmithShiftOnly = cfg.get<bool>(kLegacyFileLocksmithShiftOnlyKey, true);
    }
    return state;
}

bool ShellIntegrationManager::isActionEnabled(ShellContextAction action) {
    return isEnabledInConfig(action, readConfigState());
}

bool ShellIntegrationManager::isFileLocksmithShiftOnly() {
    return readConfigState().fileLocksmithShiftOnly;
}

bool ShellIntegrationManager::setActionEnabled(ShellContextAction action,
                                               bool enabled,
                                               bool shiftOnly,
                                               const std::wstring& exePathOverride,
                                               const std::wstring& regRootPrefixOverride) {
    auto& cfg = ConfigManager::instance();
    const bool cfgInitialized = !cfg.configFilePath().empty();
    const ShellContextConfig prevState = readConfigState();

    ShellContextConfig nextState = prevState;
    switch (action) {
        case ShellContextAction::SearchFolder:
            nextState.searchFolder = enabled;
            break;
        case ShellContextAction::PinImage:
            nextState.pinImage = enabled;
            break;
        case ShellContextAction::OcrImage:
            nextState.ocrImage = enabled;
            break;
        case ShellContextAction::PicasaViewer:
            nextState.picasaViewer = enabled;
            break;
        case ShellContextAction::QuickLookPreview:
            nextState.quickLookPreview = enabled;
            break;
        case ShellContextAction::DialogAddFavorite:
            nextState.dialogAddFavorite = enabled;
            break;
        case ShellContextAction::FileLocksmith:
            nextState.fileLocksmith = enabled;
            nextState.fileLocksmithShiftOnly = shiftOnly;
            break;
    }

    if (cfgInitialized) {
        if (action == ShellContextAction::FileLocksmith) {
            (void)cfg.mergePatch({
                {"fileLocksmith", {
                    {"contextMenuEnabled", enabled},
                    {"contextMenuShiftOnly", shiftOnly}
                }},
                {"general", {
                    {"shellMenuLocksmithEnabled", enabled},
                    {"shellMenuShiftOnly", shiftOnly}
                }}
            }, "/fileLocksmith");
        } else {
            (void)cfg.set<bool>(configKeyForAction(action), enabled);
        }
    }

    const bool ok = syncAllForConfig(nextState, exePathOverride, regRootPrefixOverride);
    if (!ok && cfgInitialized) {
        if (action == ShellContextAction::FileLocksmith) {
            (void)cfg.mergePatch({
                {"fileLocksmith", {
                    {"contextMenuEnabled", prevState.fileLocksmith},
                    {"contextMenuShiftOnly", prevState.fileLocksmithShiftOnly}
                }},
                {"general", {
                    {"shellMenuLocksmithEnabled", prevState.fileLocksmith},
                    {"shellMenuShiftOnly", prevState.fileLocksmithShiftOnly}
                }}
            }, "/fileLocksmith");
        } else {
            (void)cfg.set<bool>(configKeyForAction(action), isEnabledInConfig(action, prevState));
        }
    }
    return ok;
}

ShellScopeMenuPlan ShellIntegrationManager::planShellMenusForScope(ShellMenuScope scope,
                                                                   const ShellContextConfig& cfg,
                                                                   const std::wstring& exePath) {
    ShellScopeMenuPlan plan;
    plan.scope = scope;
    plan.scopeShellRelativePath = scopeShellRelativePath(scope);

    const uint32_t bit = scopeBit(scope);
    std::vector<const ActionMetadata*> normalItems;
    std::vector<const ActionMetadata*> shiftOnlyItems;

    for (const auto& meta : kActionMetadata) {
        if ((meta.scopeMask & bit) == 0u) {
            continue;
        }
        if (!isEnabledInConfig(meta.action, cfg)) {
            continue;
        }
        if (meta.action == ShellContextAction::FileLocksmith && cfg.fileLocksmithShiftOnly) {
            shiftOnlyItems.push_back(&meta);
        } else {
            normalItems.push_back(&meta);
        }
    }

    const std::wstring iconVal = exePath.empty() ? std::wstring{} : (L"\"" + exePath + L"\",0");

    if (normalItems.size() == 1u) {
        const ActionMetadata& meta = *normalItems.front();
        ShellPlannedVerb verb;
        verb.action = meta.action;
        verb.keyName = L"Tools3000." + std::wstring(meta.verbId);
        verb.label = UiI18n::trW(meta.flatLabelZh, meta.flatLabelEn);
        verb.icon = iconVal;
        verb.command = buildActionCommand(meta.action, scope, exePath);
        verb.extendedShiftOnly = false;
        plan.topLevelVerbs.push_back(std::move(verb));
    } else if (normalItems.size() >= 2u) {
        plan.collapsedIntoSubmenu = true;
        plan.cascadeParentKeyName = kCascadeMenuKeyName;
        plan.cascadeParentLabel = L"Tools3000";
        plan.cascadeParentIcon = iconVal;
        plan.cascadeVerbs.reserve(normalItems.size());

        for (size_t idx = 0; idx < normalItems.size(); ++idx) {
            const ActionMetadata& meta = *normalItems[idx];
            ShellPlannedVerb verb;
            verb.action = meta.action;
            verb.keyName = formatTwoDigitOrdinal(idx + 1u) + L"_" + std::wstring(meta.verbId);
            verb.label = UiI18n::trW(meta.nestedLabelZh, meta.nestedLabelEn);
            verb.icon = iconVal;
            verb.command = buildActionCommand(meta.action, scope, exePath);
            verb.extendedShiftOnly = false;
            plan.cascadeVerbs.push_back(std::move(verb));
        }
    }

    for (const ActionMetadata* metaPtr : shiftOnlyItems) {
        const ActionMetadata& meta = *metaPtr;
        ShellPlannedVerb verb;
        verb.action = meta.action;
        verb.keyName = L"Tools3000." + std::wstring(meta.verbId);
        verb.label = UiI18n::trW(meta.flatLabelZh, meta.flatLabelEn);
        verb.icon = iconVal;
        verb.command = buildActionCommand(meta.action, scope, exePath);
        verb.extendedShiftOnly = true;
        plan.topLevelVerbs.push_back(std::move(verb));
    }

    return plan;
}

bool ShellIntegrationManager::syncAllFromConfig(const std::wstring& exePathOverride,
                                                const std::wstring& regRootPrefixOverride) {
    return syncAllForConfig(readConfigState(), exePathOverride, regRootPrefixOverride);
}

bool ShellIntegrationManager::syncAllForConfig(const ShellContextConfig& cfg,
                                               const std::wstring& exePathOverride,
                                               const std::wstring& regRootPrefixOverride) {
    std::lock_guard<std::mutex> lock(registrySyncMutex());
    const std::wstring prefix = normalizeRegRootPrefix(regRootPrefixOverride);

    bool ok = deleteAllManagedKeysLocked(prefix);

    const bool anyEnabled =
        cfg.searchFolder || cfg.pinImage || cfg.ocrImage || cfg.fileLocksmith ||
        cfg.picasaViewer || cfg.quickLookPreview || cfg.dialogAddFavorite;

    if (anyEnabled) {
        const std::wstring resolvedExe = exePathOverride.empty()
            ? WinUtils::getExePath().wstring()
            : exePathOverride;
        if (resolvedExe.empty()) {
            LOG_ERROR("ShellIntegrationManager: cannot resolve executable path for Explorer context menu sync");
            return false;
        }

        for (const ShellMenuScope scope : kAllScopes) {
            const ShellScopeMenuPlan plan = planShellMenusForScope(scope, cfg, resolvedExe);
            const std::wstring scopeFullPath = prefix + L"\\" + plan.scopeShellRelativePath;

            for (const auto& verb : plan.topLevelVerbs) {
                const std::wstring keyPath = scopeFullPath + L"\\" + verb.keyName;
                if (!writeVerbRegistryKey(keyPath, verb)) {
                    LOG_WARN("ShellIntegrationManager: failed writing top-level shell verb");
                    ok = false;
                }
            }

            if (plan.collapsedIntoSubmenu && !plan.cascadeVerbs.empty()) {
                if (!writeCascadeSubmenuKey(scopeFullPath, plan)) {
                    LOG_WARN("ShellIntegrationManager: failed writing cascading shell submenu");
                    ok = false;
                }
            }
        }
    }

    if (regRootPrefixOverride.empty()) {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, nullptr, nullptr);
    }

    LOG_INFO("ShellIntegrationManager: synchronized Explorer context menus, ok={}, anyEnabled={}", ok, anyEnabled);
    return ok;
}

bool ShellIntegrationManager::clearAllManagedMenus(const std::wstring& regRootPrefixOverride) {
    std::lock_guard<std::mutex> lock(registrySyncMutex());
    const std::wstring prefix = normalizeRegRootPrefix(regRootPrefixOverride);
    const bool ok = deleteAllManagedKeysLocked(prefix);
    if (regRootPrefixOverride.empty()) {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, nullptr, nullptr);
    }
    LOG_INFO("ShellIntegrationManager: cleared all managed Explorer context menus, ok={}", ok);
    return ok;
}

bool ShellIntegrationManager::isActionRegisteredInRegistry(ShellContextAction action,
                                                           bool* outShiftOnly,
                                                           const std::wstring& regRootPrefixOverride) {
    if (outShiftOnly) {
        *outShiftOnly = false;
    }

    const ActionMetadata& meta = metadataFor(action);
    const std::wstring prefix = normalizeRegRootPrefix(regRootPrefixOverride);
    const std::wstring scopeFullPath = prefix + L"\\" + scopeShellRelativePath(meta.probeScope);
    const std::wstring verbId(meta.verbId);

    // 1. 一级平铺键 Tools3000.<VerbId>
    const std::wstring flatKeyPath = scopeFullPath + L"\\Tools3000." + verbId;
    HKEY hFlat = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, flatKeyPath.c_str(), 0, KEY_READ, &hFlat) == ERROR_SUCCESS) {
        if (outShiftOnly) {
            DWORD type = 0;
            *outShiftOnly = (RegQueryValueExW(hFlat, L"Extended", nullptr, &type, nullptr, nullptr) == ERROR_SUCCESS);
        }
        RegCloseKey(hFlat);
        return true;
    }

    // 2. 自动折叠级联子菜单 Tools3000.Menu\shell\<NN>_<VerbId>
    const std::wstring cascadeShellPath = scopeFullPath + L"\\" + kCascadeMenuKeyName + L"\\shell";
    HKEY hCascadeShell = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, cascadeShellPath.c_str(), 0, KEY_READ, &hCascadeShell) == ERROR_SUCCESS) {
        const std::wstring expectedSuffix = L"_" + verbId;
        wchar_t subKeyName[256]{};
        for (DWORD idx = 0;; ++idx) {
            DWORD nameLen = static_cast<DWORD>(std::size(subKeyName));
            const LSTATUS st = RegEnumKeyExW(hCascadeShell, idx, subKeyName, &nameLen,
                                             nullptr, nullptr, nullptr, nullptr);
            if (st == ERROR_NO_MORE_ITEMS) {
                break;
            }
            if (st != ERROR_SUCCESS) {
                continue;
            }
            const std::wstring candidate(subKeyName, nameLen);
            if (candidate.size() >= expectedSuffix.size()) {
                const std::wstring tail = candidate.substr(candidate.size() - expectedSuffix.size());
                if (_wcsicmp(tail.c_str(), expectedSuffix.c_str()) == 0) {
                    RegCloseKey(hCascadeShell);
                    return true;
                }
            }
        }
        RegCloseKey(hCascadeShell);
    }

    // 3. 历史旧键兼容探测 (Tools3000PinImage)
    if (action == ShellContextAction::PinImage) {
        const std::wstring legacyPinPath = scopeFullPath + L"\\" + kLegacyPinImageKeyName;
        HKEY hLegacy = nullptr;
        if (RegOpenKeyExW(HKEY_CURRENT_USER, legacyPinPath.c_str(), 0, KEY_READ, &hLegacy) == ERROR_SUCCESS) {
            RegCloseKey(hLegacy);
            return true;
        }
    }

    return false;
}

std::vector<std::wstring> ShellIntegrationManager::allManagedRegistryKeyPaths(
    const std::wstring& regRootPrefixOverride) {
    const std::wstring prefix = normalizeRegRootPrefix(regRootPrefixOverride);
    std::vector<std::wstring> paths;
    paths.reserve(20);

    for (const ShellMenuScope scope : kAllScopes) {
        const uint32_t bit = scopeBit(scope);
        const std::wstring scopeBase = prefix + L"\\" + scopeShellRelativePath(scope) + L"\\";
        paths.push_back(scopeBase + kCascadeMenuKeyName);
        for (const auto& meta : kActionMetadata) {
            if ((meta.scopeMask & bit) != 0u) {
                paths.push_back(scopeBase + L"Tools3000." + meta.verbId);
            }
        }
        if (scope == ShellMenuScope::ImageFile) {
            paths.push_back(scopeBase + kLegacyPinImageKeyName);
        }
    }
    return paths;
}

std::wstring ShellIntegrationManager::normalizeShellTargetPath(std::wstring_view rawPath) {
    auto isTrimChar = [](wchar_t ch) noexcept {
        return ch == L' ' || ch == L'\t' || ch == L'\r' || ch == L'\n' || ch == L'"';
    };

    size_t start = 0;
    size_t end = rawPath.size();
    while (start < end && isTrimChar(rawPath[start])) {
        ++start;
    }
    while (end > start && isTrimChar(rawPath[end - 1u])) {
        --end;
    }
    if (start >= end) {
        return {};
    }

    std::wstring path(rawPath.substr(start, end - start));
    for (wchar_t& ch : path) {
        if (ch == L'/') {
            ch = L'\\';
        }
    }

    // 保留 UNC 前缀 "\\" 或长路径前缀 "\\?\"，折叠其余连续重复反斜杠
    const bool isUnc = path.size() >= 2u && path[0] == L'\\' && path[1] == L'\\';
    std::wstring collapsed;
    collapsed.reserve(path.size() + 1u);
    size_t idx = 0;
    if (isUnc) {
        collapsed.append(L"\\\\");
        idx = 2u;
        while (idx < path.size() && path[idx] == L'\\') {
            ++idx;
        }
    }
    for (; idx < path.size(); ++idx) {
        const wchar_t ch = path[idx];
        if (ch == L'\\' && !collapsed.empty() && collapsed.back() == L'\\') {
            continue;
        }
        collapsed.push_back(ch);
    }

    if (collapsed.empty() || collapsed == L"\\\\") {
        return {};
    }

    // 驱动器盘符根处理: "D:" / "D:\"" (已剥去引号变为 "D:") -> "D:\"；"D:\\" (已折叠) -> "D:\"
    if (collapsed.size() == 2u && isAsciiAlpha(collapsed[0]) && collapsed[1] == L':') {
        collapsed.push_back(L'\\');
        return collapsed;
    }
    if (collapsed.size() == 3u && isAsciiAlpha(collapsed[0]) && collapsed[1] == L':' && collapsed[2] == L'\\') {
        return collapsed;
    }

    // 非驱动器根目录（含普通目录与 UNC 共享根 \\server\share\）去除尾部反斜杠
    while (collapsed.size() > 3u && collapsed.back() == L'\\') {
        collapsed.pop_back();
    }
    if (isUnc && collapsed.size() > 2u && collapsed.back() == L'\\') {
        collapsed.pop_back();
    }

    if (collapsed == L"\\\\") {
        return {};
    }
    return collapsed;
}

bool ShellIntegrationManager::writeCliActionRequest(const std::wstring& fileName,
                                                    const std::string& action,
                                                    const std::wstring& targetPath,
                                                    const std::wstring& overrideDir) {
    if (!isSafeSingleSegmentFileName(fileName) || action.empty()) {
        LOG_WARN("ShellIntegrationManager: rejected invalid CLI action request parameters");
        return false;
    }

    const std::filesystem::path baseDir = resolveCliRequestDirectory(overrideDir);
    if (baseDir.empty()) {
        return false;
    }

    std::error_code ec;
    std::filesystem::create_directories(baseDir, ec);
    if (ec) {
        LOG_WARN("ShellIntegrationManager: failed to create CLI request directory, code={}", ec.value());
        return false;
    }

    const std::wstring normalizedPath = targetPath.empty()
        ? std::wstring{}
        : normalizeShellTargetPath(targetPath);

    const uint64_t nowMs = static_cast<uint64_t>(
        std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::system_clock::now().time_since_epoch()).count());

    const nlohmann::json payload = {
        {"action", action},
        {"path", WinUtils::wstringToUtf8(normalizedPath)},
        {"timestampMs", nowMs}
    };

    const std::filesystem::path reqFilePath = baseDir / fileName;
    return WinUtils::atomicWriteFileWithFlush(reqFilePath.wstring(), payload.dump());
}

std::optional<std::pair<std::string, std::wstring>> ShellIntegrationManager::consumeCliActionRequest(
    const std::wstring& fileName,
    const std::wstring& overrideDir) {
    if (!isSafeSingleSegmentFileName(fileName)) {
        return std::nullopt;
    }

    const std::filesystem::path baseDir = resolveCliRequestDirectory(overrideDir);
    if (baseDir.empty()) {
        return std::nullopt;
    }

    const std::filesystem::path reqFilePath = baseDir / fileName;
    std::error_code ec;
    if (!std::filesystem::exists(reqFilePath, ec) ||
        !std::filesystem::is_regular_file(reqFilePath, ec)) {
        return std::nullopt;
    }

    constexpr uintmax_t kMaxRequestBytes = 64ULL * 1024ULL;
    const uintmax_t fileSize = std::filesystem::file_size(reqFilePath, ec);
    if (ec || fileSize == 0 || fileSize > kMaxRequestBytes) {
        std::filesystem::remove(reqFilePath, ec);
        return std::nullopt;
    }

    std::string raw(static_cast<size_t>(fileSize), '\0');
    {
        std::ifstream ifs(reqFilePath, std::ios::binary);
        if (!ifs.is_open() || !ifs.read(raw.data(), static_cast<std::streamsize>(fileSize))) {
            return std::nullopt;
        }
    }

    // 消费即删，确保单实例转发事件严防重复回放
    std::filesystem::remove(reqFilePath, ec);

    const nlohmann::json parsed = nlohmann::json::parse(raw, nullptr, false);
    if (!parsed.is_object() ||
        !parsed.contains("action") || !parsed["action"].is_string() ||
        !parsed.contains("path") || !parsed["path"].is_string()) {
        return std::nullopt;
    }

    std::string action = parsed["action"].get<std::string>();
    if (action.empty()) {
        return std::nullopt;
    }
    std::wstring targetPath = WinUtils::utf8ToWstring(parsed["path"].get<std::string>());
    return std::make_pair(std::move(action), std::move(targetPath));
}

}  // namespace tools3000::core
