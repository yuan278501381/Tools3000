// ─────────────────────────────────────────────────────────────────────────────
// test_capture_feedback_sound.inc — 截图流程音效反馈（开关判定 + 节流判定）单元测试
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/CaptureFeedbackSound.h"

#include <set>
#include <string>

namespace {

using tools3000::capture::CaptureFeedbackCue;
using tools3000::capture::CaptureFeedbackSoundSwitches;

namespace cue_keys = tools3000::capture::capture_feedback_sound_keys;

TEST(CaptureFeedbackSoundTest, DefaultMasterSwitchIsOffWhileSubCuesReady) {
    const CaptureFeedbackSoundSwitches switches;
    EXPECT_FALSE(switches.enabled);
    EXPECT_TRUE(switches.paste);
    EXPECT_TRUE(switches.copy);
    EXPECT_TRUE(switches.save);
    EXPECT_TRUE(switches.quickSave);
    EXPECT_FALSE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Paste, switches));
    EXPECT_FALSE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Copy, switches));
    EXPECT_FALSE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Save, switches));
    EXPECT_FALSE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::QuickSave, switches));
}

TEST(CaptureFeedbackSoundTest, MasterSwitchEnablesEveryDefaultSubCue) {
    CaptureFeedbackSoundSwitches switches;
    switches.enabled = true;
    EXPECT_TRUE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Paste, switches));
    EXPECT_TRUE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Copy, switches));
    EXPECT_TRUE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Save, switches));
    EXPECT_TRUE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::QuickSave, switches));
}

TEST(CaptureFeedbackSoundTest, PerCueSwitchOnlyAffectsItsOwnScenario) {
    CaptureFeedbackSoundSwitches switches;
    switches.enabled = true;
    switches.paste = false;
    EXPECT_FALSE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Paste, switches));
    EXPECT_TRUE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Copy, switches));
    EXPECT_TRUE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Save, switches));
    EXPECT_TRUE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::QuickSave, switches));

    switches = {};
    switches.enabled = true;
    switches.quickSave = false;
    EXPECT_TRUE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Paste, switches));
    EXPECT_TRUE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Copy, switches));
    EXPECT_TRUE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Save, switches));
    EXPECT_FALSE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::QuickSave, switches));
}

TEST(CaptureFeedbackSoundTest, FirstPlayIsNotBlockedByThrottleWindow) {
    CaptureFeedbackSoundSwitches switches;
    switches.enabled = true;
    // 从未播放过时（lastPlayMs == 0）首播必须放行
    EXPECT_TRUE(tools3000::capture::captureFeedbackShouldPlay(CaptureFeedbackCue::Copy, switches, 1, 0));
    EXPECT_TRUE(tools3000::capture::captureFeedbackShouldPlay(CaptureFeedbackCue::Copy, switches, 1000, 0));
}

TEST(CaptureFeedbackSoundTest, RapidRepeatInsideThrottleWindowIsSuppressed) {
    CaptureFeedbackSoundSwitches switches;
    switches.enabled = true;
    EXPECT_FALSE(tools3000::capture::captureFeedbackShouldPlay(CaptureFeedbackCue::Copy, switches, 1050, 1000));
    EXPECT_FALSE(tools3000::capture::captureFeedbackShouldPlay(CaptureFeedbackCue::Save, switches, 1119, 1000));
    // 恰好达到节流窗口时恢复播放
    EXPECT_TRUE(tools3000::capture::captureFeedbackShouldPlay(CaptureFeedbackCue::Copy, switches, 1120, 1000));
    EXPECT_TRUE(tools3000::capture::captureFeedbackShouldPlay(CaptureFeedbackCue::Copy, switches, 5000, 1000));
}

TEST(CaptureFeedbackSoundTest, DisabledCueNeverPlaysRegardlessOfThrottle) {
    CaptureFeedbackSoundSwitches switches;
    switches.enabled = true;
    switches.copy = false;
    EXPECT_FALSE(tools3000::capture::captureFeedbackShouldPlay(CaptureFeedbackCue::Copy, switches, 5000, 0));
    EXPECT_FALSE(tools3000::capture::captureFeedbackShouldPlay(CaptureFeedbackCue::Copy, switches, 5000, 1000));

    switches = {};
    switches.enabled = false;
    EXPECT_FALSE(tools3000::capture::captureFeedbackShouldPlay(CaptureFeedbackCue::Paste, switches, 5000, 0));
}

TEST(CaptureFeedbackSoundTest, ThrottleWindowConstantMatchesDesignValue) {
    EXPECT_EQ(tools3000::capture::kCaptureFeedbackMinIntervalMs, 120ULL);
}

TEST(CaptureFeedbackSoundTest, ConfigKeyContractMatchesSettingsPage) {
    EXPECT_STREQ(cue_keys::kEnabled, "/capture/feedbackSoundEnabled");
    EXPECT_STREQ(cue_keys::kPaste, "/capture/feedbackSoundPaste");
    EXPECT_STREQ(cue_keys::kCopy, "/capture/feedbackSoundCopy");
    EXPECT_STREQ(cue_keys::kSave, "/capture/feedbackSoundSave");
    EXPECT_STREQ(cue_keys::kQuickSave, "/capture/feedbackSoundQuickSave");

    EXPECT_EQ(cue_keys::kAll.size(), 5U);
    std::set<std::string> uniqueKeys;
    for (const char* key : cue_keys::kAll) {
        EXPECT_TRUE(uniqueKeys.insert(std::string(key)).second) << "duplicated config key: " << key;
        // 全部键必须落在 /capture 命名空间下
        EXPECT_EQ(std::string(key).rfind("/capture/", 0), 0U) << "unexpected config namespace: " << key;
    }
}

TEST(CaptureFeedbackSoundTest, LoadedSnapshotNeverThrowsAndKeepsMasterSwitchInvariant) {
    CaptureFeedbackSoundSwitches switches;
    ASSERT_NO_THROW(switches = tools3000::capture::loadCaptureFeedbackSoundSwitches());
    if (!switches.enabled) {
        // 主开关关闭时四个场景子开关必须全部失效
        EXPECT_FALSE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Paste, switches));
        EXPECT_FALSE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Copy, switches));
        EXPECT_FALSE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::Save, switches));
        EXPECT_FALSE(tools3000::capture::captureFeedbackCueEnabled(CaptureFeedbackCue::QuickSave, switches));
    }
}

} // namespace
