// ─────────────────────────────────────────────────────────────────────────────
// HostIpcRouteCatalog.cpp — 宿主 MessageBridge 全量按域路由表常量实现
// ─────────────────────────────────────────────────────────────────────────────

#include "host/HostIpcRouteCatalog.h"

namespace tools3000::host {

const std::vector<HostIpcRouteEntry>& HostIpcRouteCatalog::allRoutes() {
    static const std::vector<HostIpcRouteEntry> kRoutes = {
        // ── QuickLook & Search ────────────────────────────────────────────────
        {"search.toggle", HostIpcDomain::QuickLookSearch, false, false},
        {"search.quickLook", HostIpcDomain::QuickLookSearch, false, false},
        {"search.browseFolder", HostIpcDomain::QuickLookSearch, true, false},
        {"todo.browseAttachmentFiles", HostIpcDomain::QuickLookSearch, true, false},
        {"todo.browseThemeImage", HostIpcDomain::QuickLookSearch, true, false},
        {"todo.saveClipboardAttachment", HostIpcDomain::QuickLookSearch, true, false},
        {"todo.openAttachment", HostIpcDomain::QuickLookSearch, false, false},
        {"todo.revealAttachment", HostIpcDomain::QuickLookSearch, false, false},
        {"todo.printHtml", HostIpcDomain::QuickLookSearch, true, false},
        {"todo.openMailto", HostIpcDomain::QuickLookSearch, false, false},
        {"todo.pinListShortcut", HostIpcDomain::QuickLookSearch, true, false},
        {"todo.copyText", HostIpcDomain::QuickLookSearch, false, false},
        {"todo.browseImportFile", HostIpcDomain::QuickLookSearch, true, false},
        {"quicklook.previewFile", HostIpcDomain::QuickLookSearch, false, false},
        {"clipboard.showWindow", HostIpcDomain::QuickLookSearch, false, false},
        {"quicklook.open", HostIpcDomain::QuickLookSearch, false, false},
        {"quicklook.showInFolder", HostIpcDomain::QuickLookSearch, false, false},
        {"quicklook.inspect", HostIpcDomain::QuickLookSearch, true, true},
        {"quicklook.renderPdfPage", HostIpcDomain::QuickLookSearch, true, false},
        {"quicklook.probeVideo", HostIpcDomain::QuickLookSearch, true, true},
        {"quicklook.stepSibling", HostIpcDomain::QuickLookSearch, true, false},
        {"quicklook.openWith", HostIpcDomain::QuickLookSearch, true, false},
        {"quicklook.copyImage", HostIpcDomain::QuickLookSearch, true, false},
        {"quicklook.ocrImage", HostIpcDomain::QuickLookSearch, true, false},
        {"quicklook.extractArchive", HostIpcDomain::QuickLookSearch, true, true},
        {"quicklook.stateSync", HostIpcDomain::QuickLookSearch, false, false},
        {"quicklook.syncSearchState", HostIpcDomain::QuickLookSearch, false, false},
        {"quicklook.setOfficeViewModeForHwnd", HostIpcDomain::QuickLookSearch, false, false},
        {"quicklook.renderOfficePdf", HostIpcDomain::QuickLookSearch, true, true},
        {"quicklook.syncNativeHostRect", HostIpcDomain::QuickLookSearch, false, false},
        {"quicklook.videoStart", HostIpcDomain::QuickLookSearch, false, false},
        {"quicklook.videoControl", HostIpcDomain::QuickLookSearch, false, false},
        {"quicklook.videoState", HostIpcDomain::QuickLookSearch, false, true},

        // ── System & Workflow ─────────────────────────────────────────────────
        {"workflow.getAll", HostIpcDomain::System, false, false},
        {"workflow.save", HostIpcDomain::System, false, false},
        {"workflow.delete", HostIpcDomain::System, false, false},
        {"workflow.setHotkey", HostIpcDomain::System, false, false},
        {"workflow.dryRun", HostIpcDomain::System, true, false},
        {"workflow.execute", HostIpcDomain::System, false, false},
        {"superPanel.show", HostIpcDomain::System, false, false},
        {"app.openLogDir", HostIpcDomain::System, false, false},
        {"system.openFolder", HostIpcDomain::System, true, false},
        {"capture.startOcr", HostIpcDomain::System, false, false},
        {"system.openFileLocksmith", HostIpcDomain::System, false, false},
        {"system.getRuntimeCapabilities", HostIpcDomain::System, false, false},
        {"system.getShellMenuConfig", HostIpcDomain::System, false, false},
        {"system.updateShellMenuConfig", HostIpcDomain::System, false, false},
        {"system.browseFileLocksmithTarget", HostIpcDomain::System, true, false},
        {"app.exportLogs", HostIpcDomain::System, true, false},
        {"app.restart", HostIpcDomain::System, false, false},
        {"app.restartElevated", HostIpcDomain::System, false, false},
        {"app.restartDemoted", HostIpcDomain::System, false, false},
        {"tray.action", HostIpcDomain::System, false, false},

        // ── Input & Overlay ───────────────────────────────────────────────────
        {"spotlight.getSettings", HostIpcDomain::InputOverlay, false, false},
        {"spotlight.updateSettings", HostIpcDomain::InputOverlay, false, false},
        {"spotlight.trigger", HostIpcDomain::InputOverlay, false, false},
        {"spotlight.dismiss", HostIpcDomain::InputOverlay, false, false},
        {"spotlight.resetDefaults", HostIpcDomain::InputOverlay, false, false},
        {"screenAnnotator.toggle", HostIpcDomain::InputOverlay, false, false},
        {"screenAnnotator.clear", HostIpcDomain::InputOverlay, false, false},
        {"screenAnnotator.getSettings", HostIpcDomain::InputOverlay, false, false},
        {"screenAnnotator.updateSettings", HostIpcDomain::InputOverlay, false, false},
        {"remote.getSettings", HostIpcDomain::InputOverlay, false, false},
        {"remote.updateSettings", HostIpcDomain::InputOverlay, false, false},
        {"remote.emergencyFlush", HostIpcDomain::InputOverlay, false, false},
        {"clipboard.getSettings", HostIpcDomain::InputOverlay, false, false},
        {"clipboard.updateSettings", HostIpcDomain::InputOverlay, false, false},
        {"clipboard.clearHistory", HostIpcDomain::InputOverlay, false, false},
        {"clipboard.getStats", HostIpcDomain::InputOverlay, false, false},
        {"clipboard.openDataDir", HostIpcDomain::InputOverlay, false, false},
        {"clipboard.captureFixedPlacement", HostIpcDomain::InputOverlay, false, false},
        {"clipboard.resetPlacement", HostIpcDomain::InputOverlay, false, false},
        {"textExpander.getSettings", HostIpcDomain::InputOverlay, false, false},
        {"textExpander.updateSettings", HostIpcDomain::InputOverlay, false, false},
        {"textExpander.listRules", HostIpcDomain::InputOverlay, false, false},
        {"textExpander.upsertRule", HostIpcDomain::InputOverlay, false, false},
        {"textExpander.deleteRule", HostIpcDomain::InputOverlay, false, false},
        {"textExpander.toggleRule", HostIpcDomain::InputOverlay, false, false},
        {"textExpander.importRules", HostIpcDomain::InputOverlay, false, false},
        {"textExpander.exportRules", HostIpcDomain::InputOverlay, false, false},
        {"textExpander.testRule", HostIpcDomain::InputOverlay, false, false},
        {"keyboardRemapper.getSettings", HostIpcDomain::InputOverlay, false, false},
        {"keyboardRemapper.updateSettings", HostIpcDomain::InputOverlay, false, false},
        {"keyboardRemapper.applyPreset", HostIpcDomain::InputOverlay, false, false},
        {"keyboardRemapper.testLaunchProgram", HostIpcDomain::InputOverlay, false, false},
        {"keyboardRemapper.browseProgram", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.getSettings", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.updateSettings", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.execAction", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.getMonitors", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.getVirtualDesktops", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.captureWorkspace", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.startWorkspaceCapture", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.createWorkspaceShortcut", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.auditBindings", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.cleanStaleBindings", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.previewBorderStyle", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.importPowerToysLayouts", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.getRuntimeStats", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.browseFolder", HostIpcDomain::InputOverlay, false, false},
        {"windowManager.browseExecutable", HostIpcDomain::InputOverlay, false, false},
        {"remote.resetDefaults", HostIpcDomain::InputOverlay, false, false},
        {"remote.getState", HostIpcDomain::InputOverlay, false, false},

        // ── Post-Plugin Host Routes ───────────────────────────────────────────
        {"translate.openWindow", HostIpcDomain::PostPlugin, false, false},
    };
    return kRoutes;
}

std::vector<std::string_view> HostIpcRouteCatalog::methodsForDomain(HostIpcDomain domain) {
    std::vector<std::string_view> result;
    for (const auto& entry : allRoutes()) {
        if (entry.domain == domain) {
            result.push_back(entry.method);
        }
    }
    return result;
}

bool HostIpcRouteCatalog::contains(std::string_view method) noexcept {
    for (const auto& entry : allRoutes()) {
        if (entry.method == method) {
            return true;
        }
    }
    return false;
}

size_t HostIpcRouteCatalog::count() noexcept {
    return allRoutes().size();
}

}  // namespace tools3000::host
