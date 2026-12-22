<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Rangkaian produktivitas desktop serba ada yang ringan dan natif untuk Windows**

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

**[Situs Web Resmi](https://tools3000.org/?lang=id)** · **[Perbandingan & Tolok Ukur](https://tools3000.org/compare.html?lang=id)** · **[Unduh Versi Terbaru](#unduh--instal)** · [Sekilas Fitur](#sekilas-fitur) · [Demo Langsung](#demo-fitur-langsung) · [Keamanan & Kepercayaan](#verifikasi-keamanan--kepercayaan) · [Mengapa Tools3000](#mengapa-saya-membuat-tools3000) · [Apa yang Digantikan](#apa-yang-digantikan) · [Kontribusi](#umpan-balik--ko-kreasi) · [Panduan Pengembang](../DEVELOPER.md)

</div>

<br />

Tools3000 menyatukan kebutuhan harian dalam satu aplikasi Windows natif: **pencarian berkas, aplikasi, perintah sistem & marka buku peramban dengan Favicon asli (dengan Live Watch, 3 tingkatan RAM & CLI / MCP), pencarian isi dokumen, riwayat papan klip persisten, Ekspander Teks natif, Pengelola Jendela natif (SnapZones, Ruang Kerja & Fluent Alt+Tab), Pemetaan Papan Ketik, pencarian sebaris pada dialog berkas, Pembuka Kunci Berkas, tangkapan gulir, anotasi presisi, sematan desktop berkelompok, antarmuka 16 bahasa, OCR luring lokal 50 bahasa & Terjemahan di tempat 1:1 opsional (daring atau BYOK / Ollama lokal), perekaman layar dengan Studio zoom otomatis (ekspor MP4, GIF ringkas siap Discord/Slack/GitHub, dan WebP animasi), gestur tetikus global, cadangan konfigurasi terenkripsi, dan penampil foto Picasa berbasis Rust**. Fitur inti berjalan 100% secara lokal dengan dukungan penuh untuk folder instalasi dan nama pengguna Windows non-Inggris, menjaga host utama residen sekitar **2–6 MB** (**~7,6 MB** seluruh pohon proses bawaan, dengan opsi tidur pencarian 0 MB saat menganggur), serta mendukung PC pribadi (`x64` & `ARM64`) maupun desktop Windows Server multipengguna secara bersamaan.

> **Instalasi Cepat** — Unduh **[Penginstal `.exe` / Portabel `.zip` (Rilis Terbaru)](https://github.com/yuan278501381/Tools3000/releases/latest)**, atau pasang melalui **Scoop** (PR `winget install Yy1.Tools3000` `#487469` menunggu penggabungan):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Sekilas Fitur

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Ringkasan Lima Belas Kemampuan Inti Tools3000" width="100%" />
</p>

---

## Tolok Ukur Dunia Nyata

Satu mikrokernal natif C++20 + Rust versus 8 utilitas terpisah — diukur di **40 pengujian perangkat keras Windows 11 terisolasi** pada **3,08 juta berkas NTFS nyata** dengan pengungkapan penuh Private WS, Private Commit, dan VRAM GPU:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Utilitas Terpisah: Tolok Ukur Memori Terisolasi pada Mesin Nyata & Linimasa Langsung" width="100%" />
</p>

> **Jelajahi Secara Interaktif**: Buka **[Bandingkan Semua 11 Alat & Hitung RAM Tumpukan (tools3000.org/compare.html)](https://tools3000.org/compare.html?lang=id)**, lompat ke **[Perbandingan Puncak Aktif 8-Jalur & Matriks Penggantian](#apa-yang-digantikan)**, atau audit **[Laporan Perangkat Keras Lengkap 40 Pengujian](../BENCHMARK_AND_COMPARISON.md)**.

---

## Demo Fitur Langsung

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Pencarian milidetik di berkas, aplikasi, perintah, dan marka buku ber-Favicon asli dengan QuickLook Bilah Spasi" width="100%" /><br />
      <sub><b>Pencarian Instan &amp; Pratinjau Bilah Spasi</b> · Ikon aplikasi natif, Favicon marka buku luring asli, Live Watch &amp; pratinjau arsip/font</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="OCR luring 50 bahasa, pemilihan Live Text, dan penyuntingan teks di tempat" width="100%" /><br />
      <sub><b>OCR Luring 50 Bahasa &amp; Live Text</b> · Deteksi otomatis EN/CJK/JA/KO/RU/ES/PT secara lokal; pilih, beri anotasi, atau sunting langsung di tempat</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Terjemahan tangkapan layar di tempat 1:1 yang bersih dengan perlindungan kode" width="100%" /><br />
      <sub><b>Terjemahan di Tempat 1:1 pada Tangkapan Layar</b> · Saluran gratis ganda tanpa konfigurasi + LLM BYOK, lapisan 1:1 bersih, perlindungan kode &amp; alih 0ms</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Perekaman layar dan Studio zoom otomatis" width="100%" /><br />
      <sub><b>Perekam Layar &amp; Studio Zoom Otomatis</b> · Zoom ikuti kursor cerdas, ekspor MP4, GIF ringkas Discord/Slack/GitHub &amp; WebP animasi</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/clipboard_demo.webp" alt="Riwayat papan klip persisten dengan tempel-seret dan tempel-gabung berurutan Shift/Ctrl" width="100%" /><br />
      <sub><b>Riwayat Papan Klip Persisten (Alt + V)</b> · Bertahan setelah mulai ulang, ikon aplikasi berwarna, tempel-seret universal peramban/CLI &amp; tempel-gabung berurutan</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/text_expander_demo.webp" alt="Ekspander Teks menyeluruh sistem: ekspansi cuplikan instan, makro dinamis, dan nol polusi papan klip" width="100%" /><br />
      <sub><b>Ekspander Teks Natif</b> · Ketik <code>;date</code> atau <code>;sig</code> di mana saja untuk ekspansi instan dengan 15 makro dinamis &amp; penjaga pengelola kata sandi</sub>
    </td>
  </tr>
</table>

<details>
<summary><b>Lihat 9 demo langsung lainnya</b> — Pencarian Sebaris Dialog Berkas, Pembuka Kunci Berkas, Tangkapan Gulir, Anotasi Presisi, Grup Sematan 120Hz, Pencarian Teks Penuh Dokumen &amp; Gestur Tetikus Global, Pengelola Jendela Natif &amp; Pemetaan Papan Ketik</summary>
<br />
<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/dialog_enhancer_demo.webp" alt="Asisten Dialog Berkas dengan pencarian sebaris dan lompat ala Listary" width="100%" /><br />
      <sub><b>Asisten Dialog Berkas</b> · Pencarian folder sebaris ala Listary di dialog Windows &amp; Tools3000 tanpa menimpa nama Simpan Sebagai</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/file_locksmith_demo.webp" alt="Pembuka Kunci Berkas dengan klik kanan nol-RAM dan sakelar baki sistem" width="100%" /><br />
      <sub><b>Pembuka Kunci Berkas</b> · Klik kanan nol-RAM, halaman pemilih khusus &amp; pelepasan kunci sekali klik</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/scroll_capture_demo.webp" alt="Tangkapan gulir dengan pratinjau langsung dan pemangkasan tanpa rugi" width="100%" /><br />
      <sub><b>Tangkapan Gulir</b> · Penjahitan mulus gulir otomatis dengan pratinjau bilah sisi langsung dan pemangkasan kepala/ekor tanpa rugi</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/capture_markup_demo.webp" alt="Anotasi tangkapan layar presisi dan kaca pembesar garis putus-putus" width="100%" /><br />
      <sub><b>Anotasi Tangkapan Layar Presisi</b> · Penepatan elemen cerdas, kaca pembesar optik garis putus-putus, mosaik privasi &amp; prasetel area tersimpan</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/pin_groups_demo.webp" alt="Sematan desktop berkelompok dengan alih cepat dan penyusunan ubin tepi" width="100%" /><br />
      <sub><b>Sematan Desktop &amp; Grup Sematan</b> · Sematan selalu-di-atas F3 dengan grup warna, kompresi RAM 4K tanpa rugi &amp; penyusunan ubin sekali klik</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/content_search_demo.webp" alt="Pencarian isi dokumen teks penuh dengan salin baris sekali klik" width="100%" /><br />
      <sub><b>Pencarian Isi Dokumen</b> · Cari di dalam PDF, Word, Excel, dan kode sumber dengan konteks tersorot</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/mouse_gesture_demo.webp" alt="Gestur tetikus global dan kontrol volume roda gulir tepi layar" width="68%" /><br />
      <sub><b>Gestur Tetikus Global</b> · Jeda-untuk-batal aktif bawaan, alih jendela sadar profil, pemicu instan &amp; roda tepi layar</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/window_manager_demo.webp" alt="Rangkaian Pengelola Jendela Natif: penyusunan ubin SnapZones, tangkapan bingkai merah Ruang Kerja, dan pengalih Fluent Alt+Tab" width="100%" /><br />
      <sub><b>Pengelola Jendela Natif (Opsional)</b> · Penyusunan ubin magnetik 1:1 SnapZones, tangkapan Ruang Kerja bingkai merah 4px &amp; Fluent Alt+Tab / Alt+` (0 VRAM, 0 RAM saat mati)</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/caps_layer_demo.webp" alt="Pemetaan Papan Ketik terpadu untuk tombol/pintasan, peluncur CLI senyap, dan navigasi pemimpin CapsLock" width="100%" /><br />
      <sub><b>Pemetaan Papan Ketik (Opsional)</b> · Pemetaan ulang tombol/pintasan, peluncuran CLI/aplikasi senyap &amp; pemimpin CapsLock + IJKL dengan profil per-aplikasi (0 hook saat mati)</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/picasa_viewer_demo.webp" alt="Penampil Foto Mandiri &lt;2 MB (Rekreasi Rust Picasa)" width="100%" /><br />
      <sub><b>Penampil Foto Mandiri &lt;2 MB</b> · Penampil Rust+D2D tanpa dependensi vs IrfanView/ImageGlass · Tajam 4K &amp; 41 format (RAW/PSD/AVIF/SVG), nol iklan</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/presenter_zoom_demo.webp" alt="Zoom interaktif langsung Ctrl ganda, sorotan, dan lapisan penekanan tombol Direct2D natif" width="100%" /><br />
      <sub><b>Zoom Presentasi Langsung &amp; Keycast (Ctrl Ganda)</b> · Zoom interaktif 2,2x halus di mana klik &amp; mengetik tetap berfungsi + sorotan &amp; Keycast D2D aman-PPT</sub>
    </td>
  </tr>
</table>
</details>

| Modul | Pengalaman Inti |
| :--- | :--- |
| **Pencarian Berkas Instan** | `Alt + Space` mencari jutaan berkas dalam hitungan milidetik bersama aplikasi desktop/UWP (`app:`), 37 alat sistem (`cmd:env`, dll.), dan marka buku Chrome/Edge/Brave/Vivaldi (`bm:`/`b:`, menampilkan ikon situs asli sepenuhnya luring); dilengkapi pembaruan **Live Watch**, **3 tingkatan RAM** (hingga tidur menganggur 0 MB), pelacakan Jumlah Buka, tab kategori yang dapat diseret, QuickLook `Space` (pratinjau Office, PDF, kode, CAD, PSD, 3D, arsip ZIP/7Z/RAR, font TTF/OTF & media), serta alat CLI & MCP ringan 350 KB `tools3000-cli.exe`. |
| **Pencarian Isi Dokumen** | Awali dengan `content:` untuk mencari langsung di dalam Word, Excel, PDF, PowerPoint, CAD, dan kode sumber dengan cuplikan tersorot dan salin baris sekali klik. |
| **Riwayat Papan Klip Persisten** | Tekan `Alt + V` (dengan akses menu baki sistem dan sakelar cepat baki) untuk riwayat papan klip yang bertahan melewati mulai ulang; menampilkan ikon aplikasi sumber berwarna asli & nama ramah, mendukung tempel-seret universal di peramban web modern, terminal CLI, aplikasi tanpa bingkai & IDE AI, tempel-gabung berurutan & hapus massal `Shift / Ctrl`, teks kaya HTML/RTF, grup koleksi, sunting sebaris, tempel instan `Alt + 1..9`, contoh warna, sembunyikan-yang-disematkan sekali klik di kategori lain, dan pengecualian aplikasi sensitif. |
| **Ekspander Teks** | Ketik pemicu pendek (mis. `;date`, `;now`, `;sig`) di aplikasi Windows mana saja untuk memperluas frasa lengkap dan 15 makro dinamis (selisih tanggal `{{date+Nd}}`, `{{weekday}}` terlokalisasi, `{{uuid}}`, `{{timestamp}}`, `{{user}}`, papan klip & penempatan `{{cursor}}`); mencakup kompatibilitas pemicu lebar-penuh/setengah-lebar CJK otomatis, retensi pembatas opsional, pratinjau langsung, jeda otomatis pengelola kata sandi, penanda privasi Windows (nol riwayat / polusi `Win + V`), dan nol hook/RAM saat mati. |
| **Rangkaian Pengelola Jendela (Opsional · 0 RAM Saat Mati)** | Mesin Fluent Rust + Slint mandiri (nol WebView2, nol VRAM GPU; mati total secara bawaan dengan 0 proses &amp; 0 RAM hingga diaktifkan): **SnapZones** lapis ganda dengan kanvas magnetik proporsional 1:1 &amp; tombol cepat 0–9, **Ruang Kerja** tangkapan desktop bingkai merah tua 4px + pintasan `.lnk`, **Alih Cepat (`Alt+Tab` &amp; `Alt+`` mandiri)** yang dapat diubah ukurannya dengan lompat `1–9` &amp; pencarian, plus bingkai fokus/selalu-di-atas tanpa jeda. |
| **Pemetaan Papan Ketik (Opsional)** | Petakan ulang tombol tunggal, pintasan, luncurkan berkas eksekusi/alat CLI secara senyap dengan argumen kustom, atau tahan `CapsLock` untuk tombol panah baris utama yang ergonomis (`I/J/K/L`) dan penyuntingan — dengan profil per-aplikasi, pagar pengaman OS, dan nol hook saat mati. |
| **Asisten Dialog Berkas** | Menambatkan bilah lompat cepat dengan pencarian folder sebaris ala Listary langsung ke dialog Buka / Simpan Sebagai / Folder Windows (termasuk dialog internal Tools3000), secara ketat melindungi nama berkas Simpan Sebagai dari penimpaan. |
| **Pembuka Kunci Berkas** | Cari tahu proses apa yang mengunci berkas membandel dan buka kuncinya dengan aman — melalui klik kanan Explorer (opsional `Shift + Klik kanan`), klik kanan Pencarian, atau halaman Pembuka Kunci Berkas bawaan. Menggunakan nol RAM latar belakang, membiarkan berkas sistem tetap aman, dan membersihkan menunya secara otomatis saat dinonaktifkan. |
| **Tangkapan Gulir** | Penjahitan mulus gulir otomatis untuk halaman web, dokumen, dan obrolan dengan pratinjau samping langsung, pemangkasan kepala/ekor tanpa rugi, dan anotasi langsung di tempat. |
| **Anotasi Tangkapan Layar Presisi** | `F1` menepatkan langsung ke jendela dan elemen antarmuka dengan pemilih warna piksel, kaca pembesar optik garis putus-putus bawaan, 6 gaya panah, lencana langkah penyembuhan otomatis, mosaik, bingkai berbagi, tindakan selesai salin-otomatis / simpan-otomatis terpisah, plus `Shift + F1` / `R` untuk memakai ulang area tangkapan tersimpan & terbaru. |
| **Sematan Desktop & Grup Sematan** | `F3` menyematkan tangkapan layar atau konten papan klip selalu-di-atas dengan zoom halus GPU 120Hz, opasitas, tembus-klik, grup warna, dan penataan ubin sekali klik; mencakup kompresi dingin tanpa rugi & pembongkaran tekstur GPU agar puluhan sematan 4K atau gulir tetap ringan, dengan pengenalan Live Text otomatis yang dapat diatur. |
| **OCR Luring 50 Bahasa & Terjemahan di Tempat** | OCR deteksi-otomatis lokal murni di 50 bahasa (deteksi otomatis Latin/CJK/Jepang plus paket Korea, Sirilik, Arab, dan Thai sesuai permintaan — paket bahasa ringan sesuai permintaan plus sakelar bahasa per-gambar lewat klik kanan); pilih/salin, sorot/garis bawahi, sunting di tempat, ekstrak tabel/kode QR; plus **Terjemahan di tempat 1:1 yang bersih pada tangkapan layar** (saluran ganda gratis + LLM BYOK) dengan perlindungan kode dan alih 0ms. |
| **Perekam Layar & Studio Zoom Otomatis** | Perekaman layar dengan lapisan penekanan tombol mengalir langsung ke Studio — zoom fokus-klik otomatis, latar belakang pilihan, linimasa bentuk gelombang audio, dan ekspor sekali klik ke **MP4**, **GIF ringkas siap Discord / Slack / GitHub**, dan **WebP animasi**. |
| **Gestur Tetikus Global** | Seret-kanan untuk beralih tab, kembali, atau menutup jendela; jeda-untuk-batal aktif bawaan, alih jendela aplikasi cerdas tanpa meluncurkan duplikat (bahkan lintas profil Chrome), pemicu instan tanpa melepas tombol, volume/kecerahan roda gulir tepi layar, telur paskah 8 detik, bypass gim layar penuh, dan skrip Lua. |
| **Presenter, Peningkat Jarak Jauh & Umpan Balik** | OSD penekanan tombol tajam dan sorotan `Ctrl` ganda; penerusan tombol pintas desktop jarak jauh (`mstsc`, RustDesk, ToDesk) dan pemulihan tombol pengubah macet sekali tekan; tombol **Umpan Balik** bilah sisi bawaan dengan penyuntingan privasi lokal otomatis sebelum mengekspor diagnostik. |
| **Penampil Foto Picasa (Rekreasi Rust · Opsional)** | Penampil gambar bergaya Picasa ringan yang dibuat ulang dengan Rust + Direct2D (**hanya penampil, bukan rangkaian Google Picasa lengkap**). **Di bawah 2 MB sebagai berkas eksekusi mandiri tanpa dependensi** yang berjalan baik di dalam Tools3000 maupun sepenuhnya mandiri di PC Windows mana saja. Tidak dicentang secara bawaan di penginstal; mengaktifkannya otomatis mengasosiasikan seluruh 41 format gambar yang didukung dengan ikon Polaroid klasik serta pengelola format Direct2D gelap/terang natif. Selain animasi zoom teredam mengikuti kursor, gelombang filmstrip, penutupan halus, dan tampilan salindia cross-dissolve yang setia pada aslinya, penampil ini **menambahkan kemampuan modern yang tidak dimiliki versi asli**: ketajaman High-DPI 4K natif (100%–250%+), rendering VSync 60–240Hz, dekode WebP / AVIF / HEIC / SVG / QOI / DDS / kamera RAW, scrubbing bingkai GIF/WebP/APNG animasi, balik horizontal/vertikal tanpa rugi, dan antarmuka 16 bahasa. |

---

## Unduh & Instal

### Opsi 1: Pengelola Paket (Disarankan)

- **Scoop (Tersedia sekarang — berjalan dalam mode portabel sejati dengan pengaturan tersimpan di `data/` lintas pembaruan)**:

```powershell
scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000
scoop install tools3000/tools3000
```

- **Winget (Manifes skema resmi disertakan)**: Manifes untuk `Yy1.Tools3000` di [`packaging/winget/`](../../packaging/winget/) dibuat otomatis dan diverifikasi dengan `winget validate` pada setiap rilis. Setelah digabungkan ke `microsoft/winget-pkgs`, instal langsung melalui `winget install Yy1.Tools3000` (atau validasi secara lokal dengan `winget install -m packaging/winget`).

### Opsi 2: Unduh Langsung dari GitHub Releases

Dapatkan rilis terbaru dari **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases/latest)**:

- **Penginstal Standar (`Tools3000-vX.Y.Z-Setup.exe`)** — Disarankan untuk penggunaan harian, dengan komponen opsional, mulai otomatis, dan pembaruan di tempat yang mulus.
- **Arsip Portabel (`Tools3000-vX.Y.Z-win-x64-portable.zip`)** — Ekstrak dan jalankan dengan seluruh konfigurasi dan data tersimpan di folder lokal, mendukung pembaruan panas di tempat sekali klik di dalam `Pengaturan -> Tentang`.
- **Checksum (`SHA256SUMS.txt`)** — Hash verifikasi SHA-256 untuk setiap artefak rilis.

> **Persyaratan Sistem**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025, dengan dukungan sumber & kompilasi natif `x64` dan `ARM64` (GitHub Releases saat ini menyediakan penginstal dan paket portabel `x64` siap pakai; perangkat ARM64 dapat dikompilasi secara natif melalui [Panduan Pengembang](../DEVELOPER.md) atau menjalankan paket `x64` secara langsung), membutuhkan Microsoft Edge WebView2 Runtime bawaan. Antarmuka aplikasi mendukung secara natif 8 bahasa (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`), dengan pengaturan bawaan **Ikuti sistem** yang menyesuaikan bahasa tampilan Windows Anda secara otomatis.

### Verifikasi Keamanan & Kepercayaan

Tools3000 dibangun untuk transparansi nol kotak hitam secara menyeluruh (detail lengkap di **[SECURITY.md](../../.github/SECURITY.md)**):

1. **Distribusi Resmi & Verifikasi SHA-256**: Unduh hanya dari saluran resmi (**[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/?lang=id)**, atau **Scoop** — hindari cermin/penyimpanan awan kemasan ulang pihak ketiga) dan verifikasi terhadap `SHA256SUMS.txt` di PowerShell:
   ```powershell
   Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256
   ```
2. **Inspeksi Publik VirusTotal**: Tempelkan SHA-256 artefak mana pun ke **[VirusTotal](https://www.virustotal.com/)** (atau buka tautan hash langsung di catatan Rilis) untuk memeriksa hasil pemindaian multi-mesin secara terbuka.
3. **Kebijakan Penandatanganan Kode (SignPath Foundation)**:
   - Penandatanganan kode gratis disediakan oleh **[SignPath.io](https://signpath.io/)**, sertifikat oleh **[SignPath Foundation](https://signpath.org/)**.
   - **Asal Usul Kompilasi**: Rilis bertanda tangan publik dibangun secara transparan dari kode sumber repositori ini pada runner GitHub-hosted Actions ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)).
   - **Peran Tim**:
     - **Kontributor dan peninjau**: [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
     - **Pemberi persetujuan**: [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
   - **Kebijakan Privasi**: Lihat **[PRIVACY.md](../PRIVACY.md)** — fitur inti berjalan ketat secara lokal tanpa PII, tanpa ID perangkat, dan tanpa pelacakan perilaku; seluruh permintaan keluar opsional (pemeriksaan pembaruan, unduhan model terjemahan/OCR atas pemicu pengguna, sinkronisasi WebDAV/S3 opsional) didokumentasikan penuh dan dapat dinonaktifkan di Pengaturan untuk operasi luring 100%.
   - *Pemberitahuan SmartScreen*: Selama peluncuran sertifikat produksi SignPath masih berlangsung atau sesaat setelah rilis baru sebelum reputasi SmartScreen terkumpul, Windows mungkin menampilkan perintah "Penerbit tidak dikenal". Verifikasi `SHA256SUMS.txt` dan VirusTotal, lalu klik **Info selengkapnya -> Tetap jalankan**, atau bangun dari sumber melalui **[Panduan Pengembang](../DEVELOPER.md)**.
4. **SPDX SBOM Tertanam**: Baik penginstal maupun arsip portabel menyertakan `SBOM.spdx.json` dan `THIRD_PARTY_NOTICES.txt` yang mendokumentasikan setiap dependensi dan lisensi.

---

## Mengapa Saya Membuat Tools3000

Saya sudah menjadi pengguna berat **Everything** selama lebih dari sepuluh tahun. Untuk tangkapan layar dan sematan desktop, saya berpindah-pindah antara **Greenshot**, **FastStone Capture**, **ShareX**, dan **Snipaste** karena membutuhkan penepatan elemen, tangkapan gulir, kaca pembesar, serta OCR luring yang cepat. Untuk riwayat papan klip dan cuplikan teks saya menjalankan **Ditto** dan **AutoHotkey**, untuk gestur tetikus saya beralih dari **WGestures** ke **StrokesPlus**, dan saya mencoba berbagai perekam layar di sela-selanya — bahkan sempat mencoba serius Microsoft **PowerToys**, namun masih kurang beberapa kebutuhan esensial harian sehingga saya kembali dikelilingi deretan aplikasi latar belakang yang padat.

Penampil gambar juga menjadi kekesalan jangka panjang lainnya: penampil gratis pihak ketiga makin penuh iklan pop-up atau kerangka kerja berat, dan setelah Google menghentikan **Picasa**, saya mencoba **FastStone Image Viewer** hingga **Void Image Viewer** (dari pembuat Everything) — namun tidak ada yang terasa semulus dan seringan Picasa klasik di layar 4K modern. Sambil membangun Tools3000, saya memutuskan membuat ulang Penampil Foto Picasa ringan dalam Rust + Direct3D 11 (di bawah 2 MB, nol dependensi eksternal, dapat dipakai sepenuhnya mandiri) sekaligus melengkapi format modern (AVIF, HEIC, WebP, SVG, RAW) dan dukungan High-DPI yang tidak pernah dimiliki versi klasik aslinya.

Suatu hari saya menatap deretan ikon di baki sistem Windows saya dan berpikir: **bagaimana jika semuanya hidup dalam satu aplikasi natif tanpa beban Electron?** Di luar baki sistem yang penuh sesak dan konflik hook global, gangguan kecil harian terus mengusik — OCR bawaan Windows kesulitan pada tangkapan layar teknis multibahasa, dan alat gestur saya sesekali meninggalkan artefak lapisan macet di layar hingga dimulai ulang. Dengan perkakas modern yang membuat proyek sistem solo ambisius menjadi realistis, saya menyingsingkan lengan baju dan membangun **Tools3000** sebagai satu kesatuan C++20 + Rust yang padu.

Agar sepenuhnya transparan kepada pengguna baru: saya telah **menggunakan Tools3000 setiap hari secara internal selama 4 bulan**, secara bertahap menambah fitur dan memperbaiki kendala yang muncul. Awalnya saya tetap menjalankan aplikasi-aplikasi lama sebagai cadangan jika ada yang bermasalah; **kini, baki sistem saya akhirnya bersih — hanya Tools3000 yang tersisa berjalan.**

Tentu saja, konfigurasi Windows di dunia nyata sangat beragam dan kasus tepi baru pasti akan bermunculan. Di era AI, menyempurnakan perangkat lunak sumber terbuka bersama-sama menjadi lebih mudah dari sebelumnya — entah Anda **[membuka laporan isu](https://github.com/yuan278501381/Tools3000/issues)** untuk melaporkan bug atau **berko-kreasi melalui Pull Request**, masukan dan kontribusi Anda sangat kami sambut.

---

## Apa yang Digantikan

Alat tujuan-tunggal khusus masing-masing unggul di alur kerja spesifik yang mendalam. Tools3000 dirancang untuk mencakup 90%+ tugas desktop sehari-hari di dalam **satu aplikasi natif sumber terbuka GPL-3.0 yang konsisten dan bebas iklan**, sembari tetap jujur tentang kapan alat khusus masih lebih unggul:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-workload-3state-en.svg" alt="Tools3000 vs Kompetitor: Siklus Memori Beban Kerja Aktif 3-Keadaan (T0 -> Puncak -> +30d & +60d)" width="100%" />
</p>

> **Jelajahi Secara Interaktif**: Buka **[Pusat Perbandingan 11 Aplikasi & Kalkulator RAM Tumpukan](https://tools3000.org/compare.html?lang=id)** (mendukung metrik ganda Private WS / Commit, duel 1v1 langsung, dan penyaringan sekali klik untuk keunggulan unik kompetitor), atau baca **[Laporan Lengkap Tolok Ukur Perangkat Keras & Matriks 11 Aplikasi](../BENCHMARK_AND_COMPARISON.md)**.
>
> <details>
> <summary><b>Lihat Peta Visual Penggantian 8 Kategori & Batasan Jujur</b></summary>
> <br />
> <img src="https://assets.tools3000.org/images/compare/feature-landscape-en.svg" alt="Peta Fitur 8 Kategori Tools3000 dan Batasan Jujur" width="100%" />
> </details>

| Utilitas Klasik | Alur Kerja Harian yang Dicakup Tools3000 | Kapan Tetap Memakai Alat Khusus |
| :--- | :--- | :--- |
| **Everything** | `Alt + Space` pencarian nama berkas NTFS milidetik, fonetik, marka buku peramban `bm:`, dan pencarian teks penuh dokumen `content:`, plus server CLI / MCP Rust murni 350 KB — berjalan ketat sesuai permintaan | Ketika Anda memerlukan server berkas jaringan HTTP/ETP, pengindeksan kolom properti EXIF/media lengkap, atau skrip lawas yang terikat sintaks `es.exe` |
| **Ditto / Papan Klip Windows `Win + V`** | `Alt + V` riwayat papan klip persisten atomik Rust murni (bertahan melewati mulai ulang) dengan tempel-gabung berurutan & hapus massal `Shift / Ctrl`, teks kaya HTML/RTF, grup kustom, sunting sebaris, dan tempel instan `Alt + 1..9` | Ketika Anda membutuhkan sinkronisasi papan klip LAN waktu-nyata antar beberapa PC atau jelajah papan klip tersinkronisasi awan |
| **Snipaste / Greenshot / PowerToys Text Extractor** | `F1` tangkapan area & anotasi, kaca pembesar garis putus-putus, tangkapan gulir, `F3` sematan desktop berkelompok 120Hz (batas RAM 4K tanpa rugi), Terjemahan di tempat 1:1 pada tangkapan layar, serta antarmuka 16 bahasa yang cepat dan OCR luring lokal 50 bahasa dengan penyuntingan teks di tempat (untuk terjemahan & penyamaran demo) | Ketika Anda bergantung pada penepatan elemen GUI lawas ultra-khusus milik Snipaste atau rantai tangkapan layar CLI kustom |
| **WGestures / StrokesPlus** | Gestur seret-kanan untuk tab/kembali/tutup, pemicu instan tanpa melepas, volume roda gulir tepi layar, sudut panas, bypass gim layar penuh, dan skrip Lua | Ketika Anda membutuhkan gestur kombinasi multi-tombol (mis. tahan-kiri + gestur-kanan), kondisi area jendela yang rumit, atau makro rekaman bertahun-tahun |
| **ShareX / Screen Studio** | Perekaman layar, lapisan penekanan tombol, Studio zoom otomatis instan (pemangkasan bentuk gelombang & zoom otomatis kursor), mengekspor MP4, GIF ringkas Discord/Slack/GitHub, dan WebP animasi | Ketika Anda membutuhkan 80+ alur unggah otomatis awan/S3/FTP/Webhook atau alur pasca-tangkapan FFmpeg yang sangat terkustomisasi |
| **Penampil Foto Picasa / FastStone / Windows Photos** | Rekreasi Rust tanpa dependensi di bawah 2 MB opsional dari penampil Picasa ringan klasik (juga bekerja sepenuhnya mandiri), menghadirkan animasi yang setia plus High-DPI 4K, WebP/AVIF/HEIC/SVG/RAW, dan balik tanpa rugi | Ketika Anda membutuhkan manajemen katalog album Google Picasa lengkap, pengenalan wajah, atau penyuntingan RAW massal khusus |
| **Listary Dialog Jump / PowerToys Pembuka Kunci Berkas** | Pencarian folder sebaris ala Listary di dialog Buka/Simpan Windows dan dialog internal (melindungi nama berkas Simpan Sebagai); Pembuka Kunci Berkas nol-RAM melalui klik kanan Explorer atau halaman bawaan | Alur kerja aksi peluncur kustom Listary lengkap atau forensik handle kernel mendalam |
| **Espanso / Beeftext / Cuplikan AutoHotkey** | Ekspander Teks natif bawaan (siap pakai langsung, nol hook saat mati) dengan pemicu instan/batas, makro tanggal/papan klip/kursor, lewati-otomatis pengelola kata sandi, kotak pasir langsung, dan impor/ekspor JSON | Dialog formulir YAML kompleks, keluaran dinamis perintah shell, atau sinkronisasi konfigurasi lintas platform Linux/macOS |
| **PowerToys FancyZones & Ruang Kerja / AltTab** | Pengelola Jendela Fluent Rust + Slint opsional (0 VRAM, 0 RAM saat mati): SnapZones lapis ganda + kanvas magnetik 1:1, tangkapan Ruang Kerja bingkai merah dengan pintasan desktop, `Alt+Tab` (`1–9` &amp; pencarian) yang bebas diubah ukurannya + `Alt+`` mandiri, serta bingkai semat/fokus tanpa jeda | Utilitas ekosistem PowerToys kompleks di luar manajemen jendela, atau skrip tiling-WM mendalam seperti GlazeWM / Komorebi |
| **AutoHotkey / SharpKeys / CapsLock+** | Pemetaan Papan Ketik visual opsional (pemetaan tombol/pintasan, peluncur program+argumen senyap &amp; pemimpin `Caps+IJKL`) dengan profil per-aplikasi (0 hook saat mati) | Bahasa makro papan ketik programatik penuh atau pemetaan ulang tingkat firmware QMK/VIA |


<details>
<summary><b>Buka Matriks Penggantian Granular 28 Fitur Lengkap &amp; Batasan Jujur (Klik untuk melihat)</b></summary>
<br />

> Setiap dari 28 kemampuan ini dapat dinyalakan/dimatikan secara independen (mati = 0 proses, 0 hook, 0 RAM). Anda juga dapat mencari dan menyaring secara interaktif di **[Meja Kerja Paritas 28 Fitur](https://tools3000.org/compare.html?lang=id#atomic)**.

| Ranah | Kemampuan Granular | Alat Mandiri Umum | Implementasi Tools3000 &amp; Vonis Jujur (Gratis &amp; GPL-3.0) |
| :--- | :--- | :--- | :--- |
| Pencarian &amp; Pratinjau | **1. Pencarian Berkas Seluruh Disk Instan** | Everything / Listary | `Alt+Space` pencarian langsung 3,08 juta NTFS MFT (190 MB Commit, tidur 0 MB); simpan Everything untuk server LAN HTTP/ETP atau drive non-NTFS |
| Pencarian &amp; Pratinjau | **2. Pencarian Dokumen Teks Penuh** | Agent Ransack / Everything 1.5 | `content:` pemindaian SIMD Rust di dalam PDF, Office &amp; kode tanpa hidrasi awan (Pengganti Langsung) |
| Pencarian &amp; Pratinjau | **3. Peluncur Aplikasi, Marka Buku &amp; Perintah** | Flow Launcher / PowerToys Run / Listary | `app:` / `bm:` / `cmd:` aplikasi terpadu, 37 perintah sistem &amp; marka buku Chromium luring dengan Favicon asli (Pengganti Langsung) |
| Pencarian &amp; Pratinjau | **4. Lompat Cepat Dialog Berkas `Ctrl+G`** | Listary Pro / QuickSwitch | Lompat ke folder aktif (`Ctrl+G`) atau cari direktori sebaris (`Ctrl+Shift+G`) di dialog Buka/Simpan tanpa menimpa nama berkas (Gratis vs Berbayar) |
| Pencarian &amp; Pratinjau | **5. Pratinjau QuickLook Bilah Spasi** | QuickLook / PowerToys Peek | RAW/PSD/CAD/3D/Font/ZIP/PDF tanpa plugin, keluar ke 14,5 MB (42,8x lebih ramping dari Peek); simpan QuickLook untuk `.qlplugin` atau hook DOpus/TC |
| Pencarian &amp; Pratinjau | **6. Server MCP AI Lokal &amp; CLI 350 KB** | `es.exe` / Node.js MCP | Biner Rust tanpa dependensi yang menghubungkan Claude, Cursor &amp; Windsurf ke berkas/teks lokal sambil memblokir `.ssh`/`.env` (Opsional) |
| Tangkapan &amp; OCR | **7. Tangkapan Presisi &amp; Area Tersemat** | ShareX / Greenshot / Snipaste | `F1` penepatan UI cerdas, 8 format warna, kaca pembesar garis putus-putus, ulangi `Shift+F1` &amp; prasetel area tersemat (Pengganti Langsung) |
| Tangkapan &amp; OCR | **8. 15 Anotasi Vektor &amp; Bingkai Cantik** | Snipaste PRO / ShareX / CleanShot X | 6 gaya panah, langkah penyembuhan otomatis, hapus OpenCV, sunting teks di tempat &amp; bingkai jendela Canvas/macOS gratis (Gratis vs Berbayar) |
| Tangkapan &amp; OCR | **9. Tangkapan Layar Panjang Bergulir** | ShareX / FastStone Capture / Snagit | Penjahitan otomatis + manual, pembuangan header lengket, pelindung OOM disk &amp; pangkas atas/bawah tanpa rugi (Pengganti Langsung) |
| Tangkapan &amp; OCR | **10. Sematan Desktop 120Hz &amp; Ubah Ukuran 8-Arah** | Snipaste / PowerToys Crop &amp; Lock | `F3` zoom 120Hz + ubah ukuran tepi/sudut 8-arah, mode hantu tembus-klik, -94% RAM dingin 4K &amp; Live Text (Pengganti Langsung) |
| Tangkapan &amp; OCR | **11. Grup Sematan 32 Warna &amp; Ubin Otomatis** | Snipaste | Kelompokkan sematan ke dalam 32 grup warna dengan sakelar instan bilah atas &amp; penyusunan ubin magnetik 1-klik (Pengganti Langsung) |
| Tangkapan &amp; OCR | **12. OCR Luring 50 Bahasa** | PowerToys Text Extractor / Capture2Text | PP-OCRv6 lokal (failover 3-tingkat GPU/CPU) + rekonstruksi tabel gratis; simpan alat spesialis untuk OCR-ke-Word atau matematika LaTeX |
| Tangkapan &amp; OCR | **13. Terjemahan di Tempat 1:1 &amp; Cepat `Alt+X`** | DeepL Desktop / Crow Translate | Saluran ganda bebas kunci + BYOK (OpenAI/DeepSeek/Ollama/DeepL), lapisan 1:1 bersih dengan perlindungan kode &amp; `Alt+X` nol-WebView (Gratis vs Berbayar) |
| Studio &amp; Presenter | **14. Perekam Layar &amp; GIF/WebP Ringkas** | ShareX / ScreenToGif / LICEcap | MP4 tanpa tanda air, GIF &amp; WebP ringkas siap Discord/Slack/GitHub (keluar pada 5,1–10,5 MB); pasangkan ShareX untuk 80+ host unggah otomatis |
| Studio &amp; Presenter | **15. Studio Layar Zoom Otomatis** | FocuSee ($199) / Screen Studio | Ikuti pegas teredam kritis, kemiringan 3D, 49 latar belakang, pangkas gelombang suara, SRT luring &amp; 0 MB kebocoran VRAM; simpan FocuSee untuk potong AI PiP webcam/tautan terhosting |
| Studio &amp; Presenter | **16. Zoom Presenter Langsung (`Ctrl Ganda`) &amp; Sorotan** | Sysinternals ZoomIt / Find My Mouse | Zoom langsung 2,2x halus di mana klik &amp; ketikan tetap berjalan + sorotan &amp; riak klik terjaga di salindia PowerPoint (Pengganti Langsung) |
| Studio &amp; Presenter | **17. OSD Keycast Direct2D Natif** | Keyviz / Carnac | OSD D2D natif ultra-ringan (vs Keyviz 206 MB WebView2), menambat otomatis di area rekaman &amp; aman-PPT; simpan Keyviz untuk keycap mekanikal 3D |
| Gestur &amp; Masukan | **18. Gestur Tetikus Global &amp; Roda Tepi** | WGestures 2 / StrokesPlus.net | Gestur multi-tombol, jeda-untuk-batal, volume/kecerahan roda tepi layar &amp; bypass klik kanan 0ms di 33 aplikasi CAD/3D (Gratis vs Berbayar) |
| Gestur &amp; Masukan | **19. Skrip Otomasi Lua Gestur** | StrokesPlus.net / AutoHotkey | Mesin skrip Lua lokal penuh terikat langsung ke gestur untuk makro multi-langkah &amp; alur CLI — 100% gratis (Gratis vs Berbayar) |
| Gestur &amp; Masukan | **20. Riwayat Papan Klip Persisten (`Alt+V`)** | Ditto / CopyQ / Windows `Win+V` | Persistensi Rust atomik, pengambilalihan `Win+V` bersih, tempel ubah-nama tanpa kehilangan fokus, tempel-seret &amp; OCR gambar; simpan Ditto untuk sinkronisasi P2P LAN |
| Gestur &amp; Masukan | **21. Ekspander Teks Visual (15 Makro)** | Espanso / Beeftext / TextExpander | GUI visual (nol YAML), 15 makro dinamis, kotak pasir langsung &amp; lewati pengelola kata sandi; simpan Espanso untuk Forms/Shell stdout/regex |
| Gestur &amp; Masukan | **22. Pemetaan Papan Ketik &amp; Lapisan CapsLock (Opsional)** | AutoHotkey / PowerToys Keyboard | Pemetaan ulang tombol/pintasan visual, peluncur CLI/aplikasi senyap &amp; pemimpin `Caps+IJKL` dengan profil per-aplikasi dan 0 hook saat mati (Pengganti Langsung) |
| Rangkaian Jendela | **23. Penyusunan Ubin Magnetik SnapZones** | PowerToys FancyZones / AquaSnap | Rust+Slint opsional (0 VRAM, 0 RAM saat mati): SnapZones lapis ganda, keluar 30,2 MB vs FancyZones 247,1 MB (8,2x lebih ramping) (Pengganti Langsung) |
| Rangkaian Jendela | **24. Cuplikan Ruang Kerja &amp; Hub Cepat** | PowerToys Workspaces | Tangkapan sadar folder &amp; proyek IDE, hub cepat yang dapat disematkan &amp; pintasan desktop, keluar 17,0 MB (14,5x lebih ramping) (Pengganti Langsung) |
| Rangkaian Jendela | **25. Pengalih Fluent `Alt+Tab` &amp; `Alt+``** | AltTab / Window Hopper | Pratinjau langsung DWM dua-panel, pencarian instan, lompat `1–9`, dukungan penuh UWP &amp; `Alt+`` sesama aplikasi (Pengganti Langsung) |
| Penampil &amp; Sistem | **26. Penampil Foto Mandiri `<2 MB`** | IrfanView / ImageGlass / FastStone / Picasa | Rekreasi Picasa Rust+D2D tanpa dependensi yang bisa dipakai mandiri — ketajaman 4K &amp; 41 format (RAW/PSD/AVIF/SVG), nol iklan (Pengganti Langsung) |
| Penampil &amp; Sistem | **27. Pembuka Kunci Berkas Nol-Residen** | LockHunter / PowerToys File Locksmith | 0 proses menganggur hingga diklik kanan untuk memeriksa proses pengunci dan membuka berkas membandel dengan bersih (Pengganti Langsung) |
| Penampil &amp; Sistem | **28. Sinkronisasi Awan E2E &amp; Penjaga Tombol Jarak Jauh** | Akun awan berbayar / dotfiles | Sinkronisasi konfigurasi/Lua AES-256-GCM tanpa akun (OneDrive/WebDAV/S3) + pelepas pengubah macet desktop jarak jauh 1 tombol |

</details>
---

## Pintasan Bawaan & Lokasi Data

Semua pintasan dapat disesuaikan di Pengaturan dengan deteksi konflik waktu nyata:

| Pintasan | Aksi |
| :--- | :--- |
| `Alt + Space` | Nyalakan/matikan pencarian instan (mendukung `app:`, `cmd:`, `bm:`, `content:`; `Space` pada hasil membuka pratinjau instan) |
| `Alt + V` | Nyalakan/matikan riwayat papan klip persisten (tempel-gabung berurutan `Shift / Ctrl` & tempel instan `Alt + 1..9`; tersedia juga di menu baki sistem) |
| `F1` / `Shift + F1` | Tangkapan layar area, anotasi & terjemahan 1-klik (`Shift + F1` mengulangi area terakhir; `R` memutar area tersimpan/terbaru) |
| `F3` | Sematkan gambar atau teks papan klip selalu-di-atas |
| Ketuk ganda `Ctrl` | Nyalakan/matikan sorotan kursor |
| `Ctrl + Alt + Backspace` | Lepaskan tombol pengubah desktop jarak jauh yang macet (atau ketuk ganda `Ctrl` kanan) |

### Tempat Menemukan Fitur & Data Lokal

Kompatibilitas penuh dengan folder instalasi dan nama pengguna Windows yang memuat karakter Tionghoa, Jepang, Korea, Sirilik, atau huruf beraksen:

| Fitur / Sumber Daya | Entri Antarmuka / Jalur Penginstal Standar | Jalur Arsip Portabel |
| :--- | :--- | :--- |
| **Cadangan Awan & Folder Sinkronisasi** | `Sistem -> Umum -> Cadangan Awan & Folder Sinkronisasi` (deteksi otomatis OneDrive/Google Drive/Dropbox/iCloud/Nutstore, WebDAV & S3 dengan enkripsi E2E AES-256-GCM opsional) | Sama (kredensial lokal dilindungi via Windows DPAPI; cuplikan pengaman pra-pulih disimpan otomatis) |
| **Jadwal Kebijakan Memori** | `Wawasan & Tentang -> Kebijakan Memori` (jadwal baca-saja 10 aturan tentang penangguhan sesuai permintaan, pembongkaran menganggur & reklamasi otomatis) | Sama |
| **OCR Otomatis Sematan & Pengelola Area** | `Produktivitas -> Tangkapan & Rekam -> Sematan & Area Tetap` (sakelar `Kenali Teks Otomatis Saat Menyematkan` & area tangkapan tersemat) | Sama |
| **Pembuka Kunci Berkas** | `Sistem -> Modul` / `Produktivitas -> Pembuka Kunci Berkas` / `Pusat Kontrol Baki`; juga lewat klik kanan Explorer & Pencarian | Sama (hanya menu tingkat pengguna, nol RAM latar belakang, bersih otomatis saat dimatikan) |
| **Ikon Pencarian / Live Watch / Tingkatan RAM** | `Produktivitas -> Pencarian Berkas` (Gaya Ikon / Live Watch / Memori Layanan); sakelar Live juga ada di bilah status Pencarian | Sama (ikon marka buku dibaca lokal secara luring, nol jaringan) |
| **Paket OCR Luring 50 Bahasa** | `Produktivitas -> OCR & Terjemahan` / Klik kanan sematan `Bahasa OCR`; `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<app-dir>\data\models\ocr\` |
| **Data Papan Klip Persisten** | Diatur di Pusat Kontrol Baki; `%LOCALAPPDATA%\Tools3000\clipboard\` | `<app-dir>\data\clipboard\` |
| **Konfigurasi & Log Diagnostik** | `%LOCALAPPDATA%\Tools3000\config\config.json` & `%LOCALAPPDATA%\Tools3000\logs\tools3000.log` (**Umpan Balik** bilah sisi otomatis menyunting nama pengguna, IP, email & token secara lokal) | `<app-dir>\data\config\` & `<app-dir>\data\logs\` |
| **CLI & Penampil Foto Mandiri** | `C:\Program Files\Tools3000\tools3000-cli.exe` (CLI/MCP) & `Tools3000_Picasa_Viewer.exe` (penampil mandiri) | `<app-dir>\tools3000-cli.exe` & `Tools3000_Picasa_Viewer.exe` |

---

## Privasi & Transparansi Jaringan

- **Utamakan Lokal, Fitur Inti Luring**: Pengindeksan berkas, pencarian teks penuh, riwayat papan klip persisten, OCR luring, anotasi, dan statistik masukan berjalan ketat di mesin Anda — bahkan saat luring. Koneksi keluar hanya terjadi untuk pemeriksaan pembaruan yang dapat dikonfigurasi atau fitur yang Anda picu secara eksplisit (terjemahan, unduhan paket OCR sesuai permintaan, sinkronisasi awan WebDAV/S3 opsional).
- **Nol Data Pribadi, Tanpa Pelacakan, Tanpa Akun**: Tanpa iklan, tanpa tembok masuk, **tanpa log IP, tanpa ID perangkat/UUID, tanpa kuki, dan tanpa telemetri perilaku/clickstream**. Tidak satu pun berkas, nama berkas, item papan klip, teks OCR, maupun ketukan tombol Anda pernah diunggah.
- **Gerbang Pembaruan Sumber Terbuka Transparan (3 Slot Entropi-Rendah Terpisah, Dapat Diinspeksi Langsung Dalam Aplikasi)**: Untuk menghindari batas laju `403` API GitHub anonim sekaligus memahami lingkungan dunia nyata tanpa sidik jari perangkat, pemeriksaan pembaruan menggunakan gerbang sumber terbuka kami [`api.tools3000.org`](../../infra/update-worker/) dengan 3 permintaan `GET` opsional yang terpisah secara fisik (hanya menyimpan hitungan bilangan bulat satu-dimensi di D1, nol IP/ID):
  ```http
  GET https://api.tools3000.org/v1/latest?v=1.6.4&a=x64&o=w11&l=en&p=setup&d=1&w=1&m=1
  GET https://api.tools3000.org/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1          # once/month, no version/OS/modules
  GET https://api.tools3000.org/v1/mod?f=cap,clp,sch,te&ocr=winml_gpu&idx=500k_2m&c=1     # once/month after 72h, no hardware/version
  ```
  Periksa permintaan persis Anda secara langsung atau matikan semua penghitung dalam 1 klik di dalam **`Pengaturan -> Sistem -> Umum -> Privasi & Transparansi Data`** (hanya mengirim `GET /v1/latest` tanpa parameter dan 0 lalu lintas `/v1/env` atau `/v1/mod`), atau nonaktifkan pemeriksaan pembaruan otomatis untuk 100% nol lalu lintas keluar. Audit bidang demi bidang selengkapnya ada di **[PRIVACY.md](../PRIVACY.md)**.
- **Ringan Secara Bawaan**: Setiap modul dinyalakan/dimatikan secara independen, dan layanan pencarian hanya diluncurkan ketat sesuai permintaan (`DEMAND_START`) untuk menjaga jejak menganggur seminimal mungkin.
---

## Umpan Balik & Ko-Kreasi

- **Laporkan Bug**: Cara tercepat adalah dari dalam aplikasi — klik **`Kirim Umpan Balik`** di pojok kiri bawah bilah sisi Pengaturan (atau **`Pengaturan -> Tentang -> Kirim Umpan Balik`**). Anda dapat menempelkan tangkapan layar dengan `Ctrl + V`, dan Tools3000 secara lokal menyunting nama pengguna, email, IP, serta token sebelum mengekspor bundel diagnostik (dengan 1000 baris log terbaru) atau mengisi awal Issue GitHub. Anda juga dapat mengirim langsung melalui **[templat Laporan Bug](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)**.
- **Bagikan Gagasan**: Usulkan fitur melalui **[Permintaan Fitur](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** atau bergabung di **[GitHub Discussions](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Ko-Kreasi**: Pull Request (buatan manusia atau dibantu AI) sangat disambut — lihat **[Panduan Pengembang](../DEVELOPER.md)** dan **[Panduan Pemaketan](../../packaging/README.md)**.

---

## Riwayat Bintang

<a href="https://www.star-history.com/#yuan278501381/tools3000&Date">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date&theme=dark" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
   <img alt="Tools3000 Star History Chart" src="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
 </picture>
</a>

---

## Ucapan Terima Kasih

Tools3000 berdiri di atas bahu komunitas dan proyek sumber terbuka yang luar biasa:

- **Penandatanganan Kode**: Penandatanganan kode gratis disediakan oleh **[SignPath.io](https://signpath.io/)**, sertifikat oleh **[SignPath Foundation](https://signpath.org/)**.
- **Pustaka Sumber Terbuka Inti**: **[FFmpeg](https://ffmpeg.org/)** (dengan `x264`, `libvpx`, `Opus`, `OpenH264`), **[OpenCV](https://opencv.org/)**, **[Slint](https://slint.dev/)**, **[Lua](https://www.lua.org/)** & **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[React](https://react.dev/)**, **[Lucide Icons](https://lucide.dev/)**, dan **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)** (teks lisensi lengkap dan SBOM disertakan di setiap rilis sebagai `THIRD_PARTY_NOTICES.txt` dan `SBOM.spdx.json`).
- **Model AI Terbuka (Unduhan Opsional Sesuai Permintaan)**: **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** (`PP-OCRv6` / `PP-OCRv4`, Apache-2.0) & **[RapidOCR](https://github.com/RapidAI/RapidOCR)** (Apache-2.0) untuk antarmuka 16 bahasa, OCR luring lokal 50 bahasa, dan **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** (`andraniksargsyan/migan`, MIT) untuk pengisian gambar cerdas opsional.
- **Inspirasi Sumber Terbuka**: **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)** (MIT) atas gagasan interaksi di balik Alih Cepat dua-panel yang dapat diubah ukurannya (`Alt+Tab`).

---

## Dokumentasi & Lisensi

- **Pengembangan, Privasi & Keamanan**: Panduan kontribusi di **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)**; kompilasi & arsitektur di **[Panduan Pengembang](../DEVELOPER.md)**; kebijakan privasi & transparansi jaringan di **[PRIVACY.md](../PRIVACY.md)**; kebijakan keamanan di **[SECURITY.md](../../.github/SECURITY.md)**; riwayat rilis di **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**.
- **Penandatanganan Kode**: Penandatanganan kode gratis disediakan oleh **[SignPath.io](https://signpath.io/)**, sertifikat oleh **[SignPath Foundation](https://signpath.org/)**.
- **Penggunaan yang Diperbolehkan**: Fitur penyuntingan teks dan pembersihan gambar bawaan ditujukan semata-mata untuk dokumentasi yang sah, terjemahan, dan penyamaran privasi demo — tidak pernah untuk memalsukan catatan, obrolan, laporan keuangan, dokumen resmi, atau menghapus tanda air hak cipta pihak ketiga (lihat **[SECURITY.md](../../.github/SECURITY.md)**).
- **Lisensi**: Dirilis di bawah **[GNU GPL v3.0](../../LICENSE)** (dengan [Pengecualian Tautan Windows / WebView2](../../LICENSE-EXCEPTION.md)).
- **Dukungan & Sponsor**: Tools3000 100% gratis, sumber terbuka GPL-3.0, bebas iklan, dan mengutamakan penggunaan luring. Jika membantu menghemat waktu Anda setiap hari, Anda dapat mendukung biaya domain, infrastruktur, dan pengembangan secara sukarela di **[Afdian](https://ifdian.net/a/tools3000)** (mendukung kartu internasional, PayPal, Alipay & WeChat Pay).
- **Hak Cipta**: `Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors` · [@yuan278501381](https://github.com/yuan278501381)
