<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Windows için hafif, %100 saf yerel hepsi bir arada masaüstü üretkenlik paketi — C++20 & Rust (GPUI 0.3 / Slint / Direct2D) ile geliştirildi, sıfır Electron ve sıfır WebView2**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · [Español](README.es.md)<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · **Türkçe** · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#yükleme-ve-kurulum)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#yükleme-ve-kurulum)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[Resmi Web Sitesi](https://tools3000.org/?lang=tr)** · **[Karşılaştırma & Kıyaslamalar](https://tools3000.org/compare.html?lang=tr)** · **[Son Sürümü İndir](#yükleme-ve-kurulum)** · **[Tam Özellik Kataloğu (28 Araç & 15 Demo)](../FEATURES.md)** · **[Sıkça Sorulan Sorular FAQ](#sıkça-sorulan-sorular-faq)** · [Gizlilik](../PRIVACY.md) · [Geliştirici Rehberi](../DEVELOPER.md)

</div>

<br />

Tools3000; **anında NTFS ve SMB/NAS/UNC paylaşımları ile bağlama noktalarında dosya, uygulama, komut, yer imi, Web araması ve Hızlı Başlatma Merkezi (ayrıca Directory Opus 13 Everything IPC, Dosya Gezgini'nde Yazarak Arama, CLI ve yerel yapay zeka MCP), tam metin belge araması, yerel QuickLook önizleme (Dosya Gezgini / DOpus 13 / 360 Desktop), Geri Dönüşüm Kutusu destekli kalıcı pano geçmişi, yapay zeka planlamalı yerel To Do, bağımsız çok motorlu Çevirmen, Eylem İş Akışları 2.0 ve uygulamaya özel Süper Panel (tek hamlede alan bırakma tetiklemesi ve `Alt + Sol Sürükleme` şeffaf tetikleyicileri), joker/regex ve betik çalıştırmalı Metin Genişletici, isteğe bağlı Pencere Yöneticisi (SnapZones / Çalışma Alanları / Fluent Alt+Tab), Fare ve Klavye Yeniden Eşleyici (çoklu uygulama grupları ve `F13–F24`), Dosya İletişim Kutusu hızlı atlama (WPS dahil), sıfır yerleşik Dosya Kilidi Açıcı, Kaydırmalı Yakalama 2.0 (çift yönlü/çok yönlü geri dönüp tamamlama) ve Kolaj Tezgahı, hassas işaretleme ve 120Hz sabitlemeler (GIF oynatma ve yerinde yeniden işaretleme ile), 50 dilli çevrimdışı OCR ve 1:1 yerinde çeviri, otomatik yakınlaştırmalı ekran Studio'su, genel fare/sallama hareketleri ve 8 bölgeli çok monitörlü Sıcak Köşeler ile isteğe bağlı `<2 MB` bağımsız Rust Picasa fotoğraf görüntüleyicisini** tek bir tutarlı yerel Windows paketinde birleştirir. **Sıfır Electron ve sıfır WebView2 çalışma zamanı yüküyle** %100 yerel olarak **C++20 + Rust (GPUI 0.3 / Slint / Direct2D)** üzerine inşa edilmiştir; en az ayrıcalıklı Medium-IL arayüz barındırma, işlem dışı Shell/COM çökme izolasyonu, sabitleme/Studio otomatik çökme kurtarma, gerçek sızıntısız Taşınabilir Mod, 16 dilli arayüz (Arapça RTL dahil) ve tam `x64` / `ARM64` ile çok oturumlu Windows Server desteği sunar.

> **Hızlı Kurulum** — **[Kurulum `.exe` / Taşınabilir `.zip` (Son Sürüm)](https://github.com/yuan278501381/Tools3000/releases/latest)** paketini indirin veya **Scoop** ile kurun (`winget install Yy1.Tools3000` bildirimi [`packaging/winget/`](../../packaging/winget/) içinde yer alır):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Genel Bakış

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Tools3000 Temel Yetenekler Özeti" width="100%" />
</p>

## Öne Çıkanlar ve Canlı Demolar

| Alan | Dahil Edilen Saf Yerel Yetenekler (Her Modül Bağımsız Açılıp Kapanır) |
| :--- | :--- |
| **Arama ve Önizleme** | `Alt + Space` / `Win + S` Everything düzeyinde NTFS + **SMB/NAS/UNC ve bağlama noktası** araması, **Directory Opus 13 IPC**, Hızlı Başlatma Merkezi, Dosya Gezgini'nde Yazarak Arama, `content:` Rust SIMD tam metin taraması, çevrimdışı gerçek Favicon'lu yer imleri, `Space` yerel GPUI QuickLook (Gezgin / DOpus 13 / 360 Desktop), `Ctrl + G` Dosya İletişim Kutusu atlama (WPS dahil) ve 350 KB yerel yapay zeka MCP CLI |
| **Yakalama, Sabitleme ve Studio** | `F1` akıllı yaslamalı işaretleme (Dolu ve İçi Boş Konik Oklar, Akıllı Silgi, ince çizgili/yırtık kenarlı Güzellik Kabukları, buzlu cam arayüz), **Kaydırmalı Yakalama 2.0** (dikey/yatay/çok yönlü geri dönüp tamamlama + görünüm radarı) ve **Kolaj Tezgahı**, `F3` 120Hz çerçevesiz/gruplanmış sabitlemeler (yerinde yeniden işaretleme, `Alt+Tekerlek` %1 yakınlaştırma, GIF oynatma, çökme kurtarma ve `Shift+F3` geri dönüşüm kutusu), filigransız kesintisiz otomatik yakınlaştırmalı Studio (MP4 / GIF / WebP) |
| **OCR ve Çeviri** | 50 dilli yerel PP-OCRv6 çevrimdışı OCR (yavaş GPU otomatik düşürme, tablo Markdown/CSV, metin panelinde tek tıkla çeviri ve isteğe bağlı Çok Modlu Vision OCR), temiz 1:1 yerinde ekran görüntüsü çevirisi, ayrıca bağımsız çok motorlu GPUI Çevirmen (`Alt + Shift + T`: Claude / BYOK / Ollama / Sözlük / Anki) |
| **İş Akışları, Pano ve Giriş** | **Eylem İş Akışları 2.0** ve **uygulamaya özel Süper Panel** (tek hamlede alan bırakma tetiklemesi, `Alt + Sol Sürükleme` şeffaf tetikleyicileri ve canlı deneme alanı), `Alt + V` / `Win + V` 5.000 öğeli Rust pano geçmişi (Geri Dönüşüm Kutusu ve kategori bazlı yoğunluk), yerel To Do (`Alt + Shift + D`, yapay zeka planlama ve MS To Do eşitleme), **Metin Genişletici** (15 makro, joker/regex ve betik çalıştırma), genel fare/sallama hareketleri, **8 bölgeli Sıcak Köşeler**, **Fare ve Klavye Yeniden Eşleyici** (çoklu uygulama grupları ve `F13–F24`) |
| **Pencereler, Dayanıklılık ve Görüntüleyici** | İsteğe bağlı Rust + Slint Pencere Yöneticisi (SnapZones + tekerlekle düzen değiştirme, doğrulanmış Çalışma Alanları, Fluent `Alt+Tab` / ``Alt+` `` — kapalıyken 0 RAM), **Medium-IL Arayüz + işlem dışı Shell/COM izolasyonu + gerçek Taşınabilir Mod**, sıfır yerleşik Dosya Kilidi Açıcı, `Çift Ctrl` 2,2x canlı sunum yakınlaştırması ve Keycast, `<2 MB` bağımsız Rust Picasa Görüntüleyici (yerel yazdırma ile) |

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Anında arama ve Boşluk tuşu QuickLook önizleme" width="100%" /><br />
      <sub><b>Anında Arama &amp; Yerel QuickLook</b> · Dosyalar, uygulamalar, çevrimdışı yer imleri &amp; Web Araması</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="50 dilli çevrimdışı OCR ve Canlı Metin" width="100%" /><br />
      <sub><b>50 Dilli Çevrimdışı OCR &amp; Canlı Metin</b> · Seçin, işaretleyin, tablo CSV &amp; Vision OCR</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Temiz 1:1 yerinde ekran görüntüsü çevirisi" width="100%" /><br />
      <sub><b>1:1 Yerinde &amp; Çok Motorlu Çeviri</b> · Kod korumalı katman + bağımsız GPUI penceresi</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Ekran kaydedici ve otomatik yakınlaştırmalı Studio" width="100%" /><br />
      <sub><b>Ekran Kaydedici &amp; Otomatik Yakınlaştırmalı Studio</b> · Yaylı takip yakınlaştırma, MP4, kompakt GIF &amp; WebP</sub>
    </td>
  </tr>
</table>

> **Tam Vitrini Keşfedin**: **15 animasyonlu canlı demonun tamamını, 17 modül ayrıntısını, varsayılan kısayolları, yerel veri yollarını ve 28 özellikli ayrıntılı değiştirme matrisini** **[docs/FEATURES.md](../FEATURES.md)** dosyasında inceleyin.

<details>
<summary><b>Hızlı Özet: Yerini Aldığı 10 Klasik Yardımcı Araç &amp; Dürüst Sınırlar</b> (Tam 28 maddelik matris docs/FEATURES.md içinde)</summary>
<br />

| Klasik Yardımcı Araç | Tools3000 Kapsamı (GPL-3.0) | Özel Aracı Tutmanız Gereken Durumlar |
| :--- | :--- | :--- |
| **Everything** | `Alt+Space` / `Win+S` NTFS MFT/USN + **SMB/NAS/UNC ve bağlama noktası** dizinleme, **Directory Opus 13 IPC**, fonetik, `bm:`, `content:` ve 350 KB MCP (`DEMAND_START`) | HTTP/ETP yerel ağ sunucusu, EFU dosya listeleri veya EXIF/karma ön dizinleme |
| **Ditto / Win+V** | `Alt+V` / `Win+V` 5.000 öğeli Rust geçmişi, **Geri Dönüşüm Kutusu geri alma**, birleşik yapıştırma, gruplar, kategori yoğunluğu ve odak kaybetmeden yeniden adlandırma yapıştırması | LAN P2P Friends eşitlemesi veya ChaiScript kancaları |
| **Snipaste / PixPin** | `F1` işaretleme (ince/yırtık Güzellik Kabukları), **Kaydırmalı Yakalama 2.0 (çok yönlü geri tamamlama)**, **Kolaj Tezgahı**, `F3` 120Hz çerçevesiz/gruplu sabitlemeler (yerinde yeniden düzenleme, GIF, çökme kurtarma), 50 dilli OCR ve 1:1 çeviri | macOS/Linux eşdeğerliği, Word/LaTeX'e OCR aktarımı veya özel CLI yakalama zincirleri |
| **WGestures / StrokesPlus** | Sağ sürükleme, **sınırlayıcı kutu yakalama** ve 3 konumlu sallama hareketleri, 33 CAD/3D uygulamada 0ms atlama, **8 bölgeli Sıcak Köşeler**, kenar tekerleği ve `t3k.*` Lua | Çok modlu çarpma/çizme sürtünme kenarları |
| **ShareX / FocuSee** | Filigransız kayıt, Keycast ve **çökme kurtarma** destekli kesintisiz otomatik yakınlaştırmalı Studio (MP4 / GIF / WebP) | 80+ otomatik yükleme sunucusu, web kamerası PiP yapay zeka kesimi/prompter veya bulut video bağlantıları |
| **Picasa / FastStone** | İsteğe bağlı `<2 MB` bağımsız Rust+D2D görüntüleyici (41 biçim, 4K HiDPI, **yerel yazdırma**, `Ctrl+Shift+O` OCR) | Tam albüm kataloğu yönetimi, yüz tanıma veya toplu RAW düzenleme |
| **Listary / File Locksmith** | `Ctrl+G` / `Ctrl+Shift+G` Aç/Kaydet, **WPS** ve WinRAR iletişim kutusu atlama, **Dosya Gezgini'nde Yazarak Arama** ve Hızlı Başlatma Merkezi; 0 RAM Dosya Kilidi Açıcı | Tam Listary harici eklenti ekosistemi veya çekirdek sürücüsü düzeyinde tanıtıcı adli analizi |
| **Espanso / AHK Parçacıkları** | Görsel GUI Metin Genişletici (15 makro, **joker/regex tetikleyicileri ve betik stdout çalıştırma**, CJK noktalama eşleştirme, parola yöneticisi atlama) | Etkileşimli YAML formları veya Linux/macOS arası yapılandırma eşitlemesi |
| **PowerToys (Pencere/Peek)** | İsteğe bağlı Rust+Slint SnapZones (tekerlek geçişi), doğrulanmış Çalışma Alanları, Fluent `Alt+Tab` ve GPUI QuickLook (**Gezgin / DOpus 13 / 360 Desktop**) | Niş PowerToys sistem araçları (MWB, Hosts/Env) veya i3 tarzı döşemeli pencere yöneticileri |
| **AutoHotkey / CapsLock+** | İsteğe bağlı görsel **Fare ve Klavye Yeniden Eşleyici** (**çoklu uygulama grupları**, `F13–F24`, `Caps+IJKL` lideri) ve **tek hamlede `Alt+Sürükleme` iş akışları** (kapalıyken 0 kanca) | Tam programlanabilir makro dilleri veya QMK/VIA donanım yazılımı eşlemesi |

</details>

---

## Gerçek Dünya Kıyaslamaları

8 ayrı yardımcı araca karşı tek bir yerel C++20 + Rust mikro çekirdeği — **3,08 milyon gerçek NTFS dosyası** üzerinde **40 izole Windows 11 donanım çalıştırmasında** tam Private WS, Private Commit ve GPU VRAM açıklamasıyla ölçülmüştür:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

> **v1.7.0 Saf Yerel Mimari Notu**: Yukarıdaki 40 izole çalıştırma, Tools3000'in hâlâ yönetilen bir WebView2 barındırıcısı kullandığı **v1.5.7 / v1.6.x** donanım denetimimizden olduğu gibi korunmuştur — ölçülmemiş sayıları asla uydurmayız. **v1.7.0** itibarıyla tüm WebView2 / Edge çalışma zamanları saf yerel **Rust GPUI 0.3 + Slint + Direct2D** lehine fiziksel olarak kaldırılmış, tarihsel ~312 MB gizli WebView2 commit ayak izi ve 155 sn kapanma beklemesi tamamen ortadan kalkmıştır. **[tools3000.org/compare.html](https://tools3000.org/compare.html?lang=tr)** adresinden etkileşimli inceleyin veya **[40 Çalıştırmalık Tam Donanım Raporunu](../BENCHMARK_AND_COMPARISON.md)** denetleyin.

---

## Yükleme ve Kurulum

- **Scoop (Önerilen — güncellemeler boyunca `data/` içinde ayarları koruyan gerçek taşınabilir mod)**:
  ```powershell
  scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
  ```
- **WinGet**: Resmi `Yy1.Tools3000` bildirimleri [`packaging/winget/`](../../packaging/winget/) içinde yer alır (her sürümde `winget validate` ile doğrulanır; `microsoft/winget-pkgs` birleştirmesi sonrası `winget install Yy1.Tools3000` çalıştırabilirsiniz).
- **GitHub Releases ([Son Kararlı Sürüm](https://github.com/yuan278501381/Tools3000/releases/latest))**:
  - `Tools3000-vX.Y.Z-Setup.exe` — Bileşen seçimi, otomatik başlatma ve sorunsuz yükseltme sunan standart kurulum (eski WebView2 dosyalarını otomatik temizler).
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — Tüm verileri `data/` altında tutan çıkar-çalıştır taşınabilir arşiv; `Ayarlar -> Hakkında` üzerinden uygulama içi sıcak güncelleme destekler.
  - `SHA256SUMS.txt` — Her dosya için kriptografik sağlama toplamları.
  - **Pre-release / Beta Kanalı**: Erken test derlemeleri GitHub Pre-releases (`vX.Y.Z-beta.N`) olarak yayınlanır ve kararlı kullanıcıları etkilemeden `Ayarlar -> Hakkında -> Güncelleme Kanalı` üzerinden isteğe bağlı etkinleştirilebilir.

> **Sistem Gereksinimleri**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025; yerel `x64` ve `ARM64` kaynak desteği (GitHub Releases önceden derlenmiş `x64` sunar; ARM64 cihazlar [Geliştirici Rehberi](../DEVELOPER.md) ile yerel derleyebilir veya `x64` çalıştırabilir). **%100 saf yerel C++20 + Rust (GPUI 0.3 / Slint / Direct2D) — sıfır Electron ve sıfır WebView2 çalışma zamanı gerekir.** Windows dilinizle otomatik eşleşen 16 arayüz dili (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`, `de-DE`, `fr-FR`, `pl-PL`, `tr-TR`, `vi-VN`, `it-IT`, `id-ID`, `ar-SA`) ile gelir.

### Güvenlik Doğrulaması ve Güven

Tam denetim politikası **[SECURITY.md](../../.github/SECURITY.md)** içindedir:

1. **Resmi Kanallar ve SHA-256**: Yalnızca **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/?lang=tr)** veya **Scoop** üzerinden indirin ve `Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256` ile `SHA256SUMS.txt` karşısında doğrulayın.
2. **VirusTotal ve SPDX SBOM**: Her dosyanın SHA-256 değeri **[VirusTotal](https://www.virustotal.com/)** üzerinde herkese açık incelenebilir; her sürüm `SBOM.spdx.json` ve `THIRD_PARTY_NOTICES.txt` içerir.
3. **Kod İmzalama Politikası (SignPath Foundation)**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**. Herkese açık imzalı sürümler GitHub-hosted Actions çalıştırıcılarında şeffaf biçimde derlenir ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)); Committers, Reviewers & Approvers: [Yy1 (@yuan278501381)](https://github.com/yuan278501381). Yeni sürümler SmartScreen itibarı kazanırken `SHA256SUMS.txt` doğrulayıp **Ek bilgi -> Yine de çalıştır** seçeneğine tıklayın veya kaynaktan derleyin.
4. **Kötü Amaçlı Yorumlara Karşı Politika**: Bakımcılar, Issues veya Discussions içinde sizden **asla** `Win+R` tuşlarına basmanızı veya harici bir PowerShell tek satırlık komutunu (`irm ... | iex`) çalıştırmanızı istemez. Bu tür yorumlar otomatik zararlı yazılım spamıdır — asla çalıştırmayın ve derhal bildirin.

---

## Sıkça Sorulan Sorular (FAQ)

### 1. Bu kadar çok yerleşik özellik birbirini yavaşlatır mı, RAM'i şişirir mi veya tüm uygulamayı birlikte çökertir mi?
Hayır. Tools3000 **sıkı modüler izolasyon ve sıfır boşta yük** ilkeleriyle tasarlanmıştır:
- **Kapalıysa maliyeti sıfır**: Her modülün bağımsız anahtarı vardır. Devre dışı bırakılan modüller **0 işlem, 0 kanca ve 0 MB RAM** kullanır (örneğin Pencere Yöneticisi / `Tools3000_WindowKit.exe` varsayılan olarak tamamen kapalıdır ve etkinleştirene kadar tek bir işlem bile başlatmaz).
- **İşlem izolasyonu, çökme sınırlama ve WAL kurtarma**: Ağır veya yüksek riskli alt sistemler çekirdek `Tools3000.exe` mikro çekirdeğinden fiziksel olarak ayrılmıştır — arayüz yüzeyleri en az ayrıcalıklı Medium-IL `Tools3000_GpuiHost.exe` içinde çalışır (çekirdek yönetici olarak çalışsa bile genel sürükle-bırak korunur), pencere yönetimi `Tools3000_WindowKit.exe` içinde, NTFS/SMB dizinleme `Tools3000_Service.exe` içinde yürütülür; yüksek riskli üçüncü taraf Shell/COM çağrıları ile OCR / kayıt / kodlama işleri ise ana uygulamayı asla donduramayacak veya çökertemeyecek izole kısa ömürlü çalışanlarda (boşta 0 MB) yürütülür. Masaüstü sabitlemeleri ve Ekran Studio'su, beklenmedik çıkışlarda çalışmanızı korumak için çökme kurtarma anlık görüntüleri saklar.
- **Saf yerel sıfır WebView2, Ed25519 güncellemeleri ve soğuk yol bellek iadesi**: v1.7.0 itibarıyla sıfır Electron ve sıfır WebView2 çalışma zamanı bulunur; uygulama içi güncellemeler resmi Ed25519 bildirim imzalarını doğrular, taşınabilir mod `data/` içinde %100 sızıntısız kalır ve soğuk yol `trimWorkingSet` geri kazanımı ağır görevler bittiğinde boş fiziksel belleği Windows'a iade eder.

### 2. Tools3000 neden Yönetici olarak çalıştırmayı öneriyor? Yönetici ayrıcalıkları olmadan kullanabilir miyim?
Evet — günlük özelliklerin çoğu standart kullanıcı ayrıcalıklarıyla sorunsuz çalışır. Yükseltme yalnızca iki özel Windows güvenlik sınırı için gereklidir:
1. **NTFS MFT / USN anında dizinleme**: Doğrudan MFT okuma yükseltilmiş birim erişimi gerektirir; Tools3000 bunu zaten kesinlikle talep üzerine başlayan (`DEMAND_START`) **`Tools3000_SearchService`** Windows hizmetine ayırmıştır — Windows açılışında asla başlamaz, yalnızca Arama'yı açıkça çağırdığınızda çalışır.
2. **Windows UIPI (Kullanıcı Arayüzü Ayrıcalık İzolasyonu)**: Windows, standart işlemlerin yükseltilmiş pencerelere (Görev Yöneticisi, yönetici terminalleri veya yönetici IDE'ler gibi) giriş göndermesini veya hareket/kısayol yakalamasını engeller. Yönetici olarak çalıştırmak fare hareketlerinin, genel kısayolların, klavye eşlemenin ve Dosya Kilidi Açıcı'nın yükseltilmiş uygulamalar üzerinde kesintisiz çalışmasını sağlar. Yükseltme olmadan, yükseltilmiş pencereleri hedefleyen eylemler dışında her şey normal çalışır.

### 3. Tools3000 Windows sistem yapılandırmamı veya kayıt defterini değiştirir mi? Tam olarak nereye dokunur?
Tools3000 sıkı bir müdahalesiz politika izler: **asla `C:\Windows\Fonts` içine yazmaz, `explorer.exe` içine DLL enjekte etmez ve Grup İlkesi ya da `hosts` dosyasını değiştirmez**. **Taşınabilir ZIP `HKLM` üzerine sıfır yazma yapar**.
- **Çalışma zamanı kullanıcı düzeyinde yazmalar (yalnızca `HKCU`, tamamı isteğe bağlı ve kapatıldığında otomatik temizlenir)**: isteğe bağlı başlangıç `HKCU\...\Run`, Dosya Kilidi Açıcı (`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`) ve Sağ Tık Resim Sabitleme (`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`) için saf statik komutlu Gezgin bağlam menüleri ile isteğe bağlı Picasa Görüntüleyici dosya ilişkilendirmeleri/tercihleri.
- **Yalnızca Standart Kurulum**: standart Windows Program Ekle/Kaldır kaldırma meta verilerini, talep üzerine çalışan `Tools3000_SearchService` (`DEMAND_START`) hizmetini ve isteğe bağlı otomatik başlatma Zamanlanmış Görevini kaydeder. Herhangi bir özelliği kapatmak veya kaldırmak tüm girdilerini temizce geri yükleyip kaldırır.

### 4. Tüm ayarlarımı, hareketlerimi, To Do listelerimi ve pano geçmişimi yeni bir bilgisayara nasıl yedekler veya taşırım?
Birleşik **`.t3kpack` v2** yapılandırılabilir yedekleme biçimini (eski `.t3kbak` anlık görüntüleriyle geriye uyumlu) kullanmak için **`Ayarlar -> Sistem -> Genel -> Yedekleme ve Eşitleme`** ekranını açın:
- **Ayrıntılı seçim**: Dahil edilecek modülleri seçin (genel yapılandırma, kısayollar, fare hareketleri ve Lua betikleri, Metin Genişletici, To Do listeleri, Pencere Yöneticisi düzenleri/Çalışma Alanları vb.) ve kalıcı pano geçmişini **Metin / Renk / Resim / Dosya** bazında ince filtreleyin.
- **Esnek hedefler ve uçtan uca şifreleme**: Tek bir yerel `.t3kpack` dosyasını dışa/içe aktarın, yerel bulut klasörleriyle (OneDrive, Google Drive, Dropbox, iCloud, Nutstore) eşitleyin veya isteğe bağlı yerel **AES-256-GCM** uçtan uca şifrelemeyle kendi **WebDAV** ya da **S3 uyumlu** depolamanıza bağlanın. Kimlik bilgileri Windows DPAPI ile mühürlenir ve her geri yükleme öncesinde otomatik olarak yerel bir güvenlik anlık görüntüsü kaydedilir.

### 5. Tools3000 hangi ağ isteklerini yapar ve %100 çevrimdışı çalışabilir mi?
Temel yetenekler (dosya/içerik araması, pano, To Do, çevrimdışı OCR, işaretleme, kayıt, hareketler, görüntüleyici) **sıfır hesap, sıfır reklam, sıfır IP günlüğü ve sıfır cihaz kimliği/UUID ile %100 çevrimdışı** çalışır. Dosyalarınızdan, panonuzdan, ekran görüntülerinizden veya tuş vuruşlarınızdan hiçbir şey yüklenmez. İsteğe bağlı güncelleme denetimleri, fiziksel olarak ayrılmış üç düşük entropili tamsayı sayaç yuvasıyla açık kaynaklı [`api.tools3000.org`](../../infra/update-worker/) uç geçidimizi kullanır; **`Ayarlar -> Sistem -> Genel -> Gizlilik ve Veri Şeffaflığı`** içinden tam isteklerinizi canlı inceleyebilir, tek tıkla anonim sayaçları kapatabilir veya %100 sıfır giden trafik için otomatik güncelleme denetimlerini devre dışı bırakabilirsiniz. Alan bazlı tam denetim **[PRIVACY.md](../PRIVACY.md)** dosyasındadır.

---

## Geri Bildirim, Hikaye ve Açık Kaynak Teşekkürleri

<details>
<summary><b>Tools3000'i Neden Geliştirdim</b> — Tek amaçlı araçlarla dolu bir sistem tepsisini tek bir tutarlı yerel paketle değiştirmek</summary>
<br />
On yıllık Everything kullanımının ardından Snipaste, FastStone, ShareX, Ditto, WGestures, AutoHotkey, PowerToys ve Picasa arasında gidip gelirken tepsi kalabalığından, çakışan kancalardan, reklamlı görüntüleyicilerden ve Electron şişkinliğinden yoruldum. C++20 + Rust ile sıfırdan inşa edilip her gün bizzat kullanılan Tools3000, bugün kendi sistem tepsimde kalan tek üretkenlik aracıdır. Hata bildirimleri ve Pull Request'ler (insan veya yapay zeka destekli) her zaman memnuniyetle karşılanır.
</details>

- **Geri Bildirim ve Birlikte Geliştirme**: Çift kanallı bildirim (**GitHub Issue** veya **Girişsiz Anında Gönderim**), 10 kurallı otomatik yerel gizlilik maskelemesi ve `Ctrl+V` çoklu görsel ekleme için Ayarlar'ın sol alt köşesindeki **`Geri Bildirim Gönder`** düğmesine tıklayın veya doğrudan **[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** / **[Discussion](https://github.com/yuan278501381/Tools3000/discussions)** açın.
- **Destek ve Sponsorluk**: Tools3000 %100 ücretsiz, GPL-3.0 açık kaynaklı, reklamsız ve çevrimdışı önceliklidir. Her gün zaman kazandırıyorsa alan adı, altyapı ve yapay zeka geliştirme giderlerine isteğe bağlı olarak **[Afdian](https://ifdian.net/a/tools3000)** üzerinden destek olabilirsiniz (WeChat Pay, Alipay, uluslararası kartlar ve PayPal desteklenir).
- **Teşekkürler**: Free code signing provided by **[SignPath.io](https://signpath.io/)** / **[SignPath Foundation](https://signpath.org/)**. **[GPUI](https://www.gpui.rs/)**, **[Slint](https://slint.dev/)**, **[FFmpeg](https://ffmpeg.org/)**, **[OpenCV](https://opencv.org/)**, **[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[Lucide Icons](https://lucide.dev/)**, **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**, **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)**, **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** ile geliştirildi ve **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)** projesinden ilham alındı.
- **Belgeler ve Lisans**: **[Tüm Özellikler](../FEATURES.md)** · **[Geliştirici Rehberi](../DEVELOPER.md)** · **[Saf Yerel Mimari](../ARCHITECTURE_V2_NATIVE.md)** · **[PRIVACY.md](../PRIVACY.md)** · **[SECURITY.md](../../.github/SECURITY.md)** · **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)** · **[GNU GPL v3.0](../../LICENSE)** altında yayımlanmıştır ([Windows Sistem Bağlama İstisnası](../../LICENSE-EXCEPTION.md) ile).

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
