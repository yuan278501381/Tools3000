#include "capture/CaptureBindings.h"
#include "capture/CaptureToolbarConfig.h"
#include "capture/ScrollCaptureOverlay.h"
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
    EXPECT_EQ(bar.keycaps[2],L"Alt+J");
    EXPECT_LE(bar.buttonRects[4].right,bar.buttonRects[5].left);
    EXPECT_LE(bar.buttonRects[5].right,bar.barWidth);
}
