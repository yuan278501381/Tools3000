<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Rangkaian produktivitas desktop serba ada yang ringan dan 100% natif murni untuk Windows — dibangun dengan C++20 & Rust (GPUI 0.3 / Slint / Direct2D), nol Electron dan nol WebView2**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · [Español](README.es.md)<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · **Bahasa Indonesia** · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#unduh--instal)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#unduh--instal)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[Situs Web Resmi](https://tools3000.org/?lang=id)** · **[Perbandingan & Tolok Ukur](https://tools3000.org/compare.html?lang=id)** · **[Unduh Terbaru](#unduh--instal)** · **[Katalog Fitur Lengkap (28 Alat & 15 Demo)](../FEATURES.md)** · **[FAQ](#pertanyaan-yang-sering-diajukan-faq)** · [Privasi](../PRIVACY.md) · [Panduan Pengembang](../DEVELOPER.md)

</div>

<br />

Tools3000 menyatukan **pencarian instan NTFS & berbagi SMB/NAS/UNC serta titik kait (mount-point) untuk berkas, aplikasi, perintah, marka buku, pencarian Web & Hub Peluncuran Cepat (plus Directory Opus 13 Everything IPC, Ketik-untuk-Mencari di Explorer, CLI & AI MCP lokal), pencarian teks penuh dokumen, pratinjau QuickLook natif (Explorer / DOpus 13 / 360 Desktop), riwayat papan klip persisten dengan Keranjang Sampah, To Do natif dengan perencanaan AI, Penerjemah multi-mesin mandiri, Alur Aksi 2.0 & Panel Super per aplikasi (pemicu sekali lepas area & pemicu transparan `Alt + Seret Kiri`), Ekspander Teks dengan wildcard/regex & eksekusi skrip, Pengelola Jendela opsional (SnapZones / Ruang Kerja / Fluent Alt+Tab), Pemeta Tetikus & Papan Ketik (dengan grup multi-aplikasi & `F13–F24`), lompat cepat Dialog Berkas (termasuk WPS), Pembuka Kunci Berkas nol-residen, Tangkapan Gulir 2.0 (mundur-isi dua arah/segala arah) & Meja Kolase, anotasi presisi & sematan 120Hz (dengan pemutaran GIF & anotasi ulang di tempat), OCR luring 50 bahasa & terjemahan 1:1 di tempat, Studio layar zoom otomatis, gestur tetikus/rocker global & Sudut Panas 8-zona multi-monitor, serta penampil foto Picasa Rust mandiri `<2 MB` opsional** ke dalam satu rangkaian Windows natif yang padu. Dibangun 100% natif pada **C++20 + Rust (GPUI 0.3 / Slint / Direct2D)** dengan **nol Electron dan nol beban runtime WebView2**, host UI Medium-IL hak istimewa minimum, isolasi kegagalan Shell/COM di luar proses, pemulihan otomatis kegagalan sematan/Studio, Mode Portabel sejati nol-kebocoran, UI 16 bahasa (termasuk Arab RTL), serta dukungan penuh `x64` / `ARM64` & Windows Server multi-sesi.

> **Instalasi Cepat** — Unduh **[Penginstal `.exe` / Portabel `.zip` (Rilis Terbaru)](https://github.com/yuan278501381/Tools3000/releases/latest)**, atau pasang via **Scoop** (manifes `winget install Yy1.Tools3000` tersedia di [`packaging/winget/`](../../packaging/winget/)):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Sekilas Fitur

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Ringkasan Kemampuan Inti Tools3000" width="100%" />
</p>

## Sorotan Inti & Demo Langsung

| Ranah | Kemampuan Natif Murni yang Disertakan (Setiap Modul Dapat Dimatikan Terpisah) |
| :--- | :--- |
| **Pencarian & Pratinjau** | `Alt + Space` / `Win + S` pencarian sekelas Everything pada NTFS + **SMB/NAS/UNC & titik kait**, **Directory Opus 13 IPC**, Hub Peluncuran Cepat, Ketik-untuk-Mencari di Explorer, pemindaian teks penuh `content:` Rust SIMD, marka buku luring dengan Favicon asli, QuickLook GPUI natif via `Space` (Explorer / DOpus 13 / 360 Desktop), lompat cepat Dialog Berkas `Ctrl + G` (termasuk WPS) & CLI AI MCP lokal 350 KB |
| **Tangkapan, Sematan & Studio** | `F1` anotasi penepatan cerdas (Panah Runcing Padat & Berongga, Penghapus Cerdas, Bingkai Cantik garis tipis/tepi sobek, UI kaca buram), **Tangkapan Gulir 2.0** (vertikal/horizontal/segala arah mundur-dan-isi + radar viewport) & **Meja Kolase**, `F3` sematan 120Hz tanpa bingkai/berkelompok (anotasi ulang di tempat, zoom 1% `Alt+Roda`, pemutaran GIF, pemulihan kegagalan & keranjang sampah `Shift+F3`), Studio zoom otomatis tanpa tanda air (MP4 / GIF / WebP) |
| **OCR & Terjemahan** | OCR luring lokal PP-OCRv6 50 bahasa (penurunan otomatis pada GPU lambat, tabel Markdown/CSV, terjemahan 1-klik di panel teks & opsi Vision OCR multimodal), terjemahan tangkapan layar 1:1 bersih di tempat, plus Penerjemah GPUI multi-mesin mandiri (`Alt + Shift + T`: Claude / BYOK / Ollama / Glosarium / Anki) |
| **Alur Kerja, Papan Klip & Masukan** | **Alur Aksi 2.0** & **Panel Super per aplikasi** (pemicu sekali lepas area, pemicu transparan `Alt + Seret Kiri` & kotak pasir langsung), `Alt + V` / `Win + V` papan klip Rust 5.000 item (Keranjang Sampah & kepadatan per kategori), To Do natif (`Alt + Shift + D`, perencanaan AI & sinkronisasi MS To Do), **Ekspander Teks** (15 makro, wildcard/regex & eksekusi skrip), gestur tetikus/rocker global, **Sudut Panas 8-zona**, **Pemeta Tetikus & Papan Ketik** (grup multi-aplikasi & `F13–F24`) |
| **Jendela, Ketahanan & Penampil** | Pengelola Jendela Rust + Slint opsional (SnapZones + ganti tata letak dengan roda, Ruang Kerja terverifikasi, Fluent `Alt+Tab` / ``Alt+` `` — 0 RAM saat mati), **UI Medium-IL + isolasi Shell/COM luar proses + Mode Portabel sejati**, Pembuka Kunci Berkas nol-residen, zoom presenter langsung 2,2x `Ctrl Ganda` & Keycast, Penampil Picasa Rust mandiri `<2 MB` (dengan cetak natif) |

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Pencarian instan dan pratinjau QuickLook bilah spasi" width="100%" /><br />
      <sub><b>Pencarian Instan &amp; QuickLook Natif</b> · Berkas, aplikasi, marka buku luring &amp; Pencarian Web</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="OCR luring 50 bahasa dan Live Text" width="100%" /><br />
      <sub><b>OCR Luring 50 Bahasa &amp; Live Text</b> · Pilih, beri anotasi, tabel CSV &amp; Vision OCR</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Terjemahan tangkapan layar 1:1 bersih di tempat" width="100%" /><br />
      <sub><b>Terjemahan 1:1 di Tempat &amp; Multi-Mesin</b> · Lapisan aman-kode + jendela GPUI mandiri</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Perekam layar dan Studio zoom otomatis" width="100%" /><br />
      <sub><b>Perekam Layar &amp; Studio Zoom Otomatis</b> · Zoom pegas mengikuti kursor, MP4, GIF ringkas &amp; WebP</sub>
    </td>
  </tr>
</table>

> **Jelajahi Pameran Lengkap**: Lihat **semua 15 demo animasi langsung, rincian lengkap 17 modul, pintasan bawaan, jalur data lokal, serta matriks penggantian 28 fitur terperinci** di **[docs/FEATURES.md](../FEATURES.md)**.

<details>
<summary><b>Ringkasan Cepat: 10 Utilitas Klasik yang Digantikan &amp; Batasan Jujur</b> (Matriks lengkap 28 item di docs/FEATURES.md)</summary>
<br />

| Utilitas Klasik | Dicakup oleh Tools3000 (GPL-3.0) | Kapan Tetap Memakai Alat Khusus |
| :--- | :--- | :--- |
| **Everything** | `Alt+Space` / `Win+S` pengindeksan NTFS MFT/USN + **SMB/NAS/UNC & titik kait**, **Directory Opus 13 IPC**, fonetik, `bm:`, `content:` & MCP 350 KB (`DEMAND_START`) | Server LAN HTTP/ETP, daftar berkas EFU, atau pra-indeksasi EXIF/hash |
| **Ditto / Win+V** | `Alt+V` / `Win+V` riwayat Rust 5.000 item, **urungkan lewat Keranjang Sampah**, tempel gabung, grup, kepadatan per kategori & tempel ubah-nama tanpa hilang fokus | Sinkronisasi LAN P2P Friends atau hook ChaiScript |
| **Snipaste / PixPin** | `F1` anotasi (Bingkai Cantik tipis/sobek), **Tangkapan Gulir 2.0 (mundur segala arah)**, **Meja Kolase**, `F3` sematan 120Hz tanpa bingkai/grup (sunting ulang di tempat, GIF, pemulihan kegagalan), OCR 50 bahasa & terjemahan 1:1 | Paritas macOS/Linux, OCR ke Word/LaTeX, atau rantai tangkapan CLI kustom |
| **WGestures / StrokesPlus** | Seret kanan, **tangkapan kotak pembatas** & gestur rocker 3 posisi, bypass 0ms di 33 aplikasi CAD/3D, **Sudut Panas 8-zona**, roda tepi & Lua `t3k.*` | Tepi gesekan multi-modal bentur/gambar |
| **ShareX / FocuSee** | Perekaman tanpa tanda air, Keycast & Studio zoom otomatis mulus dengan **pemulihan kegagalan** (MP4 / GIF / WebP) | 80+ host unggah otomatis, pemotongan AI webcam PiP/teleprompter, atau tautan video awan |
| **Picasa / FastStone** | Penampil mandiri Rust+D2D `<2 MB` opsional (41 format, 4K HiDPI, **cetak natif**, OCR `Ctrl+Shift+O`) | Manajemen katalog album penuh, pengenalan wajah, atau penyuntingan RAW massal |
| **Listary / File Locksmith** | `Ctrl+G` / `Ctrl+Shift+G` lompat Buka/Simpan, **WPS** & WinRAR, **Ketik-untuk-Mencari di Explorer** & Hub Peluncuran Cepat; Pembuka Kunci Berkas 0 RAM | Ekosistem plugin eksternal Listary penuh atau forensik handle driver kernel |
| **Espanso / Cuplikan AHK** | Ekspander Teks GUI visual (15 makro, **pemicu wildcard/regex & eksekusi stdout skrip**, kecocokan tanda baca CJK, lewati pengelola kata sandi) | Formulir YAML interaktif atau sinkronisasi konfigurasi lintas OS Linux/macOS |
| **PowerToys (Jendela/Peek)** | SnapZones Rust+Slint opsional (ganti dengan roda), Ruang Kerja terverifikasi, Fluent `Alt+Tab` & GPUI QuickLook (**Explorer / DOpus 13 / 360 Desktop**) | Alat operasi khusus PowerToys (MWB, Hosts/Env) atau tiling WM ala i3 |
| **AutoHotkey / CapsLock+** | **Pemeta Tetikus & Papan Ketik** visual opsional (**grup multi-aplikasi**, `F13–F24`, pemimpin `Caps+IJKL`) & **alur kerja langsung `Alt+Seret`** (0 hook saat mati) | Bahasa makro terprogram penuh atau pemetaan firmware QMK/VIA |

</details>

---

## Tolok Ukur Dunia Nyata

Satu mikrokernal natif C++20 + Rust versus 8 utilitas terpisah — diukur di **40 pengujian perangkat keras Windows 11 terisolasi** pada **3,08 juta berkas NTFS nyata** dengan pengungkapan penuh Private WS, Private Commit, dan GPU VRAM:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

> **Catatan Arsitektur Natif Murni v1.7.0**: 40 pengujian terisolasi di atas dipertahankan apa adanya dari audit perangkat keras **v1.5.7 / v1.6.x** kami (saat Tools3000 masih memakai host WebView2 terkelola) — kami tidak pernah mengarang angka yang tidak diukur. Pada **v1.7.0**, seluruh runtime WebView2 / Edge telah dihapus secara fisik demi **Rust GPUI 0.3 + Slint + Direct2D** natif murni, sepenuhnya menghilangkan jejak commit tersembunyi WebView2 ~312 MB dan waktu tunggu pelepasan 155 detik. Jelajahi secara interaktif di **[tools3000.org/compare.html](https://tools3000.org/compare.html?lang=id)** atau audit **[Laporan Perangkat Keras Lengkap 40 Pengujian](../BENCHMARK_AND_COMPARISON.md)**.

---

## Unduh & Instal

- **Scoop (Disarankan — mode portabel sejati dengan pengaturan tersimpan di `data/` lintas pembaruan)**:
  ```powershell
  scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
  ```
- **WinGet**: Manifes resmi `Yy1.Tools3000` berada di [`packaging/winget/`](../../packaging/winget/) (diverifikasi `winget validate` pada setiap rilis; setelah masuk ke `microsoft/winget-pkgs`, jalankan `winget install Yy1.Tools3000`).
- **GitHub Releases ([Stabil Terbaru](https://github.com/yuan278501381/Tools3000/releases/latest))**:
  - `Tools3000-vX.Y.Z-Setup.exe` — Penginstal standar dengan pemilihan komponen, mulai otomatis, dan pembaruan mulus (membersihkan berkas WebView2 lama secara otomatis).
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — Arsip portabel ekstrak-dan-jalankan yang menyimpan semua data di `data/`, dengan pembaruan panas dalam aplikasi lewat `Pengaturan -> Tentang`.
  - `SHA256SUMS.txt` — Checksum kriptografis untuk setiap artefak.
  - **Saluran Pre-release / Beta**: Build uji awal dipublikasikan sebagai GitHub Pre-releases (`vX.Y.Z-beta.N`) dan dapat dipilih di `Pengaturan -> Tentang -> Saluran Pembaruan` tanpa mengganggu pengguna versi stabil.

> **Persyaratan Sistem**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025; dukungan kode sumber natif `x64` & `ARM64` (GitHub Releases menyediakan `x64` siap pakai; perangkat ARM64 dapat membangun secara natif lewat [Panduan Pengembang](../DEVELOPER.md) atau menjalankan `x64`). **100% natif murni C++20 + Rust (GPUI 0.3 / Slint / Direct2D) — nol Electron dan tidak butuh runtime WebView2.** Hadir dengan 16 bahasa UI (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`, `de-DE`, `fr-FR`, `pl-PL`, `tr-TR`, `vi-VN`, `it-IT`, `id-ID`, `ar-SA`) yang menyesuaikan lokal Windows secara otomatis.

### Verifikasi Keamanan & Kepercayaan

Kebijakan audit lengkap di **[SECURITY.md](../../.github/SECURITY.md)**:

1. **Saluran Resmi & SHA-256**: Unduh hanya dari **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/?lang=id)**, atau **Scoop**, lalu verifikasi dengan `Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256` terhadap `SHA256SUMS.txt`.
2. **VirusTotal & SPDX SBOM**: SHA-256 setiap artefak dapat diperiksa secara terbuka di **[VirusTotal](https://www.virustotal.com/)**, dan tiap rilis menyertakan `SBOM.spdx.json` serta `THIRD_PARTY_NOTICES.txt`.
3. **Kebijakan Penandatanganan Kode (SignPath Foundation)**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**. Rilis bertanda tangan publik dibangun secara transparan di runner GitHub-hosted Actions ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)); Committers, Reviewers & Approvers: [Yy1 (@yuan278501381)](https://github.com/yuan278501381). Saat rilis baru membangun reputasi SmartScreen, verifikasi `SHA256SUMS.txt` lalu klik **Info selengkapnya -> Tetap jalankan**, atau bangun dari kode sumber.
4. **Kebijakan Anti-Komentar Malware**: Pengelola **tidak akan pernah** meminta Anda di Issues atau Discussions untuk menekan `Win+R` atau menjalankan perintah satu baris PowerShell eksternal (`irm ... | iex`). Komentar semacam itu adalah spam malware otomatis — jangan pernah jalankan dan segera laporkan.

---

## Pertanyaan yang Sering Diajukan (FAQ)

### 1. Dengan begitu banyak fitur bawaan, apakah semuanya akan saling memperlambat, membengkakkan RAM, atau membuat seluruh aplikasi macet bersama?
Tidak. Tools3000 dirancang dengan **isolasi modular ketat dan nol beban saat menganggur**:
- **Mati berarti nol biaya**: Setiap modul memiliki sakelar terpisah. Modul yang dinonaktifkan menghasilkan **0 proses, 0 hook, dan 0 MB RAM** (misalnya Pengelola Jendela / `Tools3000_WindowKit.exe` mati sepenuhnya secara bawaan dengan nol proses hingga Anda mengaktifkannya).
- **Isolasi proses, pembatasan kegagalan & pemulihan WAL**: Subsistem berat atau berisiko tinggi dipisahkan secara fisik dari mikrokernal `Tools3000.exe` — permukaan UI berjalan dalam `Tools3000_GpuiHost.exe` hak istimewa minimum Medium-IL (menjaga seret-dan-lepas global bahkan saat inti berjalan sebagai administrator), manajemen jendela di `Tools3000_WindowKit.exe`, pengindeksan NTFS/SMB di `Tools3000_Service.exe`, serta panggilan Shell/COM pihak ketiga berisiko tinggi ditambah pekerjaan OCR / perekaman / penyandian berjalan pada worker singkat terisolasi (0 MB saat diam) yang tidak pernah bisa membekukan atau menjatuhkan aplikasi inti. Sematan desktop dan Studio Layar menyimpan cuplikan pemulihan kegagalan sehingga pekerjaan selamat dari penutupan tak terduga.
- **Natif murni nol WebView2, pembaruan Ed25519 & pemangkasan jalur dingin**: Sejak v1.7.0 tidak ada Electron maupun WebView2; pembaruan dalam aplikasi memverifikasi tanda tangan manifes Ed25519 resmi, mode portabel tetap 100% nol-kebocoran di dalam `data/`, dan reklamasi `trimWorkingSet` jalur dingin mengembalikan memori fisik menganggur ke Windows setelah tugas berat selesai.

### 2. Mengapa Tools3000 menyarankan dijalankan sebagai Administrator? Bisakah saya memakainya tanpa hak admin?
Ya — sebagian besar fitur harian berjalan baik di bawah hak pengguna standar. Elevasi hanya dibutuhkan untuk dua batas keamanan Windows tertentu:
1. **Pengindeksan instan NTFS MFT / USN**: Membaca MFT langsung memerlukan akses volume tinggi, yang sudah dipisahkan Tools3000 ke layanan Windows **`Tools3000_SearchService`** ketat sesuai permintaan (`DEMAND_START`) — tidak pernah berjalan saat boot Windows dan hanya aktif ketika Anda memanggil Pencarian secara eksplisit.
2. **Windows UIPI (Isolasi Hak Istimewa Antarmuka Pengguna)**: Windows memblokir proses standar mengirim input atau mencegat gestur/pintasan di atas jendela elevated (seperti Task Manager, terminal admin, atau IDE elevated). Berjalan dengan elevasi membuat gestur tetikus, pintasan global, pemetaan papan ketik, dan Pembuka Kunci Berkas bekerja mulus di atas aplikasi elevated. Tanpa elevasi, fitur lainnya berjalan normal kecuali aksi yang menarget jendela elevated.

### 3. Apakah Tools3000 mengubah konfigurasi sistem Windows atau registri saya? Apa persisnya yang disentuh?
Tools3000 mengikuti kebijakan non-invasif ketat: **tidak pernah menulis ke `C:\Windows\Fonts`, tidak pernah menyuntikkan DLL ke `explorer.exe`, dan tidak pernah mengubah Group Policy atau `hosts`**. **ZIP Portabel melakukan nol penulisan ke `HKLM`**.
- **Penulisan runtime tingkat pengguna (`HKCU` saja, semuanya opsional & dibersihkan otomatis saat mati)**: mulai otomatis opsional `HKCU\...\Run`, menu konteks Explorer perintah statis murni untuk Pembuka Kunci Berkas (`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`) dan Sematkan Gambar Klik Kanan (`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`), serta asosiasi berkas/preferensi opsional Penampil Picasa.
- **Khusus Penginstal Standar**: mendaftarkan metadata pencopotan standar Windows, layanan sesuai permintaan `Tools3000_SearchService` (`DEMAND_START`), dan Tugas Terjadwal mulai otomatis opsional. Menonaktifkan fitur atau mencopot pemasangan akan memulihkan dan menghapus entrinya secara bersih.

### 4. Bagaimana cara mencadangkan atau memindahkan seluruh pengaturan, gestur, daftar To Do, dan riwayat papan klip ke PC baru?
Buka **`Pengaturan -> Sistem -> Umum -> Cadangan & Sinkronisasi`** untuk memakai format cadangan terpadu yang dapat dikonfigurasi **`.t3kpack` v2** (kompatibel mundur dengan cuplikan `.t3kbak` lama):
- **Pilihan terperinci**: Pilih modul mana yang disertakan (konfigurasi umum, pintasan, gestur tetikus & skrip Lua, Ekspander Teks, daftar To Do, tata letak/Ruang Kerja Pengelola Jendela, dll.) dan saring riwayat papan klip persisten menurut **Teks / Warna / Gambar / Berkas**.
- **Tujuan fleksibel & enkripsi E2E**: Ekspor/impor satu berkas `.t3kpack` lokal, sinkronkan lewat folder awan lokal (OneDrive, Google Drive, Dropbox, iCloud, Nutstore), atau sambungkan penyimpanan **WebDAV** maupun **kompatibel S3** milik Anda dengan enkripsi ujung-ke-ujung lokal **AES-256-GCM** opsional. Kredensial disegel dengan Windows DPAPI, dan tiap pemulihan otomatis menyimpan cuplikan pengaman lokal terlebih dahulu.

### 5. Permintaan jaringan apa yang dilakukan Tools3000, dan bisakah berjalan 100% luring?
Kemampuan inti (pencarian berkas/isi, papan klip, To Do, OCR luring, anotasi, perekaman, gestur, penampil) berjalan **100% luring dengan nol akun, nol iklan, nol log IP, dan nol ID/UUID perangkat**. Tidak ada berkas, papan klip, tangkapan layar, maupun ketukan tombol Anda yang pernah diunggah. Pemeriksaan pembaruan opsional menggunakan gerbang tepi sumber terbuka [`api.tools3000.org`](../../infra/update-worker/) dengan tiga slot penghitung bilangan bulat entropi rendah yang terpisah secara fisik; Anda dapat memeriksa permintaan persis Anda secara langsung dan mematikan penghitung anonim dalam 1 klik di **`Pengaturan -> Sistem -> Umum -> Privasi & Transparansi Data`**, atau menonaktifkan pemeriksaan pembaruan otomatis untuk 100% nol lalu lintas keluar. Audit lengkap per bidang ada di **[PRIVACY.md](../PRIVACY.md)**.

---

## Umpan Balik, Kisah & Apresiasi Sumber Terbuka

<details>
<summary><b>Mengapa Saya Membuat Tools3000</b> — Mengganti baki sistem penuh alat terpisah dengan satu rangkaian natif yang padu</summary>
<br />
Setelah sepuluh tahun bersama Everything dan berpindah-pindah antara Snipaste, FastStone, ShareX, Ditto, WGestures, AutoHotkey, PowerToys, dan Picasa, saya lelah menghadapi baki sistem yang penuh sesak, konflik hook, penampil beriklan, dan beban berat Electron. Dibangun dari awal dengan C++20 + Rust dan dipakai sendiri setiap hari, kini Tools3000 adalah satu-satunya utilitas produktivitas yang tersisa di baki sistem saya. Laporan bug dan Pull Request (buatan manusia maupun dibantu AI) selalu kami sambut hangat.
</details>

- **Umpan Balik & Ko-Kreasi**: Klik **`Kirim Umpan Balik`** di pojok kiri bawah Pengaturan untuk pelaporan dua saluran (**GitHub Issue** atau **Kirim Instan Tanpa Login**) dengan 10 aturan penyuntingan privasi lokal otomatis dan lampiran banyak gambar via `Ctrl+V`, atau buka **[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** / **[Discussion](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Dukungan & Sponsor**: Tools3000 100% gratis, sumber terbuka GPL-3.0, bebas iklan, dan mengutamakan luring. Jika menghemat waktu Anda setiap hari, Anda dapat membantu secara sukarela menutup biaya domain, infrastruktur, dan pengembangan AI di **[Afdian](https://ifdian.net/a/tools3000)** (mendukung WeChat Pay, Alipay, kartu internasional & PayPal).
- **Ucapan Terima Kasih**: Free code signing provided by **[SignPath.io](https://signpath.io/)** / **[SignPath Foundation](https://signpath.org/)**. Dibangun dengan **[GPUI](https://www.gpui.rs/)**, **[Slint](https://slint.dev/)**, **[FFmpeg](https://ffmpeg.org/)**, **[OpenCV](https://opencv.org/)**, **[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[Lucide Icons](https://lucide.dev/)**, **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**, **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)**, **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)**, serta terinspirasi oleh **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)**.
- **Dokumentasi & Lisensi**: **[Fitur Lengkap](../FEATURES.md)** · **[Panduan Pengembang](../DEVELOPER.md)** · **[Arsitektur Natif Murni](../ARCHITECTURE_V2_NATIVE.md)** · **[PRIVACY.md](../PRIVACY.md)** · **[SECURITY.md](../../.github/SECURITY.md)** · **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)** · Dirilis di bawah **[GNU GPL v3.0](../../LICENSE)** (dengan [Pengecualian Penautan Sistem Windows](../../LICENSE-EXCEPTION.md)).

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
