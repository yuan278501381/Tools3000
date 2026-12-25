#pragma once
#ifndef TOOLS3000_SERVICE_SEARCHCATEGORYMACROS_H
#define TOOLS3000_SERVICE_SEARCHCATEGORYMACROS_H

// ─────────────────────────────────────────────────────────────────────────────
// SearchCategoryMacros.h — 搜索分类语义宏与重复文件指令前缀目录 (SSOT)
// ─────────────────────────────────────────────────────────────────────────────

#include "SearchExpression.h"
#include "SearchPathPrefixCoalescer.h"

#include <iterator>
#include <string_view>

namespace tools3000::service::detail {

struct CategoryMacroSpec {
    std::wstring_view canonicalId;
    const std::wstring_view* aliases;
    size_t aliasCount;
    const std::wstring_view* extensions;
    size_t extensionCount;
};

inline constexpr std::wstring_view kDocMacroAliases[] = {L"doc:", L"docs:", L"document:", L"文档:"};
inline constexpr std::wstring_view kDocMacroExtensions[] = {
    L"doc", L"docx", L"docm", L"dot", L"dotx", L"dotm",
    L"xls", L"xlsx", L"xlsm", L"xlsb", L"xlt", L"xltx", L"xltm", L"xlam",
    L"ppt", L"pptx", L"pptm", L"pot", L"potx", L"potm", L"pps", L"ppsx", L"ppsm", L"sldx", L"sldm",
    L"pdf", L"txt", L"md", L"markdown", L"rtf", L"csv", L"tsv", L"wri",
    L"wps", L"wpt", L"et", L"ett", L"dps", L"dpt",
    L"ofd", L"xps", L"odt", L"ods", L"odp", L"ott", L"ots", L"otp", L"fodt", L"fods", L"fodp", L"wpd",
    L"vsd", L"vsdx", L"pub",
    L"pages", L"numbers", L"key",
    L"epub", L"mobi", L"azw", L"azw3", L"djvu", L"fb2", L"chm",
    L"mht", L"mhtml", L"eml", L"msg", L"one", L"xmind", L"mmap", L"opml",
    L"tex", L"bib", L"rst", L"adoc", L"org"
};

inline constexpr std::wstring_view kPicMacroAliases[] = {L"pic:", L"img:", L"image:", L"图片:"};
inline constexpr std::wstring_view kPicMacroExtensions[] = {
    L"jpg", L"jpeg", L"png", L"webp", L"gif", L"bmp", L"svg", L"ico", L"tif", L"tiff",
    L"avif", L"heic", L"heif", L"jxl",
    L"raw", L"dng", L"cr2", L"cr3", L"nef", L"arw", L"orf", L"rw2", L"raf",
    L"psd", L"psb", L"ai", L"eps", L"cdr", L"xcf", L"sketch", L"fig",
    L"tga", L"dds", L"exr", L"hdr", L"cur"
};

inline constexpr std::wstring_view kVideoMacroAliases[] = {L"video:", L"vid:", L"视频:"};
inline constexpr std::wstring_view kVideoMacroExtensions[] = {
    L"mp4", L"mkv", L"avi", L"mov", L"wmv", L"flv", L"webm", L"m4v",
    L"mpg", L"mpeg", L"m2ts", L"rm", L"rmvb", L"3gp", L"vob",
    L"asf", L"f4v", L"ogv", L"mp2", L"divx"
};

inline constexpr std::wstring_view kAudioMacroAliases[] = {L"audio:", L"音频:"};
inline constexpr std::wstring_view kAudioMacroExtensions[] = {
    L"mp3", L"wav", L"flac", L"aac", L"m4a", L"ogg", L"opus", L"wma",
    L"ape", L"alac", L"aiff", L"aif", L"amr", L"mid", L"midi", L"wv",
    L"dsf", L"dff", L"mka", L"ac3", L"m4b"
};

inline constexpr std::wstring_view kArchiveMacroAliases[] = {L"archive:", L"zip:", L"压缩包:"};
inline constexpr std::wstring_view kArchiveMacroExtensions[] = {
    L"zip", L"rar", L"7z", L"tar", L"gz", L"tgz", L"bz2", L"xz", L"zst", L"lz4",
    L"cab", L"iso", L"img", L"dmg", L"wim", L"esd",
    L"jar", L"war", L"ear", L"apk", L"ipa", L"crx", L"xpi", L"deb"
};

inline constexpr std::wstring_view kCodeMacroAliases[] = {L"code:", L"代码:"};
inline constexpr std::wstring_view kCodeMacroExtensions[] = {
    L"cpp", L"c", L"h", L"hpp", L"hxx", L"cc", L"cxx", L"inl", L"cs",
    L"rs", L"go", L"zig", L"v", L"nim", L"odin", L"d",
    L"java", L"kt", L"kts", L"scala", L"groovy", L"dart", L"swift", L"m", L"mm",
    L"ts", L"tsx", L"mts", L"cts", L"js", L"jsx", L"mjs", L"cjs",
    L"vue", L"svelte", L"astro", L"html", L"htm", L"css", L"scss", L"sass", L"less",
    L"py", L"pyw", L"pyi", L"rb", L"php", L"pl", L"pm", L"lua",
    L"sh", L"bash", L"zsh", L"ps1", L"psm1", L"psd1", L"bat", L"cmd", L"vbs", L"ahk", L"au3",
    L"sql", L"prc", L"fnc", L"trg", L"pks", L"pkb", L"pls", L"ch", L"pld", L"abap",
    L"asm", L"s", L"glsl", L"hlsl", L"wgsl",
    L"json", L"jsonc", L"json5", L"yaml", L"yml", L"toml", L"xml", L"xaml",
    L"ini", L"cfg", L"conf", L"proto", L"graphql", L"gql", L"cmake", L"gradle", L"diff", L"patch"
};

inline constexpr std::wstring_view kShortcutMacroAliases[] = {L"lnk:", L"shortcut:", L"shortcuts:", L"快捷方式:"};
inline constexpr std::wstring_view kShortcutMacroExtensions[] = {
    L"lnk", L"url", L"appref-ms", L"desklink"
};

inline constexpr CategoryMacroSpec kCategoryMacros[] = {
    {L"doc", kDocMacroAliases, std::size(kDocMacroAliases), kDocMacroExtensions, std::size(kDocMacroExtensions)},
    {L"image", kPicMacroAliases, std::size(kPicMacroAliases), kPicMacroExtensions, std::size(kPicMacroExtensions)},
    {L"video", kVideoMacroAliases, std::size(kVideoMacroAliases), kVideoMacroExtensions, std::size(kVideoMacroExtensions)},
    {L"audio", kAudioMacroAliases, std::size(kAudioMacroAliases), kAudioMacroExtensions, std::size(kAudioMacroExtensions)},
    {L"archive", kArchiveMacroAliases, std::size(kArchiveMacroAliases), kArchiveMacroExtensions, std::size(kArchiveMacroExtensions)},
    {L"code", kCodeMacroAliases, std::size(kCodeMacroAliases), kCodeMacroExtensions, std::size(kCodeMacroExtensions)},
    {L"shortcut", kShortcutMacroAliases, std::size(kShortcutMacroAliases), kShortcutMacroExtensions, std::size(kShortcutMacroExtensions)},
};

inline const CategoryMacroSpec* matchCategoryMacroToken(std::wstring_view token, size_t& outPrefixLen) noexcept {
    for (const auto& spec : kCategoryMacros) {
        for (size_t i = 0; i < spec.aliasCount; ++i) {
            const std::wstring_view alias = spec.aliases[i];
            if (startsWithAsciiOrExactNoCase(token, alias)) {
                outPrefixLen = alias.size();
                return &spec;
            }
        }
    }
    return nullptr;
}

inline SearchDuplicateMode matchDuplicateDirectivePrefix(std::wstring_view token, size_t& outPrefixLen) noexcept {
    static constexpr std::wstring_view kSizeDupeAliases[] = {
        L"sizedupe:", L"size-dupe:", L"同大小:"
    };
    for (std::wstring_view alias : kSizeDupeAliases) {
        if (startsWithAsciiOrExactNoCase(token, alias)) {
            outPrefixLen = alias.size();
            return SearchDuplicateMode::FileSize;
        }
    }
    static constexpr std::wstring_view kNameDupeAliases[] = {
        L"dupe:", L"namedupe:", L"name-dupe:", L"重复:"
    };
    for (std::wstring_view alias : kNameDupeAliases) {
        if (startsWithAsciiOrExactNoCase(token, alias)) {
            outPrefixLen = alias.size();
            return SearchDuplicateMode::FileName;
        }
    }
    outPrefixLen = 0;
    return SearchDuplicateMode::None;
}

}  // namespace tools3000::service::detail

#endif  // TOOLS3000_SERVICE_SEARCHCATEGORYMACROS_H
