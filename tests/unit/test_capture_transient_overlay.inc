// ─────────────────────────────────────────────────────────────────────────────
// test_capture_transient_overlay.inc — Issue #555 截图原位翻译浮层关闭策略与贴图快捷键回归单测
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/editor/TransientResultOverlayPolicy.h"
#include "core/utils/WindowImeGuard.h"

namespace {

TEST(TransientResultOverlayPolicyTest, ParsesPinClosePreferencesIdenticallyToPinWindow) {
    using namespace tools3000::capture;

    // 1. 双击动作配置映射与 PinWindow::parseDoubleClickAction 100% 同构
    EXPECT_EQ(TransientClosePolicy::parsePinDoubleClickAction("close"), TransientDoubleClickMode::Close);
    EXPECT_EQ(TransientClosePolicy::parsePinDoubleClickAction("fold"), TransientDoubleClickMode::Fold);
    EXPECT_EQ(TransientClosePolicy::parsePinDoubleClickAction("edit"), TransientDoubleClickMode::Edit);
    EXPECT_EQ(TransientClosePolicy::parsePinDoubleClickAction(""), TransientDoubleClickMode::Edit);
    EXPECT_EQ(TransientClosePolicy::parsePinDoubleClickAction("unknown"), TransientDoubleClickMode::Edit);

    // 2. 中键动作配置映射与历史布尔键 /capture/pinMiddleClickClose 优先覆盖语义
    EXPECT_EQ(TransientClosePolicy::parsePinMiddleClickAction("reset_scale", false),
              TransientMiddleClickMode::ResetScale);
    EXPECT_EQ(TransientClosePolicy::parsePinMiddleClickAction("close", false),
              TransientMiddleClickMode::Close);
    EXPECT_EQ(TransientClosePolicy::parsePinMiddleClickAction("fold", false),
              TransientMiddleClickMode::Fold);
    EXPECT_EQ(TransientClosePolicy::parsePinMiddleClickAction("reset_scale", true),
              TransientMiddleClickMode::Close);
    EXPECT_EQ(TransientClosePolicy::parsePinMiddleClickAction("fold", true),
              TransientMiddleClickMode::Close);
}

TEST(TransientResultOverlayPolicyTest, DoubleClickAndRightClickFollowPinCloseSettings) {
    using namespace tools3000::capture;

    // 场景 A：贴图设为「双击关闭」
    TransientCloseConfig dblCloseCfg{};
    dblCloseCfg.doubleClickAction = TransientDoubleClickMode::Close;
    dblCloseCfg.middleClickAction = TransientMiddleClickMode::ResetScale;

    // 译文态双击图像区域 -> 直接关闭
    EXPECT_EQ(TransientClosePolicy::resolveDoubleClickOutcome(
                  dblCloseCfg, /*hitBar=*/false, /*hitImage=*/true, /*showingTrans=*/true, /*hitOcr=*/false),
              TransientDoubleClickOutcome::CloseOverlay);
    EXPECT_TRUE(TransientClosePolicy::shouldCloseOnDoubleClick(
        dblCloseCfg, false, true, true, false));

    // 原文 OCR 态双击非文字空白处与文字行 -> 均对齐 PinWindow 直接关闭
    EXPECT_EQ(TransientClosePolicy::resolveDoubleClickOutcome(
                  dblCloseCfg, /*hitBar=*/false, /*hitImage=*/true, /*showingTrans=*/false, /*hitOcr=*/false),
              TransientDoubleClickOutcome::CloseOverlay);
    EXPECT_EQ(TransientClosePolicy::resolveDoubleClickOutcome(
                  dblCloseCfg, /*hitBar=*/false, /*hitImage=*/true, /*showingTrans=*/false, /*hitOcr=*/true),
              TransientDoubleClickOutcome::CloseOverlay);

    // 命中操作条或图像外边缘 -> 严禁误关
    EXPECT_EQ(TransientClosePolicy::resolveDoubleClickOutcome(
                  dblCloseCfg, /*hitBar=*/true, /*hitImage=*/true, /*showingTrans=*/true, /*hitOcr=*/false),
              TransientDoubleClickOutcome::None);
    EXPECT_EQ(TransientClosePolicy::resolveDoubleClickOutcome(
                  dblCloseCfg, /*hitBar=*/false, /*hitImage=*/false, /*showingTrans=*/true, /*hitOcr=*/false),
              TransientDoubleClickOutcome::None);

    // 此时右键单击绝不误关窗口
    EXPECT_FALSE(TransientClosePolicy::shouldCloseOnRightClick(dblCloseCfg, /*hitBar=*/false));
    EXPECT_FALSE(TransientClosePolicy::shouldCloseOnRightClick(dblCloseCfg, /*hitBar=*/true));

    // 场景 B：贴图默认配置（双击 edit + 中键 reset_scale）
    TransientCloseConfig defaultCfg{};
    defaultCfg.doubleClickAction = TransientDoubleClickMode::Edit;
    defaultCfg.middleClickAction = TransientMiddleClickMode::ResetScale;

    // 原文态双击 OCR 行保留单行复制，译文态/空白处双击不关闭
    EXPECT_EQ(TransientClosePolicy::resolveDoubleClickOutcome(
                  defaultCfg, false, true, false, true),
              TransientDoubleClickOutcome::CopyOcrLine);
    EXPECT_EQ(TransientClosePolicy::resolveDoubleClickOutcome(
                  defaultCfg, false, true, false, false),
              TransientDoubleClickOutcome::None);
    EXPECT_EQ(TransientClosePolicy::resolveDoubleClickOutcome(
                  defaultCfg, false, true, true, false),
              TransientDoubleClickOutcome::None);

    // 贴图未配置鼠标关闭手势时，保留无痕浮层右键快捷关闭（操作条除外）
    EXPECT_TRUE(TransientClosePolicy::shouldCloseOnRightClick(defaultCfg, /*hitBar=*/false));
    EXPECT_FALSE(TransientClosePolicy::shouldCloseOnRightClick(defaultCfg, /*hitBar=*/true));

    // 场景 C：贴图配置「中键关闭」
    TransientCloseConfig midCloseCfg{};
    midCloseCfg.doubleClickAction = TransientDoubleClickMode::Edit;
    midCloseCfg.middleClickAction = TransientMiddleClickMode::Close;
    EXPECT_EQ(TransientClosePolicy::resolveMiddleClickOutcome(midCloseCfg, /*hitBar=*/false),
              TransientMiddleClickOutcome::CloseOverlay);
    EXPECT_EQ(TransientClosePolicy::resolveMiddleClickOutcome(midCloseCfg, /*hitBar=*/true),
              TransientMiddleClickOutcome::None);
    EXPECT_FALSE(TransientClosePolicy::shouldCloseOnRightClick(midCloseCfg, /*hitBar=*/false));

    // 默认中键配置复原缩放
    EXPECT_EQ(TransientClosePolicy::resolveMiddleClickOutcome(defaultCfg, /*hitBar=*/false),
              TransientMiddleClickOutcome::ResetZoom);
}

TEST(TransientResultOverlayPolicyTest, MatchesPinShortcutAcrossCustomKeysAndImeProcessKey) {
    using namespace tools3000::capture;

    // 1. 默认 Ctrl+T 组合键精确匹配且修饰键严格隔离
    TransientShortcutBinding ctrlT{};
    ctrlT.ctrl = true;
    ctrlT.vk = 'T';
    ctrlT.displayLabel = L"Ctrl+T";
    EXPECT_TRUE(TransientClosePolicy::matchesPromoteToPinKey(ctrlT, 'T', true, false, false, false, false, true));
    EXPECT_FALSE(TransientClosePolicy::matchesPromoteToPinKey(ctrlT, 'T', false, false, false, false, false, true));
    EXPECT_FALSE(TransientClosePolicy::matchesPromoteToPinKey(ctrlT, 'T', true, true, false, false, false, true));
    EXPECT_FALSE(TransientClosePolicy::matchesPromoteToPinKey(ctrlT, 'T', true, false, false, false, /*repeat=*/true, true));
    EXPECT_FALSE(TransientClosePolicy::matchesPromoteToPinKey(ctrlT, 'T', true, false, false, false, false, /*canPin=*/false));

    // 2. 自定义单键 T / 功能键 F3 / Alt 组合键 Alt+P
    TransientShortcutBinding singleT{};
    singleT.vk = 'T';
    singleT.displayLabel = L"T";
    EXPECT_TRUE(TransientClosePolicy::matchesPromoteToPinKey(singleT, 'T', false, false, false, false, false, true));

    TransientShortcutBinding f3Key{};
    f3Key.vk = VK_F3;
    f3Key.displayLabel = L"F3";
    EXPECT_TRUE(TransientClosePolicy::matchesPromoteToPinKey(f3Key, VK_F3, false, false, false, false, false, true));

    TransientShortcutBinding altP{};
    altP.alt = true;
    altP.vk = 'P';
    altP.displayLabel = L"Alt+P";
    EXPECT_TRUE(TransientClosePolicy::matchesPromoteToPinKey(altP, 'P', false, false, true, false, false, true));
    EXPECT_FALSE(TransientClosePolicy::matchesPromoteToPinKey(altP, 'P', false, false, false, false, false, true));

    // 3. 解绑态与 Esc 永不误触发贴图
    TransientShortcutBinding unbound{};
    EXPECT_FALSE(TransientClosePolicy::matchesPromoteToPinKey(unbound, 'T', true, false, false, false, false, true));
    TransientShortcutBinding illegalEsc{};
    illegalEsc.vk = VK_ESCAPE;
    EXPECT_FALSE(TransientClosePolicy::matchesPromoteToPinKey(illegalEsc, VK_ESCAPE, false, false, false, false, false, true));

    // 4. 鼠标按键绑定仅走鼠标通道，绝不污染键盘通道
    TransientShortcutBinding mouseX1{};
    mouseX1.vk = VK_XBUTTON1;
    mouseX1.displayLabel = L"侧键 1";
    EXPECT_FALSE(TransientClosePolicy::matchesPromoteToPinKey(mouseX1, VK_XBUTTON1, false, false, false, false, false, true));
    EXPECT_TRUE(TransientClosePolicy::matchesPromoteToPinMouse(mouseX1, VK_XBUTTON1, false, false, false, false, true));
    EXPECT_FALSE(TransientClosePolicy::matchesPromoteToPinMouse(mouseX1, VK_XBUTTON2, false, false, false, false, true));
    EXPECT_FALSE(TransientClosePolicy::matchesPromoteToPinMouse(mouseX1, VK_XBUTTON1, false, false, false, false, false));

    // 5. 中文输入法 VK_PROCESSKEY (0xE5) 反解回归：反解出真实物理键后 100% 命中贴图快捷键
    const UINT scanCodeT = MapVirtualKeyW('T', MAPVK_VK_TO_VSC);
    const LPARAM lParamT = static_cast<LPARAM>(scanCodeT << 16);
    const WPARAM resolvedFromIme = tools3000::core::WindowImeGuard::resolveVirtualKeyFromProcessKey(
        VK_PROCESSKEY, lParamT, /*immVirtualKey=*/'T', /*allowTextInput=*/false);
    EXPECT_EQ(resolvedFromIme, static_cast<WPARAM>('T'));
    EXPECT_TRUE(TransientClosePolicy::matchesPromoteToPinKey(
        singleT, resolvedFromIme, false, false, false, false, false, true));
}

TEST(TransientResultOverlayPolicyTest, FormatsPinButtonLabelAndTooltipDynamically) {
    using namespace tools3000::capture;

    // 短单键（<=3 字符）在按钮内联追加「·键帽」，同时 Tooltip 展示完整「标题 (键帽)」
    EXPECT_EQ(TransientClosePolicy::formatPinButtonLabel(L"转为贴图", L"T"), L"转为贴图\u00B7T");
    EXPECT_EQ(TransientClosePolicy::formatPinButtonLabel(L"Pin", L"F3"), L"Pin\u00B7F3");
    EXPECT_EQ(TransientClosePolicy::formatButtonTooltipWithShortcut(L"转为贴图", L"T"), L"转为贴图 (T)");
    EXPECT_EQ(TransientClosePolicy::formatButtonTooltipWithShortcut(L"Pin", L"F3"), L"Pin (F3)");

    // 组合键（>3 字符）保持按钮本身简洁不挤压操作条，Tooltip 完整展示当前快捷键
    EXPECT_EQ(TransientClosePolicy::formatPinButtonLabel(L"转为贴图", L"Ctrl+T"), L"转为贴图");
    EXPECT_EQ(TransientClosePolicy::formatPinButtonLabel(L"Pin", L"Ctrl+Shift+T"), L"Pin");
    EXPECT_EQ(TransientClosePolicy::formatButtonTooltipWithShortcut(L"转为贴图", L"Ctrl+T"), L"转为贴图 (Ctrl+T)");
    EXPECT_EQ(TransientClosePolicy::formatButtonTooltipWithShortcut(L"Pin", L"Ctrl+T"), L"Pin (Ctrl+T)");

    // 解绑清空时无冗余空括号
    EXPECT_EQ(TransientClosePolicy::formatPinButtonLabel(L"转为贴图", L""), L"转为贴图");
    EXPECT_EQ(TransientClosePolicy::formatButtonTooltipWithShortcut(L"转为贴图", L""), L"转为贴图");
}

TEST(TransientResultOverlayPolicyTest, ConfigManagerRoundTripUsesExactPinCloseKeys) {
    using namespace tools3000::capture;
    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto prevCfgPath = cfg.configFilePath();
    std::error_code ec;
    const auto cfgTmpDir = std::filesystem::temp_directory_path(ec) /
                           (L"t3k_transient_overlay_policy_test_" + std::to_wstring(GetCurrentProcessId()) + L"_" +
                            std::to_wstring(GetTickCount64()));
    std::filesystem::remove_all(cfgTmpDir, ec);
    std::filesystem::create_directories(cfgTmpDir, ec);
    ASSERT_TRUE(cfg.initialize(cfgTmpDir));

    struct ScopedConfigRestore {
        std::filesystem::path prevPath;
        std::filesystem::path tmpDir;
        ~ScopedConfigRestore() {
            if (!prevPath.empty()) {
                (void)tools3000::core::ConfigManager::instance().initialize(
                    prevPath.parent_path(), prevPath.filename().string());
            } else {
                tools3000::core::ConfigManager::instance().shutdown();
            }
            std::error_code rmEc;
            std::filesystem::remove_all(tmpDir, rmEc);
        }
    } guard{prevCfgPath, cfgTmpDir};

    // 1. 设为双击关闭 -> 双击关闭生效，右键单击不再误关
    ASSERT_TRUE(cfg.set<std::string>(TransientCloseConfigKeys::kPinDoubleClickAction, "close"));
    ASSERT_TRUE(cfg.set<std::string>(TransientCloseConfigKeys::kPinMiddleClickAction, "reset_scale"));
    ASSERT_TRUE(cfg.set<bool>(TransientCloseConfigKeys::kPinMiddleClickClose, false));

    auto loadSnapshot = [&]() {
        TransientCloseConfig out{};
        out.doubleClickAction = TransientClosePolicy::parsePinDoubleClickAction(
            cfg.get<std::string>(TransientCloseConfigKeys::kPinDoubleClickAction, "edit"));
        out.middleClickAction = TransientClosePolicy::parsePinMiddleClickAction(
            cfg.get<std::string>(TransientCloseConfigKeys::kPinMiddleClickAction, "reset_scale"),
            cfg.get<bool>(TransientCloseConfigKeys::kPinMiddleClickClose, false));
        return out;
    };

    const TransientCloseConfig dblCfg = loadSnapshot();
    EXPECT_TRUE(TransientClosePolicy::shouldCloseOnDoubleClick(dblCfg, false, true, true, false));
    EXPECT_FALSE(TransientClosePolicy::shouldCloseOnRightClick(dblCfg, false));

    // 2. 切回默认 edit + reset_scale -> 恢复无痕浮层右键快捷退场，双击仅对 OCR 行复制
    ASSERT_TRUE(cfg.set<std::string>(TransientCloseConfigKeys::kPinDoubleClickAction, "edit"));
    const TransientCloseConfig defCfg = loadSnapshot();
    EXPECT_FALSE(TransientClosePolicy::shouldCloseOnDoubleClick(defCfg, false, true, true, false));
    EXPECT_EQ(TransientClosePolicy::resolveDoubleClickOutcome(defCfg, false, true, false, true),
              TransientDoubleClickOutcome::CopyOcrLine);
    EXPECT_TRUE(TransientClosePolicy::shouldCloseOnRightClick(defCfg, false));

    // 3. 历史布尔键 pinMiddleClickClose=true -> 优先解析为中键关闭并屏蔽右键误关
    ASSERT_TRUE(cfg.set<bool>(TransientCloseConfigKeys::kPinMiddleClickClose, true));
    const TransientCloseConfig midCfg = loadSnapshot();
    EXPECT_EQ(TransientClosePolicy::resolveMiddleClickOutcome(midCfg, false),
              TransientMiddleClickOutcome::CloseOverlay);
    EXPECT_FALSE(TransientClosePolicy::shouldCloseOnRightClick(midCfg, false));
}

} // namespace
