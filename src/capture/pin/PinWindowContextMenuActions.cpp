// ─────────────────────────────────────────────────────────────────────────────
// PinWindowContextMenuActions.cpp — 贴图右键菜单状态快照构造与命令分派
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinWindowInternal.h"
#include "capture/pin/PinContextMenu.h"
#include "capture/pin/PinGroupBarOverlay.h"
#include "capture/pin/PinGroupManager.h"
#include "capture/pin/PinInputController.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "ocr/DeepOcrEngine.h"

#include <string>
#include <utility>

namespace tools3000::capture::pin_detail {

PinContextMenuSnapshot buildPinContextMenuSnapshot(const PinWindow* self) {
    PinContextMenuSnapshot snap;
    if (!self) return snap;

    const bool isZh = tools3000::core::isUiLanguageChinese();
    snap.isChinese = isZh;
    snap.isFolded = self->isFolded();
    snap.isInverted = self->isInverted();
    snap.isGrayscale = self->isGrayscale();
    snap.isClickThrough = self->isClickThrough();
    snap.isAlwaysOnTop = self->isAlwaysOnTop();
    snap.showBorder = self->showBorder() && (self->effectiveBorderStyle() != PinBorderStyle::None);
    snap.showShadow = self->showShadow();
    snap.doubleClickAction = PinWindow::doubleClickActionToString(PinWindow::parseDoubleClickAction(
        tools3000::core::ConfigManager::instance().get<std::string>("/capture/pinDoubleClickAction", "edit")));
    snap.isTextSelectionMode = self->isTextSelectionMode();
    snap.hasSelectedText = (self->selectedTextBlockCount() > 0);
    snap.hasPinnedSourceText = !self->pinnedSourceText().empty();
    snap.hasTranslation = self->hasTranslationResult();
    snap.isShowingTranslation = self->isShowingTranslation();
    snap.isTranslationInFlight = self->isTranslationInFlight();
    snap.activeTranslateTargetLang = PinWindow::configuredTranslateTargetLang();
    snap.activeOcrScriptMode = self->effectiveOcrScriptMode();
    snap.hasOcrScriptOverride = self->hasOcrScriptModeOverride();
    snap.ocrEngineBadge = self->ocrEngineShort();
    {
        const auto& deepOcr = tools3000::ocr::DeepOcrEngine::instance();
        snap.engineIsV6 = (deepOcr.installedEngineGeneration() == "v6");
        snap.scriptPackJapanInstalled = deepOcr.isScriptPackInstalled("japan");
        snap.scriptPackKoreanInstalled = deepOcr.isScriptPackInstalled("korean");
        snap.scriptPackCyrillicInstalled = deepOcr.isScriptPackInstalled("cyrillic");
        snap.scriptPackLatinInstalled = deepOcr.isScriptPackInstalled("latin");
        snap.scriptPackArabicInstalled = deepOcr.isScriptPackInstalled("arabic");
        snap.scriptPackThaiInstalled = deepOcr.isScriptPackInstalled("thai");
    }
    snap.scale = self->scale();
    snap.opacity = self->opacity();

    snap.currentGroupId = self->groupId();
    snap.activeGroupFilter = PinWindow::activeGroupFilter();
    snap.nextAvailableGroupId = PinWindow::nextAvailableGroupId();
    snap.totalPinCount = PinWindow::count();
    snap.ungroupedPinCount = PinWindow::countInGroup(PinGroupConstants::kUngroupedId);
    snap.closedRecycleCount = PinWindow::closedRecycleCount();
    snap.isAnimatedGif = self->isAnimatedGif();
    snap.isGifPlaying = self->isGifPlaying();
    snap.isCropMode = self->isCropMode();
    snap.noteUtf8 = self->noteUtf8();
    snap.allPinsHidden = PinWindow::isAllHidden();
    {
        const std::string configuredHideAll = tools3000::core::ConfigManager::instance().get<std::string>(
            "/hotkeys/Pin Hide All", "Ctrl+Alt+Shift+H");
        snap.hideAllShortcutText = tools3000::core::WinUtils::utf8ToWstring(configuredHideAll);
    }

    if (snap.currentGroupId >= PinGroupConstants::kMinGroupId) {
        snap.currentGroupHasCustomization = PinGroupPalette::hasCustomization(snap.currentGroupId);
        snap.currentGroupShortLabel = PinGroupPalette::shortLabel(snap.currentGroupId, isZh);
        snap.currentGroupAccentColor = PinGroupPalette::accentColor(snap.currentGroupId, 1.0f);

        const std::string curHex = PinGroupPalette::accentHex(snap.currentGroupId);
        const auto& presets = PinGroupPalette::presetPaletteHexes();
        snap.currentGroupColorPresets.reserve(presets.size());
        for (int idx = 0; idx < static_cast<int>(presets.size()); ++idx) {
            PinContextMenuSnapshot::ColorPresetInfo pInfo;
            pInfo.slotIndex = idx + 1;
            pInfo.name = PinGroupPalette::presetColorName(idx + 1, isZh);
            pInfo.color = PinGroupPalette::defaultColor(idx + 1, 1.0f);
            pInfo.isCurrent = (curHex == presets[static_cast<size_t>(idx)]);
            snap.currentGroupColorPresets.push_back(std::move(pInfo));
        }
    }

    snap.groups.reserve(PinGroupConstants::kMaxGroupId);
    for (int g = PinGroupConstants::kMinGroupId; g <= PinGroupConstants::kMaxGroupId; ++g) {
        const size_t cnt = PinWindow::countInGroup(g);
        const bool explicitCreated = PinWindow::isExplicitGroupCreated(g);
        const bool customized = PinGroupPalette::hasCustomization(g);
        const bool showAssign = (g <= PinGroupConstants::kDefaultQuickGroupCount) ||
                                (cnt > 0) ||
                                explicitCreated ||
                                (snap.currentGroupId == g) ||
                                (snap.activeGroupFilter == g) ||
                                customized;
        const bool showView = (cnt > 0) || explicitCreated || (snap.activeGroupFilter == g);
        if (!showAssign && !showView && g != snap.nextAvailableGroupId) {
            continue;
        }

        PinContextMenuSnapshot::GroupEntryInfo entry;
        entry.groupId = g;
        entry.count = cnt;
        entry.showInAssignList = showAssign;
        entry.showInViewList = showView;
        entry.shortLabel = PinGroupPalette::shortLabel(g, isZh);
        entry.fullLabel = PinGroupPalette::fullLabel(g, isZh);
        entry.accentColor = PinGroupPalette::accentColor(g, 1.0f);
        snap.groups.push_back(std::move(entry));
    }

    return snap;
}

void executePinContextMenuCommand(PinWindow* self, HWND hwnd, const PinMenuCommand& cmd) {
    if (!self || !self->isAlive() || !cmd.isValid()) return;

    switch (cmd.action) {
        case PinMenuAction::CopyImage:
            self->copyPinImageWithFeedback();
            break;
        case PinMenuAction::CopySelectedText:
            self->copySelectedText();
            break;
        case PinMenuAction::CopyNoteText:
        case PinMenuAction::CopyAllText:
            self->copyAllText();
            break;
        case PinMenuAction::EditMarkup:
            self->dismissClickToolbar(/*triggerRender=*/false);
            self->editMarkup();
            break;
        case PinMenuAction::ExtractTextDialog:
            self->extractText();
            break;
        case PinMenuAction::TranslateInPlace:
            self->translateInPlace(self->selectedTextBlockCount() > 0, /*forceRetranslate=*/false);
            break;
        case PinMenuAction::RetranslateInPlace:
            self->translateInPlace(/*selectedOnly=*/false, /*forceRetranslate=*/true);
            break;
        case PinMenuAction::ToggleTranslationOverlay:
            self->toggleTranslationOverlay();
            break;
        case PinMenuAction::CopyTranslatedText:
            self->copyTranslatedText();
            break;
        case PinMenuAction::SetTranslateTargetLang:
            self->setTranslateTargetLangPreference(PinTranslateTargetParam::toLangCode(cmd.param));
            break;
        case PinMenuAction::OpenTranslateSettings:
            tools3000::core::EventBus::instance().publish(
                tools3000::core::ActionOpenTranslateSettingsEvent{});
            break;
        case PinMenuAction::ToggleTextSelectionMode:
            self->toggleTextSelectionMode();
            break;
        case PinMenuAction::SelectAllText:
            self->selectAllText();
            break;
        case PinMenuAction::SetOcrScriptMode:
            self->setOcrScriptModeOverride(PinOcrScriptParam::toModeString(cmd.param));
            break;
        case PinMenuAction::EditNote:
            self->dismissClickToolbar(/*triggerRender=*/false);
            self->openNoteEditor();
            break;
        case PinMenuAction::SaveImage:
            if (hwnd && IsWindow(hwnd)) {
                const cv::Mat display = self->activeDisplayImage();
                const auto& cleanBase = self->cleanBaseImage();
                const auto& elems = self->markupElements();
                const bool canSidecar = !self->isGrayscale() && !self->isInverted() && !cleanBase.empty() &&
                    !elems.empty() && cleanBase.cols == display.cols && cleanBase.rows == display.rows;
                savePinnedImage(hwnd, display, self->noteUtf8(),
                                canSidecar ? &cleanBase : nullptr,
                                canSidecar ? &elems : nullptr);
            }
            break;
        case PinMenuAction::ResetScale: self->resetScale(); break;
        case PinMenuAction::FitToScreen: self->fitToCurrentMonitor(); break;
        case PinMenuAction::RotateRight90: self->rotate(PinInteractionConstants::kRotateClockwiseDeg); break;
        case PinMenuAction::RotateLeft90: self->rotate(PinInteractionConstants::kRotateCounterClockwiseDeg); break;
        case PinMenuAction::FlipHorizontal: self->flip(true); break;
        case PinMenuAction::FlipVertical: self->flip(false); break;
        case PinMenuAction::ToggleInvert: self->invertColors(); break;
        case PinMenuAction::ToggleGrayscale: self->toggleGrayscale(); break;
        case PinMenuAction::ToggleFold:
            self->dismissClickToolbar(/*triggerRender=*/false);
            self->toggleFold();
            break;
        case PinMenuAction::ToggleClickThrough: self->setClickThrough(!self->isClickThrough()); break;
        case PinMenuAction::ToggleAlwaysOnTop: self->setAlwaysOnTop(!self->isAlwaysOnTop()); break;
        case PinMenuAction::ToggleBorder: self->toggleSingleBorderWithFeedback(); break;
        case PinMenuAction::ToggleShadow: self->setShowShadow(!self->showShadow()); break;
        case PinMenuAction::ToggleBorderlessPure: self->toggleBorderlessPureMode(true); break;
        case PinMenuAction::SetDoubleClickAction: PinWindow::applyDoubleClickActionPreference(cmd.param); break;
        case PinMenuAction::ArrangeAllPins: PinWindow::arrangeAll(); break;
        case PinMenuAction::MergeAllPinsToCollage: PinWindow::openCollageFromVisiblePins(); break;
        case PinMenuAction::ToggleHideAllPins: PinWindow::toggleHideAll(); break;
        case PinMenuAction::CloseOtherPins: PinWindow::closeAllExcept(self); break;
        case PinMenuAction::CloseAllPins: PinWindow::closeAll(); break;
        case PinMenuAction::ClosePin: self->close(); break;
        case PinMenuAction::UndoClosePin: PinWindow::undoLastClosed(); break;
        case PinMenuAction::PickPixelColor: self->pickColorAtClientPoint(self->lastRightClickClientPt(), cmd.param != 0); break;
        case PinMenuAction::StartCropMode: self->startCropMode(); break;
        case PinMenuAction::ToggleGifPlayback: self->toggleGifPlayback(); break;
        case PinMenuAction::DragOutFile: self->startDragOutFile(); break;

        case PinMenuAction::GroupAssign:
            self->toggleAssignGroup(cmd.param);
            break;
        case PinMenuAction::GroupCreateAndAssign:
            PinWindow::createAndActivateNewGroup(self);
            break;
        case PinMenuAction::GroupRemoveCurrent:
            self->setGroupId(PinGroupConstants::kUngroupedId);
            break;
        case PinMenuAction::GroupAutoGroupUngrouped:
            PinWindow::groupAllUngrouped();
            break;
        case PinMenuAction::GroupViewAll:
            PinWindow::setActiveGroupFilter(PinGroupConstants::kFilterAllGroups);
            break;
        case PinMenuAction::GroupViewOnly:
            if (PinWindow::activeGroupFilter() == cmd.param) {
                PinWindow::setActiveGroupFilter(PinGroupConstants::kFilterAllGroups);
            } else {
                PinWindow::setActiveGroupFilter(cmd.param);
            }
            break;
        case PinMenuAction::GroupArrangeCurrent:
            if (self->groupId() >= PinGroupConstants::kMinGroupId) {
                PinWindow::arrangeGroup(self->groupId());
            }
            break;
        case PinMenuAction::GroupDissolveCurrent:
            if (self->groupId() >= PinGroupConstants::kMinGroupId) {
                PinWindow::dissolveGroup(self->groupId());
            }
            break;
        case PinMenuAction::GroupCloseCurrent:
            if (self->groupId() >= PinGroupConstants::kMinGroupId) {
                PinWindow::closeGroup(self->groupId());
            }
            break;
        case PinMenuAction::GroupRenameCurrent:
            if (self->groupId() >= PinGroupConstants::kMinGroupId) {
                PinGroupBarOverlay::instance().beginInlineRename(self->groupId());
            }
            break;
        case PinMenuAction::GroupSetColorPreset: {
            const auto& presets = PinGroupPalette::presetPaletteHexes();
            const int slot = cmd.param - 1;
            if (self->groupId() >= PinGroupConstants::kMinGroupId &&
                slot >= 0 && static_cast<size_t>(slot) < presets.size()) {
                if (PinGroupPalette::setGroupColor(self->groupId(), presets[static_cast<size_t>(slot)])) {
                    PinWindow::refreshAllVisualsAndGroupBar();
                }
            }
            break;
        }
        case PinMenuAction::GroupResetMeta:
            if (self->groupId() >= PinGroupConstants::kMinGroupId) {
                PinGroupPalette::resetGroupCustomization(self->groupId());
                PinWindow::refreshAllVisualsAndGroupBar();
            }
            break;
        case PinMenuAction::None:
        default:
            break;
    }
}

}  // namespace tools3000::capture::pin_detail
