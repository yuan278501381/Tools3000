#pragma once

#include <string>
#include <string_view>

namespace tools3000::core { class ConfigManager; }

namespace tools3000::ocr {

inline constexpr const char* kOcrAutoMergeParagraphsConfigKey = "/ocr/autoMergeParagraphs";
bool loadOcrAutoMergeParagraphs(const core::ConfigManager& config);

// 来源由识别入口提供，避免把二维码、多语言状态文案或精确选区当作段落。
enum class OcrTextSource { Body, QrCode, Selection, Translation, Loading, Notice };

inline bool isOcrBody(std::string_view text, OcrTextSource source) noexcept {
    return source == OcrTextSource::Body && text.find_first_not_of(" \t\r\n") != std::string_view::npos;
}

// 调用方保留原文供窗口还原、原位选字和 IPC 返回。
std::string formatOcrTextForClipboard(const std::string& raw, OcrTextSource source, bool autoMerge);
bool copyOcrTextToClipboard(const std::string& raw, OcrTextSource source);

} // namespace tools3000::ocr
