<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**مجموعة أدوات إنتاجية مكتبية شاملة وخفيفة وأصلية بالكامل بنسبة 100% لنظام Windows — مبنية بـ C++20 وRust (GPUI 0.3 / Slint / Direct2D)، بلا Electron وبلا WebView2**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · [Español](README.es.md)<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · **العربية**

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#التنزيل-والتثبيت)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#التنزيل-والتثبيت)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[الموقع الرسمي](https://tools3000.org/?lang=ar)** · **[المقارنة واختبارات الأداء](https://tools3000.org/compare.html?lang=ar)** · **[تنزيل أحدث إصدار](#التنزيل-والتثبيت)** · **[كتالوج الميزات الكامل (28 أداة و15 عرضًا)](../FEATURES.md)** · **[الأسئلة الشائعة FAQ](#الأسئلة-الشائعة-faq)** · [الخصوصية](../PRIVACY.md) · [دليل المطورين](../DEVELOPER.md)

</div>

<br />

<div dir="rtl">

يوحّد Tools3000 **البحث الفوري عبر NTFS ومشاركات SMB/NAS/UNC ونقاط الوصل عن الملفات والتطبيقات والأوامر والإشارات والويب ومركز الإطلاق السريع (إضافةً إلى Directory Opus 13 Everything IPC، والكتابة للبحث المباشر في المستكشف، وواجهة CLI وAI MCP المحلي)، والبحث في النص الكامل للمستندات، ومعاينة QuickLook الأصلية (المستكشف / DOpus 13 / 360 Desktop)، وسجل الحافظة الدائم مع سلة المحذوفات، وقائمة المهام الأصلية To Do مع التخطيط بالذكاء الاصطناعي، والمترجم المستقل متعدد المحركات، وتدفقات الإجراءات 2.0 واللوحة الفائقة لكل تطبيق (تنفيذ فوري عند إفلات تحديد المنطقة ومحفزات شفافة عبر `Alt + السحب بالزر الأيسر`)، وموسّع النصوص الداعم لأحرف البدل/التعبيرات النمطية وتنفيذ السكربتات، ومدير النوافذ الاختياري (SnapZones / مساحات العمل / Fluent Alt+Tab)، وأداة إعادة تعيين الماوس ولوحة المفاتيح (مع مجموعات التطبيقات المتعددة ومفاتيح `F13–F24`)، والقفز السريع في مربعات حوار الملفات (بما في ذلك WPS)، وفك قفل الملفات بلا إقامة في الذاكرة، والالتقاط بالتمرير 2.0 (التراجع والاستكمال ثنائي ومتعدد الاتجاهات) ومنضدة الكولاج، والتعليق الدقيق والدبابيس بتردد 120Hz (مع تشغيل GIF وإعادة التعليق في الموضع)، وتقنية OCR دون اتصال لـ 50 لغة والترجمة في الموضع 1:1، واستوديو تسجيل الشاشة بالتكبير التلقائي، وإيماءات الماوس والأزرار الشاملة والزوايا الساخنة ذات 8 مناطق لعدة شاشات، وعارض صور Picasa المستقل بـ Rust بحجم `<2 MB` اختياريًا** في حزمة Windows أصلية متماسكة واحدة. مبني أصليًا بنسبة 100% على **C++20 + Rust (GPUI 0.3 / Slint / Direct2D)** مع **صفر Electron وصفر عبء وقت تشغيل WebView2**، واستضافة واجهة بأقل صلاحيات Medium-IL، وعزل أعطال Shell/COM خارج العملية، والاسترداد التلقائي للدبابيس والاستوديو بعد الأعطال، ووضع محمول حقيقي بلا تسريب، وواجهة بـ 16 لغة (تشمل العربية RTL)، ودعم كامل لمعماريتي `x64` / `ARM64` وWindows Server متعدد الجلسات.

> **التثبيت السريع** — نزّل **[المثبّت `.exe` / النسخة المحمولة `.zip` (أحدث إصدار)](https://github.com/yuan278501381/Tools3000/releases/latest)** أو ثبّت عبر **Scoop** (ملف تعريف `winget install Yy1.Tools3000` مضمّن في [`packaging/winget/`](../../packaging/winget/)):

</div>

```powershell
scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
```

---

<div dir="rtl">

## نظرة سريعة

</div>

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="نظرة شاملة على القدرات الأساسية في Tools3000" width="100%" />
</p>

<div dir="rtl">

## أبرز القدرات والعروض الحية

| المجال | القدرات الأصلية المدمجة (كل وحدة قابلة للتفعيل والتعطيل مستقلًا) |
| :--- | :--- |
| **البحث والمعاينة** | بحث فوري بمستوى Everything عبر `Alt + Space` / `Win + S` في NTFS + **مشاركات SMB/NAS/UNC ونقاط الوصل**، و**Directory Opus 13 IPC**، ومركز الإطلاق السريع، والكتابة للبحث في المستكشف، ومسح النص الكامل `content:` بـ Rust SIMD، وإشارات دون اتصال بأيقونات Favicon حقيقية، ومعاينة GPUI QuickLook بزر `Space` (المستكشف / DOpus 13 / 360 Desktop)، والقفز السريع `Ctrl + G` في حوارات الملفات (شاملًا WPS)، وأداة CLI المحلية AI MCP بحجم 350 KB |
| **الالتقاط والدبابيس والاستوديو** | تعليق ذكي الالتصاق بـ `F1` (أسهم مدببة مصمتة ومفرغة، وممحاة ذكية، وإطارات تجميل بخط رفيع/حافة ممزقة، وواجهة زجاج مصنفر)، و**الالتقاط بالتمرير 2.0** (عمودي/أفقي/متعدد الاتجاهات مع التراجع والاستكمال + رادار المعاينة) و**منضدة الكولاج**، ودبابيس `F3` بتردد 120Hz بلا حدود/مجمّعة (إعادة تعليق في الموضع، وتكبير 1% بـ `Alt+العجلة`، وتشغيل GIF، واسترداد بعد الأعطال وسلة `Shift+F3`)، واستوديو التكبير التلقائي بلا علامة مائية (MP4 / GIF / WebP) |
| **OCR والترجمة** | تقنية OCR محلية دون اتصال PP-OCRv6 لـ 50 لغة (خفض تلقائي على معالجات GPU البطيئة، وجداول Markdown/CSV، وترجمة بنقرة واحدة في لوحة النص، وVision OCR متعدد الوسائط اختياريًا)، وترجمة لقطات شاشة 1:1 نظيفة في الموضع، بالإضافة إلى نافذة المترجم المستقل متعدد المحركات بـ GPUI (`Alt + Shift + T`: Claude / BYOK / Ollama / المسرد / Anki) |
| **التدفقات والحافظة والإدخال** | **تدفقات الإجراءات 2.0** و**اللوحة الفائقة لكل تطبيق** (تنفيذ فوري عند إفلات تحديد المنطقة، ومحفزات شفافة `Alt + السحب بالزر الأيسر`، وبيئة تجربة حية)، وحافظة Rust بسعة 5,000 عنصر عبر `Alt + V` / `Win + V` (مع سلة المحذوفات وكثافة لكل فئة)، وقائمة مهام To Do أصلية (`Alt + Shift + D` مع تخطيط الذكاء الاصطناعي ومزامنة MS To Do)، و**موسّع النصوص** (15 ماكرو وأحرف البدل/التعبيرات النمطية وتنفيذ السكربتات)، وإيماءات الماوس والأزرار الشاملة، و**الزوايا الساخنة ذات 8 مناطق**، و**إعادة تعيين الماوس ولوحة المفاتيح** (مجموعات تطبيقات متعددة و`F13–F24`) |
| **النوافذ والمتانة والعارض** | مدير نوافذ اختياري بـ Rust + Slint (SnapZones + تبديل التخطيط بالعجلة، ومساحات عمل موثّقة، وFluent `Alt+Tab` / ``Alt+` `` — صفر RAM عند التعطيل)، و**واجهة Medium-IL + عزل Shell/COM خارج العملية + وضع محمول حقيقي**، وفك قفل الملفات بلا إقامة في الذاكرة، وتكبير العرض الحي 2.2x عبر `النقر المزدوج على Ctrl` وKeycast، وعارض صور Picasa المستقل بـ Rust `<2 MB` (مع الطباعة الأصلية) |

</div>

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="البحث الفوري ومعاينة QuickLook بزر المسافة" width="100%" /><br />
      <sub><b>البحث الفوري ومعاينة QuickLook الأصلية</b> · الملفات والتطبيقات والإشارات دون اتصال والبحث على الويب</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="OCR دون اتصال لـ 50 لغة والنص الحي" width="100%" /><br />
      <sub><b>OCR دون اتصال لـ 50 لغة والنص الحي</b> · تحديد وتعليق وجداول CSV وVision OCR</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="الترجمة النظيفة في الموضع 1:1 للقطات الشاشة" width="100%" /><br />
      <sub><b>الترجمة 1:1 في الموضع والمترجم متعدد المحركات</b> · تراكب يحمي الشيفرة + نافذة GPUI مستقلة</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="مسجل الشاشة واستوديو التكبير التلقائي" width="100%" /><br />
      <sub><b>مسجل الشاشة واستوديو التكبير التلقائي</b> · تكبير زنبركي متتبع، وتصدير MP4 وGIF مضغوط وWebP</sub>
    </td>
  </tr>
</table>

<div dir="rtl">

> **استكشف العرض الكامل**: شاهد **جميع العروض المتحركة الـ 15 وتفاصيل الوحدات الـ 17 والاختصارات الافتراضية ومسارات البيانات المحلية ومصفوفة الاستبدال الكاملة لـ 28 ميزة** في **[docs/FEATURES.md](../FEATURES.md)**.

<details>
<summary><b>ملخص سريع: 10 أدوات كلاسيكية يحل محلها والحدود الصريحة</b> (المصفوفة الكاملة لـ 28 عنصرًا في docs/FEATURES.md)</summary>
<br />

| الأداة الكلاسيكية | ما يغطيه Tools3000 (GPL-3.0) | متى تحتفظ بالأداة المخصصة |
| :--- | :--- | :--- |
| **Everything** | فهرسة `Alt+Space` / `Win+S` لـ NTFS MFT/USN + **مشاركات SMB/NAS/UNC ونقاط الوصل**، و**Directory Opus 13 IPC**، والبحث الصوتي، و`bm:` و`content:` وخادم MCP بحجم 350 KB (`DEMAND_START`) | خادم LAN عبر HTTP/ETP، أو قوائم ملفات EFU، أو الفهرسة المسبقة لـ EXIF/التجزئة |
| **Ditto / Win+V** | سجل Rust بسعة 5,000 عنصر عبر `Alt+V` / `Win+V`، و**التراجع عبر سلة المحذوفات**، واللصق المدمج، والمجموعات، وكثافة كل فئة، واللصق عند إعادة التسمية دون فقدان التركيز | مزامنة LAN P2P Friends أو خطافات ChaiScript |
| **Snipaste / PixPin** | تعليق `F1` (إطارات تجميل رفيعة/ممزقة)، و**الالتقاط بالتمرير 2.0 (تراجع متعدد الاتجاهات)**، و**منضدة الكولاج**، ودبابيس `F3` بتردد 120Hz بلا حدود/مجمّعة (إعادة تحرير في الموضع، وGIF، واسترداد الأعطال)، وOCR لـ 50 لغة وترجمة 1:1 | التكافؤ على macOS/Linux، أو تحويل OCR إلى Word/LaTeX، أو سلاسل التقاط CLI مخصصة |
| **WGestures / StrokesPlus** | السحب بالزر الأيمن، و**التقاط إطار الإيماءة** وإيماءات الأزرار ثلاثية المواضع، وتجاوز 0ms في 33 تطبيق CAD/3D، و**الزوايا الساخنة ذات 8 مناطق**، وعجلة الحافة وLua `t3k.*` | حواف الاحتكاك متعددة الوسائط بالصدم أو الرسم |
| **ShareX / FocuSee** | تسجيل بلا علامة مائية، وعرض المفاتيح Keycast، واستوديو تكبير تلقائي سلس مع **استرداد بعد الأعطال** (MP4 / GIF / WebP) | أكثر من 80 مضيف رفع تلقائي، أو قص كاميرا الويب PiP بالذكاء الاصطناعي/الملقّن، أو روابط الفيديو السحابية |
| **Picasa / FastStone** | عارض مستقل اختياري بـ Rust+D2D بحجم `<2 MB` (41 صيغة، و4K HiDPI، و**الطباعة الأصلية**، وOCR عبر `Ctrl+Shift+O`) | إدارة كتالوج الألبومات الكاملة، أو التعرف على الوجوه، أو تحرير RAW الدفعي |
| **Listary / File Locksmith** | القفز في حوارات الفتح/الحفظ و**WPS** وWinRAR عبر `Ctrl+G` / `Ctrl+Shift+G`، و**الكتابة للبحث في المستكشف** ومركز الإطلاق السريع؛ وفك قفل الملفات بـ 0 RAM | منظومة إضافات Listary الخارجية الكاملة أو التحليل الجنائي للمقابض عبر برنامج تشغيل النواة |
| **Espanso / مقتطفات AHK** | موسّع نصوص مرئي GUI (15 ماكرو، و**محفزات أحرف البدل/التعبيرات النمطية وتنفيذ stdout للسكربتات**، ومطابقة علامات ترقيم CJK، وتخطي مديري كلمات المرور) | نماذج YAML التفاعلية أو مزامنة الإعدادات عبر Linux/macOS |
| **PowerToys (النوافذ/Peek)** | SnapZones الاختياري بـ Rust+Slint (تبديل بالعجلة)، ومساحات عمل موثّقة، وFluent `Alt+Tab` ومعاينة GPUI QuickLook (**المستكشف / DOpus 13 / 360 Desktop**) | أدوات PowerToys التشغيلية النادرة (MWB وHosts/Env) أو مديري التبليط بنمط i3 |
| **AutoHotkey / CapsLock+** | **أداة إعادة تعيين الماوس ولوحة المفاتيح** المرئية الاختيارية (**مجموعات تطبيقات متعددة**، و`F13–F24`، وطبقة `Caps+IJKL`) و**تدفقات `Alt+السحب` الفورية** (0 خطافات عند التعطيل) | لغات الماكرو البرمجية الكاملة أو إعادة التعيين على مستوى البرامج الثابتة QMK/VIA |

</details>

</div>

---

<div dir="rtl">

## اختبارات الأداء الواقعية

نواة مصغّرة أصلية واحدة بـ C++20 + Rust مقابل 8 أدوات مستقلة — مقاسة عبر **40 تشغيلًا معزولًا على عتاد Windows 11 حقيقي** على **3.08 مليون ملف NTFS فعلي** مع الإفصاح الكامل عن Private WS وPrivate Commit وGPU VRAM:

</div>

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

<div dir="rtl">

> **ملاحظة المعمارية الأصلية الخالصة v1.7.0**: حُفظت نتائج الـ 40 تشغيلًا المعزول أعلاه حرفيًا من تدقيق العتاد لإصدارات **v1.5.7 / v1.6.x** (حين كان Tools3000 لا يزال يستخدم مضيف WebView2 مُدارًا) — فنحن لا نختلق أبدًا أرقامًا غير مقاسة. وفي **v1.7.0**، أُزيلت جميع أوقات تشغيل WebView2 / Edge ماديًا لصالح **Rust GPUI 0.3 + Slint + Direct2D** الأصلية الخالصة، مما ألغى بالكامل بصمة التزام WebView2 المخفية التاريخية (~312 MB) وانتظار التفريغ البالغ 155 ثانية. استكشف تفاعليًا على **[tools3000.org/compare.html](https://tools3000.org/compare.html?lang=ar)** أو راجع **[التقرير الكامل لـ 40 اختبارًا على العتاد](../BENCHMARK_AND_COMPARISON.md)**.

</div>

---

<div dir="rtl">

## التنزيل والتثبيت

- **Scoop (موصى به — وضع محمول حقيقي مع حفظ الإعدادات في `data/` عبر الترقيات)**:

</div>

```powershell
scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
```

<div dir="rtl">

- **WinGet**: ملفات التعريف الرسمية لـ `Yy1.Tools3000` موجودة في [`packaging/winget/`](../../packaging/winget/) (يتم التحقق منها عبر `winget validate` مع كل إصدار؛ وفور دمجها في `microsoft/winget-pkgs` نفّذ `winget install Yy1.Tools3000`).
- **GitHub Releases ([أحدث إصدار مستقر](https://github.com/yuan278501381/Tools3000/releases/latest))**:
  - `Tools3000-vX.Y.Z-Setup.exe` — المثبّت القياسي مع اختيار المكونات والتشغيل التلقائي والترقيات السلسة (ينظف تلقائيًا ملفات WebView2 القديمة).
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — أرشيف محمول فكّ وشغّل يحفظ كل البيانات في `data/`، مع تحديث ساخن داخل التطبيق عبر `الإعدادات -> حول`.
  - `SHA256SUMS.txt` — مجاميع التحقق التشفيرية لكل ملف.
  - **قناة الإصدارات التجريبية Pre-release / Beta**: تُنشر إصدارات الاختبار المبكر كـ GitHub Pre-releases (`vX.Y.Z-beta.N`) ويمكن الاشتراك بها اختياريًا من `الإعدادات -> حول -> قناة التحديث` دون التأثير على مستخدمي القناة المستقرة.

> **متطلبات النظام**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025؛ دعم أصلي في الشيفرة المصدرية لـ `x64` و`ARM64` (توفر GitHub Releases حزم `x64` مسبقة البناء؛ ويمكن لأجهزة ARM64 البناء محليًا عبر [دليل المطورين](../DEVELOPER.md) أو تشغيل `x64`). **100% أصلي خالص بـ C++20 + Rust (GPUI 0.3 / Slint / Direct2D) — بلا Electron ولا يتطلب وقت تشغيل WebView2.** يشمل 16 لغة واجهة (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`, `de-DE`, `fr-FR`, `pl-PL`, `tr-TR`, `vi-VN`, `it-IT`, `id-ID`, `ar-SA`) تتطابق تلقائيًا مع لغة Windows.

### التحقق الأمني والثقة

السياسة الأمنية الكاملة في **[SECURITY.md](../../.github/SECURITY.md)**:

1. **القنوات الرسمية وSHA-256**: نزّل فقط من **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)** أو **[tools3000.org](https://tools3000.org/?lang=ar)** أو **Scoop**، وتحقق عبر `Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256` مقابل `SHA256SUMS.txt`.
2. **VirusTotal وSPDX SBOM**: يمكن فحص بصمة SHA-256 لكل ملف علنًا على **[VirusTotal](https://www.virustotal.com/)**، كما يتضمن كل إصدار `SBOM.spdx.json` و`THIRD_PARTY_NOTICES.txt`.
3. **سياسة توقيع الشيفرة (SignPath Foundation)**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**. تُبنى الإصدارات الموقعة علنًا بشفافية على مشغّلات GitHub-hosted Actions ([`.github/workflows/release.yml`](../../.github/workflows/release.yml))؛ Committers, Reviewers & Approvers: [Yy1 (@yuan278501381)](https://github.com/yuan278501381). ريثما تكتسب الإصدارات الجديدة سمعة SmartScreen، تحقق من `SHA256SUMS.txt` وانقر **مزيد من المعلومات -> التشغيل على أي حال**، أو ابنِ من المصدر.
4. **سياسة مكافحة التعليقات الخبيثة**: لن يطلب منك المشرفون **أبدًا** في Issues أو Discussions الضغط على `Win+R` أو تشغيل سطر PowerShell خارجي (`irm ... | iex`). أي تعليق من هذا القبيل هو بريد عشوائي خبيث مؤتمت — لا تشغّله أبدًا وأبلغ عنه فورًا.

</div>

---

<div dir="rtl">

## الأسئلة الشائعة (FAQ)

### 1. مع وجود هذا العدد الكبير من الميزات المدمجة، هل ستبطئ بعضها البعض أو تستهلك الذاكرة أو تتسبب في تعطل التطبيق بالكامل معًا؟
لا. صُمم Tools3000 على أساس **العزل المعياري الصارم وانعدام العبء في الخمول**:
- **التعطيل يعني تكلفة صفرية**: لكل وحدة مفتاح تشغيل مستقل. الوحدات المعطلة تستهلك **0 عمليات، 0 خطافات، و0 MB من ذاكرة RAM** (فعلى سبيل المثال، مدير النوافذ / `Tools3000_WindowKit.exe` معطل افتراضيًا بالكامل دون أي عملية حتى تفعّله).
- **عزل العمليات واحتواء الأعطال واسترداد WAL**: الأنظمة الفرعية الثقيلة أو عالية المخاطر مفصولة ماديًا عن النواة المصغرة `Tools3000.exe` — تعمل واجهة المستخدم ضمن `Tools3000_GpuiHost.exe` بأقل صلاحيات Medium-IL (بما يحفظ السحب والإفلات الشامل حتى عند تشغيل النواة بصلاحيات المسؤول)، وإدارة النوافذ في `Tools3000_WindowKit.exe`، وفهرسة NTFS/SMB في `Tools3000_Service.exe`، بينما تعمل استدعاءات Shell/COM عالية المخاطر من الأطراف الثالثة ومهام OCR / التسجيل / الترميز في عمليات عاملة معزولة قصيرة العمر (0 MB عند الخمول) لا يمكنها أبدًا تجميد التطبيق الرئيسي أو إسقاطه. وتحفظ الدبابيس المكتبية واستوديو الشاشة لقطات استرداد للأعطال بحيث ينجو عملك من الإغلاق المفاجئ.
- **أصلي خالص بلا WebView2 وتحديثات Ed25519 وتقليص المسار البارد**: منذ v1.7.0 لا يوجد Electron ولا WebView2؛ وتتحقق التحديثات داخل التطبيق من توقيعات البيان الرسمية Ed25519، ويبقى الوضع المحمول بلا تسريب بنسبة 100% داخل `data/`، وتعيد سياسة `trimWorkingSet` في المسار البارد الذاكرة الفعلية الخاملة إلى Windows بعد انتهاء المهام الثقيلة.

### 2. لماذا يوصي Tools3000 بالتشغيل كمسؤول؟ وهل يمكنني استخدامه دون صلاحيات المسؤول؟
نعم — تعمل معظم الميزات اليومية بسلاسة بصلاحيات المستخدم القياسي. لا تلزم الصلاحيات المرتفعة إلا لحدّين أمنيين محددين في Windows:
1. **الفهرسة الفورية لـ NTFS MFT / USN**: تتطلب قراءة MFT المباشرة وصولًا مرتفعًا إلى وحدة التخزين، وهو ما فصله Tools3000 بالفعل في خدمة Windows **`Tools3000_SearchService`** ذات التشغيل الصارم عند الطلب (`DEMAND_START`) — فلا تبدأ أبدًا مع إقلاع Windows ولا تنطلق إلا عند استدعائك للبحث صراحةً.
2. **عزل صلاحيات واجهة المستخدم Windows UIPI**: يمنع Windows العمليات القياسية من إرسال المدخلات أو اعتراض الإيماءات والاختصارات فوق النوافذ المرتفعة (مثل مدير المهام أو الطرفيات وبيئات التطوير الإدارية). يتيح التشغيل بصلاحيات المسؤول عمل إيماءات الماوس والاختصارات الشاملة وإعادة تعيين لوحة المفاتيح وفك قفل الملفات بسلاسة فوق التطبيقات المرتفعة. دون صلاحيات المسؤول يعمل كل شيء آخر كالمعتاد باستثناء الإجراءات الموجهة للنوافذ المرتفعة.

### 3. هل يعدّل Tools3000 إعدادات نظام Windows أو السجل؟ وما الذي يلمسه تحديدًا؟
يتبع Tools3000 سياسة صارمة غير تطفلية: **لا يكتب أبدًا في `C:\Windows\Fonts`، ولا يحقن أي مكتبات DLL في `explorer.exe`، ولا يعدّل نهج المجموعة أو ملف `hosts`**. كما أن **الأرشيف المحمول ZIP لا يجري أي كتابة في `HKLM`**.
- **الكتابات وقت التشغيل للمستخدم الحالي فقط (`HKCU`، كلها اختيارية وتُنظّف تلقائيًا عند التعطيل)**: التشغيل التلقائي الاختياري `HKCU\...\Run`، وقوائم سياق مستكشف الملفات ذات الأوامر الثابتة لفك قفل الملفات (`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`) وتثبيت الصورة بالنقر الأيمن (`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`)، وارتباطات وتفضيلات عارض Picasa الاختيارية.
- **المثبّت القياسي فقط**: يسجّل بيانات إلغاء التثبيت القياسية في Windows، وخدمة `Tools3000_SearchService` عند الطلب (`DEMAND_START`)، ومهمة مجدولة اختيارية للتشغيل التلقائي. يؤدي تعطيل أي ميزة أو إلغاء التثبيت إلى استعادة وإزالة إدخالاتها بنظافة.

### 4. كيف أنسخ احتياطيًا أو أنقل جميع إعداداتي وإيماءاتي وقوائم To Do وسجل الحافظة إلى جهاز جديد؟
افتح **`الإعدادات -> النظام -> عام -> النسخ الاحتياطي والمزامنة`** لاستخدام تنسيق النسخ الاحتياطي الموحد القابل للتخصيص **`.t3kpack` v2** (المتوافق عكسيًا مع لقطات `.t3kbak` السابقة):
- **اختيار دقيق**: حدّد الوحدات المطلوب تضمينها (الإعدادات العامة، والاختصارات، وإيماءات الماوس وسكربتات Lua، وموسّع النصوص، وقوائم To Do، وتخطيطات/مساحات عمل مدير النوافذ، إلخ) وصفِّ سجل الحافظة الدائم حسب **النص / اللون / الصورة / الملف**.
- **وجهات مرنة وتشفير طرف لطرف E2E**: صدّر/استورد ملف `.t3kpack` محليًا واحدًا، أو زامن عبر مجلدات السحابة المحلية (OneDrive وGoogle Drive وDropbox وiCloud وNutstore)، أو اربط تخزينك الخاص عبر **WebDAV** أو **متوافق مع S3** مع تشفير محلي اختياري من طرف لطرف بـ **AES-256-GCM**. تُختم بيانات الاعتماد عبر Windows DPAPI، وتُحفظ لقطة أمان محلية تلقائيًا قبل كل عملية استعادة.

### 5. ما طلبات الشبكة التي يجريها Tools3000، وهل يمكن تشغيله دون إنترنت بنسبة 100%؟
تعمل القدرات الأساسية (البحث في الملفات والمحتوى، والحافظة، وTo Do، وOCR دون اتصال، والتعليق، والتسجيل، والإيماءات، والعارض) **دون إنترنت بنسبة 100% بلا حسابات ولا إعلانات ولا سجلات IP ولا معرفات أجهزة/UUIDs**. لا يتم أبدًا رفع أي من ملفاتك أو حافظتك أو لقطاتك أو ضربات مفاتيحك. وتستخدم فحوصات التحديث الاختيارية بوابتنا مفتوحة المصدر [`api.tools3000.org`](../../infra/update-worker/) مع ثلاث خانات عدادات أعداد صحيحة منخفضة الإنتروبيا منفصلة ماديًا؛ يمكنك فحص طلباتك الحرفية مباشرة وإيقاف العدادات المجهولة بنقرة واحدة في **`الإعدادات -> النظام -> عام -> الخصوصية وشفافية البيانات`**، أو تعطيل فحص التحديثات التلقائي لتحقيق صفر حركة مرور صادرة بنسبة 100%. التدقيق الكامل حقلًا بحقل في **[PRIVACY.md](../PRIVACY.md)**.

</div>

---

<div dir="rtl">

## الملاحظات والقصة وشكر المصادر المفتوحة

<details>
<summary><b>لماذا أنشأت Tools3000</b> — استبدال علبة نظام مزدحمة بأدوات متفرقة بحزمة أصلية متماسكة واحدة</summary>
<br />
بعد عشر سنوات مع Everything والتنقل بين Snipaste وFastStone وShareX وDitto وWGestures وAutoHotkey وPowerToys وPicasa، سئمت فوضى علبة النظام وتعارض الخطافات وعارضات الصور المليئة بالإعلانات وتضخم Electron. مبنيًا من الصفر بـ C++20 + Rust ومختبرًا في الاستخدام اليومي الفعلي، أصبح Tools3000 الآن أداة الإنتاجية الوحيدة المتبقية في علبة نظامي. نرحب بحرارة دائمًا ببلاغات الأخطاء وطلبات الدمج Pull Requests (بشرية أو بمساعدة الذكاء الاصطناعي).
</details>

- **الملاحظات والمشاركة في التطوير**: انقر **`إرسال ملاحظات`** أسفل يسار الإعدادات للإرسال عبر قناتين (**GitHub Issue** أو **إرسال فوري دون تسجيل دخول**) مع 10 قواعد تنقيح محلي تلقائي للخصوصية وإرفاق عدة صور عبر `Ctrl+V`، أو افتح **[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** / **[Discussion](https://github.com/yuan278501381/Tools3000/discussions)**.
- **الدعم والرعاية**: Tools3000 مجاني 100% ومفتوح المصدر برخصة GPL-3.0 وخالٍ من الإعلانات وأولويته العمل دون اتصال. إذا كان يوفر وقتك يوميًا، يمكنك المساهمة اختياريًا في تغطية النطاقات والبنية التحتية وتكاليف التطوير بالذكاء الاصطناعي عبر **[Afdian](https://ifdian.net/a/tools3000)** (يدعم WeChat Pay وAlipay والبطاقات الدولية وPayPal).
- **شكر وتقدير**: Free code signing provided by **[SignPath.io](https://signpath.io/)** / **[SignPath Foundation](https://signpath.org/)**. مبني باستخدام **[GPUI](https://www.gpui.rs/)** و**[Slint](https://slint.dev/)** و**[FFmpeg](https://ffmpeg.org/)** و**[OpenCV](https://opencv.org/)** و**[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)** و**[spdlog](https://github.com/gabime/spdlog)** و**[fmt](https://github.com/fmtlib/fmt)** و**[nlohmann/json](https://github.com/nlohmann/json)** و**[Lucide Icons](https://lucide.dev/)** و**[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)** و**[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)** و**[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)**، ومستلهم من **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)**.
- **التوثيق والترخيص**: **[جميع الميزات](../FEATURES.md)** · **[دليل المطورين](../DEVELOPER.md)** · **[المعمارية الأصلية الخالصة](../ARCHITECTURE_V2_NATIVE.md)** · **[PRIVACY.md](../PRIVACY.md)** · **[SECURITY.md](../../.github/SECURITY.md)** · **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)** · منشور بموجب **[GNU GPL v3.0](../../LICENSE)** (مع [استثناء الربط لنظام Windows](../../LICENSE-EXCEPTION.md)).

</div>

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
