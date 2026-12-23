<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Bộ công cụ năng suất desktop tất-cả-trong-một gọn nhẹ, 100% thuần nguyên bản cho Windows — xây dựng trên C++20 & Rust (GPUI 0.3 / Slint / Direct2D), không Electron và không WebView2**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · [Español](README.es.md)<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · [Türkçe](README.tr.md) · **Tiếng Việt** · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#tải-xuống-và-cài-đặt)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#tải-xuống-và-cài-đặt)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[Trang chủ chính thức](https://tools3000.org/?lang=vi)** · **[So sánh & Benchmark](https://tools3000.org/compare.html?lang=vi)** · **[Tải bản mới nhất](#tải-xuống-và-cài-đặt)** · **[Danh mục đầy đủ (28 công cụ & 15 demo)](../FEATURES.md)** · **[Câu hỏi thường gặp FAQ](#câu-hỏi-thường-gặp-faq)** · [Quyền riêng tư](../PRIVACY.md) · [Hướng dẫn phát triển](../DEVELOPER.md)

</div>

<br />

Tools3000 hợp nhất **tìm kiếm tức thì trên NTFS và chia sẻ SMB/NAS/UNC & điểm gắn kết cho tệp, ứng dụng, lệnh, dấu trang, tìm kiếm Web và Trung tâm Khởi chạy Nhanh (cùng Directory Opus 13 Everything IPC, gõ-để-tìm trong Explorer, CLI & AI MCP cục bộ), tìm kiếm toàn văn tài liệu, xem nhanh QuickLook nguyên bản (Explorer / DOpus 13 / 360 Desktop), lịch sử bảng nhớ tạm bền vững kèm Thùng rác, To Do nguyên bản có lập kế hoạch AI, Trình dịch độc lập đa động cơ, Luồng Hành động 2.0 & Siêu Bảng theo ứng dụng (thả chuột sau chọn vùng kích hoạt tức thì & kích hoạt trong suốt `Alt + Kéo Chuột Trái`), Mở rộng Văn bản hỗ trợ ký tự đại diện/regex & chạy kịch bản, Quản lý Cửa sổ tùy chọn (SnapZones / Không gian làm việc / Fluent Alt+Tab), Ánh xạ Chuột & Bàn phím (nhóm nhiều ứng dụng & `F13–F24`), nhảy nhanh hộp thoại Tệp (bao gồm WPS), Mở khóa Tệp không thường trú, Chụp Cuộn Trang 2.0 (lùi lại bù khung hai chiều/đa hướng) & Bàn Ghép Ảnh, chú thích chính xác & ghim 120Hz (phát GIF & chú thích lại ngay tại chỗ), OCR ngoại tuyến 50 ngôn ngữ & dịch 1:1 tại chỗ, Studio quay màn hình tự động thu phóng, cử chỉ chuột/lắc nút toàn cục & Góc Nóng 8 vùng đa màn hình, cùng trình xem ảnh Picasa Rust `<2 MB` độc lập tùy chọn** vào một bộ công cụ nguyên bản đồng nhất cho Windows. Xây dựng 100% nguyên bản trên **C++20 + Rust (GPUI 0.3 / Slint / Direct2D)** với **không Electron và không gánh nặng runtime WebView2**, lưu trữ UI đặc quyền tối thiểu Medium-IL, cách ly sự cố Shell/COM ngoài tiến trình, tự phục hồi ghim/Studio sau sự cố, Chế độ Di động thực thụ không rò rỉ, giao diện 16 ngôn ngữ (gồm tiếng Ả Rập RTL) và hỗ trợ đầy đủ `x64` / `ARM64` lẫn Windows Server đa phiên.

> **Cài đặt nhanh** — Tải **[Trình cài đặt `.exe` / Bản di động `.zip` (Bản mới nhất)](https://github.com/yuan278501381/Tools3000/releases/latest)** hoặc cài qua **Scoop** (tệp kê khai `winget install Yy1.Tools3000` nằm trong [`packaging/winget/`](../../packaging/winget/)):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Tổng quan nhanh

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Tổng quan năng lực cốt lõi của Tools3000" width="100%" />
</p>

## Điểm nổi bật & Minh họa trực tiếp

| Lĩnh vực | Năng lực thuần nguyên bản đi kèm (Mọi mô-đun bật/tắt độc lập) |
| :--- | :--- |
| **Tìm kiếm & Xem trước** | `Alt + Space` / `Win + S` tìm kiếm cấp độ Everything trên NTFS + **SMB/NAS/UNC & điểm gắn kết**, **Directory Opus 13 IPC**, Trung tâm Khởi chạy Nhanh, gõ-để-tìm trong Explorer, quét toàn văn `content:` bằng Rust SIMD, dấu trang ngoại tuyến kèm Favicon thật, QuickLook GPUI nguyên bản bằng `Space` (Explorer / DOpus 13 / 360 Desktop), nhảy nhanh hộp thoại `Ctrl + G` (gồm WPS) & CLI AI MCP cục bộ 350 KB |
| **Chụp, Ghim & Studio** | `F1` chú thích bắt dính thông minh (Mũi tên nhọn đặc & rỗng, Tẩy thông minh, Khung làm đẹp đường mảnh/viền xé, UI kính mờ), **Chụp Cuộn Trang 2.0** (dọc/ngang/đa hướng lùi lại bù khung + ra-đa khung nhìn) & **Bàn Ghép Ảnh**, `F3` ghim 120Hz không viền/phân nhóm (chú thích lại tại chỗ, `Alt+Cuộn` phóng 1%, phát GIF, khôi phục sau sự cố & thùng rác `Shift+F3`), Studio tự động thu phóng không hình mờ (MP4 / GIF / WebP) |
| **OCR & Dịch thuật** | OCR ngoại tuyến cục bộ PP-OCRv6 50 ngôn ngữ (tự hạ cấp GPU chậm, bảng Markdown/CSV, dịch 1 nhấp trong khung văn bản & tùy chọn Vision OCR đa phương thức), dịch ảnh chụp màn hình 1:1 tại chỗ sạch sẽ, cùng Trình dịch GPUI độc lập đa động cơ (`Alt + Shift + T`: Claude / BYOK / Ollama / Bảng thuật ngữ / Anki) |
| **Luồng, Bảng nhớ tạm & Nhập liệu** | **Luồng Hành động 2.0** & **Siêu Bảng theo ứng dụng** (thả chuột sau chọn vùng kích hoạt tức thì, kích hoạt trong suốt `Alt + Kéo Chuột Trái` & hộp thử trực tiếp), `Alt + V` / `Win + V` bảng nhớ tạm Rust 5.000 mục (Thùng rác & mật độ theo danh mục), To Do nguyên bản (`Alt + Shift + D`, lập kế hoạch AI & đồng bộ MS To Do), **Mở rộng Văn bản** (15 macro, ký tự đại diện/regex & chạy kịch bản), cử chỉ chuột/lắc nút toàn cục, **Góc Nóng 8 vùng**, **Ánh xạ Chuột & Bàn phím** (nhóm nhiều ứng dụng & `F13–F24`) |
| **Cửa sổ, Độ bền & Xem ảnh** | Quản lý Cửa sổ tùy chọn Rust + Slint (SnapZones + đổi bố cục bằng con lăn, Không gian làm việc đã xác minh, Fluent `Alt+Tab` / ``Alt+` `` — 0 RAM khi tắt), **UI Medium-IL + cách ly Shell/COM ngoài tiến trình + Chế độ Di động thực thụ**, Mở khóa Tệp không thường trú, phóng to thuyết trình 2.2x `Nhấn đúp Ctrl` & Keycast, Trình xem ảnh Picasa Rust `<2 MB` độc lập (hỗ trợ in nguyên bản) |

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Tìm kiếm tức thì và xem nhanh QuickLook bằng phím Space" width="100%" /><br />
      <sub><b>Tìm kiếm tức thì &amp; QuickLook nguyên bản</b> · Tệp, ứng dụng, dấu trang ngoại tuyến &amp; Tìm kiếm Web</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="OCR ngoại tuyến 50 ngôn ngữ và Live Text" width="100%" /><br />
      <sub><b>OCR ngoại tuyến 50 ngôn ngữ &amp; Live Text</b> · Chọn, chú thích, bảng CSV &amp; Vision OCR</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Dịch 1:1 tại chỗ sạch sẽ trên ảnh chụp màn hình" width="100%" /><br />
      <sub><b>Dịch 1:1 tại chỗ &amp; Đa động cơ</b> · Lớp phủ bảo vệ mã nguồn + cửa sổ GPUI độc lập</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Quay màn hình và Studio tự động thu phóng" width="100%" /><br />
      <sub><b>Quay màn hình &amp; Studio tự động thu phóng</b> · Thu phóng lò xo bám điểm, MP4, GIF gọn nhẹ &amp; WebP</sub>
    </td>
  </tr>
</table>

> **Khám phá toàn bộ bộ sưu tập**: Xem **đủ 15 demo động trực tiếp, chi tiết 17 mô-đun, phím tắt mặc định, đường dẫn dữ liệu cục bộ và ma trận thay thế chi tiết 28 tính năng** tại **[docs/FEATURES.md](../FEATURES.md)**.

<details>
<summary><b>Tóm tắt nhanh: 10 tiện ích kinh điển được thay thế &amp; Ranh giới trung thực</b> (Ma trận đầy đủ 28 mục trong docs/FEATURES.md)</summary>
<br />

| Tiện ích kinh điển | Được Tools3000 bao phủ (GPL-3.0) | Khi nào nên giữ công cụ chuyên dụng |
| :--- | :--- | :--- |
| **Everything** | `Alt+Space` / `Win+S` lập chỉ mục NTFS MFT/USN + **SMB/NAS/UNC & điểm gắn kết**, **Directory Opus 13 IPC**, tìm phiên âm, `bm:`, `content:` & MCP 350 KB (`DEMAND_START`) | Máy chủ LAN HTTP/ETP, danh sách tệp EFU hoặc lập chỉ mục trước EXIF/mã băm |
| **Ditto / Win+V** | `Alt+V` / `Win+V` lịch sử Rust 5.000 mục, **hoàn tác qua Thùng rác**, dán gộp, nhóm, mật độ theo danh mục & dán khi đổi tên không mất tiêu điểm | Đồng bộ LAN P2P Friends hoặc hook ChaiScript |
| **Snipaste / PixPin** | `F1` chú thích (Khung làm đẹp đường mảnh/viền xé), **Chụp Cuộn Trang 2.0 (lùi bù đa hướng)**, **Bàn Ghép Ảnh**, `F3` ghim 120Hz không viền/phân nhóm (sửa lại tại chỗ, GIF, khôi phục sự cố), OCR 50 ngôn ngữ & dịch 1:1 | Tương đương macOS/Linux, OCR sang Word/LaTeX hoặc chuỗi chụp CLI tùy chỉnh |
| **WGestures / StrokesPlus** | Kéo chuột phải, **chụp khung bao quanh cử chỉ** & cử chỉ lắc 3 vị trí, bỏ qua 0ms cho 33 app CAD/3D, **Góc Nóng 8 vùng**, cuộn cạnh màn hình & Lua `t3k.*` | Cạnh ma sát đa phương thức va chạm/vẽ |
| **ShareX / FocuSee** | Quay màn hình không hình mờ, Keycast & Studio tự động thu phóng liền mạch có **khôi phục sự cố** (MP4 / GIF / WebP) | 80+ dịch vụ tự tải lên, cắt nền webcam PiP AI/máy nhắc chữ hoặc liên kết video đám mây |
| **Picasa / FastStone** | Trình xem độc lập Rust+D2D `<2 MB` tùy chọn (41 định dạng, 4K HiDPI, **in nguyên bản**, OCR `Ctrl+Shift+O`) | Quản lý thư viện album đầy đủ, nhận diện khuôn mặt hoặc chỉnh sửa RAW hàng loạt |
| **Listary / File Locksmith** | `Ctrl+G` / `Ctrl+Shift+G` nhảy trong Mở/Lưu, **WPS** & WinRAR, **gõ-để-tìm trong Explorer** & Trung tâm Khởi chạy Nhanh; Mở khóa Tệp 0 RAM | Hệ sinh thái plugin ngoài đầy đủ của Listary hoặc phân tích handle ở trình điều khiển nhân |
| **Espanso / AHK Snippets** | Mở rộng Văn bản GUI trực quan (15 macro, **kích hoạt ký tự đại diện/regex & thực thi stdout kịch bản**, khớp dấu câu CJK, bỏ qua trình quản lý mật khẩu) | Biểu mẫu YAML tương tác hoặc đồng bộ cấu hình chéo Linux/macOS |
| **PowerToys (Cửa sổ/Peek)** | SnapZones Rust+Slint tùy chọn (đổi bằng con lăn), Không gian làm việc đã xác minh, Fluent `Alt+Tab` & GPUI QuickLook (**Explorer / DOpus 13 / 360 Desktop**) | Công cụ vận hành ngách PowerToys (MWB, Hosts/Env) hoặc trình quản lý lát gạch kiểu i3 |
| **AutoHotkey / CapsLock+** | **Ánh xạ Chuột & Bàn phím** trực quan tùy chọn (**nhóm nhiều ứng dụng**, `F13–F24`, phím dẫn `Caps+IJKL`) & **luồng một chạm `Alt+Kéo`** (0 hook khi tắt) | Ngôn ngữ macro lập trình đầy đủ hoặc ánh xạ firmware QMK/VIA |

</details>

---

## Đánh giá thực tế

Một vi nhân nguyên bản C++20 + Rust so với 8 tiện ích rời — đo qua **40 lượt chạy phần cứng độc lập trên Windows 11** với **3,08 triệu tệp NTFS thực tế**, công bố đầy đủ Private WS, Private Commit và GPU VRAM:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

> **Ghi chú kiến trúc thuần nguyên bản v1.7.0**: 40 lượt đo độc lập phía trên được giữ nguyên từ cuộc kiểm thử phần cứng **v1.5.7 / v1.6.x** (khi Tools3000 vẫn dùng host WebView2 được quản lý) — chúng tôi không bao giờ bịa đặt con số chưa đo. Từ **v1.7.0**, toàn bộ runtime WebView2 / Edge đã bị gỡ bỏ vật lý để chuyển sang **Rust GPUI 0.3 + Slint + Direct2D** thuần nguyên bản, xóa sổ hoàn toàn mức ~312 MB commit WebView2 ẩn trước đây và 155 giây chờ thu hồi. Khám phá tương tác tại **[tools3000.org/compare.html](https://tools3000.org/compare.html?lang=vi)** hoặc kiểm tra **[Báo cáo phần cứng đầy đủ 40 lượt chạy](../BENCHMARK_AND_COMPARISON.md)**.

---

## Tải xuống và Cài đặt

- **Scoop (Khuyến nghị — chế độ di động thực thụ, lưu giữ thiết lập trong `data/` qua các lần nâng cấp)**:
  ```powershell
  scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
  ```
- **WinGet**: Tệp kê khai chính thức `Yy1.Tools3000` nằm tại [`packaging/winget/`](../../packaging/winget/) (kiểm tra bằng `winget validate` mỗi bản phát hành; sau khi hợp nhất vào `microsoft/winget-pkgs`, chạy `winget install Yy1.Tools3000`).
- **GitHub Releases ([Bản ổn định mới nhất](https://github.com/yuan278501381/Tools3000/releases/latest))**:
  - `Tools3000-vX.Y.Z-Setup.exe` — Trình cài đặt chuẩn có chọn thành phần, tự khởi động và nâng cấp mượt mà (tự động dọn tệp WebView2 cũ).
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — Gói di động giải nén là chạy, lưu toàn bộ dữ liệu trong `data/`, hỗ trợ cập nhật nóng trong ứng dụng qua `Cài đặt -> Giới thiệu`.
  - `SHA256SUMS.txt` — Mã kiểm tra mật mã cho từng tệp phát hành.
  - **Kênh Pre-release / Beta**: Bản thử nghiệm sớm được phát hành qua GitHub Pre-releases (`vX.Y.Z-beta.N`) và có thể bật tùy chọn trong `Cài đặt -> Giới thiệu -> Kênh cập nhật` mà không ảnh hưởng người dùng bản ổn định.

> **Yêu cầu hệ thống**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025; hỗ trợ mã nguồn gốc cho `x64` & `ARM64` (GitHub Releases phân phối sẵn bản `x64`; thiết bị ARM64 có thể biên dịch nguyên bản qua [Hướng dẫn phát triển](../DEVELOPER.md) hoặc chạy `x64`). **100% thuần nguyên bản C++20 + Rust (GPUI 0.3 / Slint / Direct2D) — không cần Electron và không cần runtime WebView2.** Tích hợp sẵn 16 ngôn ngữ giao diện (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`, `de-DE`, `fr-FR`, `pl-PL`, `tr-TR`, `vi-VN`, `it-IT`, `id-ID`, `ar-SA`) tự khớp với ngôn ngữ Windows.

### Xác minh bảo mật và Độ tin cậy

Chính sách kiểm toán đầy đủ tại **[SECURITY.md](../../.github/SECURITY.md)**:

1. **Kênh chính thức & SHA-256**: Chỉ tải từ **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/?lang=vi)** hoặc **Scoop**, và đối chiếu bằng `Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256` với `SHA256SUMS.txt`.
2. **VirusTotal & SPDX SBOM**: Mã SHA-256 của từng tệp có thể kiểm tra công khai trên **[VirusTotal](https://www.virustotal.com/)**, và mỗi bản phát hành đều kèm `SBOM.spdx.json` cùng `THIRD_PARTY_NOTICES.txt`.
3. **Chính sách ký mã (SignPath Foundation)**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**. Các bản phát hành có chữ ký công khai được biên dịch minh bạch trên runner GitHub-hosted Actions ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)); Committers, Reviewers & Approvers: [Yy1 (@yuan278501381)](https://github.com/yuan278501381). Khi bản mới đang tích lũy uy tín SmartScreen, hãy kiểm tra `SHA256SUMS.txt` rồi nhấn **More info -> Run anyway**, hoặc tự biên dịch từ mã nguồn.
4. **Chính sách chống bình luận mã độc**: Người duy trì dự án sẽ **không bao giờ** yêu cầu bạn trong Issues hay Discussions nhấn `Win+R` hoặc chạy lệnh PowerShell một dòng từ bên ngoài (`irm ... | iex`). Mọi bình luận như vậy là spam mã độc tự động — tuyệt đối không chạy và hãy báo cáo ngay.

---

## Câu hỏi thường gặp (FAQ)

### 1. Tích hợp nhiều tính năng như vậy có làm chậm lẫn nhau, ngốn RAM hay làm sập cả ứng dụng cùng lúc không?
Không. Tools3000 được thiết kế xoay quanh **cách ly mô-đun nghiêm ngặt và không tải nền khi nhàn rỗi**:
- **Tắt nghĩa là 0 chi phí**: Mọi mô-đun đều có công tắc riêng. Mô-đun tắt tạo **0 tiến trình, 0 hook và 0 MB RAM** (ví dụ: Quản lý Cửa sổ / `Tools3000_WindowKit.exe` mặc định tắt hoàn toàn với 0 tiến trình cho đến khi bạn chủ động bật).
- **Cách ly tiến trình, khoanh vùng sự cố & phục hồi WAL**: Các phân hệ nặng hoặc rủi ro cao được tách vật lý khỏi vi nhân lõi `Tools3000.exe` — bề mặt UI chạy trong tiến trình đặc quyền tối thiểu Medium-IL `Tools3000_GpuiHost.exe` (giữ nguyên kéo-thả toàn cục ngay cả khi lõi chạy quyền quản trị), quản lý cửa sổ trong `Tools3000_WindowKit.exe`, lập chỉ mục NTFS/SMB trong `Tools3000_Service.exe`, còn các lời gọi Shell/COM bên thứ ba rủi ro cao cùng tác vụ OCR / quay màn hình / mã hóa chạy trong các worker ngắn hạn cách ly (0 MB khi nghỉ) không bao giờ có thể làm treo hay sập ứng dụng lõi. Ghim desktop và Studio quay màn hình lưu ảnh chụp khôi phục sự cố để giữ lại công việc khi thoát đột ngột.
- **Thuần nguyên bản không WebView2, cập nhật ký Ed25519 & thu hồi đường lạnh**: Từ v1.7.0 không còn Electron hay WebView2; cập nhật trong ứng dụng xác minh chữ ký bảng kê Ed25519 chính thức, chế độ di động giữ 100% không rò rỉ trong `data/`, và cơ chế `trimWorkingSet` trên đường lạnh trả lại bộ nhớ vật lý nhàn rỗi cho Windows sau khi hoàn tất tác vụ nặng.

### 2. Tại sao Tools3000 khuyến nghị chạy với quyền Quản trị viên? Có thể dùng không cần quyền quản trị không?
Có — hầu hết tính năng hằng ngày hoạt động tốt dưới quyền người dùng chuẩn. Quyền nâng cao chỉ cần cho hai ranh giới bảo mật cụ thể của Windows:
1. **Lập chỉ mục NTFS MFT / USN tức thì**: Đọc trực tiếp MFT cần quyền truy cập phân vùng nâng cao, vốn đã được Tools3000 tách vào dịch vụ Windows **`Tools3000_SearchService`** khởi chạy nghiêm ngặt theo nhu cầu (`DEMAND_START`) — không bao giờ tự chạy khi khởi động Windows mà chỉ chạy khi bạn chủ động gọi Tìm kiếm.
2. **Windows UIPI (Cách ly Đặc quyền Giao diện Người dùng)**: Windows chặn tiến trình thường gửi thao tác nhập liệu hoặc bắt cử chỉ/phím tắt trên cửa sổ có quyền quản trị (như Task Manager, terminal quản trị hoặc IDE quyền quản trị). Chạy với quyền quản trị giúp cử chỉ chuột, phím tắt toàn cục, ánh xạ bàn phím và Mở khóa Tệp hoạt động mượt mà trên cả cửa sổ nâng quyền. Khi không nâng quyền, mọi thứ khác vẫn hoạt động bình thường trừ thao tác trên cửa sổ quản trị.

### 3. Tools3000 có sửa cấu hình hệ thống Windows hay Registry không? Chính xác là chạm vào đâu?
Tools3000 tuân thủ chính sách không xâm lấn nghiêm ngặt: **không bao giờ ghi vào `C:\Windows\Fonts`, không bao giờ tiêm DLL vào `explorer.exe` và không bao giờ sửa Group Policy hay `hosts`**. **Bản ZIP Di động ghi 0 khóa vào `HKLM`**.
- **Ghi ở cấp người dùng khi chạy (chỉ `HKCU`, tất cả đều tùy chọn và tự xóa khi tắt)**: tự khởi động tùy chọn `HKCU\...\Run`, menu chuột phải lệnh tĩnh thuần túy trong Explorer cho Mở khóa Tệp (`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`) và Ghim Ảnh Chuột Phải (`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`), cùng tùy chọn liên kết định dạng/tùy chỉnh cho Trình xem ảnh Picasa.
- **Chỉ Trình cài đặt chuẩn**: đăng ký siêu dữ liệu gỡ cài đặt chuẩn của Windows, dịch vụ theo nhu cầu `Tools3000_SearchService` (`DEMAND_START`) và Tác vụ lên lịch tự khởi động tùy chọn. Tắt tính năng hoặc gỡ cài đặt sẽ khôi phục và xóa sạch các mục này.

### 4. Làm thế nào để sao lưu hoặc chuyển toàn bộ cài đặt, cử chỉ, danh sách To Do và lịch sử bảng nhớ tạm sang máy mới?
Mở **`Cài đặt -> Hệ thống -> Chung -> Sao lưu & Đồng bộ`** để dùng định dạng sao lưu cấu hình hợp nhất **`.t3kpack` v2** (tương thích ngược với ảnh chụp `.t3kbak` cũ):
- **Chọn chi tiết từng mục**: Tự chọn mô-đun cần đưa vào (cấu hình chung, phím tắt, cử chỉ chuột & kịch bản Lua, Mở rộng Văn bản, danh sách To Do, bố cục/Không gian làm việc, v.v.) và lọc lịch sử bảng nhớ tạm bền vững theo **Văn bản / Màu sắc / Hình ảnh / Tệp**.
- **Đích linh hoạt & mã hóa đầu cuối E2E**: Xuất/nhập một tệp `.t3kpack` cục bộ duy nhất, đồng bộ qua thư mục đám mây cục bộ (OneDrive, Google Drive, Dropbox, iCloud, Nutstore), hoặc kết nối kho lưu trữ **WebDAV** hay **tương thích S3** của riêng bạn kèm mã hóa cục bộ đầu cuối **AES-256-GCM** tùy chọn. Thông tin đăng nhập được niêm phong bằng Windows DPAPI và trước mỗi lần khôi phục đều tự động lưu một ảnh chụp an toàn cục bộ.

### 5. Tools3000 thực hiện những yêu cầu mạng nào và có thể chạy ngoại tuyến 100% không?
Các năng lực cốt lõi (tìm tệp/nội dung, bảng nhớ tạm, To Do, OCR ngoại tuyến, chú thích, quay màn hình, cử chỉ, xem ảnh) chạy **100% ngoại tuyến, không tài khoản, không quảng cáo, không nhật ký IP và không ID/UUID thiết bị**. Không có bất kỳ tệp, bảng nhớ tạm, ảnh chụp màn hình hay phím gõ nào được tải lên. Kiểm tra cập nhật tùy chọn sử dụng cổng biên mã nguồn mở [`api.tools3000.org`](../../infra/update-worker/) với ba bộ đếm nguyên entropy thấp tách rời vật lý; bạn có thể xem trực tiếp nguyên văn yêu cầu và tắt bộ đếm ẩn danh bằng 1 nhấp trong **`Cài đặt -> Hệ thống -> Chung -> Quyền riêng tư & Minh bạch Dữ liệu`**, hoặc tắt tự động kiểm tra cập nhật để đạt 100% không lưu lượng mạng đi ra. Kiểm toán đầy đủ từng trường tại **[PRIVACY.md](../PRIVACY.md)**.

---

## Phản hồi, Câu chuyện & Tri ân Mã nguồn mở

<details>
<summary><b>Lý do tôi xây dựng Tools3000</b> — Thay thế khay hệ thống chật chội các công cụ rời bằng một bộ công cụ nguyên bản thống nhất</summary>
<br />
Sau mười năm gắn bó với Everything và xoay vòng qua Snipaste, FastStone, ShareX, Ditto, WGestures, AutoHotkey, PowerToys và Picasa, tôi mệt mỏi vì khay hệ thống bừa bộn, xung đột hook, trình xem ảnh quảng cáo và sự nặng nề của Electron. Được xây dựng từ đầu bằng C++20 + Rust và sử dụng hằng ngày cho chính công việc của mình, Tools3000 nay là tiện ích năng suất duy nhất còn lại trên khay hệ thống của tôi. Mọi báo lỗi và Pull Request (do người viết hay có AI hỗ trợ) đều luôn được chào đón.
</details>

- **Phản hồi & Đồng sáng tạo**: Nhấn **`Gửi phản hồi`** ở góc dưới bên trái Cài đặt để gửi qua hai kênh (**GitHub Issue** hoặc **Gửi nhanh không cần đăng nhập**) kèm 10 quy tắc tự động che thông tin nhạy cảm cục bộ và dán nhiều ảnh bằng `Ctrl+V`, hoặc mở **[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** / **[Discussion](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Ủng hộ & Tài trợ**: Tools3000 miễn phí 100%, mã nguồn mở GPL-3.0, không quảng cáo và ưu tiên ngoại tuyến. Nếu công cụ giúp bạn tiết kiệm thời gian mỗi ngày, bạn có thể tự nguyện hỗ trợ chi phí tên miền, hạ tầng và AI phát triển trên **[Afdian](https://ifdian.net/a/tools3000)** (hỗ trợ WeChat Pay, Alipay, thẻ quốc tế & PayPal).
- **Tri ân**: Free code signing provided by **[SignPath.io](https://signpath.io/)** / **[SignPath Foundation](https://signpath.org/)**. Xây dựng cùng **[GPUI](https://www.gpui.rs/)**, **[Slint](https://slint.dev/)**, **[FFmpeg](https://ffmpeg.org/)**, **[OpenCV](https://opencv.org/)**, **[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[Lucide Icons](https://lucide.dev/)**, **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**, **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)**, **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** và lấy cảm hứng từ **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)**.
- **Tài liệu & Giấy phép**: **[Đầy đủ tính năng](../FEATURES.md)** · **[Hướng dẫn phát triển](../DEVELOPER.md)** · **[Kiến trúc thuần nguyên bản](../ARCHITECTURE_V2_NATIVE.md)** · **[PRIVACY.md](../PRIVACY.md)** · **[SECURITY.md](../../.github/SECURITY.md)** · **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)** · Phát hành theo **[GNU GPL v3.0](../../LICENSE)** (kèm [Ngoại lệ liên kết hệ thống Windows](../../LICENSE-EXCEPTION.md)).

<p align="center">
  <a href="https://www.star-history.com/#yuan278501381/tools3000&Date">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date&theme=dark" />
      <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
      <img alt="Tools3000 Star History Chart" src="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" width="76%" />
    </picture>
  </a>
</p>

`Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors` · [@yuan278501381](https://github.com/yuan278501381)
