<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Windows için hafif, yerel ve hepsi bir arada masaüstü üretkenlik paketi**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · [Español](README.es.md)<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · **Türkçe** · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#indirme-ve-kurulum)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#indirme-ve-kurulum)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[Resmi Web Sitesi](https://tools3000.org/?lang=tr)** · **[Karşılaştırma ve Kıyaslamalar](https://tools3000.org/compare.html?lang=tr)** · **[Son Sürümü İndir](#indirme-ve-kurulum)** · [Genel Bakış](#genel-bakış) · [Canlı Demolar](#canlı-özellik-demoları) · [Güvenlik ve Güven](#güvenlik-doğrulaması-ve-güven) · [Neden Tools3000](#tools3000i-neden-geliştirdim) · [Nelerin Yerini Alır](#nelerin-yerini-alır) · [Katkıda Bulunun](#geri-bildirim-ve-birlikte-geliştirme) · [Geliştirici Rehberi](../DEVELOPER.md)

</div>

<br />

Tools3000; günlük **dosya, uygulama, sistem komutu ve gerçek Favicon destekli tarayıcı yer imi araması (Live Watch, 3 RAM katmanı ve CLI / MCP ile), belge içeriği araması, kalıcı Pano geçmişi, yerel Metin Genişletici, yerel Pencere Yöneticisi (SnapZones, Çalışma Alanları ve Fluent Alt+Tab), Klavye Yeniden Eşleyici, satır içi Dosya İletişim Kutusu araması, Dosya Kilidi Açıcı, Kaydırmalı yakalama, hassas işaretleme, gruplandırılmış masaüstü sabitlemeleri, 16 dilli arayüz, 50 dilli yerel çevrimdışı OCR ve isteğe bağlı 1:1 Yerinde çeviri (çevrimiçi veya BYOK / yerel Ollama), otomatik yakınlaştırmalı Studio ile Ekran kaydı (MP4, Discord/Slack/GitHub uyumlu kompakt GIF ve hareketli WebP dışa aktarma), genel Fare hareketleri, şifreli yapılandırma yedeklemesi ve Rust tabanlı Picasa fotoğraf görüntüleyicisini** tek bir yerel Windows uygulamasında birleştirir. Çekirdek özellikler %100 yerel olarak çalışır, Latin olmayan kurulum klasörlerini ve Windows kullanıcı adlarını tam destekler, yerleşik ana barındırıcı belleğini **2–6 MB** civarında tutar (tam varsayılan işlem ağacı **~7,6 MB**, isteğe bağlı 0 MB boşta arama uykusu ile) ve hem kişisel bilgisayarları (`x64` ve `ARM64`) hem de eşzamanlı çok kullanıcılı Windows Server masaüstlerini destekler.

> **Hızlı Kurulum** — **[Kurulum `.exe` / Taşınabilir `.zip` (Son Sürüm)](https://github.com/yuan278501381/Tools3000/releases/latest)** paketini indirin veya **Scoop** ile kurun (`winget install Yy1.Tools3000` PR `#487469` birleştirilmeyi bekliyor):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Genel Bakış

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Tools3000 On Beş Temel Yetenek Özeti" width="100%" />
</p>

---

## Gerçek Dünya Kıyaslamaları

8 ayrı yardımcı araca karşı tek bir yerel C++20 + Rust mikro çekirdeği — **3,08 milyon gerçek NTFS dosyası** üzerinde **40 izole Windows 11 donanım testinde** tam Private WS, Private Commit ve GPU VRAM açıklamasıyla ölçülmüştür:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 ve 8 Ayrı Yardımcı Araç: Gerçek Makine İzole Bellek Kıyaslaması ve Canlı Zaman Çizelgesi" width="100%" />
</p>

> **Etkileşimli Keşfedin**: **[11 Aracı Karşılaştır ve Yığın RAM Hesapla (tools3000.org/compare.html)](https://tools3000.org/compare.html?lang=tr)** sayfasını açın, **[8 Kulvarlı Etkin Tepe Karşılaştırması ve Yerini Aldığı Araçlar Matrisi](#nelerin-yerini-alır)** bölümüne atlayın veya **[40 Testlik Tam Donanım Raporunu](../BENCHMARK_AND_COMPARISON.md)** inceleyin.

---

## Canlı Özellik Demoları

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Spacebar QuickLook ile dosyalar, uygulamalar, komutlar ve gerçek Favicon yer imlerinde milisaniyelik arama" width="100%" /><br />
      <sub><b>Anında Arama ve Boşluk Tuşu ile Önizleme</b> · Yerel uygulama simgeleri, gerçek çevrimdışı yer imi Favicon'ları, Live Watch ve arşiv/yazı tipi önizlemesi</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="50 dilli çevrimdışı OCR, Canlı Metin seçimi ve yerinde metin düzenleme" width="100%" /><br />
      <sub><b>50 Dilli Çevrimdışı OCR ve Canlı Metin</b> · EN/CJK/JA/KO/RU/ES/PT dillerini yerel olarak otomatik algılar; seçin, işaretleyin veya yerinde düzenleyin</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Kod korumalı temiz 1:1 yerinde ekran görüntüsü çevirisi" width="100%" /><br />
      <sub><b>1:1 Yerinde Ekran Görüntüsü Çevirisi</b> · Yapılandırmasız çift ücretsiz kanal + BYOK LLM'ler, temiz 1:1 katman, kod koruması ve 0 ms geçiş</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Ekran kaydı ve otomatik yakınlaştırmalı Studio" width="100%" /><br />
      <sub><b>Ekran Kaydedici ve Otomatik Yakınlaştırmalı Studio</b> · Akıllı imleç takipli yakınlaştırma; MP4, Discord/Slack/GitHub uyumlu kompakt GIF ve hareketli WebP dışa aktarma</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/clipboard_demo.webp" alt="Sürükle-yapıştır ve Shift/Ctrl sıralı birleşik yapıştırma özellikli kalıcı Pano geçmişi" width="100%" /><br />
      <sub><b>Kalıcı Pano Geçmişi (Alt + V)</b> · Yeniden başlatmalarda korunur, renkli uygulama simgeleri, evrensel tarayıcı/CLI sürükle-yapıştır ve sıralı birleşik yapıştırma</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/text_expander_demo.webp" alt="Sistem geneli Metin Genişletici: anında parçacık genişletme, dinamik makrolar ve sıfır Pano kirliliği" width="100%" /><br />
      <sub><b>Yerel Metin Genişletici</b> · 15 dinamik makro ve parola yöneticisi korumasıyla her yerde anında genişletmek için <code>;date</code> veya <code>;sig</code> yazın</sub>
    </td>
  </tr>
</table>

<details>
<summary><b>9 canlı demoyu daha görüntüle</b> — Dosya İletişim Kutusu Satır İçi Arama, Dosya Kilidi Açıcı, Kaydırmalı Yakalama, Hassas İşaretleme, 120Hz Sabitleme Grupları, Belge Tam Metin Arama ve Genel Fare Hareketleri, Yerel Pencere Yöneticisi ve Klavye Yeniden Eşleyici</summary>
<br />
<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/dialog_enhancer_demo.webp" alt="Listary tarzı satır içi arama ve atlama özellikli Dosya İletişim Kutusu Asistanı" width="100%" /><br />
      <sub><b>Dosya İletişim Kutusu Asistanı</b> · Farklı Kaydet dosya adlarının üzerine yazmadan Windows ve Tools3000 iletişim kutularında Listary tarzı satır içi klasör araması</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/file_locksmith_demo.webp" alt="Sıfır RAM sağ tık ve sistem tepsisi anahtarlı Dosya Kilidi Açıcı" width="100%" /><br />
      <sub><b>Dosya Kilidi Açıcı</b> · Sıfır RAM sağ tık menüsü, özel sayfa seçici ve tek tıkla kilit açma</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/scroll_capture_demo.webp" alt="Canlı önizleme ve kayıpsız kırpma özellikli Kaydırmalı yakalama" width="100%" /><br />
      <sub><b>Kaydırmalı Yakalama</b> · Canlı kenar çubuğu önizlemesi ve kayıpsız baş/son kırpma ile otomatik kaydırmalı kesintisiz birleştirme</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/capture_markup_demo.webp" alt="Hassas ekran görüntüsü işaretleme ve kesikli büyüteç" width="100%" /><br />
      <sub><b>Hassas Ekran Görüntüsü İşaretleme</b> · Akıllı öğe yakalama, kesikli optik büyüteç, gizlilik mozaiği ve kayıtlı bölge ön ayarları</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/pin_groups_demo.webp" alt="Hızlı geçiş ve yaslama döşeme özellikli gruplandırılmış masaüstü sabitlemeleri" width="100%" /><br />
      <sub><b>Masaüstü Sabitlemeleri ve Sabitleme Grupları</b> · Renkli gruplar, 4K kayıpsız RAM sıkıştırması ve tek tıkla döşeme ile F3 her zaman üstte sabitlemeleri</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/content_search_demo.webp" alt="Tek tıkla satır kopyalamalı tam metin belge içeriği araması" width="100%" /><br />
      <sub><b>Belge İçeriği Araması</b> · Vurgulanmış bağlamla PDF, Word, Excel ve kaynak kodlarının içinde arama yapın</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/mouse_gesture_demo.webp" alt="Genel fare hareketleri ve ekran kenarı tekerlek ses kontrolü" width="68%" /><br />
      <sub><b>Genel Fare Hareketleri</b> · Varsayılan olarak açık duraklatarak iptal, profile duyarlı pencere geçişi, anında tetikleme ve ekran kenarı tekerleği</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/window_manager_demo.webp" alt="Yerel Pencere Yöneticisi Paketi: SnapZones döşeme, Çalışma Alanları kırmızı çerçeve yakalama ve Fluent Alt+Tab değiştirici" width="100%" /><br />
      <sub><b>Yerel Pencere Yöneticisi (İsteğe Bağlı)</b> · SnapZones manyetik 1:1 döşeme, 4 px kırmızı çerçeveli Çalışma Alanları yakalama ve Fluent Alt+Tab / Alt+` (kapalıyken 0 VRAM, 0 RAM)</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/caps_layer_demo.webp" alt="Klavye Yeniden Eşleyici birleşik tuş/kısayol yeniden eşleme, sessiz CLI başlatıcı ve CapsLock lider gezinmesi" width="100%" /><br />
      <sub><b>Klavye Yeniden Eşleyici (İsteğe Bağlı)</b> · Uygulamaya özel profillerle tuş/kısayol eşleme, sessiz CLI/uygulama başlatma ve CapsLock + IJKL lider katmanı (kapalıyken 0 kanca)</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/picasa_viewer_demo.webp" alt="Bağımsız &lt;2 MB Fotoğraf Görüntüleyici (Rust Picasa Yeniden Yapımı)" width="100%" /><br />
      <sub><b>Bağımsız &lt;2 MB Fotoğraf Görüntüleyici</b> · IrfanView/ImageGlass'a karşı bağımlılıksız Rust+D2D görüntüleyici · 4K netlik ve 41 biçim (RAW/PSD/AVIF/SVG), sıfır reklam</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/presenter_zoom_demo.webp" alt="Çift Ctrl canlı etkileşimli yakınlaştırma, spot ışığı ve yerel Direct2D tuş vuruşu katmanı" width="100%" /><br />
      <sub><b>Canlı Sunum Yakınlaştırması ve Tuş Gösterimi (Çift Ctrl)</b> · Tıklama ve yazmanın çalışmaya devam ettiği akıcı 2,2x etkileşimli yakınlaştırma + spot ışığı ve PPT güvenli D2D Tuş Gösterimi</sub>
    </td>
  </tr>
</table>
</details>

| Modül | Temel Deneyim |
| :--- | :--- |
| **Anında Dosya Araması** | `Alt + Space`, masaüstü/UWP uygulamaları (`app:`), 37 sistem aracı (`cmd:env` vb.) ve Chrome/Edge/Brave/Vivaldi yer imleriyle (`bm:`/`b:`, tamamen çevrimdışı gerçek site simgelerini gösterir) birlikte milyonlarca dosyayı milisaniyeler içinde arar; **Live Watch** güncellemeleri, **3 RAM katmanı** (0 MB boşta uykuya kadar), Açılma Sayısı takibi, sürüklenebilir kategori sekmeleri, `Space` ile QuickLook (Office, PDF, kod, CAD, PSD, 3D, ZIP/7Z/RAR arşivleri, TTF/OTF yazı tipleri ve medya önizlemesi) ve hafif 350 KB CLI & MCP aracı `tools3000-cli.exe` özelliklerini sunar. |
| **Belge İçeriği Araması** | Vurgulanmış kod parçacıkları ve tek tıkla satır kopyalama ile doğrudan Word, Excel, PDF, PowerPoint, CAD ve kaynak kodu içinde arama yapmak için `content:` ön ekini kullanın. |
| **Kalıcı Pano Geçmişi** | Yeniden başlatmalarda korunan Pano geçmişi için `Alt + V` tuşlarına basın (tepsi menüsü erişimi ve hızlı tepsi açma/kapama ile); gerçek renkli kaynak uygulama simgelerini ve dostane adları gösterir; modern web tarayıcıları, CLI terminalleri, çerçevesiz uygulamalar ve yapay zeka IDE'leri genelinde evrensel sürükleyip yapıştırmayı, `Shift / Ctrl` sıralı birleşik yapıştırmayı ve toplu silmeyi, HTML/RTF zengin metni, koleksiyon gruplarını, satır içi düzenlemeyi, `Alt + 1..9` anında yapıştırmayı, renk örneklerini, diğer kategorilerde sabitlenenleri tek tıkla gizlemeyi ve hassas uygulama hariç tutmayı destekler. |
| **Metin Genişletici** | Herhangi bir Windows uygulamasında tam ifadeleri ve 15 dinamik makroyu (tarih kaydırmaları `{{date+Nd}}`, yerelleştirilmiş `{{weekday}}`, `{{uuid}}`, `{{timestamp}}`, `{{user}}`, pano ve `{{cursor}}` yerleşimi) genişletmek için kısa tetikleyiciler (ör. `;date`, `;now`, `;sig`) yazın; otomatik CJK tam genişlik/yarım genişlik tetikleyici uyumluluğu, isteğe bağlı ayırıcı koruma, canlı önizleme, parola yöneticisi otomatik duraklatma, Windows gizlilik işaretleyicileri (sıfır geçmiş / `Win + V` kirliliği) içerir ve kapalıyken sıfır kanca/RAM kullanır. |
| **Pencere Yöneticisi Paketi (İsteğe Bağlı · Kapalıyken 0 RAM)** | Bağımsız Rust + Slint Fluent motoru (sıfır WebView2, sıfır GPU VRAM; etkinleştirilene kadar varsayılan olarak 0 işlem ve 0 RAM ile tamamen kapalı): orantılı manyetik 1:1 tuval ve 0–9 kısayol tuşlarıyla çift katmanlı **SnapZones**, 4 px kızıl çerçeveli masaüstü yakalama ve `.lnk` kısayollarıyla **Çalışma Alanları**, `1–9` atlama ve arama özellikli serbestçe yeniden boyutlandırılabilir **Hızlı Geçiş (`Alt+Tab` ve bağımsız ``Alt+` ``)**, ayrıca sıfır gecikmeli odak/her zaman üstte kenarlıkları. |
| **Klavye Yeniden Eşleyici (İsteğe Bağlı)** | Uygulamaya özel profiller, işletim sistemi güvenli korumalar ve kapalıyken sıfır kanca ile tek tuşları ve kısayolları yeniden eşleyin, yürütülebilir dosyaları/CLI araçlarını özel argümanlarla sessizce başlatın veya ergonomik ana sıra ok tuşları (`I/J/K/L`) ve düzenleme için `CapsLock` tuşunu basılı tutun. |
| **Dosya İletişim Kutusu Asistanı** | Kaydetme (Farklı Kaydet) dosya adlarının üzerine yazılmasını kesinlikle koruyarak, Listary tarzı satır içi klasör aramalı hızlı atlama çubuğunu doğrudan Windows Aç / Farklı Kaydet / Klasör iletişim kutularına (Tools3000'in kendi iletişim kutuları dahil) yerleştirir. |
| **Dosya Kilidi Açıcı** | İnatçı bir dosyayı neyin kilitlediğini öğrenin ve güvenle kilidini açın — Dosya Gezgini sağ tıkı (isteğe bağlı `Shift + Sağ tık`), Arama sağ tıkı veya yerleşik Dosya Kilidi Açıcı sayfası aracılığıyla. Arka planda sıfır RAM kullanır, sistem dosyalarına dokunmaz ve devre dışı bırakıldığında menüsünü otomatik olarak temizler. |
| **Kaydırmalı Yakalama** | Web sayfaları, belgeler ve sohbetler için canlı yan önizleme, kayıpsız baş/son kırpma ve yerinde işaretleme ile otomatik kaydırmalı kesintisiz birleştirme. |
| **Hassas Ekran Görüntüsü İşaretleme** | `F1` piksel renk seçici, varsayılan kesikli optik büyüteç, 6 ok stili, kendi kendini onaran adım rozetleri, mozaik, paylaşım çerçeveleri, ayrıştırılmış otomatik kopyalama / otomatik kaydetme bitiş eylemleri ve ayrıca kayıtlı ve son yakalama bölgelerini yeniden kullanmak için `Shift + F1` / `R` ile doğrudan pencerelere ve arayüz öğelerine yaslanır. |
| **Masaüstü Sabitlemeleri ve Sabitleme Grupları** | `F3`, 120 Hz GPU akıcı yakınlaştırma, opaklık, tıklama geçirgenliği, renkli gruplar ve tek tıkla yaslama-döşeme ile ekran görüntülerini veya pano içeriğini her zaman üstte sabitler; yapılandırılabilir otomatik Canlı Metin tanıma özelliğiyle düzinelerce 4K veya kaydırmalı sabitlemenin bile hafif kalması için kayıpsız soğuk sıkıştırma ve GPU doku boşaltma içerir. |
| **50 Dilli Çevrimdışı OCR ve Yerinde Çeviri** | 50 dilde saf yerel otomatik algılamalı OCR (Latin/CJK/Japonca otomatik algılamanın yanı sıra isteğe bağlı Korece, Kiril, Arapça ve Tayca paketleri — isteğe bağlı hafif dil paketleri ve görüntü başına sağ tık dil değiştirme); seçme/kopyalama, vurgulama/altını çizme, yerinde düzenleme, tablo/QR kod çıkarma; ayrıca kod korumalı ve 0 ms geçişli **temiz 1:1 Yerinde ekran görüntüsü çevirisi** (ücretsiz çift kanal + BYOK LLM'ler). |
| **Ekran Kaydedici ve Otomatik Yakınlaştırmalı Studio** | Tuş vuruşu katmanlı Ekran kaydı doğrudan Studio'ya aktarılır — otomatik tıklama odaklı yakınlaştırma, özenle seçilmiş duvar kağıtları, ses dalga formu zaman çizelgesi ve **MP4**, **Discord / Slack / GitHub uyumlu kompakt GIF** ve **hareketli WebP** biçimlerine tek tıkla dışa aktarma. |
| **Genel Fare Hareketleri** | Sekme değiştirmek, geri gitmek veya pencereleri kapatmak için sağ sürükleme; varsayılan olarak açık duraklatarak iptal, yinelenen başlatma olmadan akıllı uygulama penceresi değiştirme (Chrome profilleri arasında bile), bırakmadan anında tetikleme, ekran kenarı tekerleği ile ses/parlaklık kontrolü, 8 saniyelik sürpriz yumurta, tam ekran oyun atlama ve Lua betikleme. |
| **Sunum, Uzak Masaüstü Güçlendirme ve Geri Bildirim** | Net tuş vuruşu OSD ve çift `Ctrl` spot ışığı; uzak masaüstü (`mstsc`, RustDesk, ToDesk) kısayol tuşu geçişi ve tek tuşla takılı değiştirici tuş kurtarma; tanılama verilerini dışa aktarmadan önce otomatik yerel gizlilik sansürleme özelliğine sahip yerleşik kenar çubuğu **Geri Bildirim** düğmesi. |
| **Picasa Fotoğraf Görüntüleyici (Rust Yeniden Yapımı · İsteğe Bağlı)** | Rust + Direct2D ile yeniden oluşturulan hafif Picasa tarzı resim görüntüleyici (**yalnızca görüntüleyici, tam Google Picasa paketi değil**). Hem Tools3000 içinde hem de herhangi bir Windows bilgisayarda tamamen bağımsız çalışan **bağımlılıksız 2 MB altı tek yürütülebilir dosya**. Kurulumda varsayılan olarak seçili değildir; etkinleştirildiğinde desteklenen tüm 41 resim biçimini klasik Polaroid simgeleri ve yerel koyu/açık Direct2D biçim yöneticisiyle otomatik olarak ilişkilendirir. Aslına sadık imleç odaklı sönümlü yakınlaştırma, film şeridi dalgası, akıcı kapatma ve çapraz geçişli slayt gösterisi animasyonlarının yanı sıra **orijinalinde olmayan modern yetenekler ekler**: yerel 4K Yüksek DPI (%100–%250+) netliği, 60–240 Hz VSync işleme, WebP / AVIF / HEIC / SVG / QOI / DDS / kamera RAW kod çözme, hareketli GIF/WebP/APNG kare tarama, kayıpsız yatay/dikey çevirme ve 16 dilli arayüz. |

---

## İndirme ve Kurulum

### Seçenek 1: Paket Yöneticileri (Önerilen)

- **Scoop (Şimdi kullanılabilir — yükseltmeler arasında `data/` içinde korunan ayarlarla gerçek taşınabilir modda çalışır)**:

```powershell
scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000
scoop install tools3000/tools3000
```

- **Winget (Resmi şema bildirimleri dahildir)**: [`packaging/winget/`](../../packaging/winget/) içindeki `Yy1.Tools3000` bildirimleri her sürümde otomatik olarak oluşturulur ve `winget validate` ile doğrulanır. `microsoft/winget-pkgs` deposuna birleştirildiğinde doğrudan `winget install Yy1.Tools3000` ile kurun (veya `winget install -m packaging/winget` ile yerel olarak doğrulayın).

### Seçenek 2: GitHub Releases Üzerinden Doğrudan İndirme

En son sürümü **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases/latest)** sayfasından indirin:

- **Standart Kurulum (`Tools3000-vX.Y.Z-Setup.exe`)** — İsteğe bağlı bileşenler, otomatik başlatma ve sorunsuz yerinde yükseltmelerle günlük kullanım için önerilir.
- **Taşınabilir Arşiv (`Tools3000-vX.Y.Z-win-x64-portable.zip`)** — Çıkarın ve tüm yapılandırma ile verileri yerel klasörde tutarak çalıştırın; `Ayarlar -> Hakkında` içinden tek tıkla yerinde sıcak güncellemeleri destekler.
- **Sağlama Toplamları (`SHA256SUMS.txt`)** — Her sürüm çıktısı için SHA-256 doğrulama karmaları.

> **Sistem Gereksinimleri**: Yerel `x64` ve `ARM64` kaynak ve derleme desteğiyle Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025 (GitHub Releases şu anda önceden derlenmiş `x64` kurulum ve taşınabilir paketler sunar; ARM64 cihazlar [Geliştirici Rehberi](../DEVELOPER.md) üzerinden yerel olarak derleyebilir veya `x64` derlemesini doğrudan çalıştırabilir), yerleşik Microsoft Edge WebView2 Runtime gerektirir. Uygulama arayüzü yerel olarak 8 dili (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`) destekler ve varsayılan olarak Windows görüntüleme dilinizi otomatik izler (Sistemi takip et).

### Güvenlik Doğrulaması ve Güven

Tools3000 sıfır kara kutu ilkesiyle tam şeffaflık için geliştirilmiştir (tüm ayrıntılar **[SECURITY.md](../../.github/SECURITY.md)** dosyasındadır):

1. **Resmi Dağıtım ve SHA-256 Doğrulaması**: Yalnızca resmi kanallardan (**[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/?lang=tr)** veya **Scoop** — üçüncü taraf yeniden paketlenmiş yansılardan/bulut sürücülerden kaçının) indirin ve PowerShell'de `SHA256SUMS.txt` ile doğrulayın:
   ```powershell
   Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256
   ```
2. **VirusTotal Herkese Açık İncelemesi**: Çoklu motor tarama sonuçlarını herkese açık olarak incelemek için herhangi bir çıktının SHA-256 değerini **[VirusTotal](https://www.virustotal.com/)** sitesine yapıştırın (veya Sürüm notlarındaki doğrudan karma bağlantılarını açın).
3. **Kod İmzalama Politikası (SignPath Foundation)**:
   - Ücretsiz kod imzalama **[SignPath.io](https://signpath.io/)** tarafından, sertifika **[SignPath Foundation](https://signpath.org/)** tarafından sağlanmaktadır.
   - **Derleme Kaynağı (Provenance)**: Herkese açık imzalı sürümler, bu deponun kaynak kodundan GitHub tarafından barındırılan Actions çalıştırıcılarında şeffaf bir şekilde derlenir ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)).
   - **Ekip Rolleri**:
     - **İşleyenler (Committers) ve inceleyenler (reviewers)**: [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
     - **Onaylayanlar (Approvers)**: [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
   - **Gizlilik Politikası**: Bkz. **[PRIVACY.md](../PRIVACY.md)** — çekirdek özellikler sıfır kişisel veri (PII), sıfır cihaz kimliği ve sıfır davranışsal izleme ile kesinlikle yerel olarak çalışır; tüm isteğe bağlı giden istekler (güncelleme denetimleri, kullanıcı tarafından tetiklenen çeviri/OCR model indirmeleri, isteğe bağlı WebDAV/S3 eşitleme) tamamen belgelenmiştir ve %100 çevrimdışı çalışma için Ayarlar'dan devre dışı bırakılabilir.
   - *SmartScreen Bildirimi*: SignPath üretim sertifikası dağıtımı tamamlanırken veya yeni bir sürümden hemen sonra SmartScreen itibarı oluşana kadar Windows "Bilinmeyen yayıncı" uyarısı gösterebilir. `SHA256SUMS.txt` ve VirusTotal sonuçlarını doğruladıktan sonra **Ek bilgi -> Yine de çalıştır** seçeneğine tıklayın veya **[Geliştirici Rehberi](../DEVELOPER.md)** üzerinden kaynaktan derleyin.
4. **Gömülü SPDX SBOM**: Hem kurulum dosyası hem de taşınabilir arşiv, her bağımlılığı ve lisansı belgeleyen `SBOM.spdx.json` ve `THIRD_PARTY_NOTICES.txt` dosyalarıyla birlikte gelir.

---

## Tools3000'i Neden Geliştirdim

On yılı aşkın süredir yoğun bir **Everything** kullanıcısıyım. Ekran görüntüleri ve masaüstü sabitlemeleri için öğe yakalama, kaydırmalı yakalama, büyüteç belirtme çizgileri ve hızlı çevrimdışı OCR gerektikçe **Greenshot**, **FastStone Capture**, **ShareX** ve **Snipaste** arasında gidip geldim. Pano geçmişi ve metin parçacıkları için **Ditto** ve **AutoHotkey**, fare hareketleri için **WGestures**'tan **StrokesPlus**'a geçtim ve bu süreçte pek çok ekran kaydedici denedim — hatta arada Microsoft **PowerToys**'a ciddi bir şans verdim, ancak yine de günlük birkaç temel ihtiyacı karşılayamadı ve beni kalabalık bir ayrı arka plan uygulamaları sırasıyla baş başa bıraktı.

Resim görüntüleyiciler uzun süredir devam eden bir diğer hayal kırıklığıydı: üçüncü taraf ücretsiz görüntüleyiciler giderek daha fazla açılır pencere reklamı veya ağır çerçevelerle doluyordu ve Google **Picasa**'yı sonlandırdıktan sonra **FastStone Image Viewer**'ı ve hatta **Void Image Viewer**'ı (Everything yazarından) denedim — ancak hiçbiri modern 4K ekranlarda klasik Picasa kadar akıcı ve zahmetsiz hissettirmedi. Tools3000'i geliştirirken, hafif Picasa Fotoğraf Görüntüleyicisini Rust + Direct3D 11 ile yeniden oluşturmaya (2 MB'ın altında, sıfır harici bağımlılık, tamamen bağımsız kullanılabilir) ve klasik orijinalinin hiç sahip olmadığı modern biçimleri (AVIF, HEIC, WebP, SVG, RAW) ve Yüksek DPI yeteneklerini eklemeye karar verdim.

Bir gün Windows sistem tepsimde duran simge sırasına baktım ve düşündüm: **Ya bunların hepsi Electron şişkinliği olmadan tek bir yerel uygulamada yaşasaydı?** Tepsi karmaşasının ve çakışan genel kancaların üzerine küçük günlük sıkıntılar da peşimi bırakmıyordu — yerleşik Windows OCR karma dilli teknik ekran görüntülerinde zorlanıyordu ve fare hareketi aracım yeniden başlatılana kadar ekranda ara sıra takılı kalmış katman artıkları bırakıyordu. Modern araçların iddialı bireysel sistem projelerini pratik hale getirmesiyle kolları sıvadım ve **Tools3000**'i tek bir uyumlu C++20 + Rust paketi olarak geliştirdim.

Yeni kullanıcılara karşı tamamen şeffaf olmak gerekirse: **4 aydır her gün Tools3000'i bizzat kullanıyorum (dogfooding)**, ortaya çıktıkça aşamalı olarak özellikler ekleyip sorunları gideriyorum. Başlangıçta bir şey bozulduğunda yedek olarak eski uygulamaları açık tutuyordum; **bugün sistem tepsim nihayet tertemiz — çalışan tek uygulama Tools3000.**

Elbette gerçek dünya Windows kurulumları sonsuz çeşitliliktedir ve kaçınılmaz olarak yeni uç durumlar ortaya çıkacaktır. Yapay zeka çağında açık kaynaklı araçları birlikte geliştirmek her zamankinden daha kolay — ister bir hata bildirmek için **[bir issue açın](https://github.com/yuan278501381/Tools3000/issues)** ister **Pull Request'ler aracılığıyla birlikte üretin**, geri bildirimleriniz ve katkılarınız her zaman memnuniyetle karşılanır.

---

## Nelerin Yerini Alır

Tek amaca yönelik özel araçların her biri derin niş iş akışlarında mükemmeldir. Tools3000, özel araçların hâlâ parladığı alanlar konusunda dürüst kalarak günlük masaüstü görevlerinin %90'ından fazlasını **tek bir tutarlı, reklamsız, GPL-3.0 açık kaynaklı yerel uygulamada** kapsayacak şekilde tasarlanmıştır:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-workload-3state-en.svg" alt="Tools3000 ve Rakipler: 3 Durumlu Etkin İş Yükü Bellek Yaşam Döngüsü (T0 -> Tepe -> +30 sn ve +60 sn)" width="100%" />
</p>

> **Etkileşimli Keşfedin**: **[11 Uygulama Karşılaştırma Merkezi ve Yığın RAM Hesaplayıcısını](https://tools3000.org/compare.html?lang=tr)** açın (Private WS / Commit ikili metrikleri, 1'e 1 başa baş düellolar ve rakip özgün üstünlükleri için tek tıkla filtreleme destekler) veya **[Tam Donanım Kıyaslaması ve 11 Uygulama Matris Raporunu](../BENCHMARK_AND_COMPARISON.md)** okuyun.
>
> <details>
> <summary><b>8 Kategorili Yerini Alma ve Dürüst Sınırlar Görsel Haritasını Görüntüle</b></summary>
> <br />
> <img src="https://assets.tools3000.org/images/compare/feature-landscape-en.svg" alt="Tools3000 8 Kategorili Özellik Haritası ve Dürüst Sınırlar" width="100%" />
> </details>

| Klasik Yardımcı Araç | Tools3000 Tarafından Kapsanan Günlük İş Akışları | Özel Aracı Tutmanız Gereken Durumlar |
| :--- | :--- | :--- |
| **Everything** | `Alt + Space` milisaniyelik NTFS dosya adı, fonetik, `bm:` tarayıcı yer imleri ve `content:` tam metin belge araması, ayrıca yalnızca talep üzerine başlatılan 350 KB saf Rust CLI / MCP sunucusu | HTTP/ETP ağ dosya sunucularına, tam EXIF/medya özelliği sütun dizinlemeye veya `es.exe` sözdizimine bağlı eski betiklere ihtiyacınız olduğunda |
| **Ditto / Windows `Win + V` Panosu** | `Shift / Ctrl` sıralı birleşik yapıştırma ve toplu silme, HTML/RTF zengin metin, özel gruplar, satır içi düzenleme ve `Alt + 1..9` anında yapıştırma ile `Alt + V` saf Rust atomik kalıcı Pano geçmişi (yeniden başlatmalarda korunur) | Birden fazla bilgisayar arasında gerçek zamanlı LAN Pano eşitlemesine veya bulut tabanlı Pano dolaşımına ihtiyacınız olduğunda |
| **Snipaste / Greenshot / PowerToys Text Extractor** | `F1` bölge yakalama ve işaretleme, kesikli büyüteç, Kaydırmalı yakalama, `F3` 120 Hz gruplandırılmış masaüstü sabitlemeleri (kayıpsız 4K RAM sınırı), 1:1 Yerinde ekran görüntüsü çevirisi ve hızlı 16 dilli arayüz, yerinde metin düzenlemeli (çeviri ve demo sansürleme için) 50 dilli yerel çevrimdışı OCR | Snipaste'in ultra özelleşmiş eski GUI öğesi yakalamasına veya özel CLI ekran görüntüsü zincirlerine güvendiğinizde |
| **WGestures / StrokesPlus** | Sekmeler/geri/kapatma için sağ sürükleme hareketleri, bırakmadan anında tetikleme, ekran kenarı tekerlek sesi, sıcak köşeler, tam ekran oyun atlama ve Lua betikleme | Çoklu düğme birleşimi hareketlerine (ör. sol basılı tut + sağ hareket), karmaşık pencere bölgesi koşullarına veya yıllardır birikmiş kayıtlı makrolara ihtiyacınız olduğunda |
| **ShareX / Screen Studio** | Ekran kaydı, tuş vuruşu katmanı, anında otomatik yakınlaştırmalı Studio (dalga formu kırpma ve imleç otomatik yakınlaştırma), MP4, Discord/Slack/GitHub uyumlu kompakt GIF ve hareketli WebP dışa aktarma | 80+ bulut/S3/FTP/Webhook otomatik yükleme iş akışına veya yoğun biçimde özelleştirilmiş yakalama sonrası FFmpeg ardışık düzenlerine ihtiyacınız olduğunda |
| **Picasa Photo Viewer / FastStone / Windows Fotoğraflar** | Klasik hafif Picasa görüntüleyicinin (tamamen bağımsız da çalışan) isteğe bağlı 2 MB altı bağımlılıksız Rust yeniden yapımı; aslına sadık animasyonların yanı sıra 4K Yüksek DPI, WebP/AVIF/HEIC/SVG/RAW ve kayıpsız çevirme sunar | Tam Google Picasa albüm kataloğu yönetimine, yüz tanımaya veya özel toplu RAW düzenlemeye ihtiyacınız olduğunda |
| **Listary İletişim Kutusu Atlama / PowerToys Dosya Kilidi Açıcı** | Windows Aç/Kaydet ve dahili iletişim kutularında Listary tarzı satır içi klasör araması (Farklı Kaydet dosya adlarını koruyarak); Explorer sağ tıkı veya yerleşik sayfa üzerinden sıfır RAM Dosya Kilidi Açıcı | Tam Listary özel başlatıcı eylem iş akışları veya derin çekirdek tanıtıcı adli incelemesi gerektiğinde |
| **Espanso / Beeftext / AutoHotkey Parçacıkları** | Anlık/sınır tetikleyicileri, tarih/pano/imleç makroları, parola yöneticisi otomatik atlama, canlı deneme alanı ve JSON içe/dışa aktarma ile yerleşik yerel Metin Genişletici (kutudan çıktığı gibi hazır, kapalıyken sıfır kanca) | Karmaşık YAML form iletişim kutuları, kabuk komutu dinamik çıktısı veya platformlar arası Linux/macOS yapılandırma eşitlemesi gerektiğinde |
| **PowerToys FancyZones ve Çalışma Alanları / AltTab** | İsteğe bağlı yerel Rust + Slint Fluent Pencere Yöneticisi (kapalıyken 0 VRAM, 0 RAM): çift katmanlı SnapZones + manyetik 1:1 tuval, masaüstü kısayollarıyla kırmızı çerçeveli Çalışma Alanları yakalama, serbestçe yeniden boyutlandırılabilir `Alt+Tab` (`1–9` ve arama) + bağımsız ``Alt+` `` ve sıfır gecikmeli sabitleme/odak kenarlıkları | Pencereleme dışındaki karmaşık PowerToys ekosistem araçları veya GlazeWM / Komorebi gibi derin döşemeli pencere yöneticisi betiklemesi gerektiğinde |
| **AutoHotkey / SharpKeys / CapsLock+** | Uygulamaya özel profillerle isteğe bağlı görsel Klavye Yeniden Eşleyici (tuş/kısayol yeniden eşleme, sessiz program+argüman başlatıcı ve `Caps+IJKL` lider katmanı) (kapalıyken 0 kanca) | Tam programlanabilir klavye makro dilleri veya donanım yazılımı düzeyinde QMK/VIA yeniden eşlemesi gerektiğinde |


<details>
<summary><b>Tam 28 Özellikli Ayrıntılı Yerini Alma Matrisini ve Dürüst Sınırları Genişlet (Görüntülemek için tıklayın)</b></summary>
<br />

> Bu 28 yeteneğin her biri bağımsız olarak açılıp kapatılabilir (kapalı = 0 işlem, 0 kanca, 0 RAM). Ayrıca **[28 Özellikli Eşdeğerlik Tezgahı](https://tools3000.org/compare.html?lang=tr#atomic)** üzerinden etkileşimli olarak arama ve filtreleme yapabilirsiniz.

| Alan | Ayrıntılı Yetenek | Yaygın Bağımsız Araçlar | Tools3000 Uygulaması ve Dürüst Değerlendirme (Ücretsiz ve GPL-3.0) |
| :--- | :--- | :--- | :--- |
| Arama ve Önizleme | **1. Anında Tam Disk Dosya Araması** | Everything / Listary | `Alt+Space` 3,08M NTFS MFT canlı arama (190 MB Commit, 0 MB uyku); HTTP/ETP LAN sunucusu veya NTFS olmayan sürücüler için Everything'i tutun |
| Arama ve Önizleme | **2. Tam Metin Belge Araması** | Agent Ransack / Everything 1.5 | `content:` sıfır bulut hidrasyonu ile PDF, Office ve kod içinde Rust SIMD taraması (Doğrudan Yerine Geçer) |
| Arama ve Önizleme | **3. Uygulama, Yer İmi ve Komut Başlatıcı** | Flow Launcher / PowerToys Run / Listary | `app:` / `bm:` / `cmd:` birleşik uygulamalar, 37 sistem komutu ve gerçek Favicon'lu çevrimdışı Chromium yer imleri (Doğrudan Yerine Geçer) |
| Arama ve Önizleme | **4. Dosya İletişim Kutusu `Ctrl+G` Hızlı Atlama** | Listary Pro / QuickSwitch | Aç/Kaydet iletişim kutularında dosya adlarının üzerine yazmadan etkin klasörlere atlayın (`Ctrl+G`) veya dizinleri satır içi arayın (`Ctrl+Shift+G`) (Ücretsiz vs Ödeme Duvarı) |
| Arama ve Önizleme | **5. Boşluk Tuşu QuickLook Önizleme** | QuickLook / PowerToys Peek | Eklentisiz RAW/PSD/CAD/3D/Yazı Tipleri/ZIP/PDF, çıktığında 14,5 MB'a düşer (Peek'ten 42,8x daha hafif); `.qlplugin` veya DOpus/TC kancaları için QuickLook'u tutun |
| Arama ve Önizleme | **6. 350 KB Yerel Yapay Zeka MCP Sunucusu ve CLI** | `es.exe` / Node.js MCP | `.ssh`/`.env` dosyalarını engellerken Claude, Cursor ve Windsurf'ü yerel dosya/metinlere bağlayan bağımlılıksız Rust ikilisi (İsteğe Bağlı) |
| Yakalama ve OCR | **7. Hassas Yakalama ve Sabitlenmiş Bölgeler** | ShareX / Greenshot / Snipaste | `F1` akıllı arayüz yakalama, 8 renk biçimi, kesikli büyüteç, `Shift+F1` tekrarı ve sabitlenmiş bölge ön ayarları (Doğrudan Yerine Geçer) |
| Yakalama ve OCR | **8. 15 Vektör İşaretleme ve Güzellik Çerçeveleri** | Snipaste PRO / ShareX / CleanShot X | 6 ok stili, otomatik iyileşen adımlar, OpenCV silme, yerinde metin düzenleme ve ücretsiz Canvas/macOS pencere çerçeveleri (Ücretsiz vs Ödeme Duvarı) |
| Yakalama ve OCR | **9. Kaydırmalı Uzun Ekran Görüntüsü** | ShareX / FastStone Capture / Snagit | Otomatik + elle birleştirme, yapışkan başlık temizleme, disk OOM koruması ve kayıpsız üst/alt kırpma (Doğrudan Yerine Geçer) |
| Yakalama ve OCR | **10. 120Hz Masaüstü Sabitlemeleri ve 8 Yönlü Boyutlandırma** | Snipaste / PowerToys Crop & Lock | `F3` 120 Hz yakınlaştırma + 8 yönlü kenar/köşe boyutlandırma, tıklama geçirgen hayalet modu, -%94 4K soğuk RAM ve Canlı Metin (Doğrudan Yerine Geçer) |
| Yakalama ve OCR | **11. 32 Renkli Sabitleme Grupları ve Otomatik Döşeme** | Snipaste | Üst çubuktan anında geçiş ve tek tıkla manyetik döşeme ile sabitlemeleri 32 renkli grupta düzenleyin (Doğrudan Yerine Geçer) |
| Yakalama ve OCR | **12. 50 Dilli Çevrimdışı OCR** | PowerToys Text Extractor / Capture2Text | Yerel PP-OCRv6 (GPU/CPU 3 katmanlı yük devretme) + ücretsiz tablo yeniden oluşturma; OCR'dan Word'e veya LaTeX matematik için uzman araçları tutun |
| Yakalama ve OCR | **13. 1:1 Yerinde ve `Alt+X` Hızlı Çeviri** | DeepL Desktop / Crow Translate | Anahtarsız çift kanal + BYOK (OpenAI/DeepSeek/Ollama/DeepL), kod korumalı temiz 1:1 katman ve sıfır WebView `Alt+X` (Ücretsiz vs Ödeme Duvarı) |
| Studio ve Sunum | **14. Ekran Kaydedici ve Kompakt GIF/WebP** | ShareX / ScreenToGif / LICEcap | Filigransız MP4, Discord/Slack/GitHub uyumlu kompakt GIF ve WebP (5,1–10,5 MB ile çıkış yapar); 80+ otomatik yükleme sunucusu için ShareX ile eşleştirin |
| Studio ve Sunum | **15. Otomatik Yakınlaştırmalı Ekran Studio'su** | FocuSee ($199) / Screen Studio | Kritik sönümlü yay takibi, 3D eğim, 49 arka plan, dalga formu kırpma, çevrimdışı SRT ve 0 MB VRAM sızıntısı; web kamerası PiP yapay zeka kesimi/barındırılan bağlantılar için FocuSee'yi tutun |
| Studio ve Sunum | **16. Canlı Sunum Yakınlaştırması (`Çift Ctrl`) ve Spot Işığı** | Sysinternals ZoomIt / Find My Mouse | PowerPoint slayt gösterilerinde korunan, tıklama ve yazmanın çalışmaya devam ettiği akıcı 2,2x canlı yakınlaştırma + spot ışığı ve tıklama dalgalanmaları (Doğrudan Yerine Geçer) |
| Studio ve Sunum | **17. Yerel Direct2D Tuş Gösterimi OSD** | Keyviz / Carnac | Ultra hafif yerel D2D OSD (Keyviz 206 MB WebView2'ye karşı), kayıt alanına otomatik yerleşir ve PPT güvenlidir; 3D mekanik tuş başlıkları için Keyviz'i tutun |
| Hareketler ve Giriş | **18. Genel Fare Hareketleri ve Kenar Tekerleği** | WGestures 2 / StrokesPlus.net | Çoklu düğme hareketleri, duraklatarak iptal, ekran kenarı tekerleği ile ses/parlaklık ve 33 CAD/3D uygulamasında 0 ms sağ tık atlama (Ücretsiz vs Ödeme Duvarı) |
| Hareketler ve Giriş | **19. Hareket Lua Otomasyon Betiklemesi** | StrokesPlus.net / AutoHotkey | Çok adımlı makrolar ve CLI akışları için doğrudan hareketlere bağlı tam yerel Lua betikleme motoru — %100 ücretsiz (Ücretsiz vs Ödeme Duvarı) |
| Hareketler ve Giriş | **20. Kalıcı Pano Geçmişi (`Alt+V`)** | Ditto / CopyQ / Windows `Win+V` | Atomik Rust kalıcılığı, temiz `Win+V` devralma, odak kaybetmeden yeniden adlandırmalı yapıştırma, sürükle-yapıştır ve görüntü OCR; LAN P2P Arkadaşlar eşitlemesi için Ditto'yu tutun |
| Hareketler ve Giriş | **21. Görsel Metin Genişletici (15 Makro)** | Espanso / Beeftext / TextExpander | Görsel arayüz (sıfır YAML), 15 dinamik makro, canlı deneme alanı ve parola yöneticisi atlama; Formlar/Kabuk stdout/regex için Espanso'yu tutun |
| Hareketler ve Giriş | **22. Klavye Yeniden Eşleyici ve CapsLock Katmanı (İsteğe Bağlı)** | AutoHotkey / PowerToys Keyboard | Uygulamaya özel profiller ve kapalıyken 0 kanca ile görsel tuş/kısayol yeniden eşleme, sessiz CLI/uygulama başlatıcı ve `Caps+IJKL` lider katmanı (Doğrudan Yerine Geçer) |
| Pencere Paketi | **23. SnapZones Manyetik Döşeme** | PowerToys FancyZones / AquaSnap | İsteğe bağlı Rust+Slint (kapalıyken 0 VRAM, 0 RAM): çift katmanlı SnapZones, FancyZones'un 247,1 MB'ına karşı 30,2 MB çıkış (8,2x daha hafif) (Doğrudan Yerine Geçer) |
| Pencere Paketi | **24. Çalışma Alanları Anlık Görüntüsü ve Hızlı Merkez** | PowerToys Çalışma Alanları | Klasör ve IDE projesine duyarlı yakalama, sabitlenebilir hızlı merkez ve masaüstü kısayolları, 17,0 MB çıkış (14,5x daha hafif) (Doğrudan Yerine Geçer) |
| Pencere Paketi | **25. Fluent `Alt+Tab` ve ``Alt+` `` Değiştirici** | AltTab / Window Hopper | Çift bölmeli DWM canlı önizleme, anında arama, `1–9` atlama, tam UWP desteği ve aynı uygulama içi `Alt+`` (Doğrudan Yerine Geçer) |
| Görüntüleyici ve Sistem | **26. Bağımsız `<2 MB` Fotoğraf Görüntüleyici** | IrfanView / ImageGlass / FastStone / Picasa | Bağımsız kullanılabilen bağımlılıksız Rust+D2D Picasa yeniden yapımı — 4K keskinlik ve 41 biçim (RAW/PSD/AVIF/SVG), sıfır reklam (Doğrudan Yerine Geçer) |
| Görüntüleyici ve Sistem | **27. Sıfır Yerleşik Dosya Kilidi Açıcı** | LockHunter / PowerToys Dosya Kilidi Açıcı | Kilitleyen işlemleri incelemek ve inatçı dosyaların kilidini temizce açmak için sağ tıklanana kadar 0 boşta işlem (Doğrudan Yerine Geçer) |
| Görüntüleyici ve Sistem | **28. Uçtan Uca Bulut Eşitleme ve Uzak Tuş Koruması** | Ücretli bulut hesapları / dotfiles | Hesapsız AES-256-GCM yapılandırma/Lua eşitleme (OneDrive/WebDAV/S3) + 1 tuşla uzak masaüstü takılı değiştirici bırakma |

</details>
---

## Varsayılan Kısayollar ve Önemli Yollar

Tüm kısayollar, gerçek zamanlı çakışma algılama özelliğiyle Ayarlar'dan özelleştirilebilir:

| Kısayol | Eylem |
| :--- | :--- |
| `Alt + Space` | Anında aramayı aç/kapat (`app:`, `cmd:`, `bm:`, `content:` destekler; bir sonuç üzerinde `Space` anında önizlemeyi açar) |
| `Alt + V` | Kalıcı Pano geçmişini aç/kapat (`Shift / Ctrl` sıralı birleşik yapıştırma ve `Alt + 1..9` anında yapıştırma; sistem tepsisi menüsünde de bulunur) |
| `F1` / `Shift + F1` | Bölge ekran görüntüsü, işaretleme ve tek tıkla çeviri (`Shift + F1` son bölgeyi tekrarlar; `R` kayıtlı/son bölgeler arasında döner) |
| `F3` | Pano görselini veya metnini her zaman üstte sabitle |
| Çift dokunuş `Ctrl` | İmleç spot ışığını aç/kapat |
| `Ctrl + Alt + Backspace` | Takılı kalan uzak masaüstü değiştirici tuşlarını bırak (veya sağ `Ctrl` tuşuna çift dokunun) |

### Özellikler ve Yerel Veriler Nerede Bulunur

Çince, Japonca, Korece, Kiril veya aksanlı karakterler içeren kurulum klasörleri ve Windows kullanıcı adlarıyla tam uyumluluk:

| Özellik / Kaynak | Arayüz Girişi / Standart Kurulum Yolu | Taşınabilir Arşiv Yolu |
| :--- | :--- | :--- |
| **Bulut ve Eşitleme Klasörü Yedeklemesi** | `Sistem -> Genel -> Bulut ve Eşitleme Klasörü Yedeklemesi` (OneDrive/Google Drive/Dropbox/iCloud/Nutstore otomatik algılama, isteğe bağlı AES-256-GCM uçtan uca şifreleme ile WebDAV ve S3) | Aynı (yerel kimlik bilgileri Windows DPAPI ile korunur; geri yükleme öncesi güvenlik anlık görüntüsü otomatik kaydedilir) |
| **Bellek Politikası Çizelgesi** | `İçgörüler ve Hakkında -> Bellek Politikası` (talep üzerine askıya alma, boşta kaldığında bellekten indirme ve otomatik geri kazanım için 10 kurallı salt okunur çizelge) | Aynı |
| **Sabitleme Otomatik OCR ve Bölge Yöneticisi** | `Üretkenlik -> Yakalama ve Kayıt -> Sabitleme ve Sabit Bölgeler` (`Sabitlerken Metni Otomatik Tanı` anahtarı ve sabitlenmiş yakalama bölgeleri) | Aynı |
| **Dosya Kilidi Açıcı** | `Sistem -> Modüller` / `Üretkenlik -> Dosya Kilidi Açıcı` / `Tepsi Kontrol Merkezi`; ayrıca Gezgin ve Arama sağ tık menüsü üzerinden | Aynı (yalnızca kullanıcı düzeyinde menü, arka planda sıfır RAM, devre dışı bırakıldığında otomatik temizlenir) |
| **Arama Simgeleri / Live Watch / RAM Katmanları** | `Üretkenlik -> Dosya Arama` (Simge Stili / Live Watch / Hizmet Belleği); Live anahtarı Arama durum çubuğunda da bulunur | Aynı (yer imi simgeleri çevrimdışı yerel olarak okunur, sıfır ağ) |
| **50 Dilli Çevrimdışı OCR Paketleri** | `Üretkenlik -> OCR ve Çeviri` / Sabitleme sağ tık `OCR Dili`; `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<app-dir>\data\models\ocr\` |
| **Kalıcı Pano Verileri** | Tepsi Kontrol Merkezi'nden açılıp kapatılır; `%LOCALAPPDATA%\Tools3000\clipboard\` | `<app-dir>\data\clipboard\` |
| **Yapılandırma ve Tanılama Günlükleri** | `%LOCALAPPDATA%\Tools3000\config\config.json` ve `%LOCALAPPDATA%\Tools3000\logs\tools3000.log` (kenar çubuğu **Geri Bildirim** kullanıcı adlarını, IP'leri, e-postaları ve belirteçleri yerel olarak otomatik sansürler) | `<app-dir>\data\config\` ve `<app-dir>\data\logs\` |
| **Bağımsız CLI ve Fotoğraf Görüntüleyici** | `C:\Program Files\Tools3000\tools3000-cli.exe` (CLI/MCP) ve `Tools3000_Picasa_Viewer.exe` (bağımsız görüntüleyici) | `<app-dir>\tools3000-cli.exe` ve `Tools3000_Picasa_Viewer.exe` |

---

## Gizlilik ve Ağ Şeffaflığı

- **Önce Yerel, Çekirdek Özellikler Çevrimdışı**: Dosya dizinleme, tam metin arama, kalıcı Pano geçmişi, çevrimdışı OCR, işaretlemeler ve giriş istatistikleri tamamen kendi makinenizde çalışır — çevrimdışı olsanız bile. Giden bağlantılar yalnızca yapılandırılabilir güncelleme denetimleri veya sizin açıkça tetiklediğiniz özellikler (çeviri, isteğe bağlı OCR paketi indirmeleri, isteğe bağlı WebDAV/S3 bulut eşitleme) için gerçekleşir.
- **Sıfır Kişisel Veri, İzleme Yok, Hesap Yok**: Reklam yok, oturum açma duvarı yok, **IP günlüğü yok, cihaz kimliği/UUID yok, çerez yok ve davranışsal/tıklama akışı telemetrisi yok**. Hiçbir dosyanız, dosya adınız, Pano öğeniz, OCR metniniz veya tuş vuruşunuz asla yüklenmez.
- **Şeffaf Açık Kaynak Güncelleme Ağ Geçidi (3 Ayrıştırılmış Düşük Entropili Yuva, Uygulama İçinden Canlı Denetlenebilir)**: Anonim GitHub API `403` hız sınırlarından kaçınırken cihaz parmak izi almadan gerçek dünya ortamlarını anlayabilmek için güncelleme denetimleri, fiziksel olarak ayrıştırılmış 3 vazgeçilebilir (opt-out) `GET` isteğiyle açık kaynaklı [`api.tools3000.org`](../../infra/update-worker/) ağ geçidimizi kullanır (D1'de yalnızca tek boyutlu tamsayı sayaçlar saklar, sıfır IP/kimlik):
  ```http
  GET https://api.tools3000.org/v1/latest?v=1.6.4&a=x64&o=w11&l=en&p=setup&d=1&w=1&m=1
  GET https://api.tools3000.org/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1          # once/month, no version/OS/modules
  GET https://api.tools3000.org/v1/mod?f=cap,clp,sch,te&ocr=winml_gpu&idx=500k_2m&c=1     # once/month after 72h, no hardware/version
  ```
  Tam kelimesi kelimesine isteklerinizi canlı inceleyin veya **`Ayarlar -> Sistem -> Genel -> Gizlilik ve Veri Şeffaflığı`** içinden tek tıkla tüm sayaçları kapatın (yalnızca parametresiz `GET /v1/latest` gönderir ve `/v1/env` veya `/v1/mod` trafiği 0 olur), ya da %100 sıfır giden trafik için otomatik güncelleme denetimlerini devre dışı bırakın. Alan bazında tam denetim için bkz. **[PRIVACY.md](../PRIVACY.md)**.
- **Varsayılan Olarak Hafif**: Her modül bağımsız olarak açılıp kapatılır ve arama hizmeti boşta bellek ayak izini en aza indirmek için kesinlikle talep üzerine (`DEMAND_START`) başlatılır.
---

## Geri Bildirim ve Birlikte Geliştirme

- **Hata Bildirin**: En hızlı yol uygulama içidir — Ayarlar kenar çubuğunun sol altındaki **`Geri Bildirim Gönder`** (veya **`Ayarlar -> Hakkında -> Geri Bildirim Gönder`**) düğmesine tıklayın. `Ctrl + V` ile ekran görüntüsü yapıştırabilirsiniz; Tools3000, tanılama paketini (son 1000 günlük satırıyla) dışa aktarmadan veya bir GitHub Issue taslağını önceden doldurmadan önce kullanıcı adlarını, e-postaları, IP'leri ve belirteçleri yerel olarak sansürler. Doğrudan **[Hata Raporu şablonu](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** üzerinden de gönderebilirsiniz.
- **Fikir Paylaşın**: **[Özellik İsteği](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** aracılığıyla özellik önerin veya **[GitHub Discussions](https://github.com/yuan278501381/Tools3000/discussions)** topluluğuna katılın.
- **Birlikte Üretin**: Pull Request'ler (insan veya yapay zeka destekli) her zaman memnuniyetle karşılanır — bkz. **[Geliştirici Rehberi](../DEVELOPER.md)** ve **[Paketleme Rehberi](../../packaging/README.md)**.

---

## Yıldız Geçmişi

<a href="https://www.star-history.com/#yuan278501381/tools3000&Date">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date&theme=dark" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
   <img alt="Tools3000 Yıldız Geçmişi Grafiği" src="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
 </picture>
</a>

---

## Teşekkürler

Tools3000, olağanüstü açık kaynak topluluklarının ve projelerinin omuzlarında yükselmektedir:

- **Kod İmzalama**: Ücretsiz kod imzalama **[SignPath.io](https://signpath.io/)** tarafından, sertifika **[SignPath Foundation](https://signpath.org/)** tarafından sağlanmaktadır.
- **Çekirdek Açık Kaynak Kütüphaneleri**: **[FFmpeg](https://ffmpeg.org/)** (`x264`, `libvpx`, `Opus`, `OpenH264` ile), **[OpenCV](https://opencv.org/)**, **[Slint](https://slint.dev/)**, **[Lua](https://www.lua.org/)** ve **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[React](https://react.dev/)**, **[Lucide Icons](https://lucide.dev/)** ve **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)** (tam lisans metinleri ve SBOM her sürümde `THIRD_PARTY_NOTICES.txt` ve `SBOM.spdx.json` olarak gelir).
- **Açık Yapay Zeka Modelleri (İsteğe Bağlı Talep Üzerine İndirmeler)**: 16 dilli arayüz ve 50 dilli yerel çevrimdışı OCR için **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** (`PP-OCRv6` / `PP-OCRv4`, Apache-2.0) ve **[RapidOCR](https://github.com/RapidAI/RapidOCR)** (Apache-2.0) ile isteğe bağlı akıllı boyama (inpainting) için **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** (`andraniksargsyan/migan`, MIT).
- **Açık Kaynak İlhamları**: Yeniden boyutlandırılabilir çift bölmeli Hızlı Geçiş (`Alt+Tab`) etkileşim fikirleri için **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)** (MIT).

---

## Belgeler ve Lisans

- **Geliştirme, Gizlilik ve Güvenlik**: Katkı rehberi **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)**; derleme ve mimari **[Geliştirici Rehberi](../DEVELOPER.md)**; gizlilik ve ağ şeffaflığı politikası **[PRIVACY.md](../PRIVACY.md)**; güvenlik politikası **[SECURITY.md](../../.github/SECURITY.md)**; sürüm geçmişi **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**.
- **Kod İmzalama**: Ücretsiz kod imzalama **[SignPath.io](https://signpath.io/)** tarafından, sertifika **[SignPath Foundation](https://signpath.org/)** tarafından sağlanmaktadır.
- **Kabul Edilebilir Kullanım**: Yerleşik metin düzenleme ve görüntü temizleme özellikleri yalnızca meşru belgeleme, çeviri ve demo gizlilik sansürleme amaçlıdır — kesinlikle kayıtları, sohbetleri, mali tabloları veya resmi belgeleri sahte olarak düzenlemek ya da üçüncü taraf telif hakkı filigranlarını kaldırmak için kullanılamaz (bkz. **[SECURITY.md](../../.github/SECURITY.md)**).
- **Lisans**: **[GNU GPL v3.0](../../LICENSE)** altında yayımlanmıştır ([Windows / WebView2 Bağlantı İstisnası](../../LICENSE-EXCEPTION.md) ile).
- **Destek ve Sponsorluk**: Tools3000 %100 ücretsiz, GPL-3.0 açık kaynaklı, reklamsız ve çevrimdışı önceliklidir. Her gün zaman kazandırıyorsa alan adı, altyapı ve geliştirme giderleri için **[Afdian](https://ifdian.net/a/tools3000)** üzerinden gönüllü olarak destek olabilirsiniz (uluslararası kartlar, PayPal, Alipay ve WeChat Pay).
- **Telif Hakkı**: `Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors` · [@yuan278501381](https://github.com/yuan278501381)
