#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// QuickLookLayout — 空格快速预览纯几何自适应尺寸与 HTML 安全沙箱路径解析
//
// 特性:
//   1. 按文件类别与真实媒体宽高比智能贴合窗口尺寸，结合显示器工作区比例动态钳制；
//   2. 彻底告别 150% DPI 固定 1060x740 铺满屏幕的笨重体验；
//   3. 严格规范化本地 HTML 相对静态资源路径，杜绝目录穿越、UNC 逃逸与脚本加载。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_QUICKLOOKLAYOUT_H
#define TOOLS3000_UI_QUICKLOOKLAYOUT_H

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

#include <algorithm>
#include <cmath>
#include <filesystem>
#include <string>
#include <string_view>

namespace tools3000::ui {

struct QuickLookWindowRectSpec {
    int x = 0;
    int y = 0;
    int width = 840;
    int height = 600;
};

struct QuickLookHtmlResourceResolution {
    bool allowed = false;
    bool isMainDocument = false;
    std::wstring resolvedFilePath;
    std::wstring mimeType;
};

inline int scaleQuickLookLogicalPx(int logicalPx, float dpiScale) noexcept {
    const float safeScale = std::clamp(dpiScale, 0.75f, 4.0f);
    return (std::max)(1, static_cast<int>(std::lround(static_cast<float>(logicalPx) * safeScale)));
}

inline QuickLookWindowRectSpec computeQuickLookWindowRect(
    const RECT& workArea,
    float dpiScale,
    std::string_view fileType,
    int contentPixelW = 0,
    int contentPixelH = 0,
    bool isFallbackCard = false,
    bool hasAnchorCenter = false,
    POINT anchorCenter = {0, 0}) noexcept {
    const int workW = (std::max)(320, static_cast<int>(workArea.right - workArea.left));
    const int workH = (std::max)(240, static_cast<int>(workArea.bottom - workArea.top));
    const float safeScale = std::clamp(dpiScale, 0.75f, 4.0f);

    const int marginX = scaleQuickLookLogicalPx(24, safeScale);
    const int marginY = scaleQuickLookLogicalPx(24, safeScale);
    const int hardMaxW = (std::max)(320, workW - marginX * 2);
    const int hardMaxH = (std::max)(240, workH - marginY * 2);

    // 优雅视口上限：占当前显示器工作区 80% 宽 × 84% 高，既大气清晰又不盖满桌面
    const int maxW = (std::min)(hardMaxW, (std::max)(360, static_cast<int>(std::lround(workW * 0.80))));
    const int maxH = (std::min)(hardMaxH, (std::max)(280, static_cast<int>(std::lround(workH * 0.84))));
    // 基础最小尺寸保证卡片紧凑且不发生顶底栏折行；带完整操作组的图片/视频媒体预览另享 >=680dp 专属底宽
    const int minW = (std::min)(maxW, scaleQuickLookLogicalPx(560, safeScale));
    const int minH = (std::min)(maxH, scaleQuickLookLogicalPx(340, safeScale));

    // 顶栏 (60dp) + 底栏 (36dp) + 容器边框 (2dp) + 视觉留白
    // 图片预览模式收紧为对称 8dp 内边距（无右侧 6px 隔离带），总水平/垂直 Chrome 分别为 18dp / 114dp
    const bool isTightImageView = (fileType == "image");
    const int chromeW = scaleQuickLookLogicalPx(isTightImageView ? 18 : 32, safeScale);
    const int chromeH = scaleQuickLookLogicalPx(isTightImageView ? 114 : 118, safeScale);

    int targetW = 0;
    int targetH = 0;

    const bool hasMediaDim = (contentPixelW > 0 && contentPixelH > 0) &&
                             (fileType == "image" || fileType == "video" ||
                              fileType == "psd" || fileType == "cdr" ||
                              fileType == "cad_snapshot" || fileType == "presentation");

    if (hasMediaDim && !isFallbackCard) {
        const int availMediaW = (std::max)(240, maxW - chromeW);
        const int availMediaH = (std::max)(200, maxH - chromeH);

        double desiredMediaW = static_cast<double>(contentPixelW);
        double desiredMediaH = static_cast<double>(contentPixelH);

        // 对于小尺寸图片（如 180x180 图标），不强行拉伸失真，保证窗口不低于优雅最小宽/高以便居中留白展示且顶底栏零折行；
        // 对于超大 4K/8K 图片或高竖图，等比完整收敛至工作区可用内容视口内，绝不裁切图像
        const double scaleX = static_cast<double>(availMediaW) / desiredMediaW;
        const double scaleY = static_cast<double>(availMediaH) / desiredMediaH;
        const double downScale = (std::min)(1.0, (std::min)(scaleX, scaleY));
        desiredMediaW *= downScale;
        desiredMediaH *= downScale;

        targetW = static_cast<int>(std::lround(desiredMediaW)) + chromeW;
        targetH = static_cast<int>(std::lround(desiredMediaH)) + chromeH;

        // 图片预览顶栏自带缩放组 + 贴图 + 打开/定位/复制按钮，保证舒适最小宽 (>=680dp)，杜绝小图与窄竖图压扁顶底栏
        if (fileType == "image") {
            targetW = (std::max)(targetW, (std::min)(maxW, scaleQuickLookLogicalPx(680, safeScale)));
        }

        // 竖版长图/竖式文件预览时确保足够垂直视口，避免窗口扁平裁切
        if (contentPixelH > contentPixelW) {
            const int portraitFloorH = (std::min)(maxH, scaleQuickLookLogicalPx(520, safeScale));
            if (targetH < portraitFloorH && contentPixelH + chromeH >= portraitFloorH) {
                targetH = portraitFloorH;
            }
        }

        // 视频容器至少保证播放控制条完整可见（>= 580x380 dp）
        if (fileType == "video") {
            targetW = (std::max)(targetW, scaleQuickLookLogicalPx(600, safeScale));
            targetH = (std::max)(targetH, scaleQuickLookLogicalPx(400, safeScale));
        } else if (fileType == "presentation") {
            // 幻灯片包含左侧缩略图栏（~176dp）
            targetW = static_cast<int>(std::lround(desiredMediaW)) + scaleQuickLookLogicalPx(210, safeScale);
            targetW = (std::max)(targetW, scaleQuickLookLogicalPx(860, safeScale));
            targetH = (std::max)(targetH, scaleQuickLookLogicalPx(560, safeScale));
        }
    } else {
        int logicalW = 860;
        int logicalH = 620;

        if (isFallbackCard || fileType == "binary") {
            logicalW = 580;
            logicalH = 380;
        } else if (fileType == "audio") {
            logicalW = 560;
            logicalH = 320;
        } else if (fileType == "folder") {
            logicalW = 740;
            logicalH = 520;
        } else if (fileType == "image" || fileType == "video") {
            logicalW = 840;
            logicalH = 580;
        } else if (fileType == "code" || fileType == "markdown" || fileType == "document") {
            logicalW = 880;
            logicalH = 660;
        } else if (fileType == "html" || fileType == "pdf" || fileType == "spreadsheet" ||
                   fileType == "csv" || fileType == "presentation" || fileType == "office_legacy") {
            logicalW = 980;
            logicalH = 700;
        } else if (fileType == "archive" || fileType == "font") {
            logicalW = 860;
            logicalH = 600;
        } else if (fileType == "cad_dxf" || fileType == "model_3d" ||
                   fileType == "psd" || fileType == "cdr" ||
                   fileType == "vector_design" || fileType == "cad_snapshot") {
            logicalW = 940;
            logicalH = 660;
        }

        targetW = scaleQuickLookLogicalPx(logicalW, safeScale);
        targetH = scaleQuickLookLogicalPx(logicalH, safeScale);
    }

    targetW = std::clamp(targetW, minW, maxW);
    targetH = std::clamp(targetH, minH, maxH);

    int x = 0;
    int y = 0;
    if (hasAnchorCenter) {
        x = static_cast<int>(anchorCenter.x) - targetW / 2;
        y = static_cast<int>(anchorCenter.y) - targetH / 2;
    } else {
        x = static_cast<int>(workArea.left) + (workW - targetW) / 2;
        y = static_cast<int>(workArea.top) + (workH - targetH) / 2;
    }

    const int minX = static_cast<int>(workArea.left) + marginX / 2;
    const int maxX = (std::max)(minX, static_cast<int>(workArea.right) - targetW - marginX / 2);
    const int minY = static_cast<int>(workArea.top) + marginY / 2;
    const int maxY = (std::max)(minY, static_cast<int>(workArea.bottom) - targetH - marginY / 2);
    x = std::clamp(x, minX, maxX);
    y = std::clamp(y, minY, maxY);

    return {x, y, targetW, targetH};
}

inline std::wstring percentDecodeUrlComponentWide(std::wstring_view raw) {
    std::string bytes;
    bytes.reserve(raw.size());
    auto hexVal = [](wchar_t ch) -> int {
        if (ch >= L'0' && ch <= L'9') return ch - L'0';
        if (ch >= L'a' && ch <= L'f') return 10 + (ch - L'a');
        if (ch >= L'A' && ch <= L'F') return 10 + (ch - L'A');
        return -1;
    };
    for (size_t i = 0; i < raw.size(); ++i) {
        if (raw[i] == L'%' && i + 2 < raw.size()) {
            const int hi = hexVal(raw[i + 1]);
            const int lo = hexVal(raw[i + 2]);
            if (hi >= 0 && lo >= 0) {
                bytes.push_back(static_cast<char>((hi << 4) | lo));
                i += 2;
                continue;
            }
        }
        const wchar_t wc = raw[i];
        if (wc <= 0x7F) {
            bytes.push_back(static_cast<char>(wc));
        } else {
            // 将原始宽字符以 UTF-8 追加，保证中文/日文文件名直传与百分号编码双兼容
            char utf8Buf[8]{};
            const int len = WideCharToMultiByte(CP_UTF8, 0, &wc, 1, utf8Buf, sizeof(utf8Buf), nullptr, nullptr);
            if (len > 0) {
                bytes.append(utf8Buf, static_cast<size_t>(len));
            }
        }
    }
    if (bytes.empty()) return {};
    const int needed = MultiByteToWideChar(CP_UTF8, 0, bytes.data(), static_cast<int>(bytes.size()), nullptr, 0);
    if (needed <= 0) return {};
    std::wstring out(static_cast<size_t>(needed), L'\0');
    MultiByteToWideChar(CP_UTF8, 0, bytes.data(), static_cast<int>(bytes.size()), out.data(), needed);
    return out;
}

inline std::wstring mimeTypeForSandboxedHtmlAsset(const std::wstring& extLower) {
    if (extLower == L".html" || extLower == L".htm" || extLower == L".xhtml") {
        return L"text/html; charset=utf-8";
    }
    if (extLower == L".css") return L"text/css; charset=utf-8";
    if (extLower == L".png" || extLower == L".apng") return L"image/png";
    if (extLower == L".jpg" || extLower == L".jpeg" || extLower == L".jfif") return L"image/jpeg";
    if (extLower == L".webp") return L"image/webp";
    if (extLower == L".gif") return L"image/gif";
    if (extLower == L".bmp") return L"image/bmp";
    if (extLower == L".svg") return L"image/svg+xml";
    if (extLower == L".ico" || extLower == L".cur") return L"image/x-icon";
    if (extLower == L".avif") return L"image/avif";
    if (extLower == L".woff") return L"font/woff";
    if (extLower == L".woff2") return L"font/woff2";
    if (extLower == L".ttf") return L"font/ttf";
    if (extLower == L".otf") return L"font/otf";
    return {};
}

inline QuickLookHtmlResourceResolution resolveSandboxedHtmlResource(
    const std::wstring& rootHtmlFilePath,
    std::wstring_view requestRelativePath) {
    QuickLookHtmlResourceResolution res{};
    if (rootHtmlFilePath.empty()) return res;

    // 去掉查询串与锚点
    const size_t cut = requestRelativePath.find_first_of(L"?#");
    const std::wstring_view cleanRel = (cut == std::wstring_view::npos)
        ? requestRelativePath
        : requestRelativePath.substr(0, cut);

    const std::wstring decodedRel = percentDecodeUrlComponentWide(cleanRel);
    if (decodedRel.empty() || decodedRel == L"index" || decodedRel == L"__main__.html") {
        res.allowed = true;
        res.isMainDocument = true;
        res.resolvedFilePath = rootHtmlFilePath;
        res.mimeType = L"text/html; charset=utf-8";
        return res;
    }

    // 严禁包含反斜杠逃逸、盘符冒号、空字符或上层目录穿越
    for (wchar_t ch : decodedRel) {
        if (ch == L'\0' || ch == L':' || ch == L'\\') {
            return res;
        }
    }
    if (decodedRel.front() == L'/') {
        return res;
    }

    std::error_code ec;
    const std::filesystem::path rootFile(rootHtmlFilePath);
    const std::filesystem::path baseDir = rootFile.parent_path().lexically_normal();
    if (baseDir.empty()) return res;

    std::filesystem::path candidate = (baseDir / std::filesystem::path(decodedRel)).lexically_normal();

    // 严格确保 candidate 位于 baseDir 目录树内，拒绝任何 `..` 越界
    const std::filesystem::path relCheck = candidate.lexically_relative(baseDir);
    if (relCheck.empty()) return res;
    for (const auto& part : relCheck) {
        const std::wstring partStr = part.wstring();
        if (partStr == L".." || partStr == L".") {
            return res;
        }
    }

    // 若恰好指向主 HTML 文件本身，直接作为主文档放行
    if (_wcsicmp(candidate.wstring().c_str(), rootFile.lexically_normal().wstring().c_str()) == 0) {
        res.allowed = true;
        res.isMainDocument = true;
        res.resolvedFilePath = rootHtmlFilePath;
        res.mimeType = L"text/html; charset=utf-8";
        return res;
    }

    std::wstring extLower = candidate.extension().wstring();
    for (auto& ch : extLower) {
        if (ch >= L'A' && ch <= L'Z') ch = static_cast<wchar_t>(ch - L'A' + L'a');
    }

    // 静态白名单：只放行样式/图片/字体，严禁 .js/.mjs/.html 子脚本逃逸
    if (extLower == L".html" || extLower == L".htm" || extLower == L".xhtml") {
        return res;
    }
    const std::wstring mime = mimeTypeForSandboxedHtmlAsset(extLower);
    if (mime.empty()) {
        return res;
    }

    // 若文件真实存在，再用 weakly_canonical 校验符号链接/Junction 不越出 baseDir
    if (std::filesystem::exists(candidate, ec) && !ec) {
        const std::filesystem::path canonBase = std::filesystem::weakly_canonical(baseDir, ec);
        std::error_code ec2;
        const std::filesystem::path canonCand = std::filesystem::weakly_canonical(candidate, ec2);
        if (!ec && !ec2) {
            const std::filesystem::path canonRel = canonCand.lexically_relative(canonBase);
            if (canonRel.empty()) return res;
            for (const auto& part : canonRel) {
                if (part.wstring() == L"..") return res;
            }
        }
    }

    res.allowed = true;
    res.isMainDocument = false;
    res.resolvedFilePath = candidate.wstring();
    res.mimeType = mime;
    return res;
}

inline const wchar_t* sandboxedHtmlCspHeaderValue() noexcept {
    return L"default-src 'self' data: blob:; "
           L"style-src 'self' 'unsafe-inline' data:; "
           L"img-src 'self' data: blob:; "
           L"font-src 'self' data:; "
           L"script-src 'none'; "
           L"connect-src 'none'; "
           L"object-src 'none'; "
           L"frame-src 'none'; "
           L"form-action 'none'; "
           L"base-uri 'none';";
}

} // namespace tools3000::ui

#endif // TOOLS3000_UI_QUICKLOOKLAYOUT_H
