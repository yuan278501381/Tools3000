#include "capture/CaptureBindings.h"
#include "capture/CaptureDisplayPalette.h"
#include "capture/CaptureToolbarConfig.h"
#include "capture/ShortcutHintOverlay.h"
#include "core/utils/WindowImeGuard.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/WinUtils.h"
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
        auto region=CreateRoundRectRgn(0,0,w+1,h+1,px(22),px(22));
        if(region && !SetWindowRgn(hwnd,region,TRUE)) DeleteObject(region);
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
        RECT bounds{}; GetClientRect(hwnd,&bounds);
        CapturePaletteScope current(palette.forRect(hwnd,{0,0,float(bounds.right),float(bounds.bottom)}));
        const auto pal = FloatingGlassBar::resolveThemePalette();
        auto color = [](D2D1_COLOR_F c) { return RGB(std::lround(c.r*255),std::lround(c.g*255),std::lround(c.b*255)); };
        const auto accent = color(pal.accent);
        const auto paper = color(pal.panelBg);
        const auto ink = color(pal.primaryText);
        const auto muted = color(pal.secondaryText);
        const auto soft = pal.isDark ? RGB(52,56,69) : RGB(231,234,243);
        const auto tile = pal.isDark ? RGB(66,70,82) : RGB(255,255,255);
        HDC mem = CreateCompatibleDC(dc);
        HBITMAP bitmap = CreateCompatibleBitmap(dc,bounds.right,bounds.bottom);
        auto old = SelectObject(mem,bitmap);
        auto brush = SelectObject(mem,GetStockObject(DC_BRUSH));
        auto pen = SelectObject(mem,GetStockObject(NULL_PEN));
        SetBkMode(mem,TRANSPARENT);
        auto font = [&](int size,int weight){return CreateFontW(-px(size),0,0,0,weight,0,0,0,DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,CLIP_DEFAULT_PRECIS,CLEARTYPE_QUALITY,DEFAULT_PITCH,L"Microsoft YaHei UI");};
        auto normal=font(13,FW_NORMAL), strong=font(14,FW_SEMIBOLD), keyFont=font(12,FW_NORMAL);
        auto prior = SelectObject(mem,normal);
        auto fill = [&](RECT r,COLORREF c,int radius=7){
            SetDCBrushColor(mem,c);
            RoundRect(mem,r.left,r.top,r.right+1,r.bottom+1,px(radius*2),px(radius*2));
        };
        auto text = [&](RECT r,std::wstring_view value,COLORREF color,HFONT f,UINT align=DT_CENTER){
            SelectObject(mem,f);
            SetTextColor(mem,color);
            DrawTextW(mem,value.data(),static_cast<int>(value.size()),&r,align|DT_SINGLELINE|DT_VCENTER|DT_END_ELLIPSIS|DT_NOPREFIX);
        };
        fill(bounds,paper,0);
        text({px(19),px(8),px(width-158),px(38)},zh?L"编辑快捷键":L"Shortcuts",ink,strong,DT_LEFT);
        for (int i : {Close,Restore,Prev,Next})
            if (hover==i) fill(rect(i),soft);
        text(rect(Close),L"×",ink,strong);
        text(rect(Restore),zh?L"恢复此项":L"Reset key",muted,normal);
        const wchar_t* cn[]={L"截图标注",L"多区拼图",L"长截图",L"录屏"};
        const wchar_t* en[]={L"Capture",L"Collage",L"Scroll",L"Record"};
        for(int i=0;i<FirstRow;++i){
            bool active=i==static_cast<int>(scope);
            if (active || hover==i) fill(rect(i),active?tile:soft);
            text(rect(i),zh?cn[i]:en[i],active?ink:muted,normal);
            if(active){ auto r=rect(i); r.top=r.bottom-px(2); InflateRect(&r,-px(19),0); fill(r,accent,1); }
        }
        for(int i=FirstRow; auto* cmd=item(i); ++i) {
            auto r=rect(i);
            bool active=cmd==listening;
            if (hover==i || focus==i) fill(r,soft);
            auto keyName = active ? (zh?L"请按键…":L"Press keys…") : label(cmd->id,zh);
            if(keyName.empty()) keyName=L"—";
            SelectObject(mem,keyFont);
            SIZE extent{}; GetTextExtentPoint32W(mem,keyName.data(),static_cast<int>(keyName.size()),&extent);
            RECT cap=r; cap.right-=px(7); cap.left=cap.right-std::clamp<LONG>(extent.cx+px(16),px(40),px(139));
            InflateRect(&cap,0,-px(5));
            fill(cap,active?accent:tile,6);
            text(cap,keyName,active?color(pal.onAccent):ink,keyFont);
            r.left+=px(8); r.right=cap.left-px(4);
            text(r,cmd->title(zh),ink,normal,DT_LEFT);
        }
        if(pages()>1){
            text(rect(Prev),L"‹",page?ink:muted,strong);
            text(rect(Next),L"›",page+1<pages()?ink:muted,strong);
            text({rect(Prev).right,rect(Prev).top,rect(Next).left,rect(Next).bottom},
                std::to_wstring(page+1)+L"/"+std::to_wstring(pages()),muted,keyFont);
        }
        const wchar_t* hint=listening ? (zh?L"按下组合键 · 退格解绑 · Esc 取消":L"Press keys · Backspace clears · Esc cancels")
            : pages()>1 ? (zh?L"点击一项修改 · 滚轮翻页":L"Click to change · Scroll for more")
            : (zh?L"点击一项修改快捷键":L"Click an action to change its shortcut");
        text({px(19),rect(Prev).top,pages()>1?rect(Prev).left:px(width-16),rect(Prev).bottom},
            status.empty()?std::wstring_view(hint):std::wstring_view(status),muted,keyFont,DT_LEFT);
        BitBlt(dc,0,0,bounds.right,bounds.bottom,mem,0,0,SRCCOPY);
        SelectObject(mem,prior); SelectObject(mem,pen); SelectObject(mem,brush); SelectObject(mem,old);
        DeleteObject(normal); DeleteObject(strong); DeleteObject(keyFont); DeleteObject(bitmap); DeleteDC(mem);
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
