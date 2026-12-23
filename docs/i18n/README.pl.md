<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Lekki, w 100% czysto natywny pakiet narzędzi produktywności wszystko-w-jednym dla Windows — zbudowany w C++20 i Rust (GPUI 0.3 / Slint / Direct2D), zero Electron i zero WebView2**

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

**[Oficjalna strona](https://tools3000.org/?lang=pl)** · **[Porównanie i benchmarki](https://tools3000.org/compare.html?lang=pl)** · **[Pobierz najnowszą wersję](#pobieranie-i-instalacja)** · **[Pełny katalog funkcji (28 narzędzi i 15 demo)](../FEATURES.md)** · **[Często zadawane pytania FAQ](#najczęściej-zadawane-pytania-faq)** · [Prywatność](../PRIVACY.md) · [Przewodnik deweloperski](../DEVELOPER.md)

</div>

<br />

Tools3000 łączy **błyskawiczne wyszukiwanie plików na NTFS oraz udziałach SMB/NAS/UNC i punktach montowania, aplikacji, poleceń, zakładek, wyszukiwanie w sieci i Centrum Szybkiego Uruchamiania (z IPC Everything dla Directory Opus 13, pisaniem-aby-szukać w Eksploratorze, CLI i lokalnym AI MCP), pełnotekstowe wyszukiwanie w dokumentach, natywny podgląd QuickLook (Eksplorator / DOpus 13 / 360 Desktop), trwałą historię schowka z Koszem, natywną listę zadań To Do z planowaniem AI, niezależny wielosilnikowy Tłumacz, Przepływy Akcji 2.0 i Super Panel dla aplikacji (natychmiastowe wywołanie po puszczeniu zaznaczenia obszaru i przezroczyste wyzwalacze `Alt + Przeciągnięcie LPM`), Rozwijanie Tekstu z symbolami wieloznacznymi/regex i wykonywaniem skryptów, opcjonalny Menedżer Okien (SnapZones / Obszary robocze / Fluent Alt+Tab), Mapowanie Myszy i Klawiatury (z grupami wielu aplikacji i `F13–F24`), szybkie przechodzenie w oknach dialogowych plików (w tym WPS), Odblokowywanie Plików bez procesu w tle, Zrzut z Przewijaniem 2.0 (dwukierunkowe/wszechkierunkowe cofanie i dopełnianie) oraz Warsztat Kolażu, precyzyjne adnotacje i przypinki 120 Hz (z odtwarzaniem GIF i ponowną edycją adnotacji w miejscu), OCR offline dla 50 języków i tłumaczenie 1:1 w miejscu, Studio nagrywania ekranu z automatycznym powiększeniem, globalne gesty myszy/kołyskowe i 8-strefowe gorące narożniki wielomonitorowe oraz opcjonalną samodzielną przeglądarkę zdjęć Picasa w Rust `<2 MB`** w jeden spójny natywny pakiet dla Windows. Zbudowany w 100% natywnie w **C++20 + Rust (GPUI 0.3 / Slint / Direct2D)** z **zerowym narzutem Electron i WebView2**, hostingiem UI o minimalnych uprawnieniach Medium-IL, pozaprocesową izolacją awarii Shell/COM, automatycznym odzyskiwaniem przypinek i Studia po awarii, prawdziwym trybem przenośnym bez wycieków, interfejsem w 16 językach (w tym arabski RTL) oraz pełną obsługą `x64` / `ARM64` i wielosesyjnego Windows Server.

> **Szybka instalacja** — Pobierz **[Instalator `.exe` / Wersję przenośną `.zip` (Najnowsze wydanie)](https://github.com/yuan278501381/Tools3000/releases/latest)** lub zainstaluj przez **Scoop** (manifest `winget install Yy1.Tools3000` w [`packaging/winget/`](../../packaging/winget/)):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Przegląd

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Przegląd głównych możliwości Tools3000" width="100%" />
</p>

## Najważniejsze możliwości i dema na żywo

| Obszar | Wbudowane czysto natywne możliwości (każdy moduł przełączany niezależnie) |
| :--- | :--- |
| **Wyszukiwanie i podgląd** | `Alt + Space` / `Win + S` wyszukiwanie klasy Everything na NTFS + **SMB/NAS/UNC i punktach montowania**, **Directory Opus 13 IPC**, Centrum Szybkiego Uruchamiania, pisanie-aby-szukać w Eksploratorze, skan pełnotekstowy `content:` Rust SIMD, zakładki offline z prawdziwymi Faviconami, natywny GPUI QuickLook pod `Space` (Eksplorator / DOpus 13 / 360 Desktop), skok `Ctrl + G` w oknach dialogowych (w tym WPS) oraz lokalne CLI AI MCP 350 KB |
| **Zrzuty, przypinki i Studio** | `F1` adnotacje z inteligentnym przyciąganiem (pełne i puste strzałki stożkowe, Inteligentna Gumka, ramki Beauty Shells cienkoliniowe/z rozdartym brzegiem, interfejs matowego szkła), **Zrzut z Przewijaniem 2.0** (pionowy/poziomy/wszechkierunkowy z cofaniem-dopełnianiem + radar podglądu) i **Warsztat Kolażu**, `F3` bezramkowe/grupowane przypinki 120 Hz (ponowna adnotacja w miejscu, `Alt+Kółko` zoom co 1%, GIF, odzyskiwanie po awarii i kosz `Shift+F3`), Studio auto-zoom bez znaku wodnego (MP4 / GIF / WebP) |
| **OCR i tłumaczenie** | Lokalny OCR offline PP-OCRv6 dla 50 języków (auto-obniżenie przy wolnym GPU, tabele Markdown/CSV, tłumaczenie jednym kliknięciem w panelu tekstu i opcjonalny multimodalny Vision OCR), czyste tłumaczenie 1:1 w miejscu na zrzucie ekranu oraz niezależne wielosilnikowe okno Tłumacza GPUI (`Alt + Shift + T`: Claude / BYOK / Ollama / Glosariusz / Anki) |
| **Przepływy, schowek i wprowadzanie** | **Przepływy Akcji 2.0** i **Super Panel dla aplikacji** (natychmiastowe wywołanie po puszczeniu zaznaczenia, przezroczyste wyzwalacze `Alt + Przeciągnięcie LPM` i piaskownica na żywo), `Alt + V` / `Win + V` schowek Rust na 5 000 wpisów (Kosz i gęstość per kategoria), natywne To Do (`Alt + Shift + D`, planowanie AI i synchronizacja MS To Do), **Rozwijanie Tekstu** (15 makr, symbole wieloznaczne/regex i wykonywanie skryptów), globalne gesty myszy/kołyskowe, **8-strefowe gorące narożniki**, **Mapowanie Myszy i Klawiatury** (grupy wielu aplikacji i `F13–F24`) |
| **Okna, odporność i przeglądarka** | Opcjonalny Menedżer Okien Rust + Slint (SnapZones + zmiana układu kółkiem, zweryfikowane Obszary robocze, Fluent `Alt+Tab` / ``Alt+` `` — 0 RAM po wyłączeniu), **UI Medium-IL + pozaprocesowa izolacja Shell/COM + prawdziwy tryb przenośny**, bezrezydentne Odblokowywanie Plików, `podwójny Ctrl` 2,2x powiększenie prezentacyjne na żywo i Keycast, `<2 MB` samodzielna przeglądarka Picasa w Rust (z natywnym drukowaniem) |

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Błyskawiczne wyszukiwanie i podgląd QuickLook pod spacją" width="100%" /><br />
      <sub><b>Błyskawiczne wyszukiwanie i natywny QuickLook</b> · Pliki, aplikacje, zakładki offline i wyszukiwanie w sieci</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="OCR offline dla 50 języków i Live Text" width="100%" /><br />
      <sub><b>OCR offline 50 języków i Live Text</b> · Zaznaczanie, adnotacje, tabele CSV i Vision OCR</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Czyste tłumaczenie 1:1 w miejscu na zrzucie ekranu" width="100%" /><br />
      <sub><b>Tłumaczenie 1:1 w miejscu i wielosilnikowy Tłumacz</b> · Nakładka chroniąca kod + samodzielne okno GPUI</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Nagrywanie ekranu i Studio z automatycznym powiększeniem" width="100%" /><br />
      <sub><b>Nagrywanie ekranu i Studio auto-zoom</b> · Sprężynowe śledzenie, MP4, lekki GIF i WebP</sub>
    </td>
  </tr>
</table>

> **Poznaj pełną prezentację**: Zobacz **wszystkie 15 animowanych dem na żywo, szczegóły wszystkich 17 modułów, domyślne skróty, lokalne ścieżki danych oraz pełną 28-punktową macierz zamienników** w **[docs/FEATURES.md](../FEATURES.md)**.

<details>
<summary><b>Szybkie podsumowanie: 10 klasycznych narzędzi zastępowanych przez Tools3000 i uczciwe granice</b> (Pełna 28-elementowa macierz w docs/FEATURES.md)</summary>
<br />

| Klasyczne narzędzie | Pokryte przez Tools3000 (GPL-3.0) | Kiedy zachować dedykowane narzędzie |
| :--- | :--- | :--- |
| **Everything** | `Alt+Space` / `Win+S` indeksowanie NTFS MFT/USN + **SMB/NAS/UNC i punkty montowania**, **Directory Opus 13 IPC**, fonetyka, `bm:`, `content:` oraz 350 KB MCP (`DEMAND_START`) | Serwer LAN HTTP/ETP, listy plików EFU lub wstępne indeksowanie EXIF/haszy |
| **Ditto / Win+V** | `Alt+V` / `Win+V` historia Rust na 5 000 wpisów, **cofanie usunięć z Kosza**, wklejanie łączone, grupy, gęstość per kategoria i wklejanie podczas zmiany nazwy bez utraty fokusu | Synchronizacja LAN P2P Friends lub skrypty ChaiScript |
| **Snipaste / PixPin** | `F1` adnotacje (cienkoliniowe/rozdarte Beauty Shells), **Zrzut z Przewijaniem 2.0 (wszechkierunkowe cofanie)**, **Warsztat Kolażu**, `F3` bezramkowe/grupowane przypinki 120 Hz (ponowna edycja w miejscu, GIF, odzyskiwanie po awarii), OCR 50 języków i tłumaczenie 1:1 | Parytet na macOS/Linux, OCR do Word/LaTeX lub niestandardowe potoki CLI przechwytywania |
| **WGestures / StrokesPlus** | Przeciąganie prawym przyciskiem, **zrzut obszaru gestu** i 3-pozycyjne gesty kołyskowe, ominięcie 0 ms w 33 aplikacjach CAD/3D, **8-strefowe gorące narożniki**, kółko przy krawędzi i `t3k.*` Lua | Wielomodalne krawędzie tarcia z uderzeniem/rysowaniem |
| **ShareX / FocuSee** | Nagrywanie bez znaków wodnych, Keycast i płynne Studio auto-zoom z **odzyskiwaniem po awarii** (MP4 / GIF / WebP) | Ponad 80 hostów automatycznego wysyłania, wycinanie AI z kamery PiP/teleprompter lub linki wideo w chmurze |
| **Picasa / FastStone** | Opcjonalna `<2 MB` samodzielna przeglądarka Rust+D2D (41 formatów, 4K HiDPI, **natywne drukowanie**, OCR `Ctrl+Shift+O`) | Pełne zarządzanie katalogiem albumów, rozpoznawanie twarzy lub wsadowa edycja RAW |
| **Listary / File Locksmith** | `Ctrl+G` / `Ctrl+Shift+G` skok w oknach Otwórz/Zapisz, **WPS** i WinRAR, **pisanie-aby-szukać w Eksploratorze** i Centrum Szybkiego Uruchamiania; Odblokowywanie Plików z 0 RAM | Pełny ekosystem zewnętrznych wtyczek Listary lub analiza forensyczna uchwytów na poziomie sterownika jądra |
| **Espanso / Skróty AHK** | Wizualne GUI Rozwijania Tekstu (15 makr, **wyzwalacze z symbolami wieloznacznymi/regex i wykonanie stdout skryptów**, znaki interpunkcyjne CJK, omijanie menedżerów haseł) | Interaktywne formularze YAML lub wielosystemowa synchronizacja konfiguracji Linux/macOS |
| **PowerToys (Okna/Peek)** | Opcjonalne Rust+Slint SnapZones (przełączanie kółkiem), zweryfikowane Obszary robocze, Fluent `Alt+Tab` i GPUI QuickLook (**Eksplorator / DOpus 13 / 360 Desktop**) | Niszowe narzędzia operacyjne PowerToys (MWB, Hosts/Env) lub kafelkowe WM w stylu i3 |
| **AutoHotkey / CapsLock+** | Opcjonalne wizualne **Mapowanie Myszy i Klawiatury** (**grupy wielu aplikacji**, `F13–F24`, warstwa `Caps+IJKL`) i **jednostopniowe przepływy `Alt+Przeciągnięcie`** (0 haków po wyłączeniu) | Pełne programowalne języki makr lub mapowanie w firmware QMK/VIA |

</details>

---

## Realne benchmarki

Jeden natywny mikrojądrowy pakiet C++20 + Rust kontra 8 osobnych narzędzi — zmierzony w **40 odizolowanych uruchomieniach sprzętowych na Windows 11** i **3,08 mln prawdziwych plików NTFS** z pełnym ujawnieniem Private WS, Private Commit i GPU VRAM:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

> **Uwaga o czysto natywnej architekturze v1.7.0**: Powyższe 40 odizolowanych pomiarów zachowano bez zmian z naszego audytu sprzętowego **v1.5.7 / v1.6.x** (gdy Tools3000 nadal korzystał z zarządzanego hosta WebView2) — nigdy nie fabrykujemy niezmierzonych liczb. W **v1.7.0** wszystkie środowiska WebView2 / Edge zostały fizycznie usunięte na rzecz czysto natywnego **Rust GPUI 0.3 + Slint + Direct2D**, całkowicie eliminując dawne ~312 MB ukrytego commitu WebView2 i 155 s oczekiwania na zamknięcie. Sprawdź interaktywnie na **[tools3000.org/compare.html](https://tools3000.org/compare.html?lang=pl)** lub przejrzyj **[Pełny raport sprzętowy z 40 pomiarów](../BENCHMARK_AND_COMPARISON.md)**.

---

## Pobieranie i instalacja

- **Scoop (Zalecane — prawdziwy tryb przenośny z zachowaniem ustawień w `data/` między aktualizacjami)**:
  ```powershell
  scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
  ```
- **WinGet**: Oficjalne manifesty `Yy1.Tools3000` znajdują się w [`packaging/winget/`](../../packaging/winget/) (weryfikowane przez `winget validate` w każdym wydaniu; po scaleniu do `microsoft/winget-pkgs` uruchom `winget install Yy1.Tools3000`).
- **GitHub Releases ([Najnowsza wersja stabilna](https://github.com/yuan278501381/Tools3000/releases/latest))**:
  - `Tools3000-vX.Y.Z-Setup.exe` — Standardowy instalator z wyborem komponentów, autostartem i płynnymi aktualizacjami (automatycznie czyści starsze pliki WebView2).
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — Archiwum przenośne „rozpakuj i uruchom” przechowujące wszystkie dane w `data/`, z gorącymi aktualizacjami w `Ustawienia -> O programie`.
  - `SHA256SUMS.txt` — Kryptograficzne sumy kontrolne dla każdego artefaktu.
  - **Kanał Pre-release / Beta**: Wczesne wydania testowe są publikowane jako GitHub Pre-releases (`vX.Y.Z-beta.N`) i można je opcjonalnie włączyć w `Ustawienia -> O programie -> Kanał aktualizacji`, bez zakłócania pracy użytkowników wydań stabilnych.

> **Wymagania systemowe**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025; natywne wsparcie kodu źródłowego dla `x64` i `ARM64` (GitHub Releases dostarcza gotowe pakiety `x64`; urządzenia ARM64 mogą kompilować natywnie według [Przewodnika deweloperskiego](../DEVELOPER.md) lub uruchamiać `x64`). **100% czysto natywny C++20 + Rust (GPUI 0.3 / Slint / Direct2D) — bez Electron i bez środowiska WebView2.** Zawiera 16 języków interfejsu (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`, `de-DE`, `fr-FR`, `pl-PL`, `tr-TR`, `vi-VN`, `it-IT`, `id-ID`, `ar-SA`) automatycznie dopasowanych do języka Windows.

### Weryfikacja bezpieczeństwa i zaufanie

Pełna polityka audytu w **[SECURITY.md](../../.github/SECURITY.md)**:

1. **Oficjalne kanały i SHA-256**: Pobieraj wyłącznie z **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/?lang=pl)** lub **Scoop**, i zweryfikuj poleceniem `Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256` z `SHA256SUMS.txt`.
2. **VirusTotal i SPDX SBOM**: Sumę SHA-256 każdego pliku można publicznie sprawdzić na **[VirusTotal](https://www.virustotal.com/)**, a każde wydanie zawiera `SBOM.spdx.json` i `THIRD_PARTY_NOTICES.txt`.
3. **Polityka podpisywania kodu (SignPath Foundation)**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**. Publicznie podpisane wydania są przejrzyście budowane na runnerach GitHub-hosted Actions ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)); Committers, Reviewers & Approvers: [Yy1 (@yuan278501381)](https://github.com/yuan278501381). Zanim nowe wydanie zbuduje reputację w SmartScreen, sprawdź `SHA256SUMS.txt` i kliknij **Więcej informacji -> Uruchom mimo to** lub skompiluj ze źródeł.
4. **Polityka zwalczania złośliwych komentarzy**: Opiekunowie projektu **nigdy** nie poproszą Cię w Issues ani Discussions o naciśnięcie `Win+R` ani o uruchomienie zewnętrznego jednolinijkowca PowerShell (`irm ... | iex`). Każdy taki komentarz to zautomatyzowany spam złośliwego oprogramowania — nigdy go nie uruchamiaj i natychmiast go zgłoś.

---

## Najczęściej zadawane pytania (FAQ)

### 1. Czy przy tylu wbudowanych funkcjach nie będą się wzajemnie spowalniać, zajmować dużo RAM albo zawieszać całej aplikacji razem?
Nie. Tools3000 został zaprojektowany wokół **rygorystycznej izolacji modułowej i zerowego narzutu w bezczynności**:
- **Wyłączone oznacza zero kosztów**: Każdy moduł ma własny przełącznik. Wyłączone moduły zużywają **0 procesów, 0 haków i 0 MB RAM** (na przykład Menedżer Okien / `Tools3000_WindowKit.exe` jest domyślnie całkowicie wyłączony z zerem procesów, dopóki go nie włączysz).
- **Izolacja procesów, ograniczanie awarii i odzyskiwanie WAL**: Ciężkie lub ryzykowne podsystemy są fizycznie odseparowane od mikrojądra `Tools3000.exe` — interfejs działa w procesie o minimalnych uprawnieniach Medium-IL `Tools3000_GpuiHost.exe` (zachowując globalne przeciąganie i upuszczanie nawet przy podniesionym rdzeniu), zarządzanie oknami w `Tools3000_WindowKit.exe`, indeksowanie NTFS/SMB w `Tools3000_Service.exe`, a ryzykowne zewnętrzne wywołania Shell/COM oraz zadania OCR / nagrywania / kodowania uruchamiają się w izolowanych krótkotrwałych workerach (0 MB w spoczynku), które nie mogą zawiesić ani zamknąć aplikacji głównej. Przypinki pulpitu i Studio ekranu zapisują migawki odzyskiwania po awarii, aby praca przetrwała nieoczekiwane zamknięcie.
- **Czysto natywny bez WebView2, aktualizacje Ed25519 i zwalnianie pamięci na zimnej ścieżce**: Od v1.7.0 brak Electron i WebView2; aktualizacje w aplikacji weryfikują oficjalne podpisy manifestu Ed25519, tryb przenośny pozostaje w 100% bez wycieków wewnątrz `data/`, a odzyskiwanie `trimWorkingSet` na zimnej ścieżce zwraca wolną pamięć fizyczną systemowi Windows po zakończeniu ciężkich zadań.

### 2. Dlaczego Tools3000 zaleca uruchamianie jako Administrator? Czy mogę go używać bez praw administratora?
Tak — większość codziennych funkcji działa świetnie z uprawnieniami zwykłego użytkownika. Podniesienie uprawnień dotyczy wyłącznie dwóch konkretnych granic bezpieczeństwa Windows:
1. **Błyskawiczne indeksowanie NTFS MFT / USN**: Bezpośredni odczyt MFT wymaga podniesionego dostępu do woluminu, co Tools3000 wydziela do uruchamianej ściśle na żądanie (`DEMAND_START`) usługi Windows **`Tools3000_SearchService`** — nigdy nie uruchamia się przy starcie Windows i startuje dopiero po jawnym wywołaniu Wyszukiwania.
2. **Windows UIPI (Izolacja uprawnień interfejsu użytkownika)**: Windows blokuje zwykłym procesom wysyłanie danych wejściowych lub przechwytywanie gestów/skrótów nad oknami z podniesionymi uprawnieniami (np. Menedżer zadań, terminale lub IDE uruchomione jako administrator). Uruchomienie z uprawnieniami administratora pozwala gestom myszy, globalnym skrótom, mapowaniu klawiatury i Odblokowywaniu Plików działać płynnie nad podniesionymi aplikacjami. Bez podniesienia uprawnień wszystko inne działa normalnie, z wyjątkiem akcji nad oknami administratora.

### 3. Czy Tools3000 zmienia konfigurację systemu Windows lub rejestr? Co dokładnie modyfikuje?
Tools3000 stosuje rygorystyczną politykę nieinwazyjności: **nigdy nie zapisuje w `C:\Windows\Fonts`, nigdy nie wstrzykuje bibliotek DLL do `explorer.exe` i nigdy nie zmienia zasad grupy ani pliku `hosts`**. **Przenośny ZIP wykonuje zero zapisów do `HKLM`**.
- **Zapisy w czasie działania tylko dla bieżącego użytkownika (`HKCU`, wszystkie opcjonalne i automatycznie usuwane po wyłączeniu)**: opcjonalny autostart `HKCU\...\Run`, czysto statyczne polecenia menu kontekstowego Eksploratora dla Odblokowywania Plików (`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`) i przypinania obrazów prawym przyciskiem (`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`) oraz opcjonalne skojarzenia/preferencje przeglądarki Picasa.
- **Tylko standardowy instalator**: rejestruje standardowe metadane odinstalowywania Windows, usługę na żądanie `Tools3000_SearchService` (`DEMAND_START`) oraz opcjonalne zadanie harmonogramu autostartu. Wyłączenie funkcji lub odinstalowanie czysto przywraca i usuwa te wpisy.

### 4. Jak wykonać kopię zapasową lub przenieść wszystkie ustawienia, gesty, listy To Do i historię schowka na nowy komputer?
Otwórz **`Ustawienia -> System -> Ogólne -> Kopia zapasowa i synchronizacja`**, aby użyć ujednoliconego, konfigurowalnego formatu **`.t3kpack` v2** (zgodnego wstecznie ze starszymi migawkami `.t3kbak`):
- **Szczegółowy wybór**: Wybierz, które moduły uwzględnić (ustawienia ogólne, skróty, gesty myszy i skrypty Lua, Rozwijanie Tekstu, listy To Do, układy/Obszary robocze Menedżera Okien itp.) i filtruj historię schowka osobno według typów **Tekst / Kolor / Obraz / Plik**.
- **Elastyczne miejsca docelowe i szyfrowanie E2E**: Eksportuj/importuj pojedynczy lokalny plik `.t3kpack`, synchronizuj przez lokalne foldery chmurowe (OneDrive, Google Drive, Dropbox, iCloud, Nutstore) lub połącz własną przestrzeń **WebDAV** albo **zgodną z S3** z opcjonalnym lokalnym szyfrowaniem end-to-end **AES-256-GCM**. Dane uwierzytelniające są chronione przez Windows DPAPI, a każde przywracanie najpierw zapisuje lokalną migawkę bezpieczeństwa.

### 5. Jakie żądania sieciowe wysyła Tools3000 i czy może działać w 100% offline?
Główne funkcje (wyszukiwanie plików/treści, schowek, To Do, OCR offline, adnotacje, nagrywanie, gesty, przeglądarka) działają **w 100% offline bez kont, bez reklam, bez logów IP i bez identyfikatorów/UUID urządzeń**. Żadne pliki, schowek, zrzuty ekranu ani naciśnięcia klawiszy nigdy nie są wysyłane. Opcjonalne sprawdzanie aktualizacji korzysta z naszej otwartej bramy [`api.tools3000.org`](../../infra/update-worker/) z trzema fizycznie odseparowanymi licznikami całkowitymi o niskiej entropii; możesz obejrzeć dokładne żądania na żywo i wyłączyć anonimowe liczniki jednym kliknięciem w **`Ustawienia -> System -> Ogólne -> Prywatność i przejrzystość danych`** albo wyłączyć automatyczne sprawdzanie aktualizacji dla 100% zerowego ruchu wychodzącego. Pełny audyt pole po polu w **[PRIVACY.md](../PRIVACY.md)**.

---

## Opinie, historia i podziękowania open-source

<details>
<summary><b>Dlaczego stworzyłem Tools3000</b> — Zastąpienie zatłoczonego zasobnika pojedynczych narzędzi jednym spójnym natywnym pakietem</summary>
<br />
Po dziesięciu latach z Everything i ciągłym przełączaniu się między Snipaste, FastStone, ShareX, Ditto, WGestures, AutoHotkey, PowerToys i Picasa miałem dość zabałaganionego zasobnika, konfliktów haków, przeglądarek z reklamami i ciężkiego Electrona. Napisany od zera w C++20 + Rust i codziennie używany przeze mnie na produkcji, Tools3000 jest dziś jedynym narzędziem produktywności w moim zasobniku systemowym. Zgłoszenia błędów i Pull Requesty (ludzkie lub wspomagane przez AI) są zawsze serdecznie witane.
</details>

- **Opinie i współtworzenie**: Kliknij **`Prześlij opinię`** w lewym dolnym rogu Ustawień, aby skorzystać z dwukanałowego zgłaszania (**GitHub Issue** lub **Natychmiastowe wysłanie bez logowania**) z 10 regułami lokalnej anonimizacji prywatności i załącznikami wielu obrazów przez `Ctrl+V`, lub otwórz **[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** / **[Discussion](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Wsparcie i sponsoring**: Tools3000 jest w 100% darmowy, otwarty na licencji GPL-3.0, wolny od reklam i stawiający na pracę offline. Jeśli codziennie oszczędza Twój czas, możesz opcjonalnie wesprzeć koszty domen, infrastruktury i rozwoju AI na **[Afdian](https://ifdian.net/a/tools3000)** (obsługuje WeChat Pay, Alipay, karty międzynarodowe i PayPal).
- **Podziękowania**: Free code signing provided by **[SignPath.io](https://signpath.io/)** / **[SignPath Foundation](https://signpath.org/)**. Zbudowano z użyciem **[GPUI](https://www.gpui.rs/)**, **[Slint](https://slint.dev/)**, **[FFmpeg](https://ffmpeg.org/)**, **[OpenCV](https://opencv.org/)**, **[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[Lucide Icons](https://lucide.dev/)**, **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**, **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)**, **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** oraz inspirowane **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)**.
- **Dokumentacja i licencja**: **[Wszystkie funkcje](../FEATURES.md)** · **[Przewodnik deweloperski](../DEVELOPER.md)** · **[Czysto natywna architektura](../ARCHITECTURE_V2_NATIVE.md)** · **[PRIVACY.md](../PRIVACY.md)** · **[SECURITY.md](../../.github/SECURITY.md)** · **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)** · Udostępniono na licencji **[GNU GPL v3.0](../../LICENSE)** (z [wyjątkiem linkowania systemu Windows](../../LICENSE-EXCEPTION.md)).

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
