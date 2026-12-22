<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Bộ công cụ năng suất desktop tất-cả-trong-một, nguyên bản và siêu nhẹ cho Windows**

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

**[Trang chủ chính thức](https://tools3000.org/?lang=vi)** · **[So sánh & Benchmark](https://tools3000.org/compare.html?lang=vi)** · **[Tải phiên bản mới nhất](#tải-xuống-và-cài-đặt)** · [Tổng quan nhanh](#tổng-quan-nhanh) · [Minh họa tính năng](#minh-họa-tính-năng-trực-tiếp) · [Bảo mật & Độ tin cậy](#xác-minh-bảo-mật-và-độ-tin-cậy) · [Lý do xây dựng](#lý-do-tôi-xây-dựng-tools3000) · [Thay thế những gì](#công-cụ-mà-tools3000-thay-thế) · [Đóng góp](#phản-hồi-và-đồng-sáng-tạo) · [Hướng dẫn nhà phát triển](../DEVELOPER.md)

</div>

<br />

Tools3000 hợp nhất các công cụ thiết yếu hằng ngày vào một ứng dụng Windows nguyên bản duy nhất: **tìm kiếm tệp, ứng dụng, lệnh hệ thống và dấu trang trình duyệt kèm Favicon thật (hỗ trợ Live Watch, 3 mức RAM và CLI / MCP), tìm kiếm nội dung tài liệu, lịch sử Bảng nhớ tạm bền vững, Mở rộng văn bản nguyên bản, Quản lý cửa sổ nguyên bản (SnapZones, Không gian làm việc & Fluent Alt+Tab), Ánh xạ bàn phím, tìm kiếm nội tuyến trong hộp thoại Tệp, Mở khóa tệp đang bị chiếm, Chụp cuộn trang, chú thích chính xác, ghim ảnh desktop theo nhóm, giao diện 16 ngôn ngữ, OCR ngoại tuyến 50 ngôn ngữ & Dịch trực tiếp tại chỗ tỷ lệ 1:1 tùy chọn (trực tuyến hoặc BYOK / Ollama cục bộ), Quay màn hình kèm Studio tự động thu phóng (xuất MP4, GIF gọn nhẹ chuẩn Discord/Slack/GitHub và WebP động), Cử chỉ chuột toàn cục, sao lưu cấu hình mã hóa và trình xem ảnh Picasa viết bằng Rust**. Các tính năng cốt lõi chạy 100% cục bộ, tương thích hoàn toàn với thư mục cài đặt và tên người dùng Windows có dấu hoặc đa ngôn ngữ, giữ tiến trình chủ thường trú ở mức **2–6 MB** (toàn bộ cây tiến trình mặc định chỉ khoảng **~7.6 MB**, tùy chọn ngủ 0 MB khi dịch vụ tìm kiếm nhàn rỗi), hỗ trợ cả máy tính cá nhân (`x64` & `ARM64`) lẫn máy chủ Windows Server nhiều người dùng đồng thời.

> **Cài đặt nhanh** — Tải **[Trình cài đặt `.exe` / Bản di động `.zip` (Bản phát hành mới nhất)](https://github.com/yuan278501381/Tools3000/releases/latest)**, hoặc cài đặt qua **Scoop** (PR `winget install Yy1.Tools3000` `#487469` đang chờ hợp nhất):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Tổng quan nhanh

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Tổng quan 15 nhóm năng lực cốt lõi của Tools3000" width="100%" />
</p>

---

## Đánh giá hiệu năng thực tế

Một vi nhân nguyên bản C++20 + Rust đối đầu với 8 tiện ích rời rạc — đo đạc qua **40 lượt chạy phần cứng độc lập trên Windows 11** với **3,08 triệu tệp NTFS thực tế**, công bố đầy đủ Private WS, Private Commit và GPU VRAM:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 đối đầu 8 tiện ích rời rạc: Đo chuẩn bộ nhớ độc lập trên máy thật & Dòng thời gian trực tiếp" width="100%" />
</p>

> **Khám phá tương tác**: Mở **[So sánh toàn bộ 11 công cụ & Tính toán mức RAM (tools3000.org/compare.html)](https://tools3000.org/compare.html?lang=vi)**, chuyển thẳng tới **[Bảng so sánh đỉnh tải 8 nhóm tác vụ & Ma trận thay thế](#công-cụ-mà-tools3000-thay-thế)**, hoặc kiểm chứng **[Báo cáo phần cứng đầy đủ 40 lượt chạy](../BENCHMARK_AND_COMPARISON.md)**.

---

## Minh họa tính năng trực tiếp

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Tìm kiếm tức thì tính bằng mili-giây trên tệp, ứng dụng, lệnh và dấu trang kèm Favicon thật với xem nhanh Spacebar QuickLook" width="100%" /><br />
      <sub><b>Tìm kiếm tức thì &amp; Xem nhanh bằng Spacebar</b> · Biểu tượng ứng dụng gốc, Favicon dấu trang ngoại tuyến thật, Live Watch &amp; xem trước tệp nén/phông chữ</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="OCR ngoại tuyến 50 ngôn ngữ, chọn văn bản trực tiếp Live Text và chỉnh sửa tại chỗ" width="100%" /><br />
      <sub><b>OCR ngoại tuyến 50 ngôn ngữ &amp; Live Text</b> · Tự nhận diện EN/CJK/JA/KO/RU/ES/PT cục bộ; chọn, chú thích hoặc chỉnh sửa trực tiếp tại chỗ</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Dịch trực tiếp tại chỗ ảnh chụp màn hình tỷ lệ 1:1 sạch sẽ với bảo vệ mã nguồn" width="100%" /><br />
      <sub><b>Dịch trực tiếp tại chỗ tỷ lệ 1:1</b> · Hai kênh miễn phí không cần cấu hình + LLM BYOK, lớp phủ 1:1 gọn gàng, bảo vệ mã nguồn &amp; bật/tắt 0ms</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Quay màn hình và Studio tự động thu phóng" width="100%" /><br />
      <sub><b>Quay màn hình &amp; Studio tự động thu phóng</b> · Thu phóng bám theo con trỏ thông minh, xuất MP4, GIF gọn nhẹ chuẩn Discord/Slack/GitHub &amp; WebP động</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/clipboard_demo.webp" alt="Lịch sử Bảng nhớ tạm bền vững với kéo-thả để dán và dán gộp theo thứ tự Shift/Ctrl" width="100%" /><br />
      <sub><b>Lịch sử Bảng nhớ tạm bền vững (Alt + V)</b> · Lưu qua lần khởi động lại, biểu tượng ứng dụng có màu, kéo-thả dán đa năng cho trình duyệt/CLI &amp; dán gộp theo thứ tự</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/text_expander_demo.webp" alt="Mở rộng văn bản toàn hệ thống: bung đoạn mẫu tức thì, macro động và không làm nhiễu Bảng nhớ tạm" width="100%" /><br />
      <sub><b>Mở rộng văn bản nguyên bản</b> · Gõ <code>;date</code> hoặc <code>;sig</code> ở bất kỳ đâu để bung ngay kèm 15 macro động &amp; tự tạm dừng khi vào trình quản lý mật khẩu</sub>
    </td>
  </tr>
</table>

<details>
<summary><b>Xem thêm 9 bản minh họa trực tiếp khác</b> — Tìm kiếm nội tuyến trong hộp thoại Tệp, Mở khóa tệp đang bị chiếm, Chụp cuộn trang, Chú thích chính xác, Nhóm ghim 120Hz, Tìm kiếm toàn văn tài liệu &amp; Cử chỉ chuột toàn cục, Quản lý cửa sổ nguyên bản &amp; Ánh xạ bàn phím</summary>
<br />
<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/dialog_enhancer_demo.webp" alt="Trợ lý hộp thoại Tệp với tìm kiếm nội tuyến và nhảy thư mục kiểu Listary" width="100%" /><br />
      <sub><b>Trợ lý hộp thoại Tệp</b> · Tìm thư mục nội tuyến kiểu Listary ngay trong hộp thoại Windows &amp; Tools3000 mà không ghi đè tên tệp Lưu thành</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/file_locksmith_demo.webp" alt="Mở khóa tệp đang bị chiếm qua menu chuột phải 0 MB RAM và công tắc khay hệ thống" width="100%" /><br />
      <sub><b>Mở khóa tệp đang bị chiếm</b> · Chuột phải tốn 0 RAM, trang chọn chuyên biệt &amp; giải phóng khóa tệp chỉ với một cú nhấp</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/scroll_capture_demo.webp" alt="Chụp cuộn trang kèm xem trước trực tiếp và cắt đầu/đuôi không suy giảm chất lượng" width="100%" /><br />
      <sub><b>Chụp cuộn trang</b> · Tự động cuộn ghép liền mạch với xem trước cạnh bên trực tiếp và cắt bỏ đầu/đuôi không mất nét</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/capture_markup_demo.webp" alt="Chú thích Ảnh chụp màn hình chính xác và kính lúp nét đứt" width="100%" /><br />
      <sub><b>Chú thích Ảnh chụp màn hình chính xác</b> · Bắt dính phần tử thông minh, kính lúp quang học nét đứt, khảm che riêng tư &amp; vùng chụp lưu sẵn</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/pin_groups_demo.webp" alt="Ghim desktop phân nhóm với chuyển nhanh và xếp lát gắn cạnh" width="100%" /><br />
      <sub><b>Ghim Desktop &amp; Nhóm ghim</b> · Ghim luôn nổi trên cùng bằng F3 theo nhóm màu, nén RAM 4K không mất nét &amp; xếp lát một chạm</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/content_search_demo.webp" alt="Tìm kiếm toàn văn nội dung tài liệu kèm sao chép dòng một chạm" width="100%" /><br />
      <sub><b>Tìm kiếm nội dung tài liệu</b> · Tìm trực tiếp bên trong PDF, Word, Excel và mã nguồn với ngữ cảnh tô sáng</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/mouse_gesture_demo.webp" alt="Cử chỉ chuột toàn cục và cuộn chuột cạnh màn hình chỉnh âm lượng" width="68%" /><br />
      <sub><b>Cử chỉ chuột toàn cục</b> · Mặc định bật dừng-để-hủy, chuyển cửa sổ nhận biết hồ sơ, kích hoạt tức thì &amp; cuộn cạnh màn hình</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/window_manager_demo.webp" alt="Bộ Quản lý cửa sổ nguyên bản: xếp lát SnapZones, chụp khung đỏ Không gian làm việc và trình chuyển Fluent Alt+Tab" width="100%" /><br />
      <sub><b>Quản lý cửa sổ nguyên bản (Tùy chọn bật)</b> · SnapZones xếp lát từ tính 1:1, chụp Không gian làm việc khung đỏ 4px &amp; Fluent Alt+Tab / Alt+` (0 VRAM, 0 RAM khi tắt)</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/caps_layer_demo.webp" alt="Ánh xạ bàn phím hợp nhất đổi phím/Phím tắt, trình chạy CLI im lặng và điều hướng tầng CapsLock" width="100%" /><br />
      <sub><b>Ánh xạ bàn phím (Tùy chọn bật)</b> · Đổi phím/Phím tắt, khởi chạy CLI/ứng dụng im lặng &amp; phím dẫn CapsLock + IJKL theo từng ứng dụng (0 hook khi tắt)</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/picasa_viewer_demo.webp" alt="Trình xem ảnh độc lập &lt;2 MB (Bản tái tạo Picasa bằng Rust)" width="100%" /><br />
      <sub><b>Trình xem ảnh độc lập &lt;2 MB</b> · Trình xem Rust+D2D không phụ thuộc ngoài so với IrfanView/ImageGlass · Sắc nét 4K &amp; 41 định dạng (RAW/PSD/AVIF/SVG), không quảng cáo</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/presenter_zoom_demo.webp" alt="Thu phóng tương tác trực tiếp nhấn đúp Ctrl, đèn rọi và lớp hiển thị phím Direct2D" width="100%" /><br />
      <sub><b>Thu phóng thuyết trình &amp; Hiển thị phím (Nhấn đúp Ctrl)</b> · Thu phóng mượt 2.2x vẫn nhấp và gõ bình thường + đèn rọi &amp; hiển thị phím D2D an toàn cho PPT</sub>
    </td>
  </tr>
</table>
</details>

| Mô-đun | Trải nghiệm cốt lõi |
| :--- | :--- |
| **Tìm kiếm tệp tức thì** | `Alt + Space` tìm hàng triệu tệp trong vài mili-giây cùng ứng dụng desktop/UWP (`app:`), 37 công cụ hệ thống (`cmd:env`, v.v.) và dấu trang Chrome/Edge/Brave/Vivaldi (`bm:`/`b:`, hiển thị biểu tượng trang web thật hoàn toàn ngoại tuyến); có cập nhật **Live Watch**, **3 mức RAM** (hạ xuống 0 MB khi ngủ nhàn rỗi), đếm số lần mở, tab phân loại kéo-thả được, xem nhanh `Space` QuickLook (Office, PDF, mã nguồn, CAD, PSD, 3D, tệp nén ZIP/7Z/RAR, phông chữ TTF/OTF & đa phương tiện), cùng công cụ CLI & MCP `tools3000-cli.exe` chỉ 350 KB. |
| **Tìm kiếm nội dung tài liệu** | Dùng tiền tố `content:` để tìm trực tiếp bên trong tệp Word, Excel, PDF, PowerPoint, CAD và mã nguồn với đoạn trích tô sáng và sao chép dòng một chạm. |
| **Lịch sử Bảng nhớ tạm bền vững** | Nhấn `Alt + V` (cũng có trong menu khay hệ thống và nút bật/tắt nhanh) để mở lịch sử Bảng nhớ tạm bền vững qua các lần khởi động lại; hiển thị biểu tượng màu và tên thân thiện của ứng dụng nguồn, hỗ trợ kéo-thả để dán trên trình duyệt hiện đại, terminal CLI, ứng dụng không viền & AI IDE, dán gộp theo thứ tự bằng `Shift / Ctrl` & xóa hàng loạt, văn bản định dạng HTML/RTF, nhóm bộ sưu tập, sửa trực tiếp, dán nhanh `Alt + 1..9`, ô màu mẫu, ẩn mục đã ghim trong các danh mục khác chỉ với 1 nhấp và loại trừ ứng dụng nhạy cảm. |
| **Mở rộng văn bản** | Gõ từ khóa kích hoạt ngắn (như `;date`, `;now`, `;sig`) trong bất kỳ ứng dụng Windows nào để bung thành cụm từ đầy đủ và 15 macro động (độ lệch ngày `{{date+Nd}}`, `{{weekday}}` bản địa hóa, `{{uuid}}`, `{{timestamp}}`, `{{user}}`, nội dung Bảng nhớ tạm & vị trí con trỏ `{{cursor}}`); tự tương thích ký tự kích hoạt toàn giác/bán giác CJK, tùy chọn giữ lại ký tự phân tách, xem trước trực tiếp, tự tạm dừng trong trình quản lý mật khẩu, gắn cờ riêng tư Windows (không ghi vào lịch sử / `Win + V`), và tốn 0 hook / 0 RAM khi tắt. |
| **Bộ Quản lý cửa sổ (Tùy chọn bật · 0 RAM khi tắt)** | Động cơ Fluent Rust + Slint độc lập (không WebView2, 0 GPU VRAM; mặc định tắt hoàn toàn với 0 tiến trình &amp; 0 RAM cho tới khi bạn bật): **SnapZones** hai lớp với khung vẽ từ tính tỷ lệ 1:1 &amp; phím nóng 0–9, **Không gian làm việc** chụp bố cục viền đỏ thẫm 4px + lối tắt `.lnk`, **Chuyển cửa sổ nhanh (`Alt+Tab` &amp; `Alt+`` độc lập)** đổi cỡ tự do với nhảy nhanh `1–9` &amp; tìm kiếm, cùng viền ghim/tiêu điểm không độ trễ. |
| **Ánh xạ bàn phím (Tùy chọn bật)** | Ánh xạ lại phím đơn, Phím tắt, khởi chạy tệp thực thi/công cụ CLI im lặng kèm tham số tùy chỉnh, hoặc giữ `CapsLock` để điều hướng phím mũi tên hàng phím chính (`I/J/K/L`) và chỉnh sửa — hỗ trợ hồ sơ theo từng ứng dụng, rào chắn an toàn hệ điều hành và 0 hook khi tắt. |
| **Trợ lý hộp thoại Tệp** | Neo thanh nhảy nhanh kèm tìm thư mục nội tuyến kiểu Listary trực tiếp lên hộp thoại Mở / Lưu thành / Chọn thư mục của Windows (kể cả hộp thoại của Tools3000), bảo vệ tuyệt đối tên tệp ở ô Lưu thành khỏi bị ghi đè. |
| **Mở khóa tệp đang bị chiếm** | Xác định tiến trình nào đang khóa một tệp cứng đầu và mở khóa an toàn — qua menu chuột phải Explorer (tùy chọn `Shift + Chuột phải`), chuột phải trong Tìm kiếm, hoặc trang Mở khóa tệp đang bị chiếm tích hợp. Tốn 0 RAM nền, không chạm tới tệp hệ thống và tự dọn sạch mục menu khi tắt. |
| **Chụp cuộn trang** | Tự động cuộn ghép liền mạch cho trang web, tài liệu và khung chat kèm xem trước cạnh bên trực tiếp, cắt bỏ phần đầu/đuôi không mất nét và chú thích ngay tại chỗ. |
| **Chú thích Ảnh chụp màn hình chính xác** | `F1` tự bắt dính cửa sổ và phần tử UI kèm ống hút màu từng điểm ảnh, kính lúp quang học nét đứt mặc định, 6 kiểu mũi tên, huy hiệu bước tự đánh số lại, làm mờ khảm, khung chia sẻ, tách riêng hành động hoàn tất tự sao chép / tự lưu, cùng `Shift + F1` / `R` để dùng lại vùng chụp đã lưu & gần đây. |
| **Ghim Desktop & Nhóm ghim** | `F3` ghim Ảnh chụp màn hình hoặc nội dung Bảng nhớ tạm luôn nổi trên cùng với thu phóng GPU mượt 120Hz, chỉnh độ mờ, xuyên chuột, nhóm màu và xếp lát gắn cạnh một chạm; tích hợp nén lạnh không suy giảm & giải phóng kết cấu GPU giúp hàng chục ghim 4K hay ghim cuộn trang vẫn nhẹ nhàng, kèm tùy chọn tự động nhận dạng Live Text. |
| **OCR ngoại tuyến 50 ngôn ngữ & Dịch trực tiếp tại chỗ** | OCR cục bộ thuần túy tự nhận diện trên 50 ngôn ngữ (tự động nhận diện Latinh/CJK/Nhật cùng các gói tải theo nhu cầu cho tiếng Hàn, Kirin, Ả Rập và Thái — gói ngôn ngữ gọn nhẹ tải theo nhu cầu và chuyển ngôn ngữ chuột phải cho từng ảnh); chọn/sao chép, tô sáng/gạch chân, sửa trực tiếp tại chỗ, trích xuất bảng/mã QR; cộng thêm **Dịch trực tiếp tại chỗ ảnh chụp màn hình tỷ lệ 1:1 sạch sẽ** (2 kênh miễn phí + LLM BYOK) có bảo vệ mã nguồn và bật/tắt 0ms. |
| **Quay màn hình & Studio tự động thu phóng** | Quay màn hình kèm lớp hiển thị phím bấm đi thẳng vào Studio — tự động thu phóng theo tiêu điểm nhấp chuột, hình nền tuyển chọn, dòng thời gian dạng sóng âm thanh và xuất một nhấp sang **MP4**, **GIF gọn nhẹ chuẩn Discord / Slack / GitHub** và **WebP động**. |
| **Cử chỉ chuột toàn cục** | Giữ chuột phải kéo để chuyển tab, quay lại hoặc đóng cửa sổ; mặc định bật dừng-để-hủy, chuyển cửa sổ ứng dụng thông minh không mở trùng (kể cả giữa nhiều hồ sơ Chrome), kích hoạt tức thì không cần thả chuột, cuộn cạnh màn hình chỉnh âm lượng/độ sáng, trứng Phục sinh 8 giây, tự bỏ qua trong game toàn màn hình và hỗ trợ viết kịch bản Lua. |
| **Thuyết trình, Hỗ trợ điều khiển từ xa & Phản hồi** | Hiển thị phím bấm OSD sắc nét và đèn rọi nhấn đúp `Ctrl`; truyền thẳng phím nóng qua điều khiển từ xa (`mstsc`, RustDesk, ToDesk) và khôi phục kẹt phím bổ trợ chỉ bằng một phím; nút **Phản hồi** ở thanh bên tự động che thông tin nhạy cảm cục bộ trước khi xuất gói chẩn đoán. |
| **Trình xem ảnh Picasa (Tái tạo bằng Rust · Tùy chọn)** | Trình xem ảnh phong cách Picasa siêu nhẹ viết lại bằng Rust + Direct2D (**chỉ là trình xem ảnh, không phải toàn bộ bộ phần mềm Google Picasa**). **Dưới 2 MB dưới dạng tệp thực thi độc lập không phụ thuộc ngoài**, chạy tốt cả trong Tools3000 lẫn chạy rời trên mọi máy Windows. Mặc định bỏ chọn trong trình cài đặt; khi bật sẽ tự liên kết 41 định dạng ảnh với biểu tượng Polaroid cổ điển và trình quản lý định dạng Direct2D sáng/tối nguyên bản. Bên cạnh các hiệu ứng thu phóng giảm chấn bám con trỏ, dải phim lượn sóng, đóng êm và trình chiếu hòa tan chéo trung thành bản gốc, trình xem **bổ sung năng lực hiện đại mà bản xưa chưa có**: độ nét High-DPI 4K nguyên bản (100%–250%+), kết xuất VSync 60–240Hz, giải mã WebP / AVIF / HEIC / SVG / QOI / DDS / RAW máy ảnh, tua từng khung hình GIF/WebP/APNG động, lật ngang/dọc không suy giảm chất lượng và giao diện 16 ngôn ngữ. |

---

## Tải xuống và Cài đặt

### Lựa chọn 1: Trình quản lý gói (Khuyến nghị)

- **Scoop (Đã sẵn sàng — chạy ở chế độ di động thực thụ, lưu cấu hình trong `data/` xuyên suốt các lần nâng cấp)**:

```powershell
scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000
scoop install tools3000/tools3000
```

- **Winget (Đã bao gồm tệp kê khai chuẩn chính thức)**: Các tệp kê khai cho `Yy1.Tools3000` trong [`packaging/winget/`](../../packaging/winget/) được tạo tự động và kiểm tra bằng `winget validate` ở mỗi bản phát hành. Sau khi được hợp nhất vào `microsoft/winget-pkgs`, bạn có thể cài trực tiếp bằng `winget install Yy1.Tools3000` (hoặc kiểm thử cục bộ bằng `winget install -m packaging/winget`).

### Lựa chọn 2: Tải trực tiếp từ GitHub Releases

Tải bản phát hành mới nhất từ **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases/latest)**:

- **Trình cài đặt chuẩn (`Tools3000-vX.Y.Z-Setup.exe`)** — Khuyến nghị cho sử dụng hằng ngày, hỗ trợ thành phần tùy chọn, tự khởi động cùng Windows và nâng cấp tại chỗ mượt mà.
- **Bản di động (`Tools3000-vX.Y.Z-win-x64-portable.zip`)** — Giải nén và chạy ngay, toàn bộ cấu hình và dữ liệu nằm trong thư mục cục bộ, hỗ trợ cập nhật nóng một nhấp trong `Cài đặt -> Giới thiệu`.
- **Mã kiểm tra (`SHA256SUMS.txt`)** — Mã băm SHA-256 xác minh cho từng tệp phát hành.

> **Yêu cầu hệ thống**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025, hỗ trợ mã nguồn & biên dịch gốc cho cả `x64` và `ARM64` (GitHub Releases hiện cung cấp sẵn gói cài đặt và bản di động `x64`; thiết bị ARM64 có thể biên dịch nguyên bản theo [Hướng dẫn nhà phát triển](../DEVELOPER.md) hoặc chạy trực tiếp bản `x64`), yêu cầu có sẵn Microsoft Edge WebView2 Runtime. Giao diện ứng dụng hỗ trợ gốc 8 ngôn ngữ (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`), mặc định tự động Theo hệ thống theo ngôn ngữ hiển thị Windows.

### Xác minh bảo mật và Độ tin cậy

Tools3000 được xây dựng với sự minh bạch tuyệt đối, không hộp đen (chi tiết đầy đủ tại **[SECURITY.md](../../.github/SECURITY.md)**):

1. **Kênh phân phối chính thức & Xác minh SHA-256**: Chỉ tải từ các kênh chính thức (**[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/?lang=vi)** hoặc **Scoop** — tránh các bản đóng gói lại từ bên thứ ba/ổ lưu trữ lạ) và đối chiếu với `SHA256SUMS.txt` trong PowerShell:
   ```powershell
   Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256
   ```
2. **Kiểm tra công khai trên VirusTotal**: Dán mã SHA-256 của bất kỳ tệp nào vào **[VirusTotal](https://www.virustotal.com/)** (hoặc mở liên kết mã băm trực tiếp trong ghi chú phát hành) để xem kết quả quét đa động cơ công khai.
3. **Chính sách ký mã (SignPath Foundation)**:
   - Dịch vụ ký mã miễn phí được cung cấp bởi **[SignPath.io](https://signpath.io/)**, chứng chỉ bởi **[SignPath Foundation](https://signpath.org/)**.
   - **Nguồn gốc bản dựng**: Các bản phát hành có chữ ký số công khai được biên dịch minh bạch từ chính mã nguồn của kho lưu trữ này trên runner GitHub Actions ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)).
   - **Vai trò nhóm**:
     - **Người đóng góp mã và duyệt mã**: [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
     - **Người phê duyệt**: [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
   - **Chính sách quyền riêng tư**: Xem **[PRIVACY.md](../PRIVACY.md)** — các tính năng cốt lõi chạy hoàn toàn cục bộ với 0 dữ liệu định danh cá nhân (PII), 0 mã thiết bị và 0 theo dõi hành vi; mọi yêu cầu mạng tùy chọn (kiểm tra cập nhật, tải mô hình dịch/OCR theo yêu cầu người dùng, đồng bộ WebDAV/S3 tùy chọn) đều được ghi tài liệu đầy đủ và có thể tắt trong Cài đặt để vận hành ngoại tuyến 100%.
   - *Lưu ý SmartScreen*: Trong thời gian hoàn tất triển khai chứng chỉ SignPath hoặc ngay sau khi có bản phát hành mới trước khi tích lũy đủ độ uy tín SmartScreen, Windows có thể hiện cảnh báo "Unknown publisher". Hãy kiểm tra `SHA256SUMS.txt` cùng VirusTotal rồi nhấn **More info -> Run anyway**, hoặc tự biên dịch từ mã nguồn theo **[Hướng dẫn nhà phát triển](../DEVELOPER.md)**.
4. **Nhúng sẵn SPDX SBOM**: Cả trình cài đặt lẫn bản di động đều đi kèm `SBOM.spdx.json` và `THIRD_PARTY_NOTICES.txt` liệt kê đầy đủ mọi thư viện phụ thuộc và giấy phép.

---

## Lý do tôi xây dựng Tools3000

Tôi đã là người dùng gắn bó với **Everything** hơn mười năm. Với Ảnh chụp màn hình và ghim desktop, tôi từng luân chuyển qua lại giữa **Greenshot**, **FastStone Capture**, **ShareX** và **Snipaste** để có đủ bắt dính phần tử, Chụp cuộn trang, kính lúp chú thích và OCR ngoại tuyến nhanh. Cho lịch sử Bảng nhớ tạm và đoạn văn bản mẫu tôi dùng **Ditto** và **AutoHotkey**, Cử chỉ chuột thì đi từ **WGestures** sang **StrokesPlus**, rồi thử qua hàng loạt phần mềm Quay màn hình — thậm chí dùng thử nghiêm túc Microsoft **PowerToys** ở giữa chặng, nhưng nó vẫn thiếu vài công cụ thiết yếu hằng ngày khiến khay hệ thống của tôi lại chật kín các ứng dụng chạy nền rời rạc.

Trình xem ảnh cũng là một nỗi bực dọc kéo dài: phần mềm miễn phí bên thứ ba ngày càng nhồi nhét quảng cáo bật lên hoặc nền tảng nặng nề, và sau khi Google ngừng **Picasa**, tôi đã thử **FastStone Image Viewer** và cả **Void Image Viewer** (của tác giả Everything) — nhưng không trình nào cho cảm giác mượt mà tự nhiên như Picasa kinh điển trên màn hình 4K hiện đại. Trong quá trình xây dựng Tools3000, tôi quyết định tái tạo trình xem ảnh Picasa siêu nhẹ bằng Rust + Direct3D 11 (dưới 2 MB, không phụ thuộc ngoài, dùng độc lập hoàn toàn) và bổ sung các định dạng hiện đại (AVIF, HEIC, WebP, SVG, RAW) cùng hỗ trợ High-DPI mà bản gốc chưa từng có.

Một ngày nọ tôi nhìn hàng biểu tượng trong khay hệ thống Windows và nghĩ: **sẽ ra sao nếu tất cả chúng nằm gọn trong một ứng dụng nguyên bản duy nhất không phình to kiểu Electron?** Ngoài sự lộn xộn ở khay hệ thống và xung đột hook toàn cục, những phiền toái nhỏ hằng ngày cứ lặp lại — OCR tích hợp của Windows xử lý kém trên ảnh kỹ thuật trộn nhiều ngôn ngữ, còn công cụ cử chỉ cũ thi thoảng để kẹt vết vẽ trên màn hình buộc phải khởi động lại. Khi công cụ phát triển hiện đại giúp những dự án hệ thống cá nhân đầy tham vọng trở nên khả thi, tôi xắn tay áo xây dựng **Tools3000** như một bộ công cụ C++20 + Rust thống nhất.

Nói hoàn toàn thẳng thắn với người dùng mới: tôi đã **tự dùng Tools3000 hằng ngày suốt 4 tháng**, liên tục bổ sung tính năng và sửa lỗi phát sinh trong thực tế. Thời gian đầu tôi vẫn để các ứng dụng cũ chạy dự phòng mỗi khi có sự cố; **đến hôm nay, khay hệ thống của tôi cuối cùng đã gọn sạch — chỉ còn duy nhất Tools3000 đang chạy.**

Dĩ nhiên, môi trường Windows thực tế muôn hình vạn trạng và các trường hợp biên mới chắc chắn sẽ xuất hiện. Trong kỷ nguyên AI, việc cùng nhau cải thiện phần mềm mã nguồn mở trở nên dễ dàng hơn bao giờ hết — dù bạn **[mở một issue](https://github.com/yuan278501381/Tools3000/issues)** để báo lỗi hay **đồng sáng tạo qua Pull Requests**, mọi góp ý và đóng góp của bạn đều luôn được trân trọng chào đón.

---

## Công cụ mà Tools3000 thay thế

Mỗi công cụ chuyên biệt đơn mục đích đều xuất sắc ở các quy trình ngách chuyên sâu. Tools3000 được thiết kế để bao phủ trên 90% tác vụ desktop hằng ngày bên trong **một ứng dụng nguyên bản đồng nhất, không quảng cáo, mã nguồn mở GPL-3.0**, đồng thời luôn minh bạch về những điểm mà công cụ chuyên dụng vẫn tỏa sáng:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-workload-3state-en.svg" alt="Tools3000 so với đối thủ: Vòng đời bộ nhớ 3 trạng thái khi tải việc thực tế (T0 -> Đỉnh tải -> +30s & +60s)" width="100%" />
</p>

> **Khám phá tương tác**: Mở **[Trung tâm so sánh 11 ứng dụng & Bộ tính toán RAM tổng hợp](https://tools3000.org/compare.html?lang=vi)** (hỗ trợ đồng thời hai chỉ số Private WS / Commit, đấu đối kháng 1v1 và lọc một nhấp các ưu thế độc quyền của đối thủ), hoặc đọc **[Báo cáo Benchmark phần cứng đầy đủ & Ma trận 11 ứng dụng](../BENCHMARK_AND_COMPARISON.md)**.
>
> <details>
> <summary><b>Xem bản đồ trực quan 8 nhóm thay thế & Ranh giới trung thực</b></summary>
> <br />
> <img src="https://assets.tools3000.org/images/compare/feature-landscape-en.svg" alt="Bức tranh tính năng 8 nhóm và ranh giới trung thực của Tools3000" width="100%" />
> </details>

| Tiện ích kinh điển | Quy trình hằng ngày được Tools3000 đảm nhiệm | Khi nào nên giữ công cụ chuyên dụng |
| :--- | :--- | :--- |
| **Everything** | `Alt + Space` tìm tên tệp NTFS trong vài mili-giây, tìm theo phiên âm, dấu trang trình duyệt `bm:` và tìm toàn văn tài liệu `content:`, cộng thêm CLI / MCP thuần Rust 350 KB — chỉ khởi chạy khi được gọi | Khi bạn cần máy chủ tệp mạng HTTP/ETP, lập chỉ mục đầy đủ các cột thuộc tính EXIF/đa phương tiện, hoặc kịch bản cũ gắn chặt cú pháp `es.exe` |
| **Ditto / `Win + V` của Windows** | `Alt + V` lịch sử Bảng nhớ tạm bền vững nguyên tử bằng Rust (giữ nguyên qua lần khởi động lại) với dán gộp theo thứ tự `Shift / Ctrl` & xóa hàng loạt, văn bản định dạng HTML/RTF, nhóm tùy chỉnh, sửa trực tiếp và dán nhanh `Alt + 1..9` | Khi bạn cần đồng bộ Bảng nhớ tạm qua mạng LAN theo thời gian thực giữa nhiều máy tính hoặc đồng bộ đám mây |
| **Snipaste / Greenshot / PowerToys Text Extractor** | `F1` chụp vùng & chú thích, kính lúp nét đứt, Chụp cuộn trang, `F3` ghim desktop 120Hz phân nhóm (giới hạn RAM 4K không mất nét), Dịch trực tiếp tại chỗ ảnh chụp màn hình 1:1, giao diện 16 ngôn ngữ và OCR ngoại tuyến 50 ngôn ngữ kèm sửa chữ tại chỗ (phục vụ dịch thuật & che thông tin minh họa) | Khi bạn phụ thuộc vào cơ chế bắt dính phần tử GUI cũ đặc thù của Snipaste hoặc chuỗi lệnh CLI chụp ảnh tùy biến |
| **WGestures / StrokesPlus** | Cử chỉ giữ chuột phải kéo để chuyển tab/quay lại/đóng, kích hoạt tức thì không cần thả nút, cuộn cạnh màn hình chỉnh âm lượng, góc nóng, bỏ qua khi chơi game toàn màn hình và kịch bản Lua | Khi bạn cần cử chỉ phối hợp nhiều nút (ví dụ giữ trái + vẽ bằng chuột phải), điều kiện vùng cửa sổ phức tạp hoặc kho macro ghi sẵn nhiều năm |
| **ShareX / Screen Studio** | Quay màn hình, lớp hiển thị phím bấm, Studio tự động thu phóng tức thì (cắt theo sóng âm & bám con trỏ), xuất MP4, GIF gọn nhẹ cho Discord/Slack/GitHub và WebP động | Khi bạn cần hơn 80 quy trình tự động tải lên cloud/S3/FTP/Webhook hoặc pipeline hậu kỳ FFmpeg tùy biến sâu |
| **Picasa Photo Viewer / FastStone / Windows Photos** | Tùy chọn bản tái tạo bằng Rust dưới 2 MB không phụ thuộc ngoài của trình xem ảnh Picasa kinh điển (cũng chạy độc lập hoàn toàn), mang lại hiệu ứng mượt đúng chất cùng High-DPI 4K, WebP/AVIF/HEIC/SVG/RAW và lật ảnh không mất nét | Khi bạn cần quản lý toàn bộ danh mục album Google Picasa, nhận diện khuôn mặt hoặc chỉnh sửa RAW hàng loạt chuyên sâu |
| **Listary Dialog Jump / PowerToys File Locksmith** | Tìm thư mục nội tuyến kiểu Listary trong hộp thoại Mở/Lưu Windows và hộp thoại nội bộ (bảo vệ tên tệp Lưu thành); Mở khóa tệp đang bị chiếm 0 RAM qua chuột phải Explorer hoặc trang tích hợp | Quy trình hành động launcher tùy chỉnh đầy đủ của Listary hoặc phân tích chuyên sâu handle ở tầng nhân |
| **Espanso / Beeftext / AutoHotkey Snippets** | Mở rộng văn bản nguyên bản tích hợp sẵn (dùng ngay, 0 hook khi tắt) với kích hoạt tức thì/theo ranh giới từ, macro ngày/Bảng nhớ tạm/con trỏ, tự bỏ qua trình quản lý mật khẩu, hộp thử trực tiếp và nhập/xuất JSON | Biểu mẫu YAML phức tạp, đầu ra động từ lệnh shell hoặc đồng bộ cấu hình đa nền tảng Linux/macOS |
| **PowerToys FancyZones & Workspaces / AltTab** | Quản lý cửa sổ Fluent Rust + Slint tùy chọn bật (0 VRAM, 0 RAM khi tắt): SnapZones hai lớp + khung vẽ từ tính 1:1, chụp Không gian làm việc khung đỏ kèm lối tắt desktop, `Alt+Tab` đổi cỡ tự do (`1–9` &amp; tìm kiếm) + `Alt+`` độc lập và viền ghim/tiêu điểm không độ trễ | Các tiện ích hệ sinh thái PowerToys mở rộng ngoài quản lý cửa sổ, hoặc tiling WM viết script sâu như GlazeWM / Komorebi |
| **AutoHotkey / SharpKeys / CapsLock+** | Ánh xạ bàn phím trực quan tùy chọn bật (đổi phím/Phím tắt, chạy chương trình+tham số im lặng &amp; phím dẫn `Caps+IJKL`) với hồ sơ từng ứng dụng (0 hook khi tắt) | Ngôn ngữ macro bàn phím lập trình toàn diện hoặc ánh xạ ở tầng firmware QMK/VIA |


<details>
<summary><b>Mở rộng Ma trận thay thế chi tiết 28 tính năng &amp; Ranh giới trung thực (Nhấp để xem)</b></summary>
<br />

> Mỗi tính năng trong số 28 năng lực này đều bật/tắt độc lập (khi tắt = 0 tiến trình, 0 hook, 0 RAM). Bạn cũng có thể tìm và lọc tương tác tại **[Bàn đối chiếu 28 tính năng (Parity Workbench)](https://tools3000.org/compare.html?lang=vi#atomic)**.

| Lĩnh vực | Năng lực chi tiết | Công cụ rời phổ biến | Cách triển khai của Tools3000 &amp; Đánh giá trung thực (Miễn phí &amp; GPL-3.0) |
| :--- | :--- | :--- | :--- |
| Tìm kiếm &amp; Xem trước | **1. Tìm tệp toàn ổ đĩa tức thì** | Everything / Listary | `Alt+Space` tìm trực tiếp 3,08M NTFS MFT (190 MB Commit, 0 MB khi ngủ); giữ Everything nếu cần máy chủ LAN HTTP/ETP hoặc ổ đĩa không phải NTFS |
| Tìm kiếm &amp; Xem trước | **2. Tìm kiếm toàn văn tài liệu** | Agent Ransack / Everything 1.5 | `content:` quét SIMD bằng Rust bên trong PDF, Office &amp; mã nguồn không cần tải tệp đám mây về máy (Thay thế trực tiếp) |
| Tìm kiếm &amp; Xem trước | **3. Trình chạy ứng dụng, dấu trang &amp; lệnh** | Flow Launcher / PowerToys Run / Listary | `app:` / `bm:` / `cmd:` hợp nhất ứng dụng, 37 lệnh hệ thống &amp; dấu trang Chromium ngoại tuyến kèm Favicon thật (Thay thế trực tiếp) |
| Tìm kiếm &amp; Xem trước | **4. Nhảy nhanh `Ctrl+G` trong hộp thoại Tệp** | Listary Pro / QuickSwitch | Nhảy tới thư mục đang mở (`Ctrl+G`) hoặc tìm thư mục nội tuyến (`Ctrl+Shift+G`) trong hộp thoại Mở/Lưu mà không ghi đè tên tệp (Miễn phí vs Trả phí) |
| Tìm kiếm &amp; Xem trước | **5. Xem nhanh QuickLook bằng phím Space** | QuickLook / PowerToys Peek | Không cần plugin cho RAW/PSD/CAD/3D/Phông chữ/ZIP/PDF, thoát về 14.5 MB (nhẹ hơn Peek 42.8 lần); giữ QuickLook nếu cần `.qlplugin` hoặc hook DOpus/TC |
| Tìm kiếm &amp; Xem trước | **6. Máy chủ AI MCP cục bộ 350 KB &amp; CLI** | `es.exe` / Node.js MCP | Tệp nhị phân Rust không phụ thuộc ngoài kết nối Claude, Cursor &amp; Windsurf tới tệp/văn bản cục bộ đồng thời chặn `.ssh`/`.env` (Tùy chọn bật) |
| Chụp màn hình &amp; OCR | **7. Chụp chính xác &amp; Vùng ghim sẵn** | ShareX / Greenshot / Snipaste | `F1` bắt dính UI thông minh, 8 định dạng màu, kính lúp nét đứt, lặp lại `Shift+F1` &amp; danh sách vùng chụp cố định (Thay thế trực tiếp) |
| Chụp màn hình &amp; OCR | **8. 15 công cụ vẽ vector &amp; Khung làm đẹp** | Snipaste PRO / ShareX / CleanShot X | 6 kiểu mũi tên, bước tự đánh số lại, xóa vật thể OpenCV, sửa chữ tại chỗ &amp; khung cửa sổ Canvas/macOS miễn phí (Miễn phí vs Trả phí) |
| Chụp màn hình &amp; OCR | **9. Ảnh chụp cuộn trang dài** | ShareX / FastStone Capture / Snagit | Tự động + ghép thủ công, loại bỏ tiêu đề dính, chống tràn RAM ra đĩa &amp; cắt đầu/cuôi không mất nét (Thay thế trực tiếp) |
| Chụp màn hình &amp; OCR | **10. Ghim Desktop 120Hz &amp; Đổi cỡ 8 hướng** | Snipaste / PowerToys Crop &amp; Lock | `F3` thu phóng 120Hz + kéo cạnh/góc 8 hướng, chế độ ma xuyên chuột, giảm -94% RAM lạnh 4K &amp; Live Text (Thay thế trực tiếp) |
| Chụp màn hình &amp; OCR | **11. 32 nhóm ghim màu &amp; Xếp lát tự động** | Snipaste | Sắp xếp ghim vào 32 nhóm màu với thanh trên cùng bật/tắt tức thì &amp; xếp lát từ tính 1 nhấp (Thay thế trực tiếp) |
| Chụp màn hình &amp; OCR | **12. OCR ngoại tuyến 50 ngôn ngữ** | PowerToys Text Extractor / Capture2Text | PP-OCRv6 cục bộ (dự phòng 3 tầng GPU/CPU) + dựng lại bảng miễn phí; giữ công cụ chuyên dụng nếu cần xuất OCR sang Word hoặc công thức LaTeX |
| Chụp màn hình &amp; OCR | **13. Dịch tại chỗ 1:1 &amp; Dịch nhanh `Alt+X`** | DeepL Desktop / Crow Translate | 2 kênh không cần khóa + BYOK (OpenAI/DeepSeek/Ollama/DeepL), lớp phủ 1:1 sạch kèm bảo vệ mã nguồn &amp; `Alt+X` không WebView (Miễn phí vs Trả phí) |
| Studio &amp; Thuyết trình | **14. Quay màn hình &amp; GIF/WebP gọn nhẹ** | ShareX / ScreenToGif / LICEcap | MP4 không hình mờ, GIF &amp; WebP gọn nhẹ chuẩn Discord/Slack/GitHub (thoát về 5.1–10.5 MB); kết hợp ShareX nếu cần 80+ dịch vụ tự tải lên |
| Studio &amp; Thuyết trình | **15. Studio Quay màn hình tự động thu phóng** | FocuSee ($199) / Screen Studio | Bám con trỏ lò xo giảm chấn tới hạn, nghiêng 3D, 49 phông nền, cắt theo sóng âm, phụ đề SRT ngoại tuyến &amp; 0 MB rò rỉ VRAM; giữ FocuSee nếu cần tách nền webcam PiP bằng AI hoặc link lưu trữ sẵn |
| Studio &amp; Thuyết trình | **16. Thu phóng thuyết trình (`Nhấn đúp Ctrl`) &amp; Đèn rọi** | Sysinternals ZoomIt / Find My Mouse | Thu phóng trực tiếp 2.2x mượt mà vẫn nhấp và gõ bình thường + đèn rọi &amp; gợn sóng nhấp chuột hoạt động trong trình chiếu PowerPoint (Thay thế trực tiếp) |
| Studio &amp; Thuyết trình | **17. Hiển thị phím Direct2D nguyên bản** | Keyviz / Carnac | OSD D2D siêu nhẹ (so với Keyviz 206 MB WebView2), tự neo trong vùng quay &amp; an toàn cho PPT; giữ Keyviz nếu cần mô hình keycap cơ 3D |
| Cử chỉ &amp; Nhập liệu | **18. Cử chỉ chuột toàn cục &amp; Cuộn cạnh màn hình** | WGestures 2 / StrokesPlus.net | Cử chỉ đa nút, dừng-để-hủy, cuộn cạnh màn hình chỉnh âm lượng/độ sáng &amp; bỏ qua chuột phải 0ms trong 33 ứng dụng CAD/3D (Miễn phí vs Trả phí) |
| Cử chỉ &amp; Nhập liệu | **19. Kịch bản tự động hóa Lua theo cử chỉ** | StrokesPlus.net / AutoHotkey | Động cơ kịch bản Lua cục bộ đầy đủ gắn thẳng vào cử chỉ cho macro nhiều bước &amp; luồng CLI — miễn phí 100% (Miễn phí vs Trả phí) |
| Cử chỉ &amp; Nhập liệu | **20. Lịch sử Bảng nhớ tạm bền vững (`Alt+V`)** | Ditto / CopyQ / Windows `Win+V` | Lưu bền vững nguyên tử bằng Rust, thay thế `Win+V` sạch sẽ, dán đổi tên không mất tiêu điểm, kéo-dán &amp; OCR ảnh; giữ Ditto nếu cần đồng bộ LAN P2P |
| Cử chỉ &amp; Nhập liệu | **21. Mở rộng văn bản trực quan (15 macro)** | Espanso / Beeftext / TextExpander | Giao diện trực quan (không cần YAML), 15 macro động, hộp thử trực tiếp &amp; bỏ qua trình quản lý mật khẩu; giữ Espanso nếu cần biểu mẫu/stdout shell/regex |
| Cử chỉ &amp; Nhập liệu | **22. Ánh xạ bàn phím &amp; Tầng CapsLock (Tùy chọn)** | AutoHotkey / PowerToys Keyboard | Đổi phím/Phím tắt trực quan, trình chạy CLI/ứng dụng im lặng &amp; phím dẫn `Caps+IJKL` theo hồ sơ từng ứng dụng, 0 hook khi tắt (Thay thế trực tiếp) |
| Bộ cửa sổ | **23. Xếp lát từ tính SnapZones** | PowerToys FancyZones / AquaSnap | Rust+Slint tùy chọn bật (0 VRAM, 0 RAM khi tắt): SnapZones hai lớp, thoát ở 30.2 MB so với FancyZones 247.1 MB (nhẹ hơn 8.2 lần) (Thay thế trực tiếp) |
| Bộ cửa sổ | **24. Ảnh chụp Không gian làm việc &amp; Trạm truy cập nhanh** | PowerToys Workspaces | Chụp bố cục nhận biết thư mục &amp; dự án IDE, trạm truy cập nhanh có thể ghim &amp; lối tắt desktop, thoát ở 17.0 MB (nhẹ hơn 14.5 lần) (Thay thế trực tiếp) |
| Bộ cửa sổ | **25. Trình chuyển `Alt+Tab` &amp; `Alt+`` Fluent** | AltTab / Window Hopper | Xem trước trực tiếp DWM hai khung, tìm kiếm tức thì, nhảy nhanh `1–9`, hỗ trợ đầy đủ UWP &amp; `Alt+`` cùng ứng dụng (Thay thế trực tiếp) |
| Trình xem &amp; Hệ thống | **26. Trình xem ảnh độc lập `<2 MB`** | IrfanView / ImageGlass / FastStone / Picasa | Bản tái tạo Picasa Rust+D2D không phụ thuộc ngoài dùng độc lập được — sắc nét 4K &amp; 41 định dạng (RAW/PSD/AVIF/SVG), không quảng cáo (Thay thế trực tiếp) |
| Trình xem &amp; Hệ thống | **27. Mở khóa tệp đang bị chiếm 0 tiến trình nền** | LockHunter / PowerToys File Locksmith | 0 tiến trình nhàn rỗi cho tới khi nhấp chuột phải để kiểm tra tiến trình giữ khóa và mở khóa tệp cứng đầu sạch sẽ (Thay thế trực tiếp) |
| Trình xem &amp; Hệ thống | **28. Đồng bộ đám mây E2E &amp; Bảo vệ phím điều khiển từ xa** | Tài khoản đám mây trả phí / dotfiles | Đồng bộ cấu hình/Lua mã hóa AES-256-GCM không cần tài khoản (OneDrive/WebDAV/S3) + một phím nhả phím bổ trợ bị kẹt khi remote desktop |

</details>
---

## Phím tắt mặc định và Đường dẫn chính

Mọi Phím tắt đều có thể tùy chỉnh trong Cài đặt kèm phát hiện xung đột theo thời gian thực:

| Phím tắt | Hành động |
| :--- | :--- |
| `Alt + Space` | Bật/tắt tìm kiếm tức thì (hỗ trợ `app:`, `cmd:`, `bm:`, `content:`; nhấn `Space` trên kết quả để mở xem nhanh) |
| `Alt + V` | Bật/tắt lịch sử Bảng nhớ tạm bền vững (dán gộp theo thứ tự `Shift / Ctrl` & dán nhanh `Alt + 1..9`; cũng có trong menu khay hệ thống) |
| `F1` / `Shift + F1` | Chụp ảnh vùng màn hình, chú thích & dịch một chạm (`Shift + F1` lặp lại vùng gần nhất; `R` chuyển vòng các vùng đã lưu/gần đây) |
| `F3` | Ghim ảnh hoặc văn bản trong Bảng nhớ tạm luôn nổi trên cùng |
| Nhấn đúp `Ctrl` | Bật/tắt đèn rọi con trỏ |
| `Ctrl + Alt + Backspace` | Nhả các phím bổ trợ bị kẹt khi điều khiển từ xa (hoặc nhấn đúp `Ctrl` phải) |

### Nơi tìm tính năng và Dữ liệu cục bộ

Tương thích hoàn toàn với thư mục cài đặt và tên người dùng Windows chứa ký tự có dấu (tiếng Việt, châu Âu), tiếng Trung, tiếng Nhật, tiếng Hàn hoặc hệ chữ Kirin:

| Tính năng / Tài nguyên | Mục giao diện / Đường dẫn trình cài đặt chuẩn | Đường dẫn bản di động (Portable) |
| :--- | :--- | :--- |
| **Sao lưu Đám mây & Thư mục Đồng bộ** | `Hệ thống -> Chung -> Sao lưu Đám mây & Thư mục Đồng bộ` (tự nhận diện OneDrive/Google Drive/Dropbox/iCloud/Nutstore, WebDAV & S3 với tùy chọn mã hóa đầu cuối AES-256-GCM) | Tương tự (thông tin xác thực cục bộ được bảo vệ qua Windows DPAPI; tự động lưu bản chụp an toàn trước khi khôi phục) |
| **Lịch trình Chính sách Bộ nhớ** | `Thống kê & Giới thiệu -> Chính sách Bộ nhớ` (bảng chỉ đọc 10 quy tắc tạm ngưng theo nhu cầu, giải phóng khi nhàn rỗi & tự thu hồi) | Tương tự |
| **Tự động OCR khi ghim & Quản lý vùng** | `Năng suất -> Chụp & Quay -> Ghim & Vùng cố định` (công tắc `Tự động nhận dạng văn bản khi ghim` & các vùng chụp ghim sẵn) | Tương tự |
| **Mở khóa tệp đang bị chiếm** | `Hệ thống -> Mô-đun` / `Năng suất -> Mở khóa tệp đang bị chiếm` / `Trung tâm điều khiển khay hệ thống`; cũng có qua chuột phải Explorer & Tìm kiếm | Tương tự (chỉ thêm menu mức người dùng, 0 RAM nền, tự dọn sạch khi tắt) |
| **Biểu tượng tìm kiếm / Live Watch / Mức RAM** | `Năng suất -> Tìm kiếm tệp` (`Kiểu biểu tượng` / `Live Watch` / `Bộ nhớ dịch vụ`); nút bật/tắt Live Watch cũng nằm ngay trên thanh trạng thái Tìm kiếm | Tương tự (biểu tượng dấu trang đọc cục bộ ngoại tuyến, không dùng mạng) |
| **Gói OCR ngoại tuyến 50 ngôn ngữ** | `Năng suất -> OCR & Dịch thuật` / Chuột phải vào ghim `Ngôn ngữ OCR`; `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<app-dir>\data\models\ocr\` |
| **Dữ liệu Bảng nhớ tạm bền vững** | Bật/tắt trong Trung tâm điều khiển khay hệ thống; `%LOCALAPPDATA%\Tools3000\clipboard\` | `<app-dir>\data\clipboard\` |
| **Cấu hình & Nhật ký chẩn đoán** | `%LOCALAPPDATA%\Tools3000\config\config.json` & `%LOCALAPPDATA%\Tools3000\logs\tools3000.log` (nút **Phản hồi** ở thanh bên tự động che tên người dùng, IP, email & token cục bộ) | `<app-dir>\data\config\` & `<app-dir>\data\logs\` |
| **CLI & Trình xem ảnh độc lập** | `C:\Program Files\Tools3000\tools3000-cli.exe` (CLI/MCP) & `Tools3000_Picasa_Viewer.exe` (trình xem độc lập) | `<app-dir>\tools3000-cli.exe` & `Tools3000_Picasa_Viewer.exe` |

---

## Quyền riêng tư và Minh bạch mạng

- **Ưu tiên cục bộ, tính năng cốt lõi chạy ngoại tuyến**: Lập chỉ mục tệp, tìm kiếm toàn văn, lịch sử Bảng nhớ tạm bền vững, OCR ngoại tuyến, chú thích và thống kê nhập liệu chạy hoàn toàn trên máy của bạn — ngay cả khi ngắt mạng. Kết nối ra ngoài chỉ phát sinh cho kiểm tra cập nhật có thể tắt hoặc các tính năng bạn chủ động kích hoạt (dịch thuật, tải gói OCR theo nhu cầu, đồng bộ đám mây WebDAV/S3 tùy chọn).
- **Không dữ liệu cá nhân, không theo dõi, không cần tài khoản**: Không quảng cáo, không tường đăng nhập, **không ghi nhật ký IP, không mã thiết bị/UUID, không cookie và không đo từ xa hành vi/luồng nhấp chuột**. Không tệp tin, tên tệp, mục Bảng nhớ tạm, văn bản OCR hay tổ hợp phím nào của bạn bị tải lên.
- **Cổng cập nhật mã nguồn mở minh bạch (3 khe tách biệt entropy thấp, kiểm tra trực tiếp trong ứng dụng)**: Để tránh giới hạn tốc độ `403` của GitHub API ẩn danh đồng thời hiểu môi trường thực tế mà không tạo dấu vân tay thiết bị, việc kiểm tra cập nhật sử dụng cổng mã nguồn mở [`api.tools3000.org`](../../infra/update-worker/) với 3 yêu cầu `GET` tách biệt vật lý và có thể tắt (chỉ lưu số đếm nguyên một chiều trong D1, không lưu IP/ID):
  ```http
  GET https://api.tools3000.org/v1/latest?v=1.6.4&a=x64&o=w11&l=en&p=setup&d=1&w=1&m=1
  GET https://api.tools3000.org/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1          # once/month, no version/OS/modules
  GET https://api.tools3000.org/v1/mod?f=cap,clp,sch,te&ocr=winml_gpu&idx=500k_2m&c=1     # once/month after 72h, no hardware/version
  ```
  Bạn có thể xem trực tiếp nguyên văn từng yêu cầu gửi đi hoặc tắt toàn bộ bộ đếm chỉ với 1 nhấp trong **`Cài đặt -> Hệ thống -> Chung -> Quyền riêng tư & Minh bạch dữ liệu`** (chỉ gửi `GET /v1/latest` không tham số và 0 lưu lượng `/v1/env` hay `/v1/mod`), hoặc tắt hẳn tự động kiểm tra cập nhật để đạt 100% lưu lượng mạng bằng 0. Xem kiểm toán từng trường đầy đủ tại **[PRIVACY.md](../PRIVACY.md)**.
- **Nhẹ nhàng theo mặc định**: Mọi mô-đun đều bật/tắt độc lập, và dịch vụ tìm kiếm chỉ khởi chạy theo nhu cầu (`DEMAND_START`) để giữ mức tiêu thụ khi nhàn rỗi ở mức tối thiểu.
---

## Phản hồi và Đồng sáng tạo

- **Báo lỗi**: Cách nhanh nhất là ngay trong ứng dụng — nhấn **`Gửi phản hồi`** ở góc dưới bên trái thanh bên Cài đặt (hoặc **`Cài đặt -> Giới thiệu -> Gửi phản hồi`**). Bạn có thể dán Ảnh chụp màn hình bằng `Ctrl + V`, và Tools3000 sẽ tự che tên người dùng, email, IP và token cục bộ trước khi xuất gói chẩn đoán (kèm 1000 dòng nhật ký mới nhất) hoặc điền sẵn GitHub Issue. Bạn cũng có thể gửi trực tiếp qua **[Mẫu báo lỗi (Bug Report)](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)**.
- **Chia sẻ ý tưởng**: Đề xuất tính năng qua **[Đề xuất tính năng (Feature Request)](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** hoặc tham gia **[GitHub Discussions](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Đồng sáng tạo**: Pull Requests (do con người viết hoặc có AI hỗ trợ) luôn được hoan nghênh — xem **[Hướng dẫn nhà phát triển](../DEVELOPER.md)** và **[Hướng dẫn đóng gói](../../packaging/README.md)**.

---

## Lịch sử ngôi sao (Star History)

<a href="https://www.star-history.com/#yuan278501381/tools3000&Date">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date&theme=dark" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
   <img alt="Biểu đồ lịch sử ngôi sao Tools3000" src="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
 </picture>
</a>

---

## Lời cảm ơn

Tools3000 đứng trên vai của những cộng đồng và dự án mã nguồn mở xuất sắc:

- **Ký mã (Code Signing)**: Dịch vụ ký mã miễn phí do **[SignPath.io](https://signpath.io/)** tài trợ, chứng chỉ bởi **[SignPath Foundation](https://signpath.org/)**.
- **Thư viện mã nguồn mở cốt lõi**: **[FFmpeg](https://ffmpeg.org/)** (cùng `x264`, `libvpx`, `Opus`, `OpenH264`), **[OpenCV](https://opencv.org/)**, **[Slint](https://slint.dev/)**, **[Lua](https://www.lua.org/)** & **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[React](https://react.dev/)**, **[Lucide Icons](https://lucide.dev/)** và **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)** (toàn bộ văn bản giấy phép và SBOM được đóng gói trong mọi bản phát hành dưới dạng `THIRD_PARTY_NOTICES.txt` và `SBOM.spdx.json`).
- **Mô hình AI mở (Tải tùy chọn theo nhu cầu)**: **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** (`PP-OCRv6` / `PP-OCRv4`, Apache-2.0) & **[RapidOCR](https://github.com/RapidAI/RapidOCR)** (Apache-2.0) cho giao diện 16 ngôn ngữ, OCR ngoại tuyến cục bộ 50 ngôn ngữ, và **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** (`andraniksargsyan/migan`, MIT) cho tính năng xóa khuyết ảnh thông minh tùy chọn.
- **Cảm hứng mã nguồn mở**: **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)** (MIT) cho ý tưởng tương tác đằng sau trình Chuyển cửa sổ nhanh hai khung đổi cỡ tự do (`Alt+Tab`).

---

## Tài liệu và Giấy phép

- **Phát triển, Quyền riêng tư & Bảo mật**: Hướng dẫn đóng góp trong **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)**; hướng dẫn biên dịch & kiến trúc trong **[Hướng dẫn nhà phát triển](../DEVELOPER.md)**; chính sách quyền riêng tư & minh bạch mạng trong **[PRIVACY.md](../PRIVACY.md)**; chính sách bảo mật trong **[SECURITY.md](../../.github/SECURITY.md)**; lịch sử phát hành trên **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**.
- **Ký mã (Code Signing)**: Dịch vụ ký mã miễn phí do **[SignPath.io](https://signpath.io/)** cung cấp, chứng chỉ bởi **[SignPath Foundation](https://signpath.org/)**.
- **Sử dụng hợp lệ**: Các tính năng chỉnh sửa văn bản và làm sạch hình ảnh tích hợp chỉ dành cho mục đích lập tài liệu, dịch thuật và che thông tin riêng tư khi trình diễn hợp pháp — nghiêm cấm sử dụng để làm giả hồ sơ, đoạn chat, báo cáo tài chính, giấy tờ chính thức hoặc xóa hình mờ bản quyền của bên thứ ba (xem **[SECURITY.md](../../.github/SECURITY.md)**).
- **Giấy phép**: Phát hành theo **[GNU GPL v3.0](../../LICENSE)** (kèm [Ngoại lệ liên kết Windows / WebView2](../../LICENSE-EXCEPTION.md)).
- **Ủng hộ & Tài trợ**: Tools3000 hoàn toàn miễn phí, mã nguồn mở GPL-3.0, không quảng cáo và ưu tiên ngoại tuyến. Nếu công cụ giúp bạn tiết kiệm thời gian mỗi ngày, bạn có thể tự nguyện ủng hộ chi phí tên miền, hạ tầng và phát triển trên **[Afdian](https://ifdian.net/a/tools3000)** (hỗ trợ thẻ quốc tế, PayPal, Alipay và WeChat Pay).
- **Bản quyền**: `Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors` · [@yuan278501381](https://github.com/yuan278501381)
