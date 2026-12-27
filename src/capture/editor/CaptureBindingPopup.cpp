#include "capture/core/CaptureBindings.h"
#include "capture/core/CaptureDisplayPalette.h"
#include "capture/core/CaptureToolbarConfig.h"
#include "capture/core/CaptureVectorIcons.h"
#include "capture/core/ShortcutHintOverlay.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/WindowImeGuard.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/WinUtils.h"
#include <d2d1.h>
#include "core/utils/SharedGpuContext.h"
#include <dwrite.h>
#include <wrl/client.h>
#include <windowsx.h>
#include <cmath>
#include <memory>

namespace tools3000::capture::bindings {
namespace {
thread_local HWND popup = nullptr;
constexpr wchar_t kClass[] = L"Tools3000.Capture.ShortcutEditor";
enum Hit { None = -1, Close = -2, Prev = -3, Next = -4, Restore = -5, FirstRow = 4 };
struct Editor {
    HWND hwnd{}, owner{};
    CaptureDisplayPalette palette;
    core::WindowImeGuard ime;
    Scope scope{};
    float scale = 1;
    bool zh = core::isUiLanguageChinese(), pausedByUs = false, recapture = false;
    int width = 584, rows = 8, columns = 2, page = 0, hover = None, focus = FirstRow;
    int maxRows = 8;
    RECT work{}, anchor{};
    const Command* listening = nullptr;
    std::wstring status;
    std::function<void()> closed;
    std::vector<const Command*> list;
    int px(int n) const { return static_cast<int>(std::lround(n*scale)); }
    int height() const { return 134 + 37*rows; }
    int capacity() const { return rows*columns; }
    int pages() const { return (static_cast<int>(list.size()) + capacity()-1)/capacity(); }
    int columnRows() const {
        int count = (std::min)(capacity(),static_cast<int>(list.size())-page*capacity());
        return (count+columns-1)/columns;
    }
    RECT bounds() const {
        const int w=px(width), h=px(height());
        int x=std::clamp<LONG>(anchor.right-w,work.left,(std::max)(work.left,work.right-w));
        // Pick one side for all tabs to avoid flipping when the list expands.
        const int below=work.bottom-anchor.bottom, above=anchor.top-work.top;
        int y=below>=px(134+37*maxRows)+8 || below>=above ? anchor.bottom+8 : anchor.top-h-8;
        y=std::clamp<LONG>(y,work.top,(std::max)(work.top,work.bottom-h));
        return {x,y,x+w,y+h};
    }
    void resize() {
        auto r=bounds();
        const int w=r.right-r.left, h=r.bottom-r.top;
        SetWindowPos(hwnd,nullptr,r.left,r.top,w,h,SWP_NOZORDER|SWP_NOACTIVATE);
        core::WinUtils::applyUniversalRoundedCorners(hwnd, w, h, px(14));
    }
    void listen(const Command* target) {
        auto& hk = core::HotkeyManager::instance();
        if (target && !listening && !hk.isPaused()) {
            hk.setPaused(true);
            pausedByUs = true;
        } else if (!target && pausedByUs) {
            pausedByUs = false;
            hk.setPaused(false);
        }
        listening = target;
        status.clear();
    }
    void select(Scope group, int index = 0) {
        listen(nullptr);
        scope = group;
        list.clear();
        for (const auto& cmd : commands()) if (cmd.scope == group) list.push_back(&cmd);
        const int oldRows=rows;
        rows=(std::min)(maxRows,(static_cast<int>(list.size())+columns-1)/columns);
        page = std::clamp(index,0,pages()-1);
        focus = FirstRow;
        hover = None;
        if (hwnd && oldRows!=rows) resize();
    }
    const Command* item(int hit) const {
        int i = hit - FirstRow + page*capacity();
        return hit >= FirstRow && hit < FirstRow+capacity() && i < static_cast<int>(list.size()) ? list[i] : nullptr;
    }
    RECT rect(int hit) const {
        auto box = [&](int x,int y,int w,int h) { return RECT{px(x),px(y),px(x+w),px(y+h)}; };
        switch (hit) {
        case Close: return box(width-42,8,30,30);
        case Prev: return box(width-106,height()-39,28,28);
        case Next: return box(width-43,height()-39,28,28);
        case Restore: return box(width-155,8,103,30);
        default:
            if (hit < FirstRow) {
                int w = (width-24)/4;
                return box(12+w*hit,46,w-2,30);
            }
            int i = hit-FirstRow, w = (width-24)/columns;
            const int split=columnRows();
            return box(12+i/split*w,84+i%split*37,w-3,34);
        }
    }
    int hitTest(POINT pt) const {
        for (int i = Restore; i < FirstRow+capacity(); ++i) {
            if (i == None || (i >= FirstRow && !item(i)) ||
                (pages()==1 && (i==Prev || i==Next))) continue;
            RECT r = rect(i);
            if (PtInRect(&r,pt)) return i;
        }
        return None;
    }
    void save(const Command& cmd,const CaptureActionShortcut& key) {
        listen(nullptr);
        status = assign(cmd,key,zh);
        if (status.empty()) status = zh ? L"已保存" : L"Saved";
    }
    void click(int i) {
        if (i==Close) { PostMessageW(hwnd,WM_CLOSE,0,0); return; }
        if (i==Restore) {
            if (auto* cmd = item(focus)) save(*cmd,parseCaptureActionShortcut(cmd->initial));
        } else if (i==Prev || i==Next) {
            const int next=page+(i==Next?1:-1);
            if (next>=0 && next<pages()) select(scope,next);
        }
        else if (i>=0 && i<FirstRow) select(static_cast<Scope>(i));
        else {
            if (i!=None) focus = i;
            listen(item(i));
        }
    }
    void mouseKey(const char* canonicalName) {
        if (!listening || !canonicalName || !*canonicalName) return;
        if (listening->scope != Scope::Shot) {
            status = zh ? L"仅截图界面动作支持鼠标键" : L"Mouse buttons only supported in screenshot actions";
            return;
        }
        bool valid = false;
        auto parsed = parseCaptureActionShortcut(canonicalName, &valid);
        if (valid && parsed.isMouseButton()) save(*listening, parsed);
        else status = zh ? L"不支持该鼠标按键" : L"Unsupported mouse button";
    }
    void key(WPARAM vk) {
        if (vk==VK_ESCAPE) {
            if (listening) listen(nullptr);
            else PostMessageW(hwnd,WM_CLOSE,0,0);
            return;
        }
        if (!listening) {
            if (vk==VK_RETURN || vk==VK_SPACE) click(focus);
            if (vk==VK_NEXT || vk==VK_PRIOR) click(vk==VK_NEXT?Next:Prev);
            int step = vk==VK_UP ? -1 : vk==VK_DOWN || vk==VK_TAB ? 1 :
                       vk==VK_LEFT ? -columnRows() : vk==VK_RIGHT ? columnRows() : 0;
            if (step && item(focus+step)) focus+=step;
            return;
        }
        if (vk==VK_CONTROL || vk==VK_SHIFT || vk==VK_MENU || vk==VK_LWIN || vk==VK_RWIN) return;
        auto down = [](int k){return (GetKeyState(k)&0x8000)!=0;};
        if (vk==VK_BACK && !down(VK_CONTROL) && !down(VK_MENU) && !down(VK_SHIFT)) {
            save(*listening,{}); return;
        }
        core::HotkeyDef def{};
        def.virtualKey = static_cast<UINT>(vk);
        def.modifiers = static_cast<core::ModKey>((down(VK_CONTROL)?MOD_CONTROL:0) |
            (down(VK_SHIFT)?MOD_SHIFT:0) | (down(VK_MENU)?MOD_ALT:0) |
            (down(VK_LWIN)||down(VK_RWIN)?MOD_WIN:0));
        bool valid = false;
        auto parsed = parseCaptureActionShortcut(def.toString(),&valid);
        if (valid && parsed.vk==vk) save(*listening,parsed);
        else status = zh ? L"不支持该按键" : L"Unsupported key";
    }
    void paint(HDC dc) {
        using Microsoft::WRL::ComPtr;
        RECT bounds{}; GetClientRect(hwnd, &bounds);
        const int w = bounds.right - bounds.left;
        const int h = bounds.bottom - bounds.top;
        if (w <= 0 || h <= 0) return;

        CapturePaletteScope current(palette.forRect(hwnd, {0, 0, float(w), float(h)}));
        const auto pal = FloatingGlassBar::resolveThemePalette();
        const bool isDark = pal.isDark;
        const float s = scale;

        // 离屏 32bpp DIB + Direct2D DCRenderTarget，与新版「自定义工具栏 & 快捷键」保持 100% 同源微晶质感
        BITMAPINFO bmi{};
        bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        void* bits = nullptr;
        HDC mem = CreateCompatibleDC(dc);
        HBITMAP dib = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
        if (!mem || !dib) {
            if (dib) DeleteObject(dib);
            if (mem) DeleteDC(mem);
            return;
        }
        HGDIOBJ oldBmp = SelectObject(mem, dib);

        ComPtr<ID2D1Factory> factory;
        ComPtr<ID2D1DCRenderTarget> rt;
        ComPtr<IDWriteFactory> dw;
        const D2D1_RENDER_TARGET_PROPERTIES rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            96.0f, 96.0f, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_FEATURE_LEVEL_DEFAULT);
        const bool d2dReady =
            SUCCEEDED(tools3000::core::gpu::acquireSharedD2DFactory(factory.GetAddressOf())) &&
            SUCCEEDED(factory->CreateDCRenderTarget(&rtProps, rt.GetAddressOf())) &&
            SUCCEEDED(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                                          reinterpret_cast<IUnknown**>(dw.GetAddressOf()))) &&
            SUCCEEDED(rt->BindDC(mem, &bounds));

        if (d2dReady) {
            const wchar_t* uiFont = core::resolveInstalledUiFontFamily(dw.Get());
            const wchar_t* locale = core::resolveInstalledUiLocaleNameW();
            auto makeFmt = [&](float sizeDip, DWRITE_FONT_WEIGHT weight, DWRITE_TEXT_ALIGNMENT align) {
                ComPtr<IDWriteTextFormat> fmt;
                dw->CreateTextFormat(uiFont, nullptr, weight, DWRITE_FONT_STYLE_NORMAL,
                                     DWRITE_FONT_STRETCH_NORMAL, sizeDip * s, locale, fmt.GetAddressOf());
                if (fmt) {
                    fmt->SetTextAlignment(align);
                    fmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                }
                return fmt;
            };
            auto titleFmt = makeFmt(14.0f, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING);
            auto bodyFmt = makeFmt(13.0f, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_LEADING);
            auto centerFmt = makeFmt(12.5f, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER);
            auto keyFmt = makeFmt(12.0f, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER);
            auto hintFmt = makeFmt(12.0f, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_LEADING);

            auto makeBrush = [&](D2D1_COLOR_F c) {
                ComPtr<ID2D1SolidColorBrush> b;
                rt->CreateSolidColorBrush(c, b.GetAddressOf());
                return b;
            };
            auto toRectF = [](const RECT& r) -> D2D1_RECT_F {
                return D2D1::RectF(float(r.left), float(r.top), float(r.right), float(r.bottom));
            };
            auto measureWidth = [&](std::wstring_view str, IDWriteTextFormat* fmt) -> float {
                if (!fmt || str.empty()) return 0.0f;
                ComPtr<IDWriteTextLayout> layout;
                if (SUCCEEDED(dw->CreateTextLayout(str.data(), static_cast<UINT32>(str.size()),
                                                   fmt, 400.0f * s, 40.0f * s, layout.GetAddressOf())) && layout) {
                    DWRITE_TEXT_METRICS m{};
                    if (SUCCEEDED(layout->GetMetrics(&m))) return m.widthIncludingTrailingWhitespace;
                }
                return static_cast<float>(str.size()) * 7.5f * s;
            };

            auto primaryBr = makeBrush(pal.primaryText);
            auto secondaryBr = makeBrush(pal.secondaryText);
            auto mutedBr = makeBrush(pal.mutedText);
            auto accentBr = makeBrush(pal.accentText);
            auto onAccentBr = makeBrush(pal.onAccent);
            auto iconDefBr = makeBrush(pal.iconDefault);
            auto iconHovBr = makeBrush(pal.iconHover);
            auto hoverBr = makeBrush(pal.hoverBg);
            auto dividerBr = makeBrush(pal.divider);
            auto segTrackBg = makeBrush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.065f)
                                               : D2D1::ColorF(15.f / 255.f, 23.f / 255.f, 42.f / 255.f, 0.055f));
            auto segTrackRim = makeBrush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.10f)
                                                : D2D1::ColorF(15.f / 255.f, 23.f / 255.f, 42.f / 255.f, 0.085f));
            auto segActiveBg = makeBrush(isDark ? D2D1::ColorF(54.f / 255.f, 59.f / 255.f, 72.f / 255.f, 0.96f)
                                                : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.97f));
            auto segActiveSh = makeBrush(isDark ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.30f)
                                                : D2D1::ColorF(15.f / 255.f, 23.f / 255.f, 42.f / 255.f, 0.09f));
            auto cardBg = makeBrush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.042f)
                                           : D2D1::ColorF(15.f / 255.f, 23.f / 255.f, 42.f / 255.f, 0.032f));
            auto cardRim = makeBrush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.072f)
                                            : D2D1::ColorF(15.f / 255.f, 23.f / 255.f, 42.f / 255.f, 0.060f));
            auto keycapBg = makeBrush(isDark ? D2D1::ColorF(44.f / 255.f, 49.f / 255.f, 60.f / 255.f, 0.95f)
                                             : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.95f));
            auto keycapRim = makeBrush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f)
                                              : D2D1::ColorF(15.f / 255.f, 23.f / 255.f, 42.f / 255.f, 0.13f));
            auto restoreBg = makeBrush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.055f)
                                              : D2D1::ColorF(15.f / 255.f, 23.f / 255.f, 42.f / 255.f, 0.045f));

            rt->BeginDraw();

            // 1. 与主工具栏同源的微晶渐变表面 + 顶部 1px 玻璃高光环 + 细腻内描边
            FloatingGlassBar::drawOpaqueGlassSurface(
                rt.Get(), D2D1::RectF(0.0f, 0.0f, float(w), float(h)), 14.0f * s, isDark);

            // 2. 顶栏标题、精致微晶「恢复此项」胶囊与矢量关闭叉
            const std::wstring headerTitle = zh ? L"编辑快捷键" : L"Shortcuts";
            if (titleFmt && primaryBr) {
                rt->DrawTextW(headerTitle.c_str(), static_cast<UINT32>(headerTitle.size()), titleFmt.Get(),
                              D2D1::RectF(float(px(16)), float(px(8)), float(px(width - 158)), float(px(38))),
                              primaryBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            {
                const D2D1_RECT_F restRc = toRectF(rect(Restore));
                const D2D1_RECT_F restPill = D2D1::RectF(restRc.left + 2.f * s, restRc.top + 3.f * s,
                                                         restRc.right - 2.f * s, restRc.bottom - 3.f * s);
                const auto restRR = D2D1::RoundedRect(restPill, 7.f * s, 7.f * s);
                if (hover == Restore && hoverBr) rt->FillRoundedRectangle(restRR, hoverBr.Get());
                else if (restoreBg) rt->FillRoundedRectangle(restRR, restoreBg.Get());
                if (segTrackRim) rt->DrawRoundedRectangle(restRR, segTrackRim.Get(), 0.85f * s);
                const std::wstring restText = zh ? L"恢复此项" : L"Reset key";
                if (centerFmt) {
                    rt->DrawTextW(restText.c_str(), static_cast<UINT32>(restText.size()), centerFmt.Get(),
                                  restPill, (hover == Restore && primaryBr) ? primaryBr.Get() : secondaryBr.Get(),
                                  D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
            }
            {
                const D2D1_RECT_F closeRc = toRectF(rect(Close));
                if (hover == Close && hoverBr) {
                    rt->FillRoundedRectangle(D2D1::RoundedRect(closeRc, 7.f * s, 7.f * s), hoverBr.Get());
                }
                const float ccx = (closeRc.left + closeRc.right) * 0.5f;
                const float ccy = (closeRc.top + closeRc.bottom) * 0.5f;
                const float half = 11.5f * s;
                CaptureVectorIcons::renderIcon(
                    rt.Get(), factory.Get(), CaptureIconId::ActionCancel,
                    D2D1::RectF(ccx - half, ccy - half, ccx + half, ccy + half),
                    (hover == Close && iconHovBr) ? iconHovBr.Get() : iconDefBr.Get(), s);
            }

            // 3. 顶部 4 分类现代微凹分段控制条 (Apple/Linear Segmented Control，与自定义弹窗一致)
            {
                const D2D1_RECT_F t0 = toRectF(rect(0));
                const D2D1_RECT_F t3 = toRectF(rect(FirstRow - 1));
                const D2D1_RECT_F trackRc = D2D1::RectF(t0.left - 2.f * s, t0.top - 2.f * s,
                                                        t3.right + 2.f * s, t3.bottom + 2.f * s);
                const auto trackRR = D2D1::RoundedRect(trackRc, 9.f * s, 9.f * s);
                if (segTrackBg) rt->FillRoundedRectangle(trackRR, segTrackBg.Get());
                if (segTrackRim) rt->DrawRoundedRectangle(trackRR, segTrackRim.Get(), 0.85f * s);

                const wchar_t* cn[] = {L"截图标注", L"多区拼图", L"长截图", L"录屏"};
                const wchar_t* en[] = {L"Capture", L"Collage", L"Scroll", L"Record"};
                for (int i = 0; i < FirstRow; ++i) {
                    const D2D1_RECT_F tabRc = toRectF(rect(i));
                    const bool active = (i == static_cast<int>(scope));
                    if (active) {
                        if (segActiveSh) {
                            rt->FillRoundedRectangle(
                                D2D1::RoundedRect(D2D1::RectF(tabRc.left, tabRc.top + 0.9f * s,
                                                              tabRc.right, tabRc.bottom + 1.1f * s),
                                                  7.f * s, 7.f * s),
                                segActiveSh.Get());
                        }
                        if (segActiveBg) {
                            rt->FillRoundedRectangle(D2D1::RoundedRect(tabRc, 7.f * s, 7.f * s), segActiveBg.Get());
                        }
                        if (segTrackRim) {
                            rt->DrawRoundedRectangle(D2D1::RoundedRect(tabRc, 7.f * s, 7.f * s), segTrackRim.Get(), 0.75f * s);
                        }
                    } else if (hover == i && hoverBr) {
                        rt->FillRoundedRectangle(D2D1::RoundedRect(tabRc, 7.f * s, 7.f * s), hoverBr.Get());
                    }
                    const wchar_t* tabStr = zh ? cn[i] : en[i];
                    if (centerFmt) {
                        rt->DrawTextW(tabStr, static_cast<UINT32>(wcslen(tabStr)), centerFmt.Get(),
                                      tabRc, active ? accentBr.Get() : secondaryBr.Get(),
                                      D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                }
            }

            // 4. 列表区圆角微卡片分组底槽（双列对称双微卡 / 单列单微卡）
            const int split = columnRows();
            if (split > 0) {
                const float colW = float((width - 24) / columns) * s;
                const float cardTop = float(px(80));
                const float cardBot = float(px(84 + rows * 37 + 1));
                for (int c = 0; c < columns; ++c) {
                    const float cl = float(px(12)) + float(c) * colW;
                    const D2D1_RECT_F cardRc = D2D1::RectF(cl, cardTop, cl + colW - 4.f * s, cardBot);
                    const auto cardRR = D2D1::RoundedRect(cardRc, 10.f * s, 10.f * s);
                    if (cardBg) rt->FillRoundedRectangle(cardRR, cardBg.Get());
                    if (cardRim) rt->DrawRoundedRectangle(cardRR, cardRim.Get(), 0.85f * s);
                }
            }

            // 5. 快捷键条目与现代实体微晶键帽
            for (int i = FirstRow; auto* cmd = item(i); ++i) {
                const D2D1_RECT_F r = toRectF(rect(i));
                const D2D1_RECT_F rowBg = D2D1::RectF(r.left + 3.f * s, r.top + 1.f * s,
                                                      r.right - 4.f * s, r.bottom - 1.f * s);
                const bool active = (cmd == listening);
                if (active) {
                    FloatingGlassBar::drawButtonPill(rt.Get(), rowBg, 7.5f * s, false, true, false, false, 1.0f, isDark);
                } else if ((hover == i || focus == i) && hoverBr) {
                    rt->FillRoundedRectangle(D2D1::RoundedRect(rowBg, 7.5f * s, 7.5f * s), hoverBr.Get());
                }

                std::wstring keyName = active ? (zh ? L"请按键…" : L"Press keys…") : label(cmd->id, zh);
                if (keyName.empty()) keyName = L"—";
                const float measuredKeyW = measureWidth(keyName, keyFmt.Get());
                const float capW = std::clamp(measuredKeyW + 18.f * s, 42.f * s, 142.f * s);
                const D2D1_RECT_F capRc = D2D1::RectF(
                    rowBg.right - 6.f * s - capW, rowBg.top + 4.f * s,
                    rowBg.right - 6.f * s, rowBg.bottom - 4.f * s);

                if (active) {
                    FloatingGlassBar::drawButtonPill(rt.Get(), capRc, 6.5f * s, false, false, false, true, 1.0f, isDark);
                } else {
                    if (segActiveSh) {
                        rt->FillRoundedRectangle(
                            D2D1::RoundedRect(D2D1::RectF(capRc.left, capRc.top + 0.8f * s,
                                                          capRc.right, capRc.bottom + 1.0f * s),
                                              6.5f * s, 6.5f * s),
                            segActiveSh.Get());
                    }
                    if (keycapBg) rt->FillRoundedRectangle(D2D1::RoundedRect(capRc, 6.5f * s, 6.5f * s), keycapBg.Get());
                    if (keycapRim) rt->DrawRoundedRectangle(D2D1::RoundedRect(capRc, 6.5f * s, 6.5f * s), keycapRim.Get(), 0.85f * s);
                }
                if (keyFmt) {
                    rt->DrawTextW(keyName.c_str(), static_cast<UINT32>(keyName.size()), keyFmt.Get(),
                                  capRc, active ? onAccentBr.Get() : primaryBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
                const std::wstring titleStr = cmd->title(zh);
                if (bodyFmt && primaryBr) {
                    rt->DrawTextW(titleStr.c_str(), static_cast<UINT32>(titleStr.size()), bodyFmt.Get(),
                                  D2D1::RectF(rowBg.left + 9.f * s, rowBg.top, capRc.left - 6.f * s, rowBg.bottom),
                                  primaryBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
            }

            // 6. 底部分隔线、状态提示与现代分页微按钮
            const float footerSepY = std::floor(float(px(height() - 44))) + 0.5f;
            if (dividerBr) {
                rt->DrawLine(D2D1::Point2F(float(px(14)), footerSepY),
                             D2D1::Point2F(float(px(width - 14)), footerSepY), dividerBr.Get(), 1.0f);
            }
            if (pages() > 1) {
                const D2D1_RECT_F prevRc = toRectF(rect(Prev));
                const D2D1_RECT_F nextRc = toRectF(rect(Next));
                if (hover == Prev && hoverBr) rt->FillRoundedRectangle(D2D1::RoundedRect(prevRc, 6.5f * s, 6.5f * s), hoverBr.Get());
                if (hover == Next && hoverBr) rt->FillRoundedRectangle(D2D1::RoundedRect(nextRc, 6.5f * s, 6.5f * s), hoverBr.Get());
                if (centerFmt) {
                    rt->DrawTextW(L"‹", 1, centerFmt.Get(), prevRc, (page > 0 ? primaryBr : mutedBr).Get());
                    rt->DrawTextW(L"›", 1, centerFmt.Get(), nextRc, (page + 1 < pages() ? primaryBr : mutedBr).Get());
                    const std::wstring pageText = std::to_wstring(page + 1) + L" / " + std::to_wstring(pages());
                    rt->DrawTextW(pageText.c_str(), static_cast<UINT32>(pageText.size()), centerFmt.Get(),
                                  D2D1::RectF(prevRc.right, prevRc.top, nextRc.left, nextRc.bottom),
                                  mutedBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
            }
            const wchar_t* hint = listening
                ? (zh ? L"按下组合键 · 退格解绑 · Esc 取消" : L"Press keys · Backspace clears · Esc cancels")
                : pages() > 1
                    ? (zh ? L"点击一项修改 · 滚轮翻页" : L"Click to change · Scroll for more")
                    : (zh ? L"点击一项修改快捷键" : L"Click an action to change its shortcut");
            const std::wstring_view footerText = status.empty() ? std::wstring_view(hint) : std::wstring_view(status);
            const D2D1_RECT_F prevBox = toRectF(rect(Prev));
            if (hintFmt) {
                rt->DrawTextW(footerText.data(), static_cast<UINT32>(footerText.size()), hintFmt.Get(),
                              D2D1::RectF(float(px(16)), prevBox.top,
                                          pages() > 1 ? prevBox.left - 4.f * s : float(px(width - 16)), prevBox.bottom),
                              status.empty() ? mutedBr.Get() : accentBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }

            (void)rt->EndDraw();
            GdiFlush();
        }

        BitBlt(dc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
        SelectObject(mem, oldBmp);
        DeleteObject(dib);
        DeleteDC(mem);
    }
};
LRESULT CALLBACK proc(HWND hwnd,UINT msg,WPARAM wp,LPARAM lp) {
    auto* e = reinterpret_cast<Editor*>(GetWindowLongPtrW(hwnd,GWLP_USERDATA));
    if (!e) return DefWindowProcW(hwnd,msg,wp,lp);
    switch(msg) {
    case kCapturePaletteReady: break;
    case WM_SETFOCUS: e->ime.sync(hwnd,false); return 0;
    case WM_SHOWWINDOW:
        if (!wp && lp==SW_PARENTCLOSING) PostMessageW(hwnd,WM_CLOSE,0,0);
        return DefWindowProcW(hwnd,msg,wp,lp);
    case WM_ERASEBKGND: return 1;
    case WM_PAINT: {
        PAINTSTRUCT ps{};
        auto dc=BeginPaint(hwnd,&ps); e->paint(dc); EndPaint(hwnd,&ps); return 0;
    }
    case WM_MOUSEMOVE: {
        int hit=e->hitTest({GET_X_LPARAM(lp),GET_Y_LPARAM(lp)});
        SetCursor(LoadCursorW(nullptr,hit==None?IDC_ARROW:IDC_HAND));
        if (hit==e->hover) return 0;
        e->hover=hit; break;
    }
    case WM_LBUTTONDOWN: e->click(e->hitTest({GET_X_LPARAM(lp),GET_Y_LPARAM(lp)})); break;
    case WM_MBUTTONDOWN:
        if (e->listening) { e->mouseKey("MouseMiddle"); break; }
        return 0;
    case WM_XBUTTONDOWN:
        if (e->listening) {
            const WORD xBtn = GET_XBUTTON_WPARAM(wp);
            e->mouseKey(xBtn == XBUTTON2 ? "MouseX2" : "MouseX1");
            break;
        }
        return 0;
    case WM_MOUSEWHEEL: e->click(GET_WHEEL_DELTA_WPARAM(wp)>0?Prev:Next); break;
    case WM_KEYDOWN: case WM_SYSKEYDOWN:
        if (!(lp & (1LL<<30))) e->key(core::WindowImeGuard::resolveShortcutVirtualKey(hwnd,wp,lp,false));
        break;
    case WM_ACTIVATE:
        if(LOWORD(wp)==WA_INACTIVE) PostMessageW(hwnd,WM_CLOSE,0,0);
        return 0;
    case WM_NCDESTROY: {
        SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);
        popup=nullptr;
        e->listen(nullptr);
        if (IsWindowVisible(e->owner)) {
            if (e->recapture && GetForegroundWindow()==e->owner) SetCapture(e->owner);
            if (e->closed) e->closed();
            InvalidateRect(e->owner,nullptr,FALSE);
            ShortcutHintOverlay::instance().refreshBindings();
        }
        delete e;
        return DefWindowProcW(hwnd,msg,wp,lp);
    }
    default: return DefWindowProcW(hwnd,msg,wp,lp);
    }
    InvalidateRect(hwnd,nullptr,FALSE);
    return 0;
}
}
bool editing(){return popup!=nullptr;}
void open(HWND owner,Scope scope,RECT anchor,std::function<void()> closed){
    if(popup || !IsWindow(owner)) return;
    WNDCLASSW wc{};
    wc.lpfnWndProc=proc; wc.hInstance=GetModuleHandleW(nullptr);
    wc.lpszClassName=kClass; wc.hCursor=LoadCursorW(nullptr,IDC_ARROW);
    RegisterClassW(&wc);
    auto mon=MonitorFromRect(&anchor,MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{sizeof(mi)};
    if(!GetMonitorInfoW(mon,&mi)) return;
    const RECT area=mi.rcWork;
    auto e=std::make_unique<Editor>();
    e->owner=owner;
    e->scale=core::WinUtils::getUiScaleForMonitor(mon);
    const int width=static_cast<int>((area.right-area.left-16)/e->scale);
    e->columns=width>=572?2:1;
    e->width=(std::min)(width,e->columns==2?584:360);
    e->maxRows=std::clamp((static_cast<int>((area.bottom-area.top-16)/e->scale)-134)/37,2,8);
    e->work=area;
    e->anchor=anchor;
    e->select(scope);
    e->closed=std::move(closed);
    HWND hwnd=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_TOPMOST,kClass,L"Shortcuts",WS_POPUP,
        0,0,1,1,owner,nullptr,wc.hInstance,nullptr);
    if (!hwnd) return;
    if(scope==Scope::Shot) (void)markCaptureToolbarShortcutsHintSeen();
    e->hwnd=popup=hwnd;
    e->recapture=GetCapture()==owner;
    if(e->recapture) ReleaseCapture();
    core::WinUtils::applyCaptureExclusionIfSafe(hwnd,true);
    e->resize();
    SetWindowLongPtrW(hwnd,GWLP_USERDATA,reinterpret_cast<LONG_PTR>(e.release()));
    ShowWindow(hwnd,SW_SHOW);
    SetForegroundWindow(hwnd);
    SetFocus(hwnd);
}
} // namespace tools3000::capture::bindings
