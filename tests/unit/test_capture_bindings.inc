#include "capture/core/CaptureBindings.h"
#include "capture/core/CaptureToolbarConfig.h"
#include "capture/editor/ScrollCaptureOverlay.h"
#include <set>
#include <map>

TEST(CaptureBindingsTest, RegistryCoversEveryToolWithUniqueDefaultsPerContext) {
    using namespace tools3000::capture;
    std::set<std::string> paths;
    std::set<std::string_view> ids;
    std::set<std::pair<bindings::Scope,std::string>> combos;
    for (const auto& cmd : bindings::commands()) {
        EXPECT_TRUE(ids.insert(cmd.id).second) << cmd.id;
        EXPECT_TRUE(paths.insert(cmd.path).second) << cmd.path;
        for (auto raw : {cmd.initial,cmd.alias}) {
            if (!*raw) continue;
            bool valid = false;
            auto key = parseCaptureActionShortcut(raw,&valid);
            ASSERT_TRUE(valid) << raw;
            EXPECT_EQ(key.canonical,raw);
            EXPECT_TRUE(combos.emplace(cmd.scope,key.canonical).second) << raw;
        }
    }
    for (const auto& id : normalizeCaptureToolbarOrder({}))
        EXPECT_NE(bindings::command(id),nullptr) << id;
}

TEST(CaptureBindingsTest, RebindingRefreshesDrawnKeysAccessibilityAndDispatch) {
    using namespace tools3000::capture;
    using bindings::Scope;
    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto dir = std::filesystem::temp_directory_path() /
        ("Tools3000Bindings_" + std::to_string(GetCurrentProcessId()));
    const bool initialize = cfg.configFilePath().empty();
    if (initialize) {
        std::filesystem::create_directories(dir);
        ASSERT_TRUE(cfg.initialize(dir));
    }
    struct Restore {
        bool shutdown;
        std::filesystem::path dir;
        std::map<std::string,std::optional<std::string>> old;
        ~Restore() {
            auto& c = tools3000::core::ConfigManager::instance();
            for (const auto& [key,value] : old) {
                if (value) c.set(key,*value);
                else c.remove(key);
            }
            if (shutdown) {
                c.shutdown();
                std::error_code ec;
                std::filesystem::remove_all(dir,ec);
            }
        }
    } restore{initialize,dir,{}};
    auto change = [&](const char* id, std::string value) {
        const auto path = bindings::command(id)->path;
        if (!restore.old.contains(path)) {
            if (cfg.has(path)) restore.old[path]=cfg.get<std::string>(path,"");
            else restore.old[path]=std::nullopt;
        }
        ASSERT_TRUE(cfg.set(path,value));
    };
    change("spotlight","Shift+0");
    ToolbarButton btn{};
    btn.command=ToolbarCommand::SelectTool;
    btn.tool=MarkupTool::Spotlight;
    EXPECT_EQ(tooltipForButton(btn,true).find(L"Shift+1"),std::wstring::npos);
    change("spotlight","Ctrl+Alt+K");
    EXPECT_EQ(toolbarButtonKeyboardShortcut(btn),L"Ctrl+Alt+K");
    EXPECT_NE(tooltipForButton(btn,false).find(L"Ctrl+Alt+K"),std::wstring::npos);
    EXPECT_TRUE(bindings::replacesDefault('0',false,true,false,false));
    EXPECT_EQ(bindings::match(Scope::Shot,'K',true,false,true,false),bindings::command("spotlight"));
    EXPECT_EQ(bindings::conflict(*bindings::command("pen"),parseCaptureActionShortcut("Ctrl+Alt+K")),
        bindings::command("spotlight"));
    EXPECT_EQ(bindings::conflict(*bindings::command("join.undo"),parseCaptureActionShortcut("Ctrl+Alt+K")),nullptr);
    change("spotlight","");
    EXPECT_TRUE(toolbarButtonKeyboardShortcut(btn).empty());
    EXPECT_EQ(bindings::match(Scope::Shot,'K',true,false,true,false),nullptr);
    change("magnifier","F9");
    EXPECT_EQ(bindings::match(Scope::Shot,'G',false,false,false,false),nullptr);
    EXPECT_TRUE(bindings::replacesDefault('G',false,false,false,false));
    change("join.axis","Ctrl+K");
    EXPECT_EQ(bindings::match(Scope::Collage,'K',true,false,false,false),bindings::command("join.axis"));
    EXPECT_EQ(bindings::match(Scope::Collage,VK_TAB,false,false,false,false),nullptr);
    change("long.save","Alt+J");
    change("long.copy","");
    const auto specs=ScrollCaptureOverlay::transientHotkeySpecs(true);
    bool hasSave=false;
    for (const auto& sp : specs) {
        EXPECT_NE(sp.id,ScrollCaptureHotkeyIds::kCopy);
        if (sp.id==ScrollCaptureHotkeyIds::kSaveAs) {
            EXPECT_EQ(sp.vk,'J');
            EXPECT_EQ(sp.modifiers,MOD_ALT);
            hasSave=true;
        }
    }
    EXPECT_TRUE(hasSave);
    const auto bar=ScrollCaptureOverlay::buildControlBarLayout(1.5f,true,false,0);
    EXPECT_TRUE(bar.keycaps[5].empty());
    EXPECT_NE(bar.tooltips[5].find(L"Alt+J"),std::wstring::npos);
    EXPECT_LE(bar.buttonRects[7].right,bar.buttonRects[8].left);
    EXPECT_LE(bar.buttonRects[8].right,bar.barWidth);
}

TEST(CaptureBindingsScopeArbiterTest, AllowsGlobalF3PinWithoutFalseConflictAndBlocksRealCollisions) {
    using namespace tools3000::capture;
    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto dir = std::filesystem::temp_directory_path() /
        ("Tools3000ScopeArbiter_" + std::to_string(GetCurrentProcessId()));
    const bool initialize = cfg.configFilePath().empty();
    if (initialize) {
        std::filesystem::create_directories(dir);
        ASSERT_TRUE(cfg.initialize(dir));
    }
    const auto backupPin = cfg.get<std::string>("/capture/shortcutPin", CaptureActionShortcutDefaults::kPin);
    const auto backupOcr = cfg.get<std::string>("/capture/shortcutOcr", CaptureActionShortcutDefaults::kOcr);
    struct Restore {
        bool shutdown;
        std::filesystem::path dir;
        std::string pin, ocr;
        ~Restore() {
            auto& c = tools3000::core::ConfigManager::instance();
            c.set("/capture/shortcutPin", pin);
            c.set("/capture/shortcutOcr", ocr);
            if (shutdown) {
                c.shutdown();
                std::error_code ec;
                std::filesystem::remove_all(dir, ec);
            }
        }
    } guard{initialize, dir, backupPin, backupOcr};

    auto& hk = tools3000::core::HotkeyManager::instance();
    hk.registerHotkey("Pin Paste", {tools3000::core::ModKey::None, VK_F3}, []() {});
    hk.setHotkeyScope("Pin Paste", "global");
    hk.setHotkeyFeatureEnabled("Pin Paste", true);
    hk.setHotkeyArmed("Pin Paste", true);

    hk.registerHotkey("Record Pause", {tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Shift, 'P'},
                      []() {});
    hk.setHotkeyScope("Record Pause", "recording");
    hk.setHotkeyFeatureEnabled("Record Pause", true);
    hk.setHotkeyArmed("Record Pause", true);

    const auto* pinCmd = bindings::command("pin");
    const auto* ocrCmd = bindings::command("ocr");
    ASSERT_NE(pinCmd, nullptr);
    ASSERT_NE(ocrCmd, nullptr);

    // 1. 截屏模态下 F3 贴图绝不得被全局 Pin Paste (F3) 误报冲突
    const auto f3 = parseCaptureActionShortcut("F3");
    EXPECT_TRUE(bindings::assign(*pinCmd, f3, true).empty());
    EXPECT_EQ(bindings::get("pin").canonical, "F3");

    // 2. 同作用域 (CaptureModal) 内其他命令改为 F3 必须精确阻断
    const auto dupErr = bindings::validate(*ocrCmd, f3, true, false);
    EXPECT_FALSE(dupErr.empty());

    // 3. 录屏常驻热键 (RecordingActive) 在截屏期不挂起，必须拦截
    const auto recPause = parseCaptureActionShortcut("Ctrl+Shift+P");
    const auto recErr = bindings::validate(*ocrCmd, recPause, true, false);
    EXPECT_FALSE(recErr.empty());

    // 4. 鼠标中键在截屏内动作支持通过统一仲裁器保存
    const auto mid = parseCaptureActionShortcut("MouseMiddle");
    EXPECT_TRUE(bindings::assign(*pinCmd, mid, true).empty());
    EXPECT_EQ(bindings::get("pin").canonical, "MouseMiddle");
}
