#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ClipboardUiFfi.h — Tools3000_ClipboardUi.dll C ABI 函数指针表（延迟 LoadLibraryW 绑定）
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_CLIPBOARDUIFI_H
#define TOOLS3000_UI_CLIPBOARDUIFI_H

#include <windows.h>
#include <cstdint>

namespace tools3000::ui {

using T3kClipUiActionCallback = void (*)(void* userData, const char* actionJsonUtf8);
using T3kClipUiNativeDragCallback = int32_t (*)(
    void* userData,
    uint64_t itemId,
    intptr_t sourceHwnd,
    intptr_t* outTargetRootHwnd);
using T3kClipUiPinDragCallback = int32_t (*)(
    void* userData,
    uint64_t itemId,
    intptr_t sourceHwnd,
    uint32_t triggerKind,
    int32_t* outDropX,
    int32_t* outDropY);

struct ClipboardUiDllApi {
    using InitFn = int32_t (*)(const char*, const char*, T3kClipUiActionCallback, void*);
    using SetNativeDragHandlerFn = void (*)(T3kClipUiNativeDragCallback, void*);
    using SetPinDragHandlerFn = void (*)(T3kClipUiPinDragCallback, void*);
    using ShutdownFn = void (*)();
    using ShowFn = int32_t (*)(const char*);
    using VoidFn = void (*)();
    using GetHwndFn = intptr_t (*)();
    using IsVisibleFn = int32_t (*)();
    using SetJsonFn = void (*)(const char*);
    using SetItemsFn = void (*)(const char*, uint64_t);
    using SetItemDetailFn = void (*)(uint64_t, const char*);
    using ApplyBoundsFn = void (*)(int32_t, int32_t, int32_t, int32_t, int32_t);
    using SetFlagFn = void (*)(int32_t);
    using ConfigureCacheBudgetFn = void (*)(uint32_t);
    using TrimCachesTieredFn = void (*)(int32_t, int32_t);
    using GetDiagFn = char* (*)();
    using FreeStrFn = void (*)(char*);

    HMODULE module = nullptr;
    InitFn init = nullptr;
    SetNativeDragHandlerFn setNativeDragHandler = nullptr;
    SetPinDragHandlerFn setPinDragHandler = nullptr;
    ShutdownFn shutdown = nullptr;
    ShowFn show = nullptr;
    VoidFn hide = nullptr;
    VoidFn trimCaches = nullptr;
    TrimCachesTieredFn trimCachesTiered = nullptr;
    ConfigureCacheBudgetFn configureCacheBudget = nullptr;
    SetFlagFn setLoading = nullptr;
    VoidFn purgeWindow = nullptr;
    GetHwndFn getHwnd = nullptr;
    IsVisibleFn isVisible = nullptr;
    SetJsonFn setAppearance = nullptr;
    SetItemsFn setItemsSnapshot = nullptr;
    SetItemsFn setTrashSnapshot = nullptr;
    SetJsonFn upsertAppMeta = nullptr;
    SetJsonFn setGroups = nullptr;
    SetItemDetailFn setItemDetail = nullptr;
    SetJsonFn setQueueState = nullptr;
    SetJsonFn setSettings = nullptr;
    SetJsonFn setWindowState = nullptr;
    ApplyBoundsFn applyBounds = nullptr;
    VoidFn focusSearch = nullptr;
    SetFlagFn setNoActivate = nullptr;
    SetFlagFn setTopmost = nullptr;
    SetJsonFn dispatchNavKey = nullptr;
    VoidFn notifyDragEnded = nullptr;
    SetJsonFn showToast = nullptr;
    SetJsonFn showUndoToast = nullptr;
    GetDiagFn getDiagnosticsJson = nullptr;
    FreeStrFn freeString = nullptr;

    bool isLoaded() const noexcept {
        return module != nullptr && init != nullptr && shutdown != nullptr &&
               show != nullptr && hide != nullptr && setItemsSnapshot != nullptr;
    }

    bool load(const wchar_t* dllPath) noexcept {
        if (isLoaded()) return true;
        HMODULE h = LoadLibraryW(dllPath);
        if (!h) return false;
        auto resolve = [h](const char* name) noexcept -> FARPROC {
            return GetProcAddress(h, name);
        };
        init = reinterpret_cast<InitFn>(resolve("t3k_clip_ui_init"));
        setNativeDragHandler = reinterpret_cast<SetNativeDragHandlerFn>(resolve("t3k_clip_ui_set_native_drag_handler"));
        setPinDragHandler = reinterpret_cast<SetPinDragHandlerFn>(resolve("t3k_clip_ui_set_pin_drag_handler"));
        shutdown = reinterpret_cast<ShutdownFn>(resolve("t3k_clip_ui_shutdown"));
        show = reinterpret_cast<ShowFn>(resolve("t3k_clip_ui_show"));
        hide = reinterpret_cast<VoidFn>(resolve("t3k_clip_ui_hide"));
        trimCaches = reinterpret_cast<VoidFn>(resolve("t3k_clip_ui_trim_caches"));
        trimCachesTiered = reinterpret_cast<TrimCachesTieredFn>(resolve("t3k_clip_ui_trim_caches_tiered"));
        configureCacheBudget = reinterpret_cast<ConfigureCacheBudgetFn>(resolve("t3k_clip_ui_configure_cache_budget"));
        setLoading = reinterpret_cast<SetFlagFn>(resolve("t3k_clip_ui_set_loading"));
        purgeWindow = reinterpret_cast<VoidFn>(resolve("t3k_clip_ui_purge_window"));
        getHwnd = reinterpret_cast<GetHwndFn>(resolve("t3k_clip_ui_get_hwnd"));
        isVisible = reinterpret_cast<IsVisibleFn>(resolve("t3k_clip_ui_is_visible"));
        setAppearance = reinterpret_cast<SetJsonFn>(resolve("t3k_clip_ui_set_appearance"));
        setItemsSnapshot = reinterpret_cast<SetItemsFn>(resolve("t3k_clip_ui_set_items_snapshot"));
        setTrashSnapshot = reinterpret_cast<SetItemsFn>(resolve("t3k_clip_ui_set_trash_snapshot"));
        upsertAppMeta = reinterpret_cast<SetJsonFn>(resolve("t3k_clip_ui_upsert_app_meta"));
        setGroups = reinterpret_cast<SetJsonFn>(resolve("t3k_clip_ui_set_groups"));
        setItemDetail = reinterpret_cast<SetItemDetailFn>(resolve("t3k_clip_ui_set_item_detail"));
        setQueueState = reinterpret_cast<SetJsonFn>(resolve("t3k_clip_ui_set_queue_state"));
        setSettings = reinterpret_cast<SetJsonFn>(resolve("t3k_clip_ui_set_settings"));
        setWindowState = reinterpret_cast<SetJsonFn>(resolve("t3k_clip_ui_set_window_state"));
        applyBounds = reinterpret_cast<ApplyBoundsFn>(resolve("t3k_clip_ui_apply_bounds"));
        focusSearch = reinterpret_cast<VoidFn>(resolve("t3k_clip_ui_focus_search"));
        setNoActivate = reinterpret_cast<SetFlagFn>(resolve("t3k_clip_ui_set_no_activate"));
        setTopmost = reinterpret_cast<SetFlagFn>(resolve("t3k_clip_ui_set_topmost"));
        dispatchNavKey = reinterpret_cast<SetJsonFn>(resolve("t3k_clip_ui_dispatch_nav_key"));
        notifyDragEnded = reinterpret_cast<VoidFn>(resolve("t3k_clip_ui_notify_drag_ended"));
        showToast = reinterpret_cast<SetJsonFn>(resolve("t3k_clip_ui_show_toast"));
        showUndoToast = reinterpret_cast<SetJsonFn>(resolve("t3k_clip_ui_show_undo_toast"));
        getDiagnosticsJson = reinterpret_cast<GetDiagFn>(resolve("t3k_clip_ui_get_diagnostics_json"));
        freeString = reinterpret_cast<FreeStrFn>(resolve("t3k_clip_ui_free_string"));

        if (!init || !shutdown || !show || !hide || !trimCaches || !purgeWindow ||
            !getHwnd || !isVisible || !setAppearance || !setItemsSnapshot ||
            !upsertAppMeta || !setGroups || !setItemDetail || !setQueueState ||
            !setSettings || !setWindowState || !applyBounds || !focusSearch ||
            !setNoActivate || !setTopmost || !dispatchNavKey || !notifyDragEnded ||
            !showToast || !getDiagnosticsJson || !freeString) {
            FreeLibrary(h);
            *this = ClipboardUiDllApi{};
            return false;
        }
        module = h;
        return true;
    }

    void unload() noexcept {
        if (module) {
            FreeLibrary(module);
        }
        *this = ClipboardUiDllApi{};
    }
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_CLIPBOARDUIFI_H
