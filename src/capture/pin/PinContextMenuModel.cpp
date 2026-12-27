// ─────────────────────────────────────────────────────────────────────────────
// PinContextMenuModel.cpp — 贴图微晶自绘右键复合菜单纯数据模型与多屏布局计算实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinContextMenuModel.h"
#include "core/config/ConfigManager.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/WinUtils.h"
#include "core/translate/TranslationService.h"
#include "capture/pin/PinGroupManager.h"
#include "capture/pin/PinInputController.h"

#include <algorithm>
#include <cmath>
#include <format>

namespace tools3000::capture {

namespace PinTranslateTargetParam {

std::string normalizeCode(const std::string& raw) {
    const std::string canon =
        tools3000::core::translate::TranslationService::canonicalizeLanguageCode(raw);
    if (canon.empty() || canon == "auto") {
        return "auto";
    }
    if (findByCode(canon) != nullptr) {
        return canon;
    }
    return "auto";
}

std::string loadPersistedTargetLang() {
    const std::string raw = tools3000::core::ConfigManager::instance().get<std::string>(
        kConfigKey, "auto");
    return normalizeCode(raw);
}

} // namespace PinTranslateTargetParam

namespace {

PinMenuItem makeSeparator() {
    PinMenuItem sep;
    sep.isSeparator = true;
    return sep;
}

float fallbackMeasureText(const std::wstring& text, float fontPx) noexcept {
    float width = 0.0f;
    for (wchar_t ch : text) {
        width += (ch <= 0x007F) ? (fontPx * 0.58f) : (fontPx * 1.02f);
    }
    return std::ceil(width);
}

std::vector<PinMenuItem> buildGroupSubmenuItems(const PinContextMenuSnapshot& snap) {
    const bool zh = snap.isChinese;
    std::vector<PinMenuItem> sub;
    sub.reserve(24);

    for (const auto& g : snap.groups) {
        if (!g.showInAssignList) continue;
        PinMenuItem item;
        item.hasColorDot = true;
        item.dotColor = g.accentColor;
        item.isChecked = (snap.currentGroupId == g.groupId);
        item.label = tools3000::core::trFmtW(L"归入 {0}", L"Assign to {0}", {g.fullLabel});
        if (g.count > 0) {
            const std::wstring cntStr = std::to_wstring(g.count);
            item.statusBadge = zh ? std::format(L"{} 张", g.count) : cntStr;
            if (tools3000::core::UiI18n::getEffectiveLanguage() != tools3000::core::UiLanguage::ZhCN &&
                tools3000::core::UiI18n::getEffectiveLanguage() != tools3000::core::UiLanguage::EnUS) {
                item.statusBadge = cntStr;
            }
        }
        if (g.groupId >= PinGroupConstants::kMinGroupId &&
            g.groupId <= PinGroupConstants::kMaxShortcutGroupId) {
            item.shortcutText = std::format(L"Ctrl+{}", g.groupId);
        }
        item.command = {PinMenuAction::GroupAssign, g.groupId};
        sub.push_back(std::move(item));
    }

    if (snap.nextAvailableGroupId >= PinGroupConstants::kMinGroupId &&
        snap.nextAvailableGroupId <= PinGroupConstants::kMaxGroupId) {
        PinMenuItem createItem;
        createItem.icon = CaptureIconId::ActionPinGroup;
        const std::wstring nextIdStr = std::to_wstring(snap.nextAvailableGroupId);
        std::wstring nextLabel = tools3000::core::trFmtW(L"{0}组", L"Group {0}", {nextIdStr});
        for (const auto& g : snap.groups) {
            if (g.groupId == snap.nextAvailableGroupId && !g.fullLabel.empty()) {
                nextLabel = g.fullLabel;
                break;
            }
        }
        createItem.label = tools3000::core::trFmtW(L"新建分组并归入 ({0})", L"New Group & Assign ({0})", {nextLabel});
        createItem.command = {PinMenuAction::GroupCreateAndAssign, snap.nextAvailableGroupId};
        sub.push_back(std::move(createItem));
    }

    if (snap.currentGroupId >= PinGroupConstants::kMinGroupId) {
        PinMenuItem removeItem;
        removeItem.icon = CaptureIconId::ActionCancel;
        removeItem.label = tools3000::core::trWCstrFor(zh, L"移出当前分组", L"Remove from Group");
        removeItem.shortcutText = L"Ctrl+0";
        removeItem.command = {PinMenuAction::GroupRemoveCurrent, 0};
        sub.push_back(std::move(removeItem));
    }

    if (snap.ungroupedPinCount >= 1) {
        PinMenuItem autoItem;
        autoItem.icon = CaptureIconId::ActionPinGroup;
        autoItem.label = tools3000::core::trWCstrFor(zh, L"一键编组未分组贴图", L"Auto-Group Ungrouped");
        autoItem.statusBadge = zh
            ? std::format(L"{} 张", snap.ungroupedPinCount)
            : std::format(L"{}", snap.ungroupedPinCount);
        autoItem.shortcutText = L"Ctrl+Shift+G";
        autoItem.command = {PinMenuAction::GroupAutoGroupUngrouped, 0};
        sub.push_back(std::move(autoItem));
    }

    sub.push_back(makeSeparator());

    {
        PinMenuItem viewAll;
        viewAll.icon = CaptureIconId::ActionArrangeGrid;
        viewAll.isChecked = (snap.activeGroupFilter == PinGroupConstants::kFilterAllGroups);
        viewAll.label = tools3000::core::trWCstrFor(zh, L"按组查看：全部贴图", L"View: All Pins");
        viewAll.shortcutText = L"Alt+0";
        viewAll.command = {PinMenuAction::GroupViewAll, 0};
        sub.push_back(std::move(viewAll));
    }

    for (const auto& g : snap.groups) {
        if (!g.showInViewList) continue;
        PinMenuItem viewItem;
        viewItem.hasColorDot = true;
        viewItem.dotColor = g.accentColor;
        viewItem.isChecked = (snap.activeGroupFilter == g.groupId);
        viewItem.label = tools3000::core::trFmtW(L"仅查看 {0}", L"View Only {0}", {g.shortLabel});
        viewItem.statusBadge = (tools3000::core::UiI18n::getEffectiveLanguage() == tools3000::core::UiLanguage::ZhCN && zh)
            ? std::format(L"{} 张", g.count)
            : std::to_wstring(g.count);
        if (g.groupId >= PinGroupConstants::kMinGroupId &&
            g.groupId <= PinGroupConstants::kMaxShortcutGroupId) {
            viewItem.shortcutText = std::format(L"Alt+{}", g.groupId);
        }
        viewItem.command = {PinMenuAction::GroupViewOnly, g.groupId};
        sub.push_back(std::move(viewItem));
    }

    if (snap.currentGroupId >= PinGroupConstants::kMinGroupId) {
        sub.push_back(makeSeparator());

        PinMenuItem arrangeGrp;
        arrangeGrp.icon = CaptureIconId::ActionArrangeGrid;
        arrangeGrp.label = tools3000::core::trWCstrFor(zh, L"网格整理本组贴图", L"Arrange Group in Grid");
        arrangeGrp.command = {PinMenuAction::GroupArrangeCurrent, snap.currentGroupId};
        sub.push_back(std::move(arrangeGrp));

        PinMenuItem renameGrp;
        renameGrp.icon = CaptureIconId::ToolPen;
        renameGrp.label = tools3000::core::trWCstrFor(zh, L"重命名本组...", L"Rename Group...");
        renameGrp.command = {PinMenuAction::GroupRenameCurrent, snap.currentGroupId};
        sub.push_back(std::move(renameGrp));

        if (!snap.currentGroupColorPresets.empty()) {
            PinMenuItem colorParent;
            colorParent.hasColorDot = true;
            colorParent.dotColor = snap.currentGroupAccentColor;
            colorParent.label = tools3000::core::trWCstrFor(zh, L"切换本组颜色", L"Set Group Color");
            for (const auto& preset : snap.currentGroupColorPresets) {
                PinMenuItem cItem;
                cItem.hasColorDot = true;
                cItem.dotColor = preset.color;
                cItem.isChecked = preset.isCurrent;
                cItem.label = preset.name;
                cItem.command = {PinMenuAction::GroupSetColorPreset, preset.slotIndex};
                colorParent.submenu.push_back(std::move(cItem));
            }
            sub.push_back(std::move(colorParent));
        }

        if (snap.currentGroupHasCustomization) {
            PinMenuItem resetMeta;
            resetMeta.icon = CaptureIconId::ActionResetSelection;
            resetMeta.label = tools3000::core::trWCstrFor(zh, L"恢复默认组名与颜色", L"Reset Name & Color");
            resetMeta.command = {PinMenuAction::GroupResetMeta, snap.currentGroupId};
            sub.push_back(std::move(resetMeta));
        }

        sub.push_back(makeSeparator());

        PinMenuItem dissolveGrp;
        dissolveGrp.icon = CaptureIconId::ActionPinGroup;
        dissolveGrp.label = tools3000::core::trWCstrFor(zh, L"解散本组 (保留贴图)", L"Ungroup (Keep Pins)");
        dissolveGrp.command = {PinMenuAction::GroupDissolveCurrent, snap.currentGroupId};
        sub.push_back(std::move(dissolveGrp));

        PinMenuItem closeGrp;
        closeGrp.icon = CaptureIconId::ActionCancel;
        closeGrp.isDanger = true;
        closeGrp.label = tools3000::core::trWCstrFor(zh, L"关闭本组全部贴图", L"Close Group Pins");
        closeGrp.command = {PinMenuAction::GroupCloseCurrent, snap.currentGroupId};
        sub.push_back(std::move(closeGrp));
    }

    return sub;
}

std::vector<PinMenuItem> buildOcrScriptSubmenuItems(const PinContextMenuSnapshot& snap) {
    const bool zh = snap.isChinese;
    const std::string curScript = snap.activeOcrScriptMode.empty() ? std::string("auto") : snap.activeOcrScriptMode;
    std::vector<PinMenuItem> sub;
    sub.reserve(10);

    auto makeScriptItem = [&](int param, const char* modeKey,
                              const wchar_t* zhLabel, const wchar_t* enLabel,
                              bool installed) {
        PinMenuItem item;
        item.icon = CaptureIconId::ActionExtractText;
        item.isChecked = (curScript == modeKey);
        item.label = tools3000::core::trWCstrFor(zh, zhLabel, enLabel);
        if (!installed) {
            item.statusBadge = tools3000::core::trWCstrFor(zh, L"未安装", L"Not installed");
        }
        item.command = {PinMenuAction::SetOcrScriptMode, param};
        sub.push_back(std::move(item));
    };

    makeScriptItem(PinOcrScriptParam::kAuto, "auto", L"自动识别 (推荐)", L"Auto Detect (Recommended)", true);
    sub.push_back(makeSeparator());
    if (snap.engineIsV6) {
        makeScriptItem(PinOcrScriptParam::kCjk, "cjk", L"中 / 英 / 日 / 欧文 (50 语种)", L"CJK / EN / JA / European (50+)", true);
        makeScriptItem(PinOcrScriptParam::kKorean, "korean", L"韩语", L"Korean", snap.scriptPackKoreanInstalled);
        makeScriptItem(PinOcrScriptParam::kCyrillic, "cyrillic", L"俄语 (西里尔)", L"Russian (Cyrillic)", snap.scriptPackCyrillicInstalled);
        makeScriptItem(PinOcrScriptParam::kArabic, "arabic", L"阿拉伯语 / 波斯语", L"Arabic / Persian", snap.scriptPackArabicInstalled);
        makeScriptItem(PinOcrScriptParam::kThai, "thai", L"泰语", L"Thai", snap.scriptPackThaiInstalled);
    } else {
        makeScriptItem(PinOcrScriptParam::kCjk, "cjk", L"中文与英文", L"Chinese & English", true);
        makeScriptItem(PinOcrScriptParam::kJapan, "japan", L"日语", L"Japanese", snap.scriptPackJapanInstalled);
        makeScriptItem(PinOcrScriptParam::kKorean, "korean", L"韩语", L"Korean", snap.scriptPackKoreanInstalled);
        makeScriptItem(PinOcrScriptParam::kCyrillic, "cyrillic", L"俄语 (西里尔)", L"Russian (Cyrillic)", snap.scriptPackCyrillicInstalled);
        makeScriptItem(PinOcrScriptParam::kLatin, "latin", L"西 / 葡 / 欧文 (拉丁)", L"Spanish / Portuguese (Latin)", snap.scriptPackLatinInstalled);
    }
    return sub;
}

std::vector<PinMenuItem> buildTranslateTargetSubmenuItems(const PinContextMenuSnapshot& snap) {
    const bool zh = snap.isChinese;
    const std::string curTarget = snap.activeTranslateTargetLang.empty()
        ? std::string("auto")
        : snap.activeTranslateTargetLang;
    std::vector<PinMenuItem> sub;
    sub.reserve(PinTranslateTargetParam::kExplicitLanguages.size() + 4);

    PinMenuItem autoItem;
    autoItem.icon = CaptureIconId::ActionTranslate;
    autoItem.isChecked = (curTarget == "auto");
    autoItem.label = tools3000::core::trWCstrFor(
        zh, L"智能自动（双向互译）", L"Smart Auto (Bidirectional)");
    autoItem.command = {PinMenuAction::SetTranslateTargetLang, PinTranslateTargetParam::kAuto};
    sub.push_back(std::move(autoItem));

    sub.push_back(makeSeparator());

    for (const auto& opt : PinTranslateTargetParam::kExplicitLanguages) {
        PinMenuItem langItem;
        langItem.icon = CaptureIconId::ActionTranslate;
        langItem.isChecked = (curTarget == opt.code);
        langItem.label = tools3000::core::trWCstrFor(zh, opt.zhMenu, opt.enMenu);
        langItem.command = {PinMenuAction::SetTranslateTargetLang, opt.param};
        sub.push_back(std::move(langItem));
    }

    sub.push_back(makeSeparator());

    PinMenuItem openSettingsItem;
    openSettingsItem.icon = CaptureIconId::ActionTranslate;
    openSettingsItem.label = tools3000::core::trWCstrFor(
        zh, L"打开翻译引擎设置...", L"Open Translation Settings...");
    openSettingsItem.command = {PinMenuAction::OpenTranslateSettings, 0};
    sub.push_back(std::move(openSettingsItem));

    return sub;
}

std::vector<PinMenuItem> buildDoubleClickActionSubmenuItems(const PinContextMenuSnapshot& snap) {
    const bool zh = snap.isChinese;
    const int curAction = PinDoubleClickActionParam::fromConfigString(snap.doubleClickAction);
    std::vector<PinMenuItem> sub;
    sub.reserve(3);

    PinMenuItem editItem;
    editItem.icon = CaptureIconId::ToolPen;
    editItem.isChecked = (curAction == PinDoubleClickActionParam::kEdit);
    editItem.label = tools3000::core::trWCstrFor(zh, L"进入标注编辑", L"Edit Markup");
    editItem.command = {PinMenuAction::SetDoubleClickAction, PinDoubleClickActionParam::kEdit};
    sub.push_back(std::move(editItem));

    PinMenuItem foldItem;
    foldItem.icon = CaptureIconId::ActionFold;
    foldItem.isChecked = (curAction == PinDoubleClickActionParam::kFold);
    foldItem.label = tools3000::core::trWCstrFor(zh, L"折叠/展开缩略", L"Fold / Expand");
    foldItem.command = {PinMenuAction::SetDoubleClickAction, PinDoubleClickActionParam::kFold};
    sub.push_back(std::move(foldItem));

    PinMenuItem closeItem;
    closeItem.icon = CaptureIconId::ActionCancel;
    closeItem.isChecked = (curAction == PinDoubleClickActionParam::kClose);
    closeItem.label = tools3000::core::trWCstrFor(zh, L"直接关闭贴图", L"Close Pin Directly");
    closeItem.command = {PinMenuAction::SetDoubleClickAction, PinDoubleClickActionParam::kClose};
    sub.push_back(std::move(closeItem));

    return sub;
}

} // namespace

std::wstring PinContextMenuBuilder::resolveOcrScriptShortLabel(const PinContextMenuSnapshot& snap) {
    const bool zh = snap.isChinese;
    const std::string curScript = snap.activeOcrScriptMode.empty() ? std::string("auto") : snap.activeOcrScriptMode;
    if (curScript == "cjk") {
        return snap.engineIsV6
            ? tools3000::core::trWCstrFor(zh, L"通用", L"50+")
            : tools3000::core::trWCstrFor(zh, L"中英", L"CJK");
    }
    if (curScript == "japan")    return tools3000::core::trWCstrFor(zh, L"日语", L"JA");
    if (curScript == "korean")   return tools3000::core::trWCstrFor(zh, L"韩语", L"KO");
    if (curScript == "cyrillic") return tools3000::core::trWCstrFor(zh, L"俄语", L"RU");
    if (curScript == "latin")    return tools3000::core::trWCstrFor(zh, L"西/葡", L"LA");
    if (curScript == "arabic")   return tools3000::core::trWCstrFor(zh, L"阿语", L"AR");
    if (curScript == "thai")     return tools3000::core::trWCstrFor(zh, L"泰语", L"TH");
    return tools3000::core::trWCstrFor(zh, L"自动", L"Auto");
}

std::wstring PinContextMenuBuilder::resolveTranslateTargetShortLabel(const PinContextMenuSnapshot& snap) {
    const bool zh = snap.isChinese;
    const std::string curTarget = snap.activeTranslateTargetLang.empty()
        ? std::string("auto")
        : snap.activeTranslateTargetLang;
    if (const auto* activeOpt = PinTranslateTargetParam::findByCode(curTarget)) {
        return tools3000::core::trWCstrFor(zh, activeOpt->zhShort, activeOpt->enShort);
    }
    return tools3000::core::trWCstrFor(zh, L"自动", L"Auto");
}

std::wstring PinContextMenuBuilder::resolveDoubleClickActionShortLabel(const PinContextMenuSnapshot& snap) {
    const bool zh = snap.isChinese;
    const int curAction = PinDoubleClickActionParam::fromConfigString(snap.doubleClickAction);
    switch (curAction) {
        case PinDoubleClickActionParam::kFold:
            return tools3000::core::trWCstrFor(zh, L"折叠", L"Fold");
        case PinDoubleClickActionParam::kClose:
            return tools3000::core::trWCstrFor(zh, L"关闭", L"Close");
        case PinDoubleClickActionParam::kEdit:
        default:
            return tools3000::core::trWCstrFor(zh, L"标注", L"Edit");
    }
}

PinContextMenuData PinContextMenuBuilder::buildRootMenu(const PinContextMenuSnapshot& snap) {
    const bool zh = snap.isChinese;
    PinContextMenuData data;
    data.hasHeaderBar = true;
    data.hasOpacitySlider = true;
    data.opacityLabel = tools3000::core::trWCstrFor(zh, L"不透明度", L"Opacity");
    data.initialOpacity = std::clamp(
        snap.opacity, PinInteractionConstants::kMinPinOpacity, PinInteractionConstants::kMaxPinOpacity);

    // 1. 顶部 6 枚高频纯矢量快捷图文格（肌肉记忆恒定锚点）
    const PinMenuAction primaryCopyAction =
        snap.hasPinnedSourceText ? PinMenuAction::CopyNoteText : PinMenuAction::CopyImage;
    data.headerButtons[0] = {
        CaptureIconId::ActionCopy,
        tools3000::core::trWCstrFor(zh, L"复制", L"Copy"),
        {primaryCopyAction, 0},
        {primaryCopyAction, 0},
        false
    };
    data.headerButtons[1] = {
        CaptureIconId::ToolPen,
        tools3000::core::trWCstrFor(zh, L"标注", L"Edit"),
        {PinMenuAction::EditMarkup, 0},
        {PinMenuAction::EditMarkup, 0},
        false
    };
    data.headerButtons[2] = {
        CaptureIconId::ActionExtractText,
        tools3000::core::trWCstrFor(zh, L"识字", L"OCR"),
        {PinMenuAction::ExtractTextDialog, 0},
        {PinMenuAction::ExtractTextDialog, 0},
        false
    };
    data.headerButtons[3] = {
        CaptureIconId::ActionRotate,
        tools3000::core::trWCstrFor(zh, L"旋转", L"Rotate"),
        {PinMenuAction::RotateRight90, 0},
        {PinMenuAction::RotateLeft90, 0}, // Shift+点击直接逆时针旋转 90°
        false
    };
    data.headerButtons[4] = {
        CaptureIconId::ActionInvert,
        tools3000::core::trWCstrFor(zh, L"反色", L"Invert"),
        {PinMenuAction::ToggleInvert, 0},
        {PinMenuAction::ToggleInvert, 0},
        snap.isInverted
    };
    data.headerButtons[5] = {
        CaptureIconId::ActionSave,
        tools3000::core::trWCstrFor(zh, L"保存", L"Save"),
        {PinMenuAction::SaveImage, 0},
        {PinMenuAction::SaveImage, 0},
        false
    };

    // 2. 动态上下文置顶：若当前已在贴图上划选了局部 OCR 文字块，首行直接浮现「复制所选文字」
    if (snap.hasSelectedText) {
        PinMenuItem copySel;
        copySel.icon = CaptureIconId::ActionCopy;
        copySel.label = tools3000::core::trWCstrFor(zh, L"复制所选文字", L"Copy Selected Text");
        copySel.shortcutText = L"Ctrl+C";
        copySel.command = {PinMenuAction::CopySelectedText, 0};
        data.items.push_back(std::move(copySel));
        data.items.push_back(makeSeparator());
    }

    // 3. 窗口核心状态直达项（动图播放控制 / 折叠 & 穿透）
    if (snap.isAnimatedGif) {
        PinMenuItem gifItem;
        gifItem.icon = snap.isGifPlaying
            ? CaptureIconId::ActionRecordPause
            : CaptureIconId::ActionRecordStart;
        gifItem.isChecked = snap.isGifPlaying;
        gifItem.label = snap.isGifPlaying
            ? tools3000::core::trWCstrFor(zh, L"暂停动图播放", L"Pause Animation")
            : tools3000::core::trWCstrFor(zh, L"继续动图播放", L"Resume Animation");
        gifItem.shortcutText = L"Space";
        gifItem.command = {PinMenuAction::ToggleGifPlayback, 0};
        data.items.push_back(std::move(gifItem));
    }
    {
        PinMenuItem noteItem;
        noteItem.icon = CaptureIconId::ToolPen;
        noteItem.label = snap.noteUtf8.empty()
            ? tools3000::core::trWCstrFor(zh, L"添加备注...", L"Add Note...")
            : tools3000::core::trWCstrFor(zh, L"编辑备注...", L"Edit Note...");
        if (!snap.noteUtf8.empty()) {
            std::wstring noteW = tools3000::core::WinUtils::utf8ToWstring(snap.noteUtf8);
            if (noteW.size() > 12) noteW = noteW.substr(0, 12) + L"…";
            noteItem.statusBadge = std::move(noteW);
        }
        noteItem.shortcutText = L"F2";
        noteItem.command = {PinMenuAction::EditNote, 0};
        data.items.push_back(std::move(noteItem));
    }
    {
        PinMenuItem foldItem;
        foldItem.icon = CaptureIconId::ActionFold;
        foldItem.isChecked = snap.isFolded;
        foldItem.label = snap.isFolded
            ? (tools3000::core::trWCstrFor(zh, L"展开迷你贴图", L"Expand Pin"))
            : (tools3000::core::trWCstrFor(zh, L"折叠为迷你条", L"Collapse to Bar"));
        foldItem.shortcutText = L"M";
        foldItem.command = {PinMenuAction::ToggleFold, 0};
        data.items.push_back(std::move(foldItem));
    }
    {
        PinMenuItem ghostItem;
        ghostItem.icon = CaptureIconId::ActionClickThrough;
        ghostItem.isChecked = snap.isClickThrough;
        ghostItem.label = tools3000::core::trWCstrFor(zh, L"鼠标穿透 (幽灵模式)", L"Click-Through (Ghost)");
        ghostItem.shortcutText = L"T";
        ghostItem.command = {PinMenuAction::ToggleClickThrough, 0};
        data.items.push_back(std::move(ghostItem));
    }
    {
        PinMenuItem topItem;
        topItem.icon = CaptureIconId::ActionPinWindow;
        topItem.isChecked = snap.isAlwaysOnTop;
        topItem.label = tools3000::core::trWCstrFor(zh, L"始终置顶", L"Always on Top");
        if (!snap.isAlwaysOnTop) {
            topItem.statusBadge = tools3000::core::trWCstrFor(zh, L"未置顶", L"Unpinned");
        }
        topItem.shortcutText = L"P";
        topItem.command = {PinMenuAction::ToggleAlwaysOnTop, 0};
        data.items.push_back(std::move(topItem));
    }

    data.items.push_back(makeSeparator());

    // 4. 二级聚合：文字划选与翻译（4 段心智结构：核心动作 / 0 间距紧邻语言对 / 译文结果控制 / 划选与复制）
    {
        const std::string curScript = snap.activeOcrScriptMode.empty()
            ? std::string("auto")
            : snap.activeOcrScriptMode;
        const std::string curTarget = snap.activeTranslateTargetLang.empty()
            ? std::string("auto")
            : snap.activeTranslateTargetLang;
        const bool hasCustomLangPair = (curScript != "auto") || (curTarget != "auto");

        PinMenuItem ocrParent;
        ocrParent.icon = CaptureIconId::ActionExtractText;
        ocrParent.label = tools3000::core::trWCstrFor(zh, L"文字划选与翻译", L"Text, OCR & Translate");
        if (snap.isTranslationInFlight) {
            ocrParent.statusBadge = tools3000::core::trWCstrFor(zh, L"翻译中", L"Translating");
        } else if (snap.isShowingTranslation) {
            ocrParent.statusBadge = tools3000::core::trWCstrFor(zh, L"译文中", L"Translated");
        } else if (snap.isTextSelectionMode) {
            ocrParent.statusBadge = tools3000::core::trWCstrFor(zh, L"划选中", L"Active");
        } else if (hasCustomLangPair) {
            const std::wstring srcShort = resolveOcrScriptShortLabel(snap);
            const std::wstring dstShort = resolveTranslateTargetShortLabel(snap);
            const bool isRtl = tools3000::core::UiI18n::isEffectiveLanguageRtl();
            ocrParent.statusBadge = isRtl
                ? (srcShort + L"\u2190" + dstShort)
                : (srcShort + L"\u2192" + dstShort);
        } else if (!snap.ocrEngineBadge.empty()) {
            ocrParent.statusBadge = snap.ocrEngineBadge;
        }

        // [第 1 段 · 核心动作]
        PinMenuItem translateItem;
        translateItem.icon = CaptureIconId::ActionTranslate;
        translateItem.label = snap.isTranslationInFlight
            ? tools3000::core::trWCstrFor(zh, L"正在原位翻译...", L"Translating...")
            : (snap.hasSelectedText
                ? tools3000::core::trWCstrFor(zh, L"原位翻译所选文字", L"Translate Selected In-Place")
                : tools3000::core::trWCstrFor(zh, L"原位翻译图片", L"Translate Image In-Place"));
        translateItem.shortcutText = L"Ctrl+Shift+T";
        translateItem.command = {PinMenuAction::TranslateInPlace, 0};
        ocrParent.submenu.push_back(std::move(translateItem));

        PinMenuItem openOcr;
        openOcr.icon = CaptureIconId::ActionExtractText;
        openOcr.label = tools3000::core::trWCstrFor(zh, L"提取全文并复制 (OCR)", L"Extract & Copy Text (OCR)");
        openOcr.shortcutText = L"Ctrl+T";
        openOcr.command = {PinMenuAction::ExtractTextDialog, 0};
        ocrParent.submenu.push_back(std::move(openOcr));

        ocrParent.submenu.push_back(makeSeparator());

        // [第 2 段 · 语言对（物理 0 间距上下紧邻成对！）]
        {
            PinMenuItem scriptParent;
            scriptParent.icon = CaptureIconId::ActionExtractText;
            scriptParent.label = tools3000::core::trWCstrFor(zh, L"识别语言 (OCR)", L"OCR Language");
            scriptParent.statusBadge = resolveOcrScriptShortLabel(snap);
            scriptParent.submenu = buildOcrScriptSubmenuItems(snap);
            ocrParent.submenu.push_back(std::move(scriptParent));
        }
        {
            PinMenuItem targetParent;
            targetParent.icon = CaptureIconId::ActionTranslate;
            targetParent.label = tools3000::core::trWCstrFor(zh, L"翻译目标语言", L"Target Language");
            targetParent.statusBadge = resolveTranslateTargetShortLabel(snap);
            targetParent.submenu = buildTranslateTargetSubmenuItems(snap);
            ocrParent.submenu.push_back(std::move(targetParent));
        }

        // [第 3 段 · 译文结果控制（仅已存在译图时动态显现）]
        if (snap.hasTranslation) {
            ocrParent.submenu.push_back(makeSeparator());

            PinMenuItem toggleTr;
            toggleTr.icon = CaptureIconId::ActionTranslate;
            toggleTr.isChecked = snap.isShowingTranslation;
            toggleTr.label = snap.isShowingTranslation
                ? tools3000::core::trWCstrFor(zh, L"切换查看原图对照", L"Show Original Image")
                : tools3000::core::trWCstrFor(zh, L"切换显示译图", L"Show Translated Image");
            toggleTr.shortcutText = L"Tab";
            toggleTr.command = {PinMenuAction::ToggleTranslationOverlay, 0};
            ocrParent.submenu.push_back(std::move(toggleTr));

            PinMenuItem copyTr;
            copyTr.icon = CaptureIconId::ActionCopy;
            copyTr.label = tools3000::core::trWCstrFor(zh, L"复制全部译文", L"Copy Translated Text");
            copyTr.command = {PinMenuAction::CopyTranslatedText, 0};
            ocrParent.submenu.push_back(std::move(copyTr));

            PinMenuItem reTr;
            reTr.icon = CaptureIconId::ActionTranslate;
            reTr.label = tools3000::core::trWCstrFor(zh, L"重新翻译", L"Retranslate");
            reTr.command = {PinMenuAction::RetranslateInPlace, 0};
            ocrParent.submenu.push_back(std::move(reTr));
        }

        ocrParent.submenu.push_back(makeSeparator());

        // [第 4 段 · 划选与复制]
        PinMenuItem selMode;
        selMode.icon = CaptureIconId::ToolText;
        selMode.isChecked = snap.isTextSelectionMode;
        selMode.label = tools3000::core::trWCstrFor(zh, L"鼠标划选文字模式", L"Text Selection Mode");
        selMode.shortcutText = L"Alt";
        selMode.command = {PinMenuAction::ToggleTextSelectionMode, 0};
        ocrParent.submenu.push_back(std::move(selMode));

        PinMenuItem selAll;
        selAll.icon = CaptureIconId::ActionInvertSelection;
        selAll.label = tools3000::core::trWCstrFor(zh, L"全选贴图文字", L"Select All Text");
        selAll.shortcutText = L"Ctrl+A";
        selAll.command = {PinMenuAction::SelectAllText, 0};
        ocrParent.submenu.push_back(std::move(selAll));

        PinMenuItem copyAllTxt;
        copyAllTxt.icon = CaptureIconId::ActionCopy;
        copyAllTxt.label = tools3000::core::trWCstrFor(zh, L"快速复制已识文字", L"Quick Copy Recognized Text");
        copyAllTxt.shortcutText = L"Ctrl+Shift+C";
        copyAllTxt.command = {PinMenuAction::CopyAllText, 0};
        ocrParent.submenu.push_back(std::move(copyAllTxt));

        if (snap.hasPinnedSourceText) {
            PinMenuItem copyImg;
            copyImg.icon = CaptureIconId::ActionSnapshot;
            copyImg.label = tools3000::core::trWCstrFor(zh, L"复制卡片为图片", L"Copy Card as Image");
            copyImg.command = {PinMenuAction::CopyImage, 0};
            ocrParent.submenu.push_back(std::move(copyImg));
        }

        data.items.push_back(std::move(ocrParent));
    }

    // 4b. 若正处于局部裁剪态，在根菜单置顶醒目「退出局部裁剪」；常态下收敛至「旋转翻转与滤镜」二级菜单以严守 7±2 认知负荷
    if (!snap.isFolded && snap.isCropMode) {
        PinMenuItem exitCrop;
        exitCrop.icon = CaptureIconId::PropAspectRatio;
        exitCrop.isChecked = true;
        exitCrop.label = tools3000::core::trWCstrFor(zh, L"退出局部裁剪", L"Exit Crop Mode");
        exitCrop.shortcutText = L"K";
        exitCrop.command = {PinMenuAction::StartCropMode, 0};
        data.items.push_back(std::move(exitCrop));
    }

    // 5. 二级聚合：旋转翻转与滤镜（含局部裁剪/像素取色；异常缩放/滤镜状态在一级微标直观回显）
    {
        PinMenuItem transformParent;
        transformParent.icon = CaptureIconId::ActionRotate;
        transformParent.label = tools3000::core::trWCstrFor(zh, L"旋转翻转与滤镜", L"Transform & Filters");

        const int scalePct = static_cast<int>(std::lround(snap.scale * 100.0f));
        std::wstring badge;
        if (std::abs(snap.scale - 1.0f) >= 0.015f) {
            badge = std::format(L"{}%", scalePct);
        }
        if (snap.isGrayscale) {
            if (!badge.empty()) badge += L" · ";
            badge += tools3000::core::trWCstrFor(zh, L"灰度", L"Gray");
        } else if (snap.isInverted) {
            if (!badge.empty()) badge += L" · ";
            badge += tools3000::core::trWCstrFor(zh, L"反色", L"Inv");
        }
        if (!snap.showBorder && !snap.showShadow) {
            if (!badge.empty()) badge += L" · ";
            badge += tools3000::core::trWCstrFor(zh, L"无边框", L"Borderless");
        }
        transformParent.statusBadge = std::move(badge);

        if (!snap.isFolded) {
            PinMenuItem cropItem;
            cropItem.icon = CaptureIconId::PropAspectRatio;
            cropItem.isChecked = snap.isCropMode;
            cropItem.label = snap.isCropMode
                ? tools3000::core::trWCstrFor(zh, L"退出局部裁剪", L"Exit Crop Mode")
                : tools3000::core::trWCstrFor(zh, L"局部裁剪", L"Crop Pin");
            cropItem.shortcutText = L"K";
            cropItem.command = {PinMenuAction::StartCropMode, 0};
            transformParent.submenu.push_back(std::move(cropItem));

            PinMenuItem pickItem;
            pickItem.icon = CaptureIconId::PropPipette;
            pickItem.label = tools3000::core::trWCstrFor(zh, L"取此处像素颜色", L"Pick Pixel Color");
            pickItem.shortcutText = L"C";
            pickItem.command = {PinMenuAction::PickPixelColor, 0};
            transformParent.submenu.push_back(std::move(pickItem));

            transformParent.submenu.push_back(makeSeparator());
        }

        PinMenuItem reset1x;
        reset1x.icon = CaptureIconId::ActionResetScale;
        reset1x.isChecked = (std::abs(snap.scale - 1.0f) < 0.015f);
        reset1x.label = tools3000::core::trWCstrFor(zh, L"1:1 原始尺寸", L"1:1 Original Scale");
        if (std::abs(snap.scale - 1.0f) >= 0.015f) {
            reset1x.statusBadge = std::format(L"{}%", scalePct);
        }
        reset1x.shortcutText = L"0";
        reset1x.command = {PinMenuAction::ResetScale, 0};
        transformParent.submenu.push_back(std::move(reset1x));

        PinMenuItem fitScreen;
        fitScreen.icon = CaptureIconId::PropAspectRatio;
        fitScreen.label = tools3000::core::trWCstrFor(zh, L"适配屏幕", L"Fit to Screen");
        fitScreen.command = {PinMenuAction::FitToScreen, 0};
        transformParent.submenu.push_back(std::move(fitScreen));

        transformParent.submenu.push_back(makeSeparator());

        PinMenuItem rotCw;
        rotCw.icon = CaptureIconId::ActionRotate;
        rotCw.label = tools3000::core::trWCstrFor(zh, L"顺时针旋转 90°", L"Rotate Right 90°");
        rotCw.shortcutText = L"R";
        rotCw.command = {PinMenuAction::RotateRight90, 0};
        transformParent.submenu.push_back(std::move(rotCw));

        PinMenuItem rotCcw;
        rotCcw.icon = CaptureIconId::ActionRotateLeft;
        rotCcw.label = tools3000::core::trWCstrFor(zh, L"逆时针旋转 90°", L"Rotate Left 90°");
        rotCcw.shortcutText = L"L";
        rotCcw.command = {PinMenuAction::RotateLeft90, 0};
        transformParent.submenu.push_back(std::move(rotCcw));

        PinMenuItem flipH;
        flipH.icon = CaptureIconId::ActionFlipHorizontal;
        flipH.label = tools3000::core::trWCstrFor(zh, L"水平翻转", L"Flip Horizontal");
        flipH.shortcutText = L"H";
        flipH.command = {PinMenuAction::FlipHorizontal, 0};
        transformParent.submenu.push_back(std::move(flipH));

        PinMenuItem flipV;
        flipV.icon = CaptureIconId::ActionFlipVertical;
        flipV.label = tools3000::core::trWCstrFor(zh, L"垂直翻转", L"Flip Vertical");
        flipV.shortcutText = L"V";
        flipV.command = {PinMenuAction::FlipVertical, 0};
        transformParent.submenu.push_back(std::move(flipV));

        transformParent.submenu.push_back(makeSeparator());

        PinMenuItem invItem;
        invItem.icon = CaptureIconId::ActionInvert;
        invItem.isChecked = snap.isInverted;
        invItem.label = tools3000::core::trWCstrFor(zh, L"色彩反转", L"Invert Colors");
        invItem.shortcutText = L"I";
        invItem.command = {PinMenuAction::ToggleInvert, 0};
        transformParent.submenu.push_back(std::move(invItem));

        PinMenuItem grayItem;
        grayItem.icon = CaptureIconId::ActionGrayscale;
        grayItem.isChecked = snap.isGrayscale;
        grayItem.label = tools3000::core::trWCstrFor(zh, L"灰度黑白", L"Grayscale");
        grayItem.shortcutText = L"G";
        grayItem.command = {PinMenuAction::ToggleGrayscale, 0};
        transformParent.submenu.push_back(std::move(grayItem));

        transformParent.submenu.push_back(makeSeparator());

        PinMenuItem borderItem;
        borderItem.icon = CaptureIconId::PropBorderFrame;
        borderItem.isChecked = snap.showBorder;
        borderItem.label = tools3000::core::trWCstrFor(zh, L"显示边框", L"Show Border");
        borderItem.command = {PinMenuAction::ToggleBorder, 0};
        transformParent.submenu.push_back(std::move(borderItem));

        PinMenuItem shadowItem;
        shadowItem.icon = CaptureIconId::PropDropShadow;
        shadowItem.isChecked = snap.showShadow;
        shadowItem.label = tools3000::core::trWCstrFor(zh, L"显示阴影", L"Show Shadow");
        shadowItem.command = {PinMenuAction::ToggleShadow, 0};
        transformParent.submenu.push_back(std::move(shadowItem));

        PinMenuItem pureBorderlessItem;
        pureBorderlessItem.icon = CaptureIconId::PropNoColor;
        pureBorderlessItem.isChecked = (!snap.showBorder && !snap.showShadow);
        pureBorderlessItem.label = tools3000::core::trWCstrFor(
            zh, L"纯净无边框（无边无影）", L"Pure Borderless (No Border & Shadow)");
        pureBorderlessItem.shortcutText = L"B";
        pureBorderlessItem.command = {PinMenuAction::ToggleBorderlessPure, 0};
        transformParent.submenu.push_back(std::move(pureBorderlessItem));

        data.items.push_back(std::move(transformParent));
    }

    // 6. 二级聚合：贴图分组（已分组时直接展示宝石色圆点 + 组标胶囊）
    {
        PinMenuItem groupParent;
        if (snap.currentGroupId >= PinGroupConstants::kMinGroupId) {
            groupParent.hasColorDot = true;
            groupParent.dotColor = snap.currentGroupAccentColor;
            groupParent.label = tools3000::core::trWCstrFor(zh, L"贴图分组", L"Pin Group");
            groupParent.statusBadge = snap.currentGroupShortLabel;
        } else {
            groupParent.icon = CaptureIconId::ActionPinGroup;
            groupParent.label = tools3000::core::trWCstrFor(zh, L"贴图分组", L"Pin Group");
        }
        groupParent.shortcutText = L"Ctrl+1~9";
        groupParent.submenu = buildGroupSubmenuItems(snap);
        data.items.push_back(std::move(groupParent));
    }

    // 7. 贴图显隐与批量管理：即使仅 1 张贴图也始终提供「隐藏/显示全部贴图」入口（关闭其他仅在 >= 2 张时展示）
    if (snap.totalPinCount >= 1 || snap.allPinsHidden) {
        PinMenuItem multiParent;
        multiParent.icon = CaptureIconId::ActionArrangeGrid;
        multiParent.label = tools3000::core::trWCstrFor(zh, L"多贴图批量管理", L"Manage All Pins");
        multiParent.statusBadge = zh
            ? std::format(L"{} 张", snap.totalPinCount)
            : std::format(L"{}", snap.totalPinCount);

        PinMenuItem arrangeAll;
        arrangeAll.icon = CaptureIconId::ActionArrangeGrid;
        arrangeAll.label = tools3000::core::trWCstrFor(zh, L"网格整理全部贴图", L"Arrange All Pins");
        arrangeAll.command = {PinMenuAction::ArrangeAllPins, 0};
        multiParent.submenu.push_back(std::move(arrangeAll));

        if (snap.totalPinCount >= 2) {
            PinMenuItem mergeCollage;
            mergeCollage.icon = CaptureIconId::ActionArrangeGrid;
            mergeCollage.label = tools3000::core::trWCstrFor(zh, L"合并全部贴图为拼图...", L"Merge Pins into Collage...");
            mergeCollage.command = {PinMenuAction::MergeAllPinsToCollage, 0};
            multiParent.submenu.push_back(std::move(mergeCollage));
        }

        PinMenuItem undoClose;
        undoClose.icon = CaptureIconId::ActionUndo;
        undoClose.label = tools3000::core::trWCstrFor(zh, L"恢复最近关闭的贴图", L"Restore Last Closed Pin");
        undoClose.shortcutText = L"Shift+F3";
        undoClose.isDisabled = (snap.closedRecycleCount == 0);
        if (snap.closedRecycleCount > 0) {
            undoClose.statusBadge = std::format(L"{}", snap.closedRecycleCount);
        }
        undoClose.command = {PinMenuAction::UndoClosePin, 0};
        multiParent.submenu.push_back(std::move(undoClose));

        PinMenuItem hideAll;
        hideAll.icon = CaptureIconId::ActionClickThrough;
        hideAll.isChecked = snap.allPinsHidden;
        hideAll.label = snap.allPinsHidden
            ? (tools3000::core::trWCstrFor(zh, L"显示全部贴图", L"Show All Pins"))
            : (tools3000::core::trWCstrFor(zh, L"隐藏全部贴图", L"Hide All Pins"));
        hideAll.shortcutText = snap.hideAllShortcutText;
        hideAll.command = {PinMenuAction::ToggleHideAllPins, 0};
        multiParent.submenu.push_back(std::move(hideAll));

        multiParent.submenu.push_back(makeSeparator());

        {
            PinMenuItem dblItem;
            dblItem.icon = CaptureIconId::ActionCustomizeToolbar;
            dblItem.label = tools3000::core::trWCstrFor(zh, L"双击贴图动作", L"Double-Click Action");
            dblItem.statusBadge = resolveDoubleClickActionShortLabel(snap);
            dblItem.submenu = buildDoubleClickActionSubmenuItems(snap);
            multiParent.submenu.push_back(std::move(dblItem));
        }

        multiParent.submenu.push_back(makeSeparator());

        if (snap.totalPinCount >= 2) {
            PinMenuItem closeOthers;
            closeOthers.icon = CaptureIconId::ActionCancel;
            closeOthers.label = tools3000::core::trWCstrFor(zh, L"关闭其他贴图", L"Close Other Pins");
            closeOthers.command = {PinMenuAction::CloseOtherPins, 0};
            multiParent.submenu.push_back(std::move(closeOthers));
        }

        PinMenuItem closeAll;
        closeAll.icon = CaptureIconId::ActionCancel;
        closeAll.isDanger = true;
        closeAll.label = tools3000::core::trWCstrFor(zh, L"关闭全部贴图", L"Close All Pins");
        closeAll.command = {PinMenuAction::CloseAllPins, 0};
        multiParent.submenu.push_back(std::move(closeAll));

        data.items.push_back(std::move(multiParent));
    }

    data.items.push_back(makeSeparator());

    // 8. 底部干净利落的单张关闭出口
    {
        PinMenuItem closeItem;
        closeItem.icon = CaptureIconId::ActionCancel;
        closeItem.isDanger = true;
        closeItem.label = tools3000::core::trWCstrFor(zh, L"关闭贴图", L"Close Pin");
        closeItem.shortcutText = L"Esc";
        closeItem.command = {PinMenuAction::ClosePin, 0};
        data.items.push_back(std::move(closeItem));
    }

    return data;
}

PinContextMenuData PinContextMenuBuilder::buildGroupOnlyMenu(const PinContextMenuSnapshot& snap) {
    PinContextMenuData data;
    data.hasHeaderBar = false;
    data.hasOpacitySlider = false;
    data.initialOpacity = snap.opacity;
    data.items = buildGroupSubmenuItems(snap);
    return data;
}

PinContextMenuData PinContextMenuBuilder::buildOcrScriptMenu(const PinContextMenuSnapshot& snap) {
    PinContextMenuData data;
    data.hasHeaderBar = false;
    data.hasOpacitySlider = false;
    data.initialOpacity = snap.opacity;
    data.items = buildOcrScriptSubmenuItems(snap);
    return data;
}

PinContextMenuData PinContextMenuBuilder::buildTranslateTargetMenu(const PinContextMenuSnapshot& snap) {
    PinContextMenuData data;
    data.hasHeaderBar = false;
    data.hasOpacitySlider = false;
    data.initialOpacity = snap.opacity;
    data.items = buildTranslateTargetSubmenuItems(snap);
    return data;
}

PinContextMenuData PinContextMenuBuilder::buildDoubleClickActionMenu(const PinContextMenuSnapshot& snap) {
    PinContextMenuData data;
    data.hasHeaderBar = false;
    data.hasOpacitySlider = false;
    data.initialOpacity = snap.opacity;
    data.items = buildDoubleClickActionSubmenuItems(snap);
    return data;
}

PinMenuCommand PinContextMenuBuilder::resolveDirectKeyShortcut(WPARAM vk,
                                                               bool ctrl,
                                                               bool shift,
                                                               bool alt,
                                                               const PinContextMenuSnapshot& snap) noexcept {
    if (ctrl && !alt) {
        if (vk == 'C') {
            if (shift) return {PinMenuAction::CopyAllText, 0};
            if (snap.hasSelectedText) return {PinMenuAction::CopySelectedText, 0};
            if (snap.hasPinnedSourceText) return {PinMenuAction::CopyNoteText, 0};
            return {PinMenuAction::CopyImage, 0};
        }
        if (vk == 'S' && !shift) return {PinMenuAction::SaveImage, 0};
        if (vk == 'T' && shift) return {PinMenuAction::TranslateInPlace, 0};
        if (vk == 'T' && !shift) return {PinMenuAction::ExtractTextDialog, 0};
        if (vk == 'A' && !shift) return {PinMenuAction::SelectAllText, 0};
        if (vk == 'W' && !shift) return {PinMenuAction::ClosePin, 0};
        if (vk == 'G' && shift)  return {PinMenuAction::GroupAutoGroupUngrouped, 0};
        if (vk == '0' && !shift) return {PinMenuAction::GroupRemoveCurrent, 0};
        if (vk >= '1' && vk <= '9' && !shift) {
            return {PinMenuAction::GroupAssign, static_cast<int>(vk - '0')};
        }
        return {};
    }

    if (alt && !ctrl && !shift) {
        if (vk == '0') return {PinMenuAction::GroupViewAll, 0};
        if (vk >= '1' && vk <= '9') {
            return {PinMenuAction::GroupViewOnly, static_cast<int>(vk - '0')};
        }
        return {};
    }

    if (!ctrl && !alt) {
        switch (vk) {
            case VK_F2: return !shift ? PinMenuCommand{PinMenuAction::EditNote, 0} : PinMenuCommand{};
            case 'E': return {PinMenuAction::EditMarkup, 0};
            case 'M': return {PinMenuAction::ToggleFold, 0};
            case 'T':
            case VK_F4: return {PinMenuAction::ToggleClickThrough, 0};
            case 'P': return !shift ? PinMenuCommand{PinMenuAction::ToggleAlwaysOnTop, 0}
                                    : PinMenuCommand{};
            case 'B': return !shift ? PinMenuCommand{PinMenuAction::ToggleBorderlessPure, 0}
                                    : PinMenuCommand{};
            case 'I': return {PinMenuAction::ToggleInvert, 0};
            case 'G': return {PinMenuAction::ToggleGrayscale, 0};
            case 'R': return shift ? PinMenuCommand{PinMenuAction::RotateLeft90, 0}
                                   : PinMenuCommand{PinMenuAction::RotateRight90, 0};
            case 'L':
            case '1': return {PinMenuAction::RotateLeft90, 0};
            case '2': return {PinMenuAction::RotateRight90, 0};
            case 'H':
            case '3': return {PinMenuAction::FlipHorizontal, 0};
            case 'V':
            case '4': return {PinMenuAction::FlipVertical, 0};
            case '0': return {PinMenuAction::ResetScale, 0};
            case 'C': return !snap.hasSelectedText
                ? PinMenuCommand{PinMenuAction::PickPixelColor, shift ? 1 : 0}
                : PinMenuCommand{};
            case 'K': return !shift
                ? PinMenuCommand{PinMenuAction::StartCropMode, 0}
                : PinMenuCommand{};
            case VK_F3: return (shift && snap.closedRecycleCount > 0)
                ? PinMenuCommand{PinMenuAction::UndoClosePin, 0}
                : PinMenuCommand{};
            case VK_SPACE: return (!shift && snap.isAnimatedGif)
                ? PinMenuCommand{PinMenuAction::ToggleGifPlayback, 0}
                : PinMenuCommand{};
            case VK_TAB: return snap.hasTranslation
                ? PinMenuCommand{PinMenuAction::ToggleTranslationOverlay, 0}
                : PinMenuCommand{};
            case VK_DELETE: return {PinMenuAction::ClosePin, 0};
            default: break;
        }
    }
    return {};
}

PinMenuPanelLayout PinContextMenuLayoutEngine::computePanelLayout(
    bool hasHeaderBar,
    const std::array<PinMenuHeaderButton, PinContextMenuMetrics::kHeaderActionCount>* headerButtons,
    bool hasOpacitySlider,
    const std::wstring& opacityLabel,
    const std::vector<PinMenuItem>& items,
    float dpiScale,
    float maxWorkAreaHeightPx,
    const PinMenuTextMeasureFn& measureText) {

    const float s = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 4.0f);
    const auto measure = [&](const std::wstring& txt, float fontDip) -> float {
        if (txt.empty()) return 0.0f;
        const float px = (std::max)(PinContextMenuMetrics::kMinUiFontPx, fontDip * s);
        return measureText ? measureText(txt, px) : fallbackMeasureText(txt, px);
    };

    const float shadow = std::ceil(PinContextMenuMetrics::kShadowMarginDip * s);
    const float padX = std::round(PinContextMenuMetrics::kPanelPadXDip * s);
    const float padY = std::round(PinContextMenuMetrics::kPanelPadYDip * s);

    float minPanelW = (hasHeaderBar ? PinContextMenuMetrics::kMinRootPanelWidthDip
                                    : PinContextMenuMetrics::kMinSubPanelWidthDip) * s;
    const float maxPanelW = PinContextMenuMetrics::kMaxPanelWidthDip * s;

    if (hasHeaderBar && headerButtons) {
        float maxBtnLabelW = 0.0f;
        for (const auto& b : *headerButtons) {
            maxBtnLabelW = (std::max)(maxBtnLabelW, measure(b.shortLabel, PinContextMenuMetrics::kHeaderLabelFontDip));
        }
        const float neededBtnW = maxBtnLabelW + 10.0f * s;
        const float neededHeaderTotalW =
            padX * 2.0f +
            neededBtnW * static_cast<float>(PinContextMenuMetrics::kHeaderActionCount) +
            PinContextMenuMetrics::kHeaderBtnGapDip * s * static_cast<float>(PinContextMenuMetrics::kHeaderActionCount - 1);
        minPanelW = (std::max)(minPanelW, neededHeaderTotalW);
    }

    float maxItemNeededW = 0.0f;
    for (const auto& item : items) {
        if (item.isSeparator) continue;
        float rowW = padX * 2.0f + PinContextMenuMetrics::kItemIconLeadWidthDip * s +
                     measure(item.label, PinContextMenuMetrics::kItemLabelFontDip) +
                     PinContextMenuMetrics::kItemRightPadDip * s;
        if (!item.statusBadge.empty()) {
            rowW += PinContextMenuMetrics::kItemTextGapDip * s +
                    measure(item.statusBadge, PinContextMenuMetrics::kBadgeFontDip) +
                    PinContextMenuMetrics::kStatusBadgePadXDip * 2.0f * s;
        }
        if (!item.shortcutText.empty()) {
            rowW += 16.0f * s + measure(item.shortcutText, PinContextMenuMetrics::kShortcutFontDip);
        }
        if (item.hasSubmenu()) {
            rowW += PinContextMenuMetrics::kItemChevronWidthDip * s;
        }
        maxItemNeededW = (std::max)(maxItemNeededW, rowW);
    }

    const float panelW = std::ceil(std::clamp((std::max)(minPanelW, maxItemNeededW), minPanelW, maxPanelW));

    PinMenuPanelLayout layout;
    layout.hasHeaderBar = hasHeaderBar;
    layout.hasOpacitySlider = hasOpacitySlider;

    const float panelLeft = shadow;
    const float panelTop = shadow;
    const float panelRight = panelLeft + panelW;
    float curY = panelTop + padY;

    // 1. 顶部 6 枚快捷图文栏
    if (hasHeaderBar) {
        const float gap = std::round(PinContextMenuMetrics::kHeaderBtnGapDip * s);
        const float btnH = std::round(PinContextMenuMetrics::kHeaderBtnHeightDip * s);
        const float availW = panelW - padX * 2.0f - gap * static_cast<float>(PinContextMenuMetrics::kHeaderActionCount - 1);
        const float btnW = availW / static_cast<float>(PinContextMenuMetrics::kHeaderActionCount);
        float bx = panelLeft + padX;
        for (int i = 0; i < PinContextMenuMetrics::kHeaderActionCount; ++i) {
            layout.headerButtonRects[static_cast<size_t>(i)] = D2D1::RectF(bx, curY, bx + btnW, curY + btnH);
            bx += btnW + gap;
        }
        curY += btnH + std::round(PinContextMenuMetrics::kSeparatorHeightDip * s);
    }

    // 2. 不透明度连续滑块行
    if (hasOpacitySlider) {
        const float rowH = std::round(PinContextMenuMetrics::kSliderRowHeightDip * s);
        const float rowLeft = panelLeft + padX;
        const float rowRight = panelRight - padX;
        layout.sliderRowRect = D2D1::RectF(rowLeft, curY, rowRight, curY + rowH);

        const float lblW = measure(opacityLabel, PinContextMenuMetrics::kShortcutFontDip) + 8.0f * s;
        const float pctW = std::round(PinContextMenuMetrics::kSliderPctPillWidthDip * s);
        layout.sliderLabelRect = D2D1::RectF(rowLeft + 6.0f * s, curY, rowLeft + 6.0f * s + lblW, curY + rowH);
        layout.sliderPctPillRect = D2D1::RectF(rowRight - pctW - 2.0f * s, curY + 6.0f * s,
                                                rowRight - 2.0f * s, curY + rowH - 6.0f * s);
        const float trackLeft = layout.sliderLabelRect.right + 8.0f * s;
        const float trackRight = (std::max)(trackLeft + 48.0f * s, layout.sliderPctPillRect.left - 10.0f * s);
        const float trackMidY = curY + rowH * 0.5f;
        const float halfTrackH = PinContextMenuMetrics::kSliderTrackHeightDip * s * 0.5f;
        layout.sliderTrackRect = D2D1::RectF(trackLeft, trackMidY - halfTrackH, trackRight, trackMidY + halfTrackH);

        curY += rowH + std::round(PinContextMenuMetrics::kSeparatorHeightDip * s);
    }

    // 3. 列表区滚动视口与各项矩形
    const float itemsStartY = curY;
    float itemLocalY = 0.0f;
    layout.itemRects.reserve(items.size());
    const float itemH = std::round(PinContextMenuMetrics::kItemRowHeightDip * s);
    const float sepH = std::round(PinContextMenuMetrics::kSeparatorHeightDip * s);

    for (const auto& item : items) {
        const float h = item.isSeparator ? sepH : itemH;
        layout.itemRects.push_back(D2D1::RectF(
            panelLeft + padX,
            itemsStartY + itemLocalY,
            panelRight - padX,
            itemsStartY + itemLocalY + h));
        itemLocalY += h;
    }
    layout.totalItemsContentHeight = itemLocalY;

    const float fixedChromeH = (itemsStartY - panelTop) + padY;
    const float safeMaxWorkH = (maxWorkAreaHeightPx > 140.0f * s)
        ? (maxWorkAreaHeightPx - PinContextMenuMetrics::kScreenEdgeMarginDip * 2.0f * s)
        : (fixedChromeH + itemLocalY + shadow * 2.0f);
    const float maxAllowedViewportH = (std::max)(itemH * 3.0f, safeMaxWorkH - fixedChromeH);
    const float viewportH = (std::min)(itemLocalY, maxAllowedViewportH);

    layout.itemsViewportRect = D2D1::RectF(panelLeft, itemsStartY, panelRight, itemsStartY + viewportH);
    layout.maxScrollOffsetY = (std::max)(0.0f, itemLocalY - viewportH);

    const float panelBottom = itemsStartY + viewportH + padY;
    layout.panelRect = D2D1::RectF(panelLeft, panelTop, panelRight, panelBottom);
    layout.windowSize.cx = static_cast<LONG>(std::ceil(panelRight + shadow));
    layout.windowSize.cy = static_cast<LONG>(std::ceil(panelBottom + shadow));
    return layout;
}

POINT PinContextMenuLayoutEngine::placeRootWindow(POINT cursorScreenPt,
                                                  SIZE windowSize,
                                                  const RECT& workArea,
                                                  float shadowMarginPx) noexcept {
    const int sh = static_cast<int>(std::lround(shadowMarginPx));
    const int edge = 4;
    const int panelW = (std::max)(1, static_cast<int>(windowSize.cx) - sh * 2);
    const int panelH = (std::max)(1, static_cast<int>(windowSize.cy) - sh * 2);

    int panelLeft = cursorScreenPt.x;
    int panelTop = cursorScreenPt.y;

    if (panelLeft + panelW > workArea.right - edge) {
        panelLeft = cursorScreenPt.x - panelW;
    }
    if (panelTop + panelH > workArea.bottom - edge) {
        panelTop = cursorScreenPt.y - panelH;
    }

    const int minLeft = workArea.left + edge;
    const int maxLeft = (std::max)(minLeft, static_cast<int>(workArea.right) - edge - panelW);
    const int minTop = workArea.top + edge;
    const int maxTop = (std::max)(minTop, static_cast<int>(workArea.bottom) - edge - panelH);

    panelLeft = std::clamp(panelLeft, minLeft, maxLeft);
    panelTop = std::clamp(panelTop, minTop, maxTop);

    return POINT{panelLeft - sh, panelTop - sh};
}

POINT PinContextMenuLayoutEngine::placeSubmenuWindow(const RECT& parentPanelScreenRect,
                                                     float anchorItemTopScreenY,
                                                     SIZE childWindowSize,
                                                     const RECT& workArea,
                                                     float shadowMarginPx,
                                                     float overlapPx) noexcept {
    const int sh = static_cast<int>(std::lround(shadowMarginPx));
    const int ov = static_cast<int>(std::lround(overlapPx));
    const int edge = 4;
    const int childPanelW = (std::max)(1, static_cast<int>(childWindowSize.cx) - sh * 2);
    const int childPanelH = (std::max)(1, static_cast<int>(childWindowSize.cy) - sh * 2);

    int childPanelLeft = parentPanelScreenRect.right - ov;
    if (childPanelLeft + childPanelW > workArea.right - edge) {
        const int flipLeft = parentPanelScreenRect.left - childPanelW + ov;
        if (flipLeft >= workArea.left + edge ||
            (workArea.right - parentPanelScreenRect.right) < (parentPanelScreenRect.left - workArea.left)) {
            childPanelLeft = flipLeft;
        }
    }

    const int minLeft = workArea.left + edge;
    const int maxLeft = (std::max)(minLeft, static_cast<int>(workArea.right) - edge - childPanelW);
    childPanelLeft = std::clamp(childPanelLeft, minLeft, maxLeft);

    // 子菜单面板顶部对齐父级触发行顶部（向上偏移一个面板内边距使首行水平齐平）
    int childPanelTop = static_cast<int>(std::lround(anchorItemTopScreenY)) - 6;
    const int minTop = workArea.top + edge;
    const int maxTop = (std::max)(minTop, static_cast<int>(workArea.bottom) - edge - childPanelH);
    childPanelTop = std::clamp(childPanelTop, minTop, maxTop);

    return POINT{childPanelLeft - sh, childPanelTop - sh};
}

float PinContextMenuLayoutEngine::opacityFromSliderX(float clientX,
                                                     const D2D1_RECT_F& trackRect) noexcept {
    const float trackW = trackRect.right - trackRect.left;
    if (trackW <= 1.0f) return PinInteractionConstants::kMaxPinOpacity;

    const float t = std::clamp((clientX - trackRect.left) / trackW, 0.0f, 1.0f);
    float raw = PinInteractionConstants::kMinPinOpacity +
                t * (PinInteractionConstants::kMaxPinOpacity - PinInteractionConstants::kMinPinOpacity);

    // 对常用刻度 (50%, 75%, 100%) 施加柔和磁吸，同时保持全区间 1% 精度连续可调
    for (float snapTarget : {0.50f, 0.75f, 1.00f}) {
        if (std::abs(raw - snapTarget) <= PinContextMenuMetrics::kSliderMagneticSnapTolerance) {
            return snapTarget;
        }
    }
    raw = std::round(raw * 100.0f) / 100.0f;
    return std::clamp(raw, PinInteractionConstants::kMinPinOpacity, PinInteractionConstants::kMaxPinOpacity);
}

float PinContextMenuLayoutEngine::sliderXFromOpacity(float opacity,
                                                     const D2D1_RECT_F& trackRect) noexcept {
    const float clamped = std::clamp(
        opacity, PinInteractionConstants::kMinPinOpacity, PinInteractionConstants::kMaxPinOpacity);
    const float span = PinInteractionConstants::kMaxPinOpacity - PinInteractionConstants::kMinPinOpacity;
    const float t = (span > 0.0001f) ? ((clamped - PinInteractionConstants::kMinPinOpacity) / span) : 1.0f;
    return trackRect.left + t * (trackRect.right - trackRect.left);
}

int PinContextMenuLayoutEngine::findNextSelectableIndex(const std::vector<PinMenuItem>& items,
                                                        int currentIndex,
                                                        int stepDirection) noexcept {
    if (items.empty() || stepDirection == 0) return -1;
    const int n = static_cast<int>(items.size());
    const int step = (stepDirection > 0) ? 1 : -1;
    int probe = currentIndex;
    if (probe < 0 || probe >= n) {
        probe = (step > 0) ? -1 : n;
    }
    for (int count = 0; count < n; ++count) {
        probe = (probe + step + n) % n;
        if (items[static_cast<size_t>(probe)].isSelectable()) {
            return probe;
        }
    }
    return -1;
}

PinTranslateBarLayout PinContextMenuLayoutEngine::computeTranslateBarLayout(
    const PinTranslateBarLayoutInput& input,
    const PinMenuTextMeasureFn& measureText) noexcept {

    PinTranslateBarLayout layout{};
    layout.isRtl = input.isRtl;

    const float s = std::clamp(input.dpiScale > 0.0f ? input.dpiScale : 1.0f, 1.0f, 4.0f);
    if (input.windowWidth < PinContextMenuMetrics::kTranslateBarMinWindowWidthDip * s ||
        input.windowHeight < PinContextMenuMetrics::kTranslateBarMinWindowHeightDip * s) {
        return layout;
    }

    const float barH = std::round(PinContextMenuMetrics::kTranslateBarHeightDip * s);
    const float bottomMargin = std::round(PinContextMenuMetrics::kTranslateBarBottomMarginDip * s);
    const float sideMargin = std::round(PinContextMenuMetrics::kTranslateBarSideMarginDip * s);
    const float barBottom = input.windowHeight - bottomMargin;
    const float barTop = barBottom - barH;
    if (barTop < 4.0f * s) {
        return layout;
    }

    // 极矮贴图防碰撞：若顶部 9 按钮工具栏下沿逼近底部微晶条，自动退让杜绝重叠
    const bool hasTopToolbar =
        (input.topToolbarRect.right > input.topToolbarRect.left &&
         input.topToolbarRect.bottom > input.topToolbarRect.top);
    if (hasTopToolbar &&
        barTop < input.topToolbarRect.bottom + PinContextMenuMetrics::kTranslateBarToolbarClearanceDip * s) {
        return layout;
    }

    const float maxBarW = input.windowWidth - sideMargin * 2.0f;
    if (maxBarW < 40.0f * s) {
        return layout;
    }

    const float fontPx = (std::max)(
        PinContextMenuMetrics::kMinUiFontPx,
        PinContextMenuMetrics::kTranslateBarFontDip * s);
    const auto measure = [&](const std::wstring& txt) noexcept -> float {
        if (txt.empty()) return 0.0f;
        if (measureText) {
            try {
                return (std::max)(0.0f, measureText(txt, fontPx));
            } catch (...) {
            }
        }
        return fallbackMeasureText(txt, fontPx);
    };

    const float innerPadX = std::round(PinContextMenuMetrics::kTranslateBarInnerPadXDip * s);
    const float innerPadY = std::round(PinContextMenuMetrics::kTranslateBarInnerPadYDip * s);
    const float btnPadX = std::round(PinContextMenuMetrics::kTranslateBarBtnPadXDip * s);
    const float gap = std::round(PinContextMenuMetrics::kTranslateBarBtnGapDip * s);
    const float arrowW = std::round(PinContextMenuMetrics::kTranslateBarArrowWidthDip * s);
    const float divW = std::round(PinContextMenuMetrics::kTranslateBarDividerSlotDip * s);
    const float minBtnW = std::round(36.0f * s);

    auto measureBtnW = [&](const std::wstring& txt) noexcept -> float {
        if (txt.empty()) return 0.0f;
        return (std::max)(minBtnW, std::ceil(measure(txt) + btnPadX * 2.0f));
    };

    const float wSrc = measureBtnW(input.sourceLangLabel);
    const float wDst = measureBtnW(input.targetLangLabel);
    const float wToggle = (std::max)(minBtnW, measureBtnW(input.toggleLabel));
    const float wCopy = measureBtnW(input.copyLabel);
    const float wRetry = measureBtnW(input.retranslateLabel);

    const bool hasLangPairLabels = (wSrc > 0.0f && wDst > 0.0f);
    const float w3 = hasLangPairLabels
        ? (innerPadX * 2.0f + wSrc + arrowW + wDst + divW + wToggle)
        : (maxBarW + 1.0f);
    const float w4 = (hasLangPairLabels && wCopy > 0.0f)
        ? (w3 + gap + wCopy)
        : (maxBarW + 1.0f);
    const float w5 = (hasLangPairLabels && wCopy > 0.0f && wRetry > 0.0f)
        ? (w4 + gap + wRetry)
        : (maxBarW + 1.0f);

    bool showLangPair = false;
    bool showCopy = false;
    bool showRetry = false;
    float chosenBarW = 0.0f;

    if (input.windowWidth < PinContextMenuMetrics::kTranslateBarCompactOnlyWidthDip * s ||
        !hasLangPairLabels || w3 > maxBarW) {
        layout.compactToggleOnly = true;
        chosenBarW = (std::min)(maxBarW, innerPadX * 2.0f + wToggle);
    } else if (w5 <= maxBarW) {
        showLangPair = true;
        showCopy = true;
        showRetry = true;
        chosenBarW = w5;
    } else if (w4 <= maxBarW) {
        showLangPair = true;
        showCopy = true;
        chosenBarW = w4;
    } else {
        showLangPair = true;
        chosenBarW = w3;
    }

    const float barW = std::ceil(std::clamp(chosenBarW, 36.0f * s, maxBarW));
    const float maxBarLeft = (std::max)(sideMargin, input.windowWidth - sideMargin - barW);
    const float barLeft = std::clamp(std::round((input.windowWidth - barW) * 0.5f), sideMargin, maxBarLeft);
    const float barRight = barLeft + barW;

    layout.visible = true;
    layout.barRect = D2D1::RectF(barLeft, barTop, barRight, barBottom);

    const float btnTop = barTop + innerPadY;
    const float btnBot = barBottom - innerPadY;

    if (layout.compactToggleOnly) {
        layout.toggleBtnRect = D2D1::RectF(barLeft + innerPadX, btnTop, barRight - innerPadX, btnBot);
        return layout;
    }

    float cursorX = input.isRtl ? (barRight - innerPadX) : (barLeft + innerPadX);
    auto placeSlot = [&](float w) noexcept -> D2D1_RECT_F {
        if (input.isRtl) {
            const float right = cursorX;
            const float left = right - w;
            cursorX = left;
            return D2D1::RectF(left, btnTop, right, btnBot);
        }
        const float left = cursorX;
        const float right = left + w;
        cursorX = right;
        return D2D1::RectF(left, btnTop, right, btnBot);
    };
    auto advanceGap = [&](float g) noexcept {
        cursorX += input.isRtl ? (-g) : g;
    };

    if (showLangPair) {
        layout.sourceBtnRect = placeSlot(wSrc);
        layout.arrowRect = placeSlot(arrowW);
        layout.targetBtnRect = placeSlot(wDst);
        layout.dividerX = input.isRtl ? (cursorX - divW * 0.5f) : (cursorX + divW * 0.5f);
        advanceGap(divW);
    }

    layout.toggleBtnRect = placeSlot(wToggle);
    if (showCopy) {
        advanceGap(gap);
        layout.copyBtnRect = placeSlot(wCopy);
    }
    if (showRetry) {
        advanceGap(gap);
        layout.retranslateBtnRect = placeSlot(wRetry);
    }

    return layout;
}

PinTranslateBarButton PinContextMenuLayoutEngine::hitTestTranslateBar(
    const PinTranslateBarLayout& layout,
    float clientX,
    float clientY) noexcept {

    if (!layout.visible) {
        return PinTranslateBarButton::None;
    }
    auto hit = [&](const D2D1_RECT_F& r) noexcept -> bool {
        return r.right > r.left && r.bottom > r.top &&
               clientX >= r.left && clientX <= r.right &&
               clientY >= r.top && clientY <= r.bottom;
    };
    if (hit(layout.sourceBtnRect))      return PinTranslateBarButton::SourceLang;
    if (hit(layout.targetBtnRect))      return PinTranslateBarButton::TargetLang;
    if (hit(layout.toggleBtnRect))      return PinTranslateBarButton::ToggleOriginal;
    if (hit(layout.copyBtnRect))        return PinTranslateBarButton::CopyTranslated;
    if (hit(layout.retranslateBtnRect)) return PinTranslateBarButton::Retranslate;
    return PinTranslateBarButton::None;
}

} // namespace tools3000::capture
