<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Lekki, natywny, wszechstronny pakiet narzędzi zwiększających produktywność na pulpicie Windows**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · [Español](README.es.md)<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · **Polski** · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#pobieranie-i-instalacja)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#pobieranie-i-instalacja)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[Oficjalna strona](https://tools3000.org/?lang=pl)** · **[Porównanie i testy wydajności](https://tools3000.org/compare.html?lang=pl)** · **[Pobierz najnowszą wersję](#pobieranie-i-instalacja)** · [Przegląd](#przegląd) · [Demonstracje na żywo](#demonstracje-funkcji-na-żywo) · [Bezpieczeństwo i zaufanie](#weryfikacja-bezpieczeństwa-i-zaufanie) · [Dlaczego Tools3000](#dlaczego-stworzyłem-tools3000) · [Co zastępuje](#co-zastępuje-tools3000) · [Współtworzenie](#opinie-i-współtworzenie) · [Przewodnik deweloperski](../DEVELOPER.md)

</div>

<br />

Tools3000 łączy w jednej natywnej aplikacji dla Windows codzienne narzędzia: **błyskawiczne wyszukiwanie plików, aplikacji, poleceń systemowych oraz zakładek przeglądarki z prawdziwymi ikonami Favicon (z funkcją Live Watch, 3 trybami pamięci RAM oraz obsługą CLI / MCP), wyszukiwanie treści dokumentów, trwałą historię Schowka, natywne Rozwijanie tekstu, natywny Menedżer okien (SnapZones, Obszary robocze i Fluent Alt+Tab), Mapowanie klawiatury, wyszukiwanie bezpośrednio w oknach dialogowych plików, Odblokowywanie plików, Zrzut z przewijaniem, precyzyjne adnotacje, grupowane przypinki na pulpicie, interfejs w 16 językach, lokalny OCR offline dla 50 języków i opcjonalne Tłumaczenie w miejscu 1:1 (online lub BYOK / lokalne Ollama), Nagrywanie ekranu ze studiem automatycznego powiększania (eksport do MP4, lekkiego GIF-a gotowego na Discorda/Slacka/GitHuba i animowanego WebP), globalne Gesty myszy, szyfrowaną kopię zapasową konfiguracji oraz przeglądarkę zdjęć Picasa napisaną w Rust**. Podstawowe funkcje działają w 100% lokalnie z pełną obsługą folderów instalacyjnych i nazw użytkowników systemu Windows zawierających znaki spoza języka angielskiego, utrzymują zużycie pamięci głównego procesu rezydującego na poziomie około **2–6 MB** (**~7,6 MB** dla całego domyślnego drzewa procesów, z opcjonalnym trybem uśpienia wyszukiwania 0 MB) oraz obsługują zarówno komputery osobiste (`x64` i `ARM64`), jak i wielodostępowe pulpity Windows Server.

> **Szybka instalacja** — Pobierz **[Instalator `.exe` / Wersję przenośną `.zip` (najnowsze wydanie)](https://github.com/yuan278501381/Tools3000/releases/latest)** lub zainstaluj przez **Scoop** (`winget install Yy1.Tools3000` — PR `#487469` oczekuje na scalenie):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Przegląd

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Przegląd piętnastu głównych możliwości Tools3000" width="100%" />
</p>

---

## Realne testy wydajności

Jeden natywny mikrojądrowy pakiet w C++20 + Rust kontra 8 oddzielnych narzędzi — pomiary z **40 odizolowanych uruchomień na sprzęcie z Windows 11** i **3,08 mln rzeczywistych plików NTFS** z pełnym ujawnieniem Private WS, Private Commit i GPU VRAM:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 kontra 8 oddzielnych narzędzi: test zużycia pamięci na fizycznej maszynie i oś czasu na żywo" width="100%" />
</p>

> **Sprawdź interaktywnie**: Otwórz **[Porównanie wszystkich 11 narzędzi i kalkulator RAM (tools3000.org/compare.html)](https://tools3000.org/compare.html?lang=pl)**, przejdź do **[Macierzy porównawczej 8 kategorii i szczytowego zużycia pamięci](#co-zastępuje-tools3000)** albo przejrzyj **[Pełny raport z 40 testów sprzętowych](../BENCHMARK_AND_COMPARISON.md)**.

---

## Demonstracje funkcji na żywo

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Błyskawiczne wyszukiwanie plików, aplikacji, poleceń i zakładek z prawdziwymi ikonami Favicon oraz podglądem QuickLook pod spacją" width="100%" /><br />
      <sub><b>Błyskawiczne wyszukiwanie i podgląd pod spacją</b> · Natywne ikony aplikacji, prawdziwe ikony Favicon zakładek offline, Live Watch oraz podgląd archiwów i czcionek</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="OCR offline dla 50 języków, zaznaczanie Live Text i edycja tekstu w miejscu" width="100%" /><br />
      <sub><b>OCR offline dla 50 języków i Live Text</b> · Lokalne automatyczne wykrywanie EN/CJK/JA/KO/RU/ES/PT; zaznaczanie, adnotacje i edycja w miejscu</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Czyste Tłumaczenie w miejscu 1:1 dla zrzutu ekranu z ochroną fragmentów kodu" width="100%" /><br />
      <sub><b>Tłumaczenie w miejscu 1:1 dla zrzutu ekranu</b> · Dwa bezpłatne kanały bez konfiguracji + modele BYOK LLM, czysta nakładka 1:1, ochrona kodu i przełączanie w 0 ms</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Nagrywanie ekranu i studio automatycznego powiększania" width="100%" /><br />
      <sub><b>Nagrywanie ekranu i studio automatycznego powiększania</b> · Inteligentne powiększenie podążające za kursorem, eksport MP4, lekkiego GIF-a na Discorda/Slacka/GitHuba i animowanego WebP</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/clipboard_demo.webp" alt="Trwała historia Schowka z przeciąganiem i wklejaniem łączonym według kolejności z Shift/Ctrl" width="100%" /><br />
      <sub><b>Trwała historia Schowka (Alt + V)</b> · Przetrwa restart systemu, kolorowe ikony aplikacji, uniwersalne wklejanie przez przeciągnięcie w przeglądarkach/CLI i scalanie w kolejności zaznaczenia</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/text_expander_demo.webp" alt="Systemowe Rozwijanie tekstu: natychmiastowe rozwijanie skrótów, dynamiczne makra i brak zaśmiecania Schowka" width="100%" /><br />
      <sub><b>Natywne Rozwijanie tekstu</b> · Wpisz <code>;date</code> lub <code>;sig</code> w dowolnym miejscu, aby błyskawicznie rozwinąć tekst z 15 dynamicznymi makrami i ochroną menedżerów haseł</sub>
    </td>
  </tr>
</table>

<details>
<summary><b>Zobacz 9 kolejnych demonstracji na żywo</b> — Wyszukiwanie w oknach dialogowych plików, Odblokowywanie plików, Zrzut z przewijaniem, Precyzyjne adnotacje, Grupy przypinek 120 Hz, Wyszukiwanie pełnotekstowe w dokumentach i globalne Gesty myszy, natywny Menedżer okien i Mapowanie klawiatury</summary>
<br />
<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/dialog_enhancer_demo.webp" alt="Asystent okien dialogowych plików z wyszukiwaniem i przechodzeniem w stylu Listary" width="100%" /><br />
      <sub><b>Asystent okien dialogowych plików</b> · Wyszukiwanie folderów bezpośrednio w oknach dialogowych Windows i Tools3000 bez nadpisywania nazwy przy Zapisz jako</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/file_locksmith_demo.webp" alt="Odblokowywanie plików z menu kontekstowym o zerowym zużyciu RAM i przełącznikiem w zasobniku" width="100%" /><br />
      <sub><b>Odblokowywanie plików</b> · Menu prawym przyciskiem bez zużycia RAM, dedykowana karta wyboru i odblokowanie jednym kliknięciem</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/scroll_capture_demo.webp" alt="Zrzut z przewijaniem z podglądem na żywo i bezstratnym przycinaniem" width="100%" /><br />
      <sub><b>Zrzut z przewijaniem</b> · Bezszwowe łączenie z automatycznym przewijaniem, bocznym podglądem na żywo oraz bezstratnym przycinaniem góry i dołu</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/capture_markup_demo.webp" alt="Precyzyjne adnotacje na zrzucie ekranu i przerywana lupa optyczna" width="100%" /><br />
      <sub><b>Precyzyjne adnotacje na zrzucie ekranu</b> · Inteligentne przyciąganie do elementów, przerywana lupa optyczna, mozaika prywatności i zapisane presety obszarów</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/pin_groups_demo.webp" alt="Grupowane przypinki na pulpicie z szybkim przełączaniem i kafelkowaniem" width="100%" /><br />
      <sub><b>Przypinki na pulpicie i grupy przypinek</b> · Przypinki zawsze na wierzchu pod F3 z grupami kolorów, bezstratną kompresją RAM 4K i kafelkowaniem jednym kliknięciem</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/content_search_demo.webp" alt="Pełnotekstowe wyszukiwanie treści dokumentów z kopiowaniem wiersza jednym kliknięciem" width="100%" /><br />
      <sub><b>Wyszukiwanie treści dokumentów</b> · Przeszukiwanie wnętrza PDF, Word, Excel i kodu źródłowego z podświetlonym kontekstem</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/mouse_gesture_demo.webp" alt="Globalne Gesty myszy i regulacja głośności kółkiem na krawędzi ekranu" width="68%" /><br />
      <sub><b>Globalne Gesty myszy</b> · Anulowanie przez zatrzymanie włączone domyślnie, przełączanie okien świadome profili, natychmiastowe wyzwalanie i regulacja kółkiem na krawędzi</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/window_manager_demo.webp" alt="Natywny Menedżer okien: kafelkowanie SnapZones, przechwytywanie z czerwoną ramką w Obszarach roboczych i przełącznik Fluent Alt+Tab" width="100%" /><br />
      <sub><b>Natywny Menedżer okien (opcjonalny)</b> · Magnetyczne kafelkowanie 1:1 SnapZones, przechwytywanie Obszarów roboczych z czerwoną ramką 4px oraz Fluent Alt+Tab / Alt+` (0 VRAM, 0 RAM po wyłączeniu)</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/caps_layer_demo.webp" alt="Mapowanie klawiatury: ujednolicone mapowanie klawiszy/skrótów, cichy launcher CLI i nawigacja z CapsLock" width="100%" /><br />
      <sub><b>Mapowanie klawiatury (opcjonalne)</b> · Mapowanie klawiszy i skrótów, ciche uruchamianie CLI/aplikacji oraz warstwa CapsLock + IJKL z profilami dla aplikacji (0 haków po wyłączeniu)</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/picasa_viewer_demo.webp" alt="Samodzielna przeglądarka zdjęć &lt;2 MB (rekonstrukcja Picasa w Rust)" width="100%" /><br />
      <sub><b>Samodzielna przeglądarka zdjęć &lt;2 MB</b> · Przeglądarka Rust+D2D bez zewnętrznych zależności zamiast IrfanView/ImageGlass · Ostrość 4K, 41 formatów (RAW/PSD/AVIF/SVG) i zero reklam</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/presenter_zoom_demo.webp" alt="Interaktywne powiększenie na żywo po podwójnym Ctrl, reflektor kursora i natywna nakładka klawiszy Direct2D" width="100%" /><br />
      <sub><b>Powiększenie prezentacyjne i podgląd klawiszy (podwójny Ctrl)</b> · Płynne interaktywne powiększenie 2,2x, w którym klikanie i pisanie nadal działa + reflektor kursora i nakładka D2D bezpieczna w PowerPoint</sub>
    </td>
  </tr>
</table>
</details>

| Moduł | Najważniejsze możliwości |
| :--- | :--- |
| **Błyskawiczne wyszukiwanie plików** | `Alt + Space` przeszukuje miliony plików w milisekundy wraz z aplikacjami pulpitu/UWP (`app:`), 37 narzędziami systemowymi (`cmd:env` itd.) i zakładkami Chrome/Edge/Brave/Vivaldi (`bm:`/`b:` z prawdziwymi ikonami stron całkowicie offline); oferuje aktualizacje **Live Watch**, **3 tryby pamięci RAM** (aż do uśpienia 0 MB), licznik otwarć, przeciągane karty kategorii, podgląd **QuickLook** pod `Space` (Office, PDF, kod, CAD, PSD, 3D, archiwa ZIP/7Z/RAR, czcionki TTF/OTF i multimedia) oraz lekkie narzędzie CLI i MCP `tools3000-cli.exe` o rozmiarze 350 KB. |
| **Wyszukiwanie treści dokumentów** | Prefiks `content:` pozwala szukać bezpośrednio wewnątrz plików Word, Excel, PDF, PowerPoint, CAD oraz kodu źródłowego z podświetlonymi fragmentami i kopiowaniem wiersza jednym kliknięciem. |
| **Trwała historia Schowka** | Naciśnij `Alt + V` (lub użyj menu i szybkiego przełącznika w zasobniku), aby otworzyć historię Schowka odporną na restarty; wyświetla kolorowe ikony i przyjazne nazwy aplikacji źródłowych, obsługuje uniwersalne przeciąganie i wklejanie w przeglądarkach, terminalach CLI, aplikacjach bez ramek i IDE AI, wklejanie łączone w kolejności zaznaczenia i grupowe usuwanie z `Shift / Ctrl`, formatowanie HTML/RTF, kolekcje, edycję w miejscu, natychmiastowe wklejanie `Alt + 1..9`, próbki kolorów, ukrywanie przypiętych w innych kategoriach jednym kliknięciem oraz wykluczanie wrażliwych aplikacji. |
| **Rozwijanie tekstu** | Wpisuj krótkie wyzwalacze (np. `;date`, `;now`, `;sig`) w dowolnej aplikacji Windows, aby rozwijać pełne frazy i 15 dynamicznych makr (przesunięcia dat `{{date+Nd}}`, zlokalizowane `{{weekday}}`, `{{uuid}}`, `{{timestamp}}`, `{{user}}`, zawartość Schowka i pozycja kursora `{{cursor}}`); obsługuje automatyczną zgodność wyzwalaczy pełnej/połówkowej szerokości CJK, opcjonalne zachowanie separatora, podgląd na żywo, automatyczne wstrzymanie w menedżerach haseł, znaczniki prywatności Windows (zero historii i brak zaśmiecania `Win + V`) oraz zero haków i pamięci RAM po wyłączeniu. |
| **Pakiet Menedżera okien (opcjonalny · 0 RAM po wyłączeniu)** | Samodzielny silnik Rust + Slint Fluent (zero WebView2, zero GPU VRAM; domyślnie całkowicie wyłączony — 0 procesów i 0 RAM do chwili włączenia): dwuwarstwowe **SnapZones** z proporcjonalnym magnetycznym płótnem 1:1 i skrótami 0–9, **Obszary robocze** z przechwytywaniem pulpitu w karmazynowej ramce 4px oraz skrótami `.lnk`, swobodnie skalowane **Szybkie przełączanie (`Alt+Tab` i osobne `Alt+``)** ze skokiem `1–9` i wyszukiwaniem, a także natychmiastowe obramowanie fokusu i okien zawsze na wierzchu. |
| **Mapowanie klawiatury (opcjonalne)** | Mapowanie pojedynczych klawiszy i skrótów klawiszowych, ciche uruchamianie plików wykonywalnych/narzędzi CLI z własnymi argumentami lub przytrzymanie `CapsLock` dla ergonomicznych strzałek na rzędzie domowym (`I/J/K/L`) i edycji — z profilami dla aplikacji, zabezpieczeniami na poziomie systemu i zerowym narzutem haków po wyłączeniu. |
| **Asystent okien dialogowych plików** | Dokuje pasek szybkiego przejścia z wyszukiwaniem folderów w stylu Listary bezpośrednio w oknach Otwórz / Zapisz jako / Wybierz folder systemu Windows (w tym w oknach samego Tools3000), ściśle chroniąc nazwę pliku przy Zapisz jako przed nadpisaniem. |
| **Odblokowywanie plików** | Sprawdź, co blokuje uparty plik, i odblokuj go bezpiecznie — z menu kontekstowego Eksploratora (opcjonalnie `Shift + prawy przycisk`), z menu kontekstowego wyszukiwania lub z wbudowanej karty Odblokowywanie plików. Zużywa zero pamięci RAM w tle, nie narusza plików systemowych i automatycznie sprząta wpisy menu po wyłączeniu. |
| **Zrzut z przewijaniem** | Bezszwowe łączenie z automatycznym przewijaniem stron WWW, dokumentów i komunikatorów z bocznym podglądem na żywo, bezstratnym przycinaniem góry/dołu i adnotacjami bezpośrednio w miejscu. |
| **Precyzyjne adnotacje na zrzucie ekranu** | `F1` przyciąga bezpośrednio do okien i elementów interfejsu z próbnikiem koloru pikseli, domyślną przerywaną lupą optyczną, 6 stylami strzałek, samonaprawiającą się numeracją kroków, mozaiką, estetycznymi ramkami do udostępniania, rozdzielonymi akcjami automatycznego kopiowania/zapisu oraz `Shift + F1` / `R` do ponownego użycia zapisanych i ostatnich obszarów. |
| **Przypinki na pulpicie i grupy przypinek** | `F3` przypina zrzuty ekranu lub zawartość Schowka zawsze na wierzchu z płynnym przybliżaniem GPU 120 Hz, przezroczystością, trybem klikania przez okno, grupami kolorów i kafelkowaniem jednym kliknięciem; zawiera bezstratną kompresję na zimno i zwalnianie tekstur GPU, dzięki czemu nawet dziesiątki przypinek 4K lub z przewijaniem pozostają lekkie, z konfigurowalnym automatycznym rozpoznawaniem Live Text. |
| **OCR offline dla 50 języków i Tłumaczenie w miejscu** | Czysto lokalny OCR z automatycznym wykrywaniem 50 języków (automatyczne wykrywanie alfabetu łacińskiego/CJK/japońskiego oraz pobierane na żądanie lekkie pakiety koreański, cyrylica, arabski i tajski — plus przełącznik języka dla obrazu pod prawym przyciskiem); zaznaczanie/kopiowanie, podświetlanie/podkreślanie, edycja w miejscu, wyodrębnianie tabel i kodów QR; dodatkowo **czyste Tłumaczenie w miejscu 1:1 na zrzucie ekranu** (dwa darmowe kanały + BYOK LLM) z ochroną kodu i przełączaniem w 0 ms. |
| **Nagrywanie ekranu i studio automatycznego powiększania** | Nagrywanie ekranu z nakładką naciśniętych klawiszy trafia bezpośrednio do Studia — automatyczne powiększenie na kliknięcia, wyselekcjonowane tła, oś czasu z przebiegiem audio i eksport jednym kliknięciem do **MP4**, **lekkiego GIF-a gotowego na Discorda / Slacka / GitHuba** oraz **animowanego WebP**. |
| **Globalne Gesty myszy** | Przeciągnięcie prawym przyciskiem przełącza karty, cofa lub zamyka okna; domyślnie włączone anulowanie przez zatrzymanie, inteligentne przełączanie okien aplikacji bez duplikowania instancji (nawet między profilami Chrome), natychmiastowe wyzwolenie bez puszczania przycisku, regulacja głośności/jasności kółkiem na krawędzi ekranu, 8-sekundowy easter egg, omijanie gier pełnoekranowych i skrypty Lua. |
| **Prezenter, wsparcie pulpitu zdalnego i opinie** | Wyraźna nakładka OSD klawiszy i reflektor kursora pod podwójnym `Ctrl`; przekazywanie skrótów na pulpicie zdalnym (`mstsc`, RustDesk, ToDesk) i odblokowywanie zablokowanych modyfikatorów jednym skrótem; przycisk **Opinie** w pasku bocznym z automatyczną lokalną anonimizacją danych przed eksportem diagnostyki. |
| **Przeglądarka zdjęć Picasa (rekonstrukcja w Rust · opcjonalna)** | Lekka przeglądarka obrazów w stylu Picasa odtworzona w Rust + Direct2D (**wyłącznie przeglądarka, nie pełny pakiet Google Picasa**). **Poniżej 2 MB jako samodzielny plik wykonywalny bez żadnych zależności**, działający zarówno wewnątrz Tools3000, jak i całkowicie osobno na każdym komputerze z Windows. Domyślnie odznaczona w instalatorze; włączenie automatycznie kojarzy wszystkie 41 obsługiwanych formatów obrazów z klasycznymi ikonami Polaroid i natywnym menedżerem formatów Direct2D w trybie ciemnym/jasnym. Oprócz wiernie odwzorowanego tłumionego zoomu pod kursorem, falującej taśmy miniatur, płynnego zamykania i pokazu slajdów z przenikaniem **dodaje nowoczesne funkcje, których brakowało oryginałowi**: natywną ostrość 4K High-DPI (100%–250%+), renderowanie VSync 60–240 Hz, dekodowanie WebP / AVIF / HEIC / SVG / QOI / DDS / RAW z aparatów, przewijanie klatek animowanych GIF/WebP/APNG, bezstratne odbicie w poziomie/pionie oraz interfejs w 16 językach. |

---

## Pobieranie i instalacja

### Opcja 1: Menedżery pakietów (zalecane)

- **Scoop (dostępny już teraz — działa w prawdziwym trybie przenośnym z zachowaniem ustawień w `data/` podczas aktualizacji)**:

```powershell
scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000
scoop install tools3000/tools3000
```

- **Winget (dołączone oficjalne manifesty schematu)**: Manifesty dla `Yy1.Tools3000` w [`packaging/winget/`](../../packaging/winget/) są automatycznie generowane i weryfikowane za pomocą `winget validate` przy każdym wydaniu. Po scaleniu z `microsoft/winget-pkgs` zainstalujesz bezpośrednio poleceniem `winget install Yy1.Tools3000` (lub zweryfikujesz lokalnie przez `winget install -m packaging/winget`).

### Opcja 2: Bezpośrednie pobranie z GitHub Releases

Pobierz najnowsze wydanie z **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases/latest)**:

- **Standardowy instalator (`Tools3000-vX.Y.Z-Setup.exe`)** — Zalecany do codziennej pracy, z wyborem komponentów opcjonalnych, autostartem i płynnymi aktualizacjami w miejscu.
- **Archiwum przenośne (`Tools3000-vX.Y.Z-win-x64-portable.zip`)** — Rozpakuj i uruchom, przechowując całą konfigurację i dane w lokalnym folderze, z obsługą aktualizacji w miejscu jednym kliknięciem w `Ustawienia -> O programie`.
- **Sumy kontrolne (`SHA256SUMS.txt`)** — Skróty weryfikacyjne SHA-256 dla każdego artefaktu wydania.

> **Wymagania systemowe**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025, z natywną obsługą źródeł i kompilacji dla `x64` oraz `ARM64` (GitHub Releases dostarcza obecnie gotowy instalator i paczkę przenośną `x64`; urządzenia ARM64 mogą budować natywnie według [Przewodnika deweloperskiego](../DEVELOPER.md) lub uruchamiać kompilację `x64` bezpośrednio), wymagany wbudowany Microsoft Edge WebView2 Runtime. Interfejs aplikacji natywnie obsługuje 8 języków (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`), domyślnie dopasowując się automatycznie do języka wyświetlania systemu Windows (Język systemu).

### Weryfikacja bezpieczeństwa i zaufanie

Tools3000 został zaprojektowany z myślą o pełnej przejrzystości bez czarnych skrzynek (szczegóły w **[SECURITY.md](../../.github/SECURITY.md)**):

1. **Oficjalna dystrybucja i weryfikacja SHA-256**: Pobieraj wyłącznie z oficjalnych kanałów (**[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/?lang=pl)** lub **Scoop** — unikaj przepakowanych luster i dysków w chmurze stron trzecich) i weryfikuj plik względem `SHA256SUMS.txt` w PowerShellu:
   ```powershell
   Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256
   ```
2. **Publiczna inspekcja w VirusTotal**: Wklej sumę SHA-256 dowolnego artefaktu w **[VirusTotal](https://www.virustotal.com/)** (lub otwórz bezpośrednie linki do hashy w informacjach o wydaniu), aby publicznie sprawdzić wyniki skanowania wieloma silnikami.
3. **Polityka podpisywania kodu (SignPath Foundation)**:
   - Bezpłatne podpisywanie kodu zapewnia **[SignPath.io](https://signpath.io/)**, a certyfikat wystawia **[SignPath Foundation](https://signpath.org/)**.
   - **Pochodzenie kompilacji**: Publicznie podpisane wydania są budowane w sposób przejrzysty z kodu źródłowego tego repozytorium na maszynach GitHub-hosted Actions ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)).
   - **Role w zespole**:
     - **Autorzy zmian i recenzenci**: [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
     - **Zatwierdzający**: [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
   - **Polityka prywatności**: Zobacz **[PRIVACY.md](../PRIVACY.md)** — główne funkcje działają wyłącznie lokalnie bez jakichkolwiek danych osobowych, identyfikatorów urządzeń i śledzenia zachowań; wszystkie opcjonalne połączenia wychodzące (sprawdzanie aktualizacji, wywoływane przez użytkownika pobieranie modeli tłumaczenia/OCR, opcjonalna synchronizacja WebDAV/S3) są w pełni udokumentowane i można je wyłączyć w Ustawieniach dla pracy w 100% offline.
   - *Informacja o filtrze SmartScreen*: W trakcie wdrażania produkcyjnego certyfikatu SignPath lub tuż po świeżym wydaniu, zanim reputacja w SmartScreen zostanie zbudowana, system Windows może wyświetlić komunikat „Nieznany wydawca”. Zweryfikuj `SHA256SUMS.txt` oraz VirusTotal, a następnie kliknij **Więcej informacji -> Uruchom mimo to** lub skompiluj ze źródeł zgodnie z **[Przewodnikiem deweloperskim](../DEVELOPER.md)**.
4. **Osadzony SPDX SBOM**: Zarówno instalator, jak i archiwum przenośne zawierają pliki `SBOM.spdx.json` oraz `THIRD_PARTY_NOTICES.txt`, dokumentujące każdą zależność i licencję.

---

## Dlaczego stworzyłem Tools3000

Od ponad dziesięciu lat intensywnie korzystam z **Everything**. Do zrzutów ekranu i przypinek na pulpicie przeskakiwałem między **Greenshot**, **FastStone Capture**, **ShareX** i **Snipaste**, ponieważ potrzebowałem przyciągania do elementów, zrzutu z przewijaniem, lupy z objaśnieniami oraz szybkiego OCR offline. Do historii Schowka i skrótów tekstowych używałem **Ditto** i **AutoHotkey**, do gestów myszy przeszedłem z **WGestures** na **StrokesPlus**, a po drodze przetestowałem mnóstwo programów do nagrywania ekranu — dając nawet poważną szansę Microsoft **PowerToys**, które jednak wciąż nie miało kilku codziennych funkcji, przez co znowu kończyłem z całym rzędem osobnych programów w tle.

Przeglądarki zdjęć były kolejnym wieloletnim źródłem frustracji: darmowe programy coraz częściej były przeładowane wyskakującymi reklamami albo ciężkimi frameworkami, a po zakończeniu wsparcia Google dla **Picasa** wypróbowałem **FastStone Image Viewer**, a nawet **Void Image Viewer** (od autora Everything) — jednak żaden z nich nie działał tak płynnie i lekko jak klasyczna Picasa na współczesnych monitorach 4K. Tworząc Tools3000, postanowiłem odtworzyć lekką przeglądarkę Picasa w Rust + Direct3D 11 (poniżej 2 MB, zero zewnętrznych zależności, możliwość całkowicie samodzielnego działania) oraz uzupełnić ją o nowoczesne formaty (AVIF, HEIC, WebP, SVG, RAW) i obsługę High-DPI, których klasyczny oryginał nigdy nie posiadał.

Pewnego dnia spojrzałem na rząd ikon w zasobniku systemowym Windows i pomyślałem: **a gdyby to wszystko żyło w jednej natywnej aplikacji bez narzutu Electrona?** Poza bałaganem w zasobniku i konfliktami globalnych haków męczyły mnie drobne codzienne niedogodności — wbudowany OCR w Windows słabo radził sobie z wielojęzycznymi zrzutami technicznymi, a narzędzie do gestów potrafiło zostawiać zawieszone artefakty nakładki na ekranie aż do restartu. Gdy nowoczesne narzędzia sprawiły, że ambitny solowy projekt systemowy stał się wykonalny, zakasałem rękawy i zbudowałem **Tools3000** jako jeden spójny pakiet w C++20 + Rust.

Będąc całkowicie szczerym wobec nowych użytkowników: **korzystam z Tools3000 na co dzień od 4 miesięcy**, stopniowo dodając funkcje i naprawiając pojawiające się problemy. Na początku trzymałem uruchomione stare aplikacje jako zabezpieczenie, gdyby coś zawiodło; **dziś mój zasobnik systemowy jest wreszcie czysty — działa w nim wyłącznie Tools3000.**

Oczywiście konfiguracje systemu Windows w prawdziwym świecie są nieskończenie zróżnicowane i nieuchronnie pojawią się nowe przypadki brzegowe. W erze AI wspólne ulepszanie oprogramowania open-source jest łatwiejsze niż kiedykolwiek — niezależnie od tego, czy **[zgłosisz problem (Issue)](https://github.com/yuan278501381/Tools3000/issues)**, czy **współtworzysz kod przez Pull Requesty**, Twoje uwagi i wkład są bardzo mile widziane.

---

## Co zastępuje Tools3000

Wyspecjalizowane narzędzia jednofunkcyjne świetnie sprawdzają się w zaawansowanych, niszowych zastosowaniach. Tools3000 powstało po to, aby pokryć ponad 90% codziennych zadań na pulpicie w ramach **jednej spójnej, pozbawionej reklam, natywnej aplikacji open-source na licencji GPL-3.0**, pozostając przy tym uczciwym co do tego, gdzie wyspecjalizowane programy nadal mają przewagę:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-workload-3state-en.svg" alt="Tools3000 kontra konkurencja: cykl zużycia pamięci w 3 stanach aktywnego obciążenia (T0 -> Szczyt -> +30s i +60s)" width="100%" />
</p>

> **Sprawdź interaktywnie**: Otwórz **[Centrum porównań 11 aplikacji i kalkulator stosu RAM](https://tools3000.org/compare.html?lang=pl)** (obsługuje podwójną metrykę Private WS / Commit, pojedynki 1v1 oraz filtrowanie unikalnych przewag konkurentów jednym kliknięciem) albo przeczytaj **[Pełny raport benchmarków sprzętowych i macierz 11 aplikacji](../BENCHMARK_AND_COMPARISON.md)**.
>
> <details>
> <summary><b>Zobacz wizualną mapę zamienników w 8 kategoriach i uczciwych granic możliwości</b></summary>
> <br />
> <img src="https://assets.tools3000.org/images/compare/feature-landscape-en.svg" alt="Mapa funkcji Tools3000 w 8 kategoriach i uczciwe granice zastępowalności" width="100%" />
> </details>

| Klasyczne narzędzie | Codzienne zadania obsługiwane przez Tools3000 | Kiedy zachować dedykowane narzędzie |
| :--- | :--- | :--- |
| **Everything** | `Alt + Space`: wyszukiwanie nazw plików NTFS w milisekundy, wyszukiwanie fonetyczne, zakładki przeglądarki `bm:` i wyszukiwanie treści dokumentów `content:`, plus czysty serwer CLI / MCP w Rust o rozmiarze 350 KB — uruchamiany wyłącznie na żądanie | Gdy potrzebujesz serwerów plików sieciowych HTTP/ETP, indeksowania pełnych kolumn właściwości EXIF/multimediów lub starszych skryptów opartych na składni `es.exe` |
| **Ditto / Schowek Windows `Win + V`** | `Alt + V`: atomowa trwała historia Schowka w Rust (odporna na restarty) ze scalaniem wklejania i usuwaniem grupowym przez `Shift / Ctrl`, formatowaniem HTML/RTF, własnymi grupami, edycją w miejscu i szybkim wklejaniem `Alt + 1..9` | Gdy potrzebujesz synchronizacji Schowka w sieci LAN na żywo między wieloma komputerami lub synchronizacji w chmurze |
| **Snipaste / Greenshot / PowerToys Text Extractor** | `F1`: przechwytywanie obszaru i adnotacje, przerywana lupa, Zrzut z przewijaniem, `F3`: grupowane przypinki 120 Hz na pulpicie (z limitem bezstratnej kompresji 4K RAM), Tłumaczenie w miejscu 1:1 na zrzucie ekranu oraz szybki interfejs w 16 językach i lokalny OCR offline dla 50 języków z edycją tekstu w miejscu (do tłumaczenia i maskowania na potrzeby demo) | Gdy polegasz na wysoce wyspecjalizowanym przyciąganiu do starszych elementów GUI w Snipaste lub niestandardowych potokach CLI dla zrzutów ekranu |
| **WGestures / StrokesPlus** | Gesty myszy prawym przyciskiem do przełączania kart, cofania i zamykania, natychmiastowe wyzwalanie bez puszczania przycisku, głośność kółkiem na krawędzi ekranu, gorące narożniki, omijanie gier pełnoekranowych i skrypty Lua | Gdy potrzebujesz gestów wieloprzyciskowych (np. przytrzymanie lewego + gest prawym), złożonych warunków obszarów okna lub wieloletnich nagranych makr |
| **ShareX / Screen Studio** | Nagrywanie ekranu, nakładka klawiszy, natychmiastowe studio z automatycznym powiększeniem (przycinanie na podstawie fali audio i automatyczne śledzenie kursora), eksport do MP4, kompaktowego GIF-a dla Discorda/Slacka/GitHuba oraz animowanego WebP | Gdy potrzebujesz ponad 80 automatycznych kanałów wysyłki do chmury/S3/FTP/Webhooków albo mocno spersonalizowanych potoków FFmpeg po nagraniu |
| **Picasa Photo Viewer / FastStone / Zdjęcia Windows** | Opcjonalna, pozbawiona zależności rekonstrukcja klasycznej lekkiej przeglądarki Picasa w Rust poniżej 2 MB (działająca też całkowicie samodzielnie), zapewniająca wierne animacje oraz ostrość 4K High-DPI, WebP/AVIF/HEIC/SVG/RAW i bezstratne odbicie | Gdy potrzebujesz pełnego zarządzania katalogiem albumów Google Picasa, rozpoznawania twarzy lub dedykowanej wsadowej edycji plików RAW |
| **Listary Dialog Jump / PowerToys File Locksmith** | Wyszukiwanie folderów w stylu Listary w oknach dialogowych Otwórz/Zapisz systemu Windows i aplikacji (z ochroną nazwy przy Zapisz jako); Odblokowywanie plików z zerowym zużyciem RAM przez menu Eksploratora lub wbudowaną kartę | Pełne niestandardowe przepływy akcji launchera Listary lub głęboka analiza uchwytów jądra systemu |
| **Espanso / Beeftext / Skróty AutoHotkey** | Wbudowane natywne Rozwijanie tekstu (gotowe od razu po instalacji, zero haków po wyłączeniu) z wyzwalaczami natychmiastowymi i na granicy słowa, makrami daty/Schowka/kursora, automatycznym pomijaniem menedżerów haseł, piaskownicą na żywo i importem/eksportem JSON | Złożone formularze dialogowe YAML, dynamiczne wyjście z poleceń powłoki lub międzyplatformowa synchronizacja konfiguracji Linux/macOS |
| **PowerToys FancyZones & Workspaces / AltTab** | Opcjonalny natywny Menedżer okien w Rust + Slint Fluent (0 VRAM, 0 RAM po wyłączeniu): dwuwarstwowe SnapZones + magnetyczne płótno 1:1, Obszary robocze z czerwoną ramką i skrótami na pulpicie, swobodnie skalowane `Alt+Tab` (`1–9` i wyszukiwanie) + osobne `Alt+`` oraz natychmiastowe obramowanie przypięcia/fokusu | Rozbudowane narzędzia ekosystemu PowerToys poza zarządzaniem oknami lub zaawansowane skrypty kafelkowych menedżerów okien, takich jak GlazeWM / Komorebi |
| **AutoHotkey / SharpKeys / CapsLock+** | Opcjonalne wizualne Mapowanie klawiatury (mapowanie klawiszy/skrótów, ciche uruchamianie programów z argumentami oraz warstwa `Caps+IJKL`) z profilami dla aplikacji (0 haków po wyłączeniu) | Pełne programistyczne języki makr klawiaturowych lub mapowanie sprzętowe na poziomie firmware QMK/VIA |


<details>
<summary><b>Rozwiń pełną macierz zastępowalności 28 funkcji i uczciwych granic (kliknij, aby wyświetlić)</b></summary>
<br />

> Każda z poniższych 28 funkcji przełącza się niezależnie (wyłączona = 0 procesów, 0 haków, 0 RAM). Możesz też przeszukiwać i filtrować je interaktywnie w **[Stanowisku porównania 28 funkcji](https://tools3000.org/compare.html?lang=pl#atomic)**.

| Obszar | Szczegółowa funkcja | Popularne osobne narzędzia | Implementacja w Tools3000 i uczciwy werdykt (za darmo i GPL-3.0) |
| :--- | :--- | :--- | :--- |
| Wyszukiwanie i podgląd | **1. Błyskawiczne wyszukiwanie plików na całym dysku** | Everything / Listary | `Alt+Space`: wyszukiwanie na żywo w 3,08 mln wpisów NTFS MFT (190 MB Commit, 0 MB w uśpieniu); zachowaj Everything dla serwera HTTP/ETP w LAN lub woluminów innych niż NTFS |
| Wyszukiwanie i podgląd | **2. Pełnotekstowe wyszukiwanie w dokumentach** | Agent Ransack / Everything 1.5 | `content:`: skanowanie SIMD w Rust wewnątrz PDF, Office i kodu bez pobierania plików z chmury (bezpośredni zamiennik) |
| Wyszukiwanie i podgląd | **3. Launcher aplikacji, zakładek i poleceń** | Flow Launcher / PowerToys Run / Listary | `app:` / `bm:` / `cmd:`: zunifikowane aplikacje, 37 poleceń systemowych i zakładki Chromium offline z prawdziwymi ikonami Favicon (bezpośredni zamiennik) |
| Wyszukiwanie i podgląd | **4. Szybki skok `Ctrl+G` w oknach plików** | Listary Pro / QuickSwitch | Przejście do aktywnych folderów (`Ctrl+G`) lub wyszukiwanie katalogów bezpośrednio w oknach Otwórz/Zapisz (`Ctrl+Shift+G`) bez nadpisywania nazwy pliku (za darmo vs płatna bariera) |
| Wyszukiwanie i podgląd | **5. Podgląd QuickLook pod spacją** | QuickLook / PowerToys Peek | Podgląd RAW/PSD/CAD/3D/czcionek/ZIP/PDF bez wtyczek, po zamknięciu spada do 14,5 MB (42,8x lżejszy niż Peek); zachowaj QuickLook dla `.qlplugin` lub integracji z DOpus/TC |
| Wyszukiwanie i podgląd | **6. Lokalny serwer AI MCP i CLI (350 KB)** | `es.exe` / Node.js MCP | Binarka Rust bez zależności łącząca Claude, Cursor i Windsurf z lokalnymi plikami/tekstem przy jednoczesnym blokowaniu `.ssh`/`.env` (opcjonalne) |
| Przechwytywanie i OCR | **7. Precyzyjny Zrzut ekranu i zapisane obszary** | ShareX / Greenshot / Snipaste | `F1`: inteligentne przyciąganie UI, 8 formatów kolorów, przerywana lupa, powtórzenie `Shift+F1` i presety przypiętych obszarów (bezpośredni zamiennik) |
| Przechwytywanie i OCR | **8. 15 narzędzi wektorowych i ozdobne ramki** | Snipaste PRO / ShareX / CleanShot X | 6 stylów strzałek, samonaprawiające kroki, wymazywanie OpenCV, edycja tekstu w miejscu oraz darmowe ramki Canvas/macOS (za darmo vs płatna bariera) |
| Przechwytywanie i OCR | **9. Długi Zrzut z przewijaniem** | ShareX / FastStone Capture / Snagit | Łączenie automatyczne i ręczne, usuwanie przyklejonych nagłówków, ochrona przed OOM na dysku oraz bezstratne przycinanie góry/dołu (bezpośredni zamiennik) |
| Przechwytywanie i OCR | **10. Przypinki na pulpicie 120 Hz i skalowanie z 8 stron** | Snipaste / PowerToys Crop & Lock | `F3`: zoom 120 Hz + zmiana rozmiaru za 8 krawędzi/narożników, tryb ducha z klikaniem na wylot, -94% pamięci RAM na zimno dla 4K i Live Text (bezpośredni zamiennik) |
| Przechwytywanie i OCR | **11. Grupy przypinek w 32 kolorach i autokafelkowanie** | Snipaste | Organizuj przypinki w 32 grupach kolorów z natychmiastowym przełączaniem na górnym pasku i magnetycznym kafelkowaniem jednym kliknięciem (bezpośredni zamiennik) |
| Przechwytywanie i OCR | **12. OCR offline dla 50 języków** | PowerToys Text Extractor / Capture2Text | Lokalny PP-OCRv6 (3-poziomowe przełączanie GPU/CPU) + darmowa rekonstrukcja tabel; zachowaj narzędzia specjalistyczne do konwersji OCR-na-Word lub wzorów LaTeX |
| Przechwytywanie i OCR | **13. Tłumaczenie w miejscu 1:1 i szybkie `Alt+X`** | DeepL Desktop / Crow Translate | Dwa kanały bez klucza API + BYOK (OpenAI/DeepSeek/Ollama/DeepL), czysta nakładka 1:1 z ochroną kodu i `Alt+X` bez WebView (za darmo vs płatna bariera) |
| Studio i prezenter | **14. Nagrywanie ekranu i kompaktowy GIF/WebP** | ShareX / ScreenToGif / LICEcap | MP4 bez znaku wodnego, kompaktowy GIF i WebP gotowe na Discorda/Slacka/GitHuba (po zakończeniu 5,1–10,5 MB); połącz z ShareX przy potrzebie 80+ serwisów automatycznego uploadu |
| Studio i prezenter | **15. Studio z automatycznym zoomem ekranu** | FocuSee ($199) / Screen Studio | Krytycznie tłumione śledzenie sprężynowe, pochylenie 3D, 49 teł, przycinanie po fali audio, napisy SRT offline i 0 MB wycieku VRAM; zachowaj FocuSee dla wycinania AI z kamery PiP i linków hostowanych |
| Studio i prezenter | **16. Powiększenie na żywo (`podwójny Ctrl`) i reflektor** | Sysinternals ZoomIt / Find My Mouse | Płynne powiększenie 2,2x na żywo, w którym klikanie i pisanie nadal działa + reflektor i fale kliknięć zachowane w pokazach PowerPoint (bezpośredni zamiennik) |
| Studio i prezenter | **17. Natywne OSD klawiszy Direct2D** | Keyviz / Carnac | Ultralekkie natywne OSD w D2D (kontra 206 MB WebView2 w Keyviz), autodokowanie w obszarze nagrywania i bezpieczeństwo w PPT; zachowaj Keyviz dla nakładek 3D klawiszy mechanicznych |
| Gesty i wprowadzanie | **18. Globalne Gesty myszy i kółko na krawędzi** | WGestures 2 / StrokesPlus.net | Gesty wieloprzyciskowe, anulowanie przez zatrzymanie, głośność/jasność kółkiem na krawędzi ekranu i omijanie prawego przycisku w 0 ms w 33 aplikacjach CAD/3D (za darmo vs płatna bariera) |
| Gesty i wprowadzanie | **19. Skrypty automatyzacji Lua dla gestów** | StrokesPlus.net / AutoHotkey | Pełny lokalny silnik skryptów Lua powiązany bezpośrednio z gestami dla wieloetapowych makr i przepływów CLI — w 100% za darmo (za darmo vs płatna bariera) |
| Gesty i wprowadzanie | **20. Trwała historia Schowka (`Alt+V`)** | Ditto / CopyQ / Windows `Win+V` | Atomowa trwałość w Rust, czyste przejęcie `Win+V`, wklejanie ze zmianą nazwy bez utraty fokusu, przeciąganie i wklejanie oraz OCR obrazów; zachowaj Ditto dla synchronizacji LAN P2P |
| Gesty i wprowadzanie | **21. Wizualne Rozwijanie tekstu (15 makr)** | Espanso / Beeftext / TextExpander | Wizualne GUI (zero YAML), 15 dynamicznych makr, piaskownica na żywo i pomijanie menedżerów haseł; zachowaj Espanso dla formularzy/stdout powłoki/wyrażeń regularnych |
| Gesty i wprowadzanie | **22. Mapowanie klawiatury i warstwa CapsLock (opcjonalne)** | AutoHotkey / PowerToys Keyboard | Wizualne mapowanie klawiszy i skrótów, cichy launcher CLI/aplikacji i warstwa `Caps+IJKL` z profilami dla aplikacji oraz 0 haków po wyłączeniu (bezpośredni zamiennik) |
| Pakiet okien | **23. Magnetyczne kafelkowanie SnapZones** | PowerToys FancyZones / AquaSnap | Opcjonalny Rust+Slint (0 VRAM, 0 RAM po wyłączeniu): dwuwarstwowe SnapZones, 30,2 MB po zamknięciu kontra 247,1 MB w FancyZones (8,2x lżejsze) (bezpośredni zamiennik) |
| Pakiet okien | **24. Migawki Obszarów roboczych i centrum szybkiego startu** | PowerToys Workspaces | Przechwytywanie świadome folderów i projektów IDE, przypinane centrum szybkiego startu i skróty na pulpicie, 17,0 MB po zamknięciu (14,5x lżejsze) (bezpośredni zamiennik) |
| Pakiet okien | **25. Przełącznik Fluent `Alt+Tab` i `Alt+``** | AltTab / Window Hopper | Dwupanelowy podgląd DWM na żywo, natychmiastowe wyszukiwanie, skok `1–9`, pełna obsługa UWP i `Alt+`` w obrębie jednej aplikacji (bezpośredni zamiennik) |
| Przeglądarka i system | **26. Samodzielna przeglądarka zdjęć `<2 MB`** | IrfanView / ImageGlass / FastStone / Picasa | Rekonstrukcja Picasa w Rust+D2D bez zależności, działająca samodzielnie — ostrość 4K i 41 formatów (RAW/PSD/AVIF/SVG), zero reklam (bezpośredni zamiennik) |
| Przeglądarka i system | **27. Odblokowywanie plików bez procesu w tle** | LockHunter / PowerToys File Locksmith | 0 bezczynnych procesów do czasu kliknięcia prawym przyciskiem, aby sprawdzić blokujące procesy i bezpiecznie odblokować pliki (bezpośredni zamiennik) |
| Przeglądarka i system | **28. Szyfrowana synchronizacja E2E i ochrona klawiszy zdalnych** | Płatne konta w chmurze / dotfiles | Synchronizacja konfiguracji i skryptów Lua szyfrowana AES-256-GCM bez konta (OneDrive/WebDAV/S3) + zwalnianie zablokowanych modyfikatorów pulpitu zdalnego 1 skrótem |

</details>
---

## Domyślne skróty klawiszowe i kluczowe ścieżki

Wszystkie skróty klawiszowe można dostosować w Ustawieniach z wykrywaniem konfliktów w czasie rzeczywistym:

| Skrót klawiszowy | Akcja |
| :--- | :--- |
| `Alt + Space` | Włącza/wyłącza błyskawiczne wyszukiwanie (obsługuje `app:`, `cmd:`, `bm:`, `content:`; `Space` na wyniku otwiera natychmiastowy podgląd) |
| `Alt + V` | Włącza/wyłącza trwałą historię Schowka (wklejanie łączone według kolejności z `Shift / Ctrl` i błyskawiczne wklejanie `Alt + 1..9`; dostępne też w menu zasobnika) |
| `F1` / `Shift + F1` | Zrzut ekranu wybranego obszaru, adnotacje i tłumaczenie jednym kliknięciem (`Shift + F1` powtarza ostatni obszar; `R` przełącza zapisane/ostatnie obszary) |
| `F3` | Przypina obraz lub tekst ze Schowka zawsze na wierzchu |
| Podwójne naciśnięcie `Ctrl` | Włącza/wyłącza reflektor kursora |
| `Ctrl + Alt + Backspace` | Zwalnia zablokowane klawisze modyfikujące na pulpicie zdalnym (lub podwójne naciśnięcie prawego `Ctrl`) |

### Gdzie znaleźć funkcje i dane lokalne

Pełna zgodność z folderami instalacyjnymi i nazwami użytkowników Windows zawierającymi polskie znaki diakrytyczne, znaki chińskie, japońskie, koreańskie czy cyrylicę:

| Funkcja / Zasób | Miejsce w interfejsie / Ścieżka standardowego instalatora | Ścieżka w archiwum przenośnym |
| :--- | :--- | :--- |
| **Kopia zapasowa w chmurze i folderach synchronizacji** | `System -> Ogólne -> Kopia zapasowa w chmurze i folderach synchronizacji` (autowykrywanie OneDrive/Google Drive/Dropbox/iCloud/Nutstore, WebDAV i S3 z opcjonalnym szyfrowaniem AES-256-GCM E2E) | Tak samo (lokalne poświadczenia chronione przez Windows DPAPI; migawka bezpieczeństwa przed przywróceniem tworzona automatycznie) |
| **Harmonogram polityki pamięci** | `Statystyki i informacje -> Polityka pamięci` (tylko do odczytu harmonogram 10 reguł wstrzymywania na żądanie, zwalniania w bezczynności i automatycznego odzyskiwania) | Tak samo |
| **Auto-OCR przypinek i menedżer obszarów** | `Produktywność -> Przechwytywanie i nagrywanie -> Przypinki i stałe obszary` (przełącznik `Automatycznie rozpoznawaj tekst przy przypinaniu` i przypięte obszary zrzutów) | Tak samo |
| **Odblokowywanie plików** | `System -> Moduły` / `Produktywność -> Odblokowywanie plików` / `Centrum sterowania w zasobniku`; również pod prawym przyciskiem w Eksploratorze i wyszukiwarce | Tak samo (wyłącznie menu na poziomie użytkownika, zero RAM w tle, automatyczne czyszczenie po wyłączeniu) |
| **Ikony wyszukiwania / Live Watch / tryby RAM** | `Produktywność -> Wyszukiwanie plików` (Styl ikon / Live Watch / Pamięć usługi); przełącznik Live także na pasku stanu wyszukiwania | Tak samo (ikony zakładek odczytywane lokalnie offline, zero ruchu sieciowego) |
| **Pakiety OCR offline dla 50 języków** | `Produktywność -> OCR i tłumaczenie` / prawy przycisk na przypince `Język OCR`; `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<app-dir>\data\models\ocr\` |
| **Trwałe dane Schowka** | Przełączane w Centrum sterowania w zasobniku; `%LOCALAPPDATA%\Tools3000\clipboard\` | `<app-dir>\data\clipboard\` |
| **Konfiguracja i logi diagnostyczne** | `%LOCALAPPDATA%\Tools3000\config\config.json` i `%LOCALAPPDATA%\Tools3000\logs\tools3000.log` (przycisk **Opinie** w pasku bocznym lokalnie ukrywa nazwy użytkowników, IP, e-maile i tokeny) | `<app-dir>\data\config\` i `<app-dir>\data\logs\` |
| **Samodzielne CLI i przeglądarka zdjęć** | `C:\Program Files\Tools3000\tools3000-cli.exe` (CLI/MCP) i `Tools3000_Picasa_Viewer.exe` (samodzielna przeglądarka) | `<app-dir>\tools3000-cli.exe` i `Tools3000_Picasa_Viewer.exe` |

---

## Prywatność i przejrzystość sieciowa

- **Najpierw lokalnie, główne funkcje działają offline**: Indeksowanie plików, wyszukiwanie pełnotekstowe, trwała historia Schowka, OCR offline, adnotacje oraz statystyki wprowadzania działają wyłącznie na Twoim komputerze — nawet bez dostępu do sieci. Połączenia wychodzące występują jedynie przy konfigurowalnym sprawdzaniu aktualizacji lub funkcjach wywołanych wyraźnie przez Ciebie (tłumaczenie, pobieranie pakietów OCR na żądanie, opcjonalna synchronizacja w chmurze WebDAV/S3).
- **Zero danych osobowych, brak śledzenia, brak kont**: Bez reklam, bez wymuszanego logowania, **bez logowania adresów IP, bez identyfikatorów urządzeń/UUID, bez plików cookie i bez telemetrii zachowań lub kliknięć**. Żadne z Twoich plików, nazw plików, wpisów Schowka, tekstów OCR ani naciśnięć klawiszy nigdy nie są wysyłane.
- **Przejrzysta bramka aktualizacji open-source (3 rozdzielone sloty o niskiej entropii, podgląd na żywo w aplikacji)**: Aby uniknąć limitów `403` anonimowego API GitHuba, a jednocześnie rozumieć rzeczywiste środowiska bez tworzenia odcisków palców urządzeń, sprawdzanie aktualizacji korzysta z naszej otwartej bramki [`api.tools3000.org`](../../infra/update-worker/) przez 3 fizycznie rozdzielone żądania `GET` z możliwością rezygnacji (przechowujące w D1 wyłącznie jednowymiarowe liczniki całkowite, bez IP i ID):
  ```http
  GET https://api.tools3000.org/v1/latest?v=1.6.4&a=x64&o=w11&l=en&p=setup&d=1&w=1&m=1
  GET https://api.tools3000.org/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1          # raz w miesiącu, bez wersji/OS/modułów
  GET https://api.tools3000.org/v1/mod?f=cap,clp,sch,te&ocr=winml_gpu&idx=500k_2m&c=1     # raz w miesiącu po 72h, bez sprzętu/wersji
  ```
  Podejrzyj dokładnie wysyłane żądania na żywo lub wyłącz wszystkie liczniki jednym kliknięciem w **`Ustawienia -> System -> Ogólne -> Prywatność i przejrzystość danych`** (wysyła wówczas wyłącznie bezparametrowe `GET /v1/latest` oraz zero ruchu `/v1/env` i `/v1/mod`), albo wyłącz automatyczne sprawdzanie aktualizacji, aby uzyskać w 100% zerowy ruch wychodzący. Pełny audyt pole po polu znajduje się w **[PRIVACY.md](../PRIVACY.md)**.
- **Lekkość z założenia**: Każdy moduł można włączać i wyłączać niezależnie, a usługa wyszukiwania uruchamia się ściśle na żądanie (`DEMAND_START`), aby utrzymać minimalny narzut w stanie bezczynności.
---

## Opinie i współtworzenie

- **Zgłoś błąd**: Najszybciej zrobisz to bezpośrednio w aplikacji — kliknij **`Prześlij opinię`** w lewym dolnym rogu paska bocznego Ustawień (lub **`Ustawienia -> O programie -> Prześlij opinię`**). Możesz wkleić zrzut ekranu za pomocą `Ctrl + V`, a Tools3000 lokalnie usunie nazwy użytkowników, adresy e-mail, adresy IP i tokeny przed wyeksportowaniem pakietu diagnostycznego (z ostatnimi 1000 wierszami logu) lub wstępnym wypełnieniem zgłoszenia GitHub Issue. Możesz też wysłać zgłoszenie bezpośrednio przez **[szablon raportu błędu](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)**.
- **Podziel się pomysłami**: Zaproponuj funkcje przez **[propozycję nowej funkcji](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** lub dołącz do **[GitHub Discussions](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Współtwórz**: Pull Requesty (zarówno tworzone przez ludzi, jak i wspomagane przez AI) są serdecznie mile widziane — zajrzyj do **[Przewodnika deweloperskiego](../DEVELOPER.md)** oraz **[Przewodnika pakowania](../../packaging/README.md)**.

---

## Historia gwiazdek

<a href="https://www.star-history.com/#yuan278501381/tools3000&Date">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date&theme=dark" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
   <img alt="Tools3000 Star History Chart" src="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
 </picture>
</a>

---

## Podziękowania

Tools3000 opiera się na pracy znakomitych społeczności i projektów open-source:

- **Podpisywanie kodu**: Bezpłatne podpisywanie kodu zapewnia **[SignPath.io](https://signpath.io/)**, a certyfikat wystawia **[SignPath Foundation](https://signpath.org/)**.
- **Główne biblioteki open-source**: **[FFmpeg](https://ffmpeg.org/)** (z `x264`, `libvpx`, `Opus`, `OpenH264`), **[OpenCV](https://opencv.org/)**, **[Slint](https://slint.dev/)**, **[Lua](https://www.lua.org/)** i **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[React](https://react.dev/)**, **[Lucide Icons](https://lucide.dev/)** oraz **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)** (pełne teksty licencji i SBOM są dołączane do każdego wydania w plikach `THIRD_PARTY_NOTICES.txt` i `SBOM.spdx.json`).
- **Otwarte modele AI (opcjonalne pobieranie na żądanie)**: **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** (`PP-OCRv6` / `PP-OCRv4`, Apache-2.0) oraz **[RapidOCR](https://github.com/RapidAI/RapidOCR)** (Apache-2.0) dla interfejsu w 16 językach i lokalnego OCR offline w 50 językach, a także **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** (`andraniksargsyan/migan`, MIT) do opcjonalnego inteligentnego wypełniania ubytków.
- **Inspiracje open-source**: **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)** (MIT) za pomysły interakcji stojące za skalowanym dwupanelowym Szybkim przełączaniem (`Alt+Tab`).

---

## Dokumentacja i licencja

- **Rozwój, prywatność i bezpieczeństwo**: Zasady wnoszenia wkładu w **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)**; budowanie i architektura w **[Przewodniku deweloperskim](../DEVELOPER.md)**; polityka prywatności i przejrzystości sieciowej w **[PRIVACY.md](../PRIVACY.md)**; polityka bezpieczeństwa w **[SECURITY.md](../../.github/SECURITY.md)**; historia wydań w **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**.
- **Podpisywanie kodu**: Bezpłatne podpisywanie kodu zapewnia **[SignPath.io](https://signpath.io/)**, a certyfikat wystawia **[SignPath Foundation](https://signpath.org/)**.
- **Dozwolone użycie**: Wbudowane funkcje edycji tekstu i czyszczenia obrazu są przeznaczone wyłącznie do uzasadnionej dokumentacji, tłumaczenia oraz ukrywania danych prywatnych na potrzeby prezentacji — nigdy do fałszowania dokumentacji, rozmów, wyciągów finansowych, dokumentów urzędowych ani usuwania znaków wodnych praw autorskich osób trzecich (zobacz **[SECURITY.md](../../.github/SECURITY.md)**).
- **Licencja**: Udostępniono na licencji **[GNU GPL v3.0](../../LICENSE)** (z wyjątkiem linkowania [Windows / WebView2 Linking Exception](../../LICENSE-EXCEPTION.md)).
- **Wsparcie i Sponsoring**: Tools3000 jest w 100% darmowy, otwartoźródłowy (GPL-3.0), bez reklam i działa offline. Jeśli codziennie oszczędza Twój czas, możesz dobrowolnie wesprzeć domenę, infrastrukturę i rozwój na **[Afdian](https://ifdian.net/a/tools3000)** (karty międzynarodowe, PayPal, Alipay i WeChat Pay).
- **Prawa autorskie**: `Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors` · [@yuan278501381](https://github.com/yuan278501381)
