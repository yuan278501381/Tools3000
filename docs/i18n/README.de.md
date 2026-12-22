<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Leichtgewichtige, native All-in-One-Desktop-Produktivitätssuite für Windows**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · [Español](README.es.md)<br />
**Deutsch** · [Français](README.fr.md) · [Polski](README.pl.md) · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#download--installation)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#download--installation)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[Offizielle Website](https://tools3000.org/?lang=de)** · **[Vergleich & Benchmarks](https://tools3000.org/compare.html?lang=de)** · **[Neueste Version herunterladen](#download--installation)** · [Auf einen Blick](#auf-einen-blick) · [Live-Demos](#live-funktionsdemos) · [Sicherheit & Vertrauen](#sicherheitsprüfung--vertrauen) · [Warum Tools3000](#warum-ich-tools3000-entwickelt-habe) · [Was es ersetzt](#was-tools3000-ersetzt) · [Mitwirken](#feedback--mitwirkung) · [Entwicklerhandbuch](../DEVELOPER.md)

</div>

<br />

Tools3000 vereint die täglichen Werkzeuge für **Datei-, App-, Systembefehls- und Browser-Lesezeichensuche mit echten Favicons (inkl. Live Watch, 3 RAM-Stufen & CLI / MCP), Dokument-Volltextsuche, dauerhaftem Zwischenablage-Verlauf, nativer Texterweiterung, nativer Fensterverwaltung (SnapZones, Arbeitsbereiche & Fluent Alt+Tab), Tastaturbelegung, Inline-Suche in Dateidialogen, Dateientsperrer, Scroll-Screenshot, präziser Markierung, gruppierten Desktop-Pins, 16-sprachiger Benutzeroberfläche, lokaler Offline-OCR für 50 Sprachen & optionaler 1:1-Direktübersetzung (online oder per BYOK / lokalem Ollama), Bildschirmaufnahme mit Auto-Zoom-Studio (Export als MP4, kompaktes GIF für Discord/Slack/GitHub und animiertes WebP), globalen Mausgesten, verschlüsselter Konfigurationssicherung sowie einem Rust-Picasa-Bildbetrachter** in einer einzigen nativen Windows-Anwendung. Die Kernfunktionen laufen zu 100 % lokal mit voller Unterstützung für nicht-englische Installationsordner und Windows-Benutzernamen, halten den residenten Haupthost bei etwa **2–6 MB** (**~7,6 MB** für den gesamten Standard-Prozessbaum, optional mit 0 MB Suchdienst-Ruhezustand) und unterstützen sowohl persönliche PCs (`x64` & `ARM64`) als auch gleichzeitige Mehrbenutzer-Desktops unter Windows Server.

> **Schnellinstallation** — Laden Sie den **[Installer `.exe` / das Portable-Archiv `.zip` (Neueste Version)](https://github.com/yuan278501381/Tools3000/releases/latest)** herunter oder installieren Sie über **Scoop** (`winget install Yy1.Tools3000` PR `#487469` wartet auf Merge):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Auf einen Blick

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Tools3000 – Übersicht der fünfzehn Kernfunktionen" width="100%" />
</p>

---

## Praxis-Benchmarks

Ein nativer C++20- + Rust-Mikrokernel gegen 8 einzelne Hilfsprogramme — gemessen über **40 isolierte Windows-11-Hardwareläufe** mit **3,08 Mio. echten NTFS-Dateien** unter vollständiger Offenlegung von Private WS, Private Commit und GPU-VRAM:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs. 8 separate Dienstprogramme: Isolierter Echtmaschinen-Speicherbenchmark & Live-Zeitverlauf" width="100%" />
</p>

> **Interaktiv erkunden**: Öffnen Sie **[Alle 11 Tools vergleichen & Stack-RAM berechnen (tools3000.org/compare.html)](https://tools3000.org/compare.html?lang=de)**, springen Sie zum **[8-Kategorien-Spitzenlastvergleich & zur Ersatzmatrix](#was-tools3000-ersetzt)** oder prüfen Sie den **[vollständigen 40-Läufe-Hardwarebericht](../BENCHMARK_AND_COMPARISON.md)**.

---

## Live-Funktionsdemos

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Sekundenschnelle Suche über Dateien, Apps, Befehle und Lesezeichen mit echten Favicons und Leertasten-QuickLook" width="100%" /><br />
      <sub><b>Sofortsuche &amp; Leertasten-Vorschau</b> · Native App-Icons, echte Offline-Lesezeichen-Favicons, Live Watch &amp; Archiv-/Schriftartvorschau</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="Offline-OCR in 50 Sprachen, Live-Text-Auswahl und direkte Textbearbeitung" width="100%" /><br />
      <sub><b>50-Sprachen-Offline-OCR &amp; Live-Text</b> · Erkennt EN/CJK/JA/KO/RU/ES/PT lokal automatisch; direkt auswählen, kommentieren oder bearbeiten</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Saubere 1:1-Screenshot-Direktübersetzung mit Codeschutz" width="100%" /><br />
      <sub><b>1:1-Screenshot-Direktübersetzung</b> · Konfigurationsfreie duale Gratis-Kanäle + BYOK-LLMs, sauberes 1:1-Overlay, Codeschutz &amp; 0-ms-Umschaltung</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Bildschirmaufnahme und Auto-Zoom-Studio" width="100%" /><br />
      <sub><b>Bildschirmrekorder &amp; Auto-Zoom-Studio</b> · Intelligenter Cursor-Folgezoom, Export als MP4, kompaktes GIF für Discord/Slack/GitHub &amp; animiertes WebP</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/clipboard_demo.webp" alt="Dauerhafter Zwischenablage-Verlauf mit Drag-Paste und geordnetem Shift/Ctrl-Zusammenführungseinfügen" width="100%" /><br />
      <sub><b>Dauerhafter Zwischenablage-Verlauf (Alt + V)</b> · Übersteht Neustarts, farbige App-Icons, universelles Browser-/CLI-Drag-Paste &amp; geordnetes Einfügen</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/text_expander_demo.webp" alt="Systemweite Texterweiterung: sofortige Snippet-Expansion, dynamische Makros und ohne Zwischenablage-Verschmutzung" width="100%" /><br />
      <sub><b>Native Texterweiterung</b> · Überall <code>;date</code> oder <code>;sig</code> tippen für sofortige Expansion mit 15 dynamischen Makros &amp; Passwortmanager-Schutz</sub>
    </td>
  </tr>
</table>

<details>
<summary><b>9 weitere Live-Demos ansehen</b> — Dateidialog-Inline-Suche, Dateientsperrer, Scroll-Screenshot, präzise Markierung, 120-Hz-Pin-Gruppen, Dokument-Volltextsuche &amp; globale Mausgesten, native Fensterverwaltung &amp; Tastaturbelegung</summary>
<br />
<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/dialog_enhancer_demo.webp" alt="Dateidialog-Assistent mit Listary-ähnlicher Inline-Suche und Sprungfunktion" width="100%" /><br />
      <sub><b>Dateidialog-Assistent</b> · Listary-ähnliche Inline-Ordnersuche in Windows- &amp; Tools3000-Dialogen, ohne „Speichern unter“-Dateinamen zu überschreiben</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/file_locksmith_demo.webp" alt="Dateientsperrer mit 0-RAM-Kontextmenü und Tray-Schalter" width="100%" /><br />
      <sub><b>Dateientsperrer</b> · Rechtsklick ohne Hintergrund-RAM, eigene Auswahlseite &amp; Entsperren per Klick</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/scroll_capture_demo.webp" alt="Scroll-Screenshot mit Live-Vorschau und verlustfreiem Zuschnitt" width="100%" /><br />
      <sub><b>Scroll-Screenshot</b> · Nahtloses Auto-Scroll-Stitching mit Live-Seitenleiste und verlustfreiem Kopf-/Fußzuschnitt</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/capture_markup_demo.webp" alt="Präzise Screenshot-Markierung und gestrichelte Lupe" width="100%" /><br />
      <sub><b>Präzise Screenshot-Markierung</b> · Intelligentes Einrasten an UI-Elementen, gestrichelte optische Lupe, Datenschutz-Mosaik &amp; gespeicherte Bereichsvorlagen</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/pin_groups_demo.webp" alt="Gruppierte Desktop-Pins mit Schnellwechsel und Rasteranordnung" width="100%" /><br />
      <sub><b>Desktop-Pins &amp; Pin-Gruppen</b> · Immer-im-Vordergrund-Pins per F3 mit Farbgruppen, verlustfreier 4K-RAM-Kompression &amp; Ein-Klick-Kachelung</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/content_search_demo.webp" alt="Dokument-Volltextsuche mit Ein-Klick-Zeilenkopie" width="100%" /><br />
      <sub><b>Dokument-Volltextsuche</b> · Direkt in PDF, Word, Excel und Quellcode suchen mit hervorgehobenem Kontext</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/mouse_gesture_demo.webp" alt="Globale Mausgesten und Bildschirmrand-Mausrad-Lautstärkeregelung" width="68%" /><br />
      <sub><b>Globale Mausgesten</b> · Pause-zum-Abbrechen standardmäßig aktiv, profilbewusster Fensterwechsel, Sofortauslösung &amp; Bildschirmrand-Rad</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/window_manager_demo.webp" alt="Native Fensterverwaltung: SnapZones-Kachelung, Arbeitsbereiche mit rotem Rahmen und Fluent Alt+Tab" width="100%" /><br />
      <sub><b>Native Fensterverwaltung (Opt-in)</b> · Magnetisches 1:1-SnapZones-Raster, Arbeitsbereiche-Erfassung mit 4-px-Rotrahmen &amp; Fluent Alt+Tab / Alt+` (0 VRAM, 0 RAM im Aus-Zustand)</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/caps_layer_demo.webp" alt="Tastaturbelegung: einheitliche Tasten-/Kürzel-Neubelegung, stiller CLI-Starter und CapsLock-Navigation" width="100%" /><br />
      <sub><b>Tastaturbelegung (Opt-in)</b> · Tasten-/Kürzel-Remapping, stiller CLI-/App-Start &amp; CapsLock + IJKL-Ebene mit App-Profilen (0 Hooks im Aus-Zustand)</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/picasa_viewer_demo.webp" alt="Eigenständiger &lt;2-MB-Bildbetrachter (Rust-Picasa-Nachbau)" width="100%" /><br />
      <sub><b>Eigenständiger &lt;2-MB-Bildbetrachter</b> · Abhängigkeitsfreier Rust+D2D-Viewer statt IrfanView/ImageGlass · 4K-scharf &amp; 41 Formate (RAW/PSD/AVIF/SVG), werbefrei</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/presenter_zoom_demo.webp" alt="Doppel-Ctrl Live-Zoom, Spotlight und natives Direct2D-Tastatur-Overlay" width="100%" /><br />
      <sub><b>Live-Präsentationszoom &amp; Keycast (Doppel-Ctrl)</b> · Flüssiger interaktiver 2,2x-Zoom bei voller Klick-/Tippfunktion + Spotlight &amp; PPT-sicheres D2D-Keycast</sub>
    </td>
  </tr>
</table>
</details>

| Modul | Kernerlebnis |
| :--- | :--- |
| **Sofortige Dateisuche** | `Alt + Space` durchsucht Millionen Dateien in Millisekunden zusammen mit Desktop-/UWP-Apps (`app:`), 37 Systemtools (`cmd:env` usw.) sowie Chrome/Edge/Brave/Vivaldi-Lesezeichen (`bm:`/`b:`, mit echten Website-Icons komplett offline); bietet **Live Watch**-Updates, **3 RAM-Stufen** (bis hinunter zu 0 MB Leerlauf-Ruhezustand), Open-Count-Tracking, ziehbare Kategorie-Tabs, `Space`-QuickLook (Office, PDF, Code, CAD, PSD, 3D, ZIP/7Z/RAR-Archive, TTF/OTF-Schriftarten & Medienvorschau) sowie ein leichtgewichtiges 350-KB-CLI- & MCP-Tool `tools3000-cli.exe`. |
| **Dokument-Volltextsuche** | Mit dem Präfix `content:` direkt innerhalb von Word-, Excel-, PDF-, PowerPoint-, CAD- und Quellcodedateien suchen — mit hervorgehobenen Textausschnitten und Ein-Klick-Zeilenkopie. |
| **Dauerhafte Zwischenablage** | `Alt + V` (auch über Tray-Menü und Schnellschalter) öffnet einen Zwischenablage-Verlauf, der Neustarts überdauert; zeigt echte farbige Quell-App-Icons & Klarnamen, unterstützt universelles Drag-to-Paste in modernen Browsern, CLI-Terminals, rahmenlosen Apps & KI-IDEs, geordnetes Zusammenführen & Stapellöschen per `Shift / Ctrl`, HTML/RTF-Rich-Text, Sammlungsgruppen, Inline-Bearbeitung, Soforteinfügen via `Alt + 1..9`, Farbmuster, Ein-Klick-Ausblenden angehefteter Einträge in anderen Kategorien und Ausschluss sensibler Apps. |
| **Texterweiterung** | Kurze Auslöser (z. B. `;date`, `;now`, `;sig`) in jeder Windows-App eintippen, um vollständige Texte und 15 dynamische Makros zu expandieren (Datumsversätze `{{date+Nd}}`, lokalisiertes `{{weekday}}`, `{{uuid}}`, `{{timestamp}}`, `{{user}}`, Zwischenablage & `{{cursor}}`-Positionierung); bietet automatische CJK-Voll-/Halbbreiten-Kompatibilität, optionale Trennzeichen-Beibehaltung, Live-Vorschau, automatische Pause in Passwortmanagern, Windows-Datenschutzmarkierungen (keine Verlauf-/„Win + V“-Verschmutzung) und 0 Hooks/RAM im ausgeschalteten Zustand. |
| **Fensterverwaltung (Opt-in · 0 RAM Aus)** | Eigenständige Rust- + Slint-Fluent-Engine (ohne WebView2, 0 GPU-VRAM; standardmäßig komplett deaktiviert mit 0 Prozessen &amp; 0 RAM bis zur Aktivierung): zweischichtige **SnapZones** mit proportionaler magnetischer 1:1-Arbeitsfläche &amp; 0–9-Tastenkürzeln, **Arbeitsbereiche** mit 4-px-Karmesinrot-Rahmenerfassung + `.lnk`-Verknüpfungen, frei skalierbarer **Schnellwechsel (`Alt+Tab` &amp; separates `Alt+``)** mit `1–9`-Direktsprung &amp; Suche sowie verzögerungsfreie Fokus-/Immer-im-Vordergrund-Rahmen. |
| **Tastaturbelegung (Opt-in)** | Einzeltasten und Tastenkürzel neu belegen, Programme/CLI-Tools still mit benutzerdefinierten Argumenten starten oder `CapsLock` gedrückt halten für ergonomische Home-Row-Pfeile (`I/J/K/L`) und Textbearbeitung — mit App-spezifischen Profilen, OS-Schutzmechanismen und 0 Hooks im Aus-Zustand. |
| **Dateidialog-Assistent** | Dockt eine Schnellsprung-Leiste mit Listary-ähnlicher Inline-Ordnersuche direkt an Windows-Dialoge zum Öffnen / Speichern unter / Ordner auswählen an (inkl. Tools3000-eigener Dialoge) und schützt „Speichern unter“-Dateinamen strikt vor Überschreiben. |
| **Dateientsperrer** | Findet heraus, welcher Prozess eine blockierte Datei festhält, und entsperrt sie sicher — über den Explorer-Rechtsklick (optional `Shift + Rechtsklick`), den Such-Rechtsklick oder die integrierte Dateientsperrer-Seite. Verbraucht 0 Hintergrund-RAM, lässt Systemdateien unangetastet und bereinigt sein Kontextmenü automatisch beim Deaktivieren. |
| **Scroll-Screenshot** | Nahtloses Auto-Scroll-Stitching für Webseiten, Dokumente und Chats mit Live-Seitenvorschau, verlustfreiem Kopf-/Fußzuschnitt und direkter Bearbeitung. |
| **Präzise Screenshot-Markierung** | `F1` rastet direkt an Fenstern und UI-Elementen ein, mit Pixel-Farbwähler, standardmäßig gestrichelter optischer Lupe, 6 Pfeilstilen, selbstheilenden Schrittnummern, Mosaik, Schmuckrahmen, entkoppelten Abschlussaktionen (Auto-Kopieren / Auto-Speichern) sowie `Shift + F1` / `R` zur Wiederverwendung gespeicherter und aktueller Bereiche. |
| **Desktop-Pins & Pin-Gruppen** | `F3` heftet Screenshots oder Zwischenablage-Inhalte immer im Vordergrund an — mit flüssigem 120-Hz-GPU-Zoom, Transparenz, Klickdurchlässigkeit, Farbgruppen und Ein-Klick-Rasteranordnung; umfasst verlustfreie Kaltkompression & GPU-Textur-Entladung, sodass selbst Dutzende 4K- oder Scroll-Pins schlank bleiben, plus konfigurierbare automatische Live-Texterkennung. |
| **50-Sprachen-Offline-OCR & Direktübersetzung** | Rein lokale OCR mit automatischer Spracherkennung über 50 Sprachen (automatische Erkennung von Latein/CJK/Japanisch plus bedarfsgesteuerte Pakete für Koreanisch, Kyrillisch, Arabisch und Thailändisch — kompakte Sprachpakete bei Bedarf sowie Sprachwechsel pro Bild per Rechtsklick); Text auswählen/kopieren, hervorheben/unterstreichen, direkt bearbeiten, Tabellen/QR-Codes extrahieren; dazu **saubere 1:1-Screenshot-Direktübersetzung** (zwei kostenlose Kanäle + BYOK-LLMs) mit Codeschutz und 0-ms-Umschaltung. |
| **Bildschirmrekorder & Auto-Zoom-Studio** | Bildschirmaufnahmen mit Tastatureinblendung fließen direkt ins Studio — automatischer Klick-Fokus-Zoom, kuratierte Hintergrundbilder, Audio-Wellenform-Zeitleiste und Ein-Klick-Export nach **MP4**, **kompaktem GIF für Discord / Slack / GitHub** und **animiertem WebP**. |
| **Globale Mausgesten** | Rechts-Ziehen zum Wechseln von Tabs, Zurücknavigieren oder Schließen von Fenstern; Pause-zum-Abbrechen standardmäßig aktiv, intelligenter App-Fensterwechsel ohne doppelte Starts (auch über Chrome-Profile hinweg), Sofortauslösung ohne Loslassen, Bildschirmrand-Rad für Lautstärke/Helligkeit, 8-Sekunden-Easter-Egg, Vollbildspiel-Umgehung und Lua-Scripting. |
| **Präsentation, Remote-Boost & Feedback** | Gestochen scharfes Tasten-OSD und Doppel-`Ctrl`-Spotlight; Hotkey-Passthrough für Remotedesktop (`mstsc`, RustDesk, ToDesk) mit Ein-Tasten-Befreiung hängender Modifikatortasten; integrierter **Feedback**-Button in der Seitenleiste mit automatischer lokaler Schwärzung sensibler Daten vor dem Diagnoseexport. |
| **Picasa-Bildbetrachter (Rust-Nachbau · Optional)** | Leichtgewichtiger Bildbetrachter im Picasa-Stil, neu entwickelt in Rust + Direct2D (**nur der Betrachter, nicht die gesamte Google-Picasa-Suite**). **Unter 2 MB als abhängigkeitsfreie Einzeldatei**, die sowohl in Tools3000 als auch völlig eigenständig auf jedem Windows-PC läuft. Im Installer standardmäßig abgewählt; bei Aktivierung werden automatisch alle 41 unterstützten Bildformate mit klassischen Polaroid-Icons und einem nativen hellen/dunklen Direct2D-Formatmanager verknüpft. Neben originalgetreuem cursorverankertem gedämpftem Zoom, Filmstreifen-Welle, sanftem Schließen und Überblendungs-Diashow **bietet er moderne Funktionen, die dem Original fehlten**: native 4K-High-DPI-Schärfe (100 %–250 %+), 60–240-Hz-VSync-Rendering, Decodierung für WebP / AVIF / HEIC / SVG / QOI / DDS / Kamera-RAW, Einzelbild-Scrubbing für animierte GIF/WebP/APNG, verlustfreies Spiegeln horizontal/vertikal sowie eine 16-sprachige Benutzeroberfläche. |

---

## Download & Installation

### Option 1: Paketmanager (Empfohlen)

- **Scoop (Ab sofort verfügbar — läuft im echten Portable-Modus mit Einstellungen dauerhaft in `data/` über Updates hinweg)**:

```powershell
scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000
scoop install tools3000/tools3000
```

- **Winget (Offizielle Schema-Manifeste enthalten)**: Die Manifeste für `Yy1.Tools3000` in [`packaging/winget/`](../../packaging/winget/) werden bei jedem Release automatisch erzeugt und mit `winget validate` geprüft. Sobald der PR in `microsoft/winget-pkgs` gemergt ist, installieren Sie direkt per `winget install Yy1.Tools3000` (oder validieren Sie lokal mit `winget install -m packaging/winget`).

### Option 2: Direkter Download über GitHub Releases

Laden Sie das aktuelle Release von **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases/latest)** herunter:

- **Standard-Installer (`Tools3000-vX.Y.Z-Setup.exe`)** — Empfohlen für den Alltag, mit optionalen Komponenten, Autostart und nahtlosen In-Place-Updates.
- **Portables Archiv (`Tools3000-vX.Y.Z-win-x64-portable.zip`)** — Entpacken und starten; alle Einstellungen und Daten bleiben im lokalen Ordner, inkl. Ein-Klick-Hot-Updates direkt unter `Einstellungen -> Über`.
- **Prüfsummen (`SHA256SUMS.txt`)** — SHA-256-Prüfsummen für jedes Release-Artefakt.

> **Systemanforderungen**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025 mit nativer `x64`- und `ARM64`-Quell- und Build-Unterstützung (GitHub Releases liefert derzeit vorgefertigte `x64`-Installer- und Portable-Pakete aus; ARM64-Geräte können anhand des [Entwicklerhandbuchs](../DEVELOPER.md) nativ kompilieren oder direkt den `x64`-Build ausführen), erfordert die integrierte Microsoft Edge WebView2 Runtime. Die App-Oberfläche unterstützt nativ 8 Sprachen (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`) und folgt standardmäßig automatisch Ihrer Windows-Anzeigesprache (Systemsprache).

### Sicherheitsprüfung & Vertrauen

Tools3000 ist auf vollständige Transparenz ohne Blackbox ausgelegt (alle Details in **[SECURITY.md](../../.github/SECURITY.md)**):

1. **Offizielle Distribution & SHA-256-Prüfung**: Laden Sie ausschließlich über offizielle Kanäle herunter (**[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/?lang=de)** oder **Scoop** — meiden Sie Drittanbieter-Mirrors/Cloud-Shares) und prüfen Sie gegen `SHA256SUMS.txt` in PowerShell:
   ```powershell
   Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256
   ```
2. **Öffentliche VirusTotal-Prüfung**: Fügen Sie die SHA-256-Summe eines beliebigen Artefakts bei **[VirusTotal](https://www.virustotal.com/)** ein (oder öffnen Sie die direkten Hash-Links in den Release Notes), um Multi-Engine-Scanergebnisse öffentlich einzusehen.
3. **Code-Signing-Richtlinie (SignPath Foundation)**:
   - Kostenloses Code Signing bereitgestellt durch **[SignPath.io](https://signpath.io/)**, Zertifikat von der **[SignPath Foundation](https://signpath.org/)**.
   - **Build-Provenienz**: Öffentlich signierte Releases werden transparent aus dem Quellcode dieses Repositories auf GitHub-gehosteten Actions-Runnern erstellt ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)).
   - **Teamrollen**:
     - **Committer und Reviewer**: [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
     - **Freigebende (Approvers)**: [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
   - **Datenschutzerklärung**: Siehe **[PRIVACY.md](../PRIVACY.md)** — Kernfunktionen laufen strikt lokal ohne personenbezogene Daten, ohne Geräte-IDs und ohne Verhaltens-Tracking; alle optionalen ausgehenden Anfragen (Update-Prüfungen, benutzerausgelöste Übersetzungs-/OCR-Modell-Downloads, optionaler WebDAV/S3-Sync) sind vollständig dokumentiert und lassen sich in den Einstellungen für einen 100 %igen Offline-Betrieb deaktivieren.
   - *SmartScreen-Hinweis*: Während die Einführung des SignPath-Produktionszertifikats noch läuft oder unmittelbar nach einem frischen Release, bevor sich SmartScreen-Reputation aufgebaut hat, zeigt Windows möglicherweise die Meldung „Unbekannter Herausgeber“ an. Prüfen Sie `SHA256SUMS.txt` sowie VirusTotal und klicken Sie dann auf **Weitere Informationen -> Trotzdem ausführen**, oder kompilieren Sie selbst anhand des **[Entwicklerhandbuchs](../DEVELOPER.md)**.
4. **Eingebettete SPDX-SBOM**: Sowohl der Installer als auch das portable Archiv enthalten `SBOM.spdx.json` und `THIRD_PARTY_NOTICES.txt` mit sämtlichen Abhängigkeiten und Lizenzen.

---

## Warum ich Tools3000 entwickelt habe

Ich bin seit über zehn Jahren ein intensiver **Everything**-Nutzer. Für Screenshots und Desktop-Pins wechselte ich zwischen **Greenshot**, **FastStone Capture**, **ShareX** und **Snipaste**, da ich UI-Element-Snapping, Scroll-Screenshots, Lupen-Callouts und schnelle Offline-OCR brauchte. Für den Zwischenablage-Verlauf und Textbausteine liefen bei mir **Ditto** und **AutoHotkey**, bei Mausgesten ging ich von **WGestures** zu **StrokesPlus**, und ich probierte unzählige Bildschirmrekorder aus — zwischendurch gab ich sogar Microsoft **PowerToys** eine ernsthafte Chance, doch es fehlten weiterhin mehrere tägliche Grundfunktionen, sodass ich wieder vor einer vollen Leiste einzelner Hintergrundprogramme saß.

Auch Bildbetrachter waren ein jahrelanges Ärgernis: Kostenlose Drittanbieter-Viewer wurden zunehmend mit Werbe-Popups oder schwerfälligen Frameworks überfrachtet, und nachdem Google **Picasa** eingestellt hatte, probierte ich **FastStone Image Viewer** und sogar **Void Image Viewer** (vom Everything-Entwickler) — doch keiner fühlte sich auf modernen 4K-Monitoren so flüssig und mühelos an wie das klassische Picasa. Während der Entwicklung von Tools3000 beschloss ich daher, den schlanken Picasa-Bildbetrachter in Rust + Direct3D 11 neu zu bauen (unter 2 MB, null externe Abhängigkeiten, komplett eigenständig nutzbar) und die modernen Formate (AVIF, HEIC, WebP, SVG, RAW) sowie High-DPI-Fähigkeiten zu ergänzen, die dem Original fehlten.

Eines Tages blickte ich auf die Reihe der Symbole in meinem Windows-Infobereich und dachte mir: **Was wäre, wenn all das in einer einzigen nativen App ohne Electron-Ballast leben würde?** Neben dem überfüllten Infobereich und kollidierenden globalen Hooks nervten mich täglich kleine Ärgernisse — die integrierte Windows-OCR scheiterte an gemischtsprachigen Technik-Screenshots, und mein Gesten-Tool ließ gelegentlich hängende Overlay-Artefakte auf dem Bildschirm zurück, bis es neu gestartet wurde. Da moderne Werkzeuge ambitionierte Solo-Systemprojekte heute gut umsetzbar machen, krempelte ich die Ärmel hoch und baute **Tools3000** als eine geschlossene C++20- + Rust-Suite.

Um gegenüber neuen Nutzern völlig transparent zu sein: Ich nutze Tools3000 seit **4 Monaten täglich im eigenen Produktiveinsatz** und füge schrittweise Funktionen hinzu oder behebe Probleme, sobald sie auftreten. Anfangs ließ ich die alten Apps noch als Reserve mitlaufen, falls etwas haken sollte; **heute ist mein Infobereich endlich sauber — Tools3000 ist die einzige App, die noch läuft.**

Natürlich sind reale Windows-Umgebungen endlos vielfältig, und neue Grenzfälle werden unweigerlich auftauchen. Im KI-Zeitalter ist es einfacher denn je, Open-Source-Werkzeuge gemeinsam zu verbessern — ob Sie ein **[Issue eröffnen](https://github.com/yuan278501381/Tools3000/issues)**, um einen Fehler zu melden, oder **per Pull Request mitgestalten**: Ihr Feedback und Ihre Beiträge sind herzlich willkommen.

---

## Was Tools3000 ersetzt

Spezialisierte Einzeltools glänzen jeweils bei tiefgehenden Nischen-Workflows. Tools3000 ist darauf ausgelegt, über 90 % der täglichen Desktop-Aufgaben in **einer konsistenten, werbefreien Open-Source-App unter GPL-3.0** abzudecken — und bleibt dabei ehrlich, wo Spezialtools weiterhin ihre Stärken haben:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-workload-3state-en.svg" alt="Tools3000 vs. Mitbewerber: 3-Zustands-Speicherlebenszyklus unter aktiver Last (T0 -> Spitze -> +30s & +60s)" width="100%" />
</p>

> **Interaktiv erkunden**: Öffnen Sie den **[11-Apps-Vergleichs-Hub & Stack-RAM-Rechner](https://tools3000.org/compare.html?lang=de)** (unterstützt die Doppelmetrik Private WS / Commit, 1v1-Direktduelle und Ein-Klick-Filter für Alleinstellungsmerkmale der Mitbewerber) oder lesen Sie den **[vollständigen Hardware-Benchmark & 11-Apps-Matrixbericht](../BENCHMARK_AND_COMPARISON.md)**.
>
> <details>
> <summary><b>Visuelle 8-Kategorien-Übersicht zu Ersatzumfang & ehrlichen Grenzen ansehen</b></summary>
> <br />
> <img src="https://assets.tools3000.org/images/compare/feature-landscape-en.svg" alt="Tools3000 8-Kategorien-Funktionslandschaft und ehrliche Systemgrenzen" width="100%" />
> </details>

| Klassisches Tool | Abgedeckte Alltags-Workflows in Tools3000 | Wann das Spezialtool sinnvoll bleibt |
| :--- | :--- | :--- |
| **Everything** | `Alt + Space` für sekundenschnelle NTFS-Dateinamenssuche, Phonetik, `bm:`-Browser-Lesezeichen und `content:`-Volltextsuche sowie ein 350-KB-Rust-CLI / MCP-Server — startet strikt erst bei Bedarf | Wenn Sie HTTP/ETP-Netzwerkdateiserver, vollständige EXIF-/Medien-Spaltenindizierung oder Legacy-Skripte mit `es.exe`-Syntax benötigen |
| **Ditto / Windows `Win + V` Zwischenablage** | `Alt + V` reine Rust-atomare dauerhafte Zwischenablage (übersteht Neustarts) mit geordnetem `Shift / Ctrl`-Zusammenführen & Stapellöschen, HTML/RTF-Rich-Text, eigenen Gruppen, Inline-Bearbeitung und `Alt + 1..9` Soforteinfügen | Wenn Sie Echtzeit-LAN-Synchronisierung der Zwischenablage zwischen mehreren PCs oder Cloud-Roaming benötigen |
| **Snipaste / Greenshot / PowerToys Text Extractor** | `F1` Bereichsaufnahme & Markierung, gestrichelte Lupe, Scroll-Screenshot, `F3` 120-Hz-Pin-Gruppen (verlustfreies 4K-RAM-Limit), 1:1-Screenshot-Direktübersetzung sowie schnelle 16-Sprachen-UI, lokale 50-Sprachen-Offline-OCR mit direkter Textbearbeitung (für Übersetzung & Demo-Schwärzung) | Wenn Sie auf Snipastes hochspezialisiertes Legacy-GUI-Element-Snapping oder eigene CLI-Screenshot-Ketten angewiesen sind |
| **WGestures / StrokesPlus** | Rechts-Ziehen-Gesten für Tabs/Zurück/Schließen, Sofortauslösung ohne Loslassen, Bildschirmrand-Mausrad für Lautstärke, aktive Bildschirmecken, Vollbildspiel-Umgehung und Lua-Scripting | Wenn Sie Mehrtasten-Akkordgesten (z. B. Linksklick halten + Rechtsgeste), komplexe Fensterbereich-Bedingungen oder jahrelang aufgezeichnete Makros benötigen |
| **ShareX / Screen Studio** | Bildschirmaufnahme, Tastatureinblendung, sofortiges Auto-Zoom-Studio (Wellenform-Zuschnitt & Cursor-Auto-Zoom), Export als MP4, kompaktes GIF für Discord/Slack/GitHub und animiertes WebP | Wenn Sie über 80 Cloud-/S3-/FTP-/Webhook-Auto-Upload-Workflows oder stark angepasste FFmpeg-Nachbearbeitungspipelines benötigen |
| **Picasa Photo Viewer / FastStone / Windows Fotos** | Optionaler, unter 2 MB großer, abhängigkeitsfreier Rust-Nachbau des klassischen leichten Picasa-Betrachters (auch komplett eigenständig lauffähig), mit originalgetreuen Animationen plus 4K-High-DPI, WebP/AVIF/HEIC/SVG/RAW und verlustfreiem Spiegeln | Wenn Sie die komplette Google-Picasa-Albenverwaltung, Gesichtserkennung oder dedizierte Stapel-RAW-Bearbeitung benötigen |
| **Listary Dialog Jump / PowerToys File Locksmith** | Listary-ähnliche Inline-Ordnersuche in Windows-Öffnen/Speichern- und internen Dialogen (schützt „Speichern unter“-Dateinamen); Dateientsperrer ohne Hintergrund-RAM per Explorer-Rechtsklick oder integrierter Seite | Komplette benutzerdefinierte Listary-Launcher-Aktionsketten oder tiefe Kernel-Handle-Forensik |
| **Espanso / Beeftext / AutoHotkey Snippets** | Eingebaute native Texterweiterung (sofort einsatzbereit, 0 Hooks im Aus-Zustand) mit Sofort-/Wortgrenzen-Auslösern, Datums-/Zwischenablage-/Cursor-Makros, automatischem Überspringen in Passwortmanagern, Live-Sandbox und JSON-Import/-Export | Komplexe YAML-Formulardialoge, dynamische Shell-Befehlsausgaben oder plattformübergreifende Linux/macOS-Konfigurationssynchronisierung |
| **PowerToys FancyZones & Workspaces / AltTab** | Opt-in native Rust- + Slint-Fluent-Fensterverwaltung (0 VRAM, 0 RAM im Aus-Zustand): zweischichtige SnapZones + magnetische 1:1-Arbeitsfläche, Arbeitsbereiche mit rotem Rahmen und Desktop-Verknüpfungen, frei skalierbares `Alt+Tab` (`1–9` &amp; Suche) + separates `Alt+`` sowie verzögerungsfreie Pin-/Fokus-Rahmen | Komplexe PowerToys-Ökosystem-Module jenseits der Fensterverwaltung oder tiefgehendes Tiling-WM-Scripting wie GlazeWM / Komorebi |
| **AutoHotkey / SharpKeys / CapsLock+** | Opt-in visuelle Tastaturbelegung (Tasten-/Kürzel-Remapping, stiller Programm-+Argument-Starter &amp; `Caps+IJKL`-Ebene) mit App-Profilen (0 Hooks im Aus-Zustand) | Vollständige programmatische Tastatur-Makrosprachen oder Firmware-basiertes QMK/VIA-Remapping |


<details>
<summary><b>Vollständige 28-Funktionen-Detailmatrix &amp; ehrliche Systemgrenzen aufklappen (Klicken zum Anzeigen)</b></summary>
<br />

> Jede dieser 28 Funktionen lässt sich unabhängig umschalten (aus = 0 Prozesse, 0 Hooks, 0 RAM). Sie können außerdem interaktiv in der **[28-Funktionen-Vergleichsübersicht](https://tools3000.org/compare.html?lang=de#atomic)** suchen und filtern.

| Bereich | Detailfunktion | Übliche Einzeltools | Umsetzung in Tools3000 &amp; ehrliche Bewertung (Kostenlos &amp; GPL-3.0) |
| :--- | :--- | :--- | :--- |
| Suche &amp; Vorschau | **1. Sofortige Festplattensuche** | Everything / Listary | `Alt+Space` 3,08 Mio. NTFS-MFT-Live-Suche (190 MB Commit, 0 MB Ruhezustand); Everything für HTTP/ETP-LAN-Server oder Nicht-NTFS-Laufwerke behalten |
| Suche &amp; Vorschau | **2. Dokument-Volltextsuche** | Agent Ransack / Everything 1.5 | `content:` Rust-SIMD-Scan in PDF, Office &amp; Code ohne Cloud-Hydration (Direkter Ersatz) |
| Suche &amp; Vorschau | **3. App-, Lesezeichen- &amp; Befehlsstarter** | Flow Launcher / PowerToys Run / Listary | `app:` / `bm:` / `cmd:` vereint Apps, 37 Systembefehle &amp; Offline-Chromium-Lesezeichen mit echten Favicons (Direkter Ersatz) |
| Suche &amp; Vorschau | **4. Dateidialog `Ctrl+G` Schnellsprung** | Listary Pro / QuickSwitch | Direkt zum aktiven Ordner springen (`Ctrl+G`) oder Ordner inline durchsuchen (`Ctrl+Shift+G`) in Öffnen/Speichern-Dialogen, ohne Dateinamen zu überschreiben (Kostenlos vs. Paywall) |
| Suche &amp; Vorschau | **5. Leertasten-QuickLook-Vorschau** | QuickLook / PowerToys Peek | Ohne Plugins für RAW/PSD/CAD/3D/Schriftarten/ZIP/PDF, beendet sich auf 14,5 MB (42,8x schlanker als Peek); QuickLook für `.qlplugin` oder DOpus/TC-Hooks behalten |
| Suche &amp; Vorschau | **6. 350-KB-Lokal-KI MCP-Server &amp; CLI** | `es.exe` / Node.js MCP | Abhängigkeitsfreie Rust-Binary verbindet Claude, Cursor &amp; Windsurf mit lokalen Dateien/Texten und blockiert `.ssh`/`.env` (Opt-in) |
| Aufnahme &amp; OCR | **7. Präzise Aufnahme &amp; feste Bereiche** | ShareX / Greenshot / Snipaste | `F1` intelligentes UI-Snapping, 8 Farbformate, gestrichelte Lupe, `Shift+F1` Wiederholung &amp; gespeicherte Bereichsvorlagen (Direkter Ersatz) |
| Aufnahme &amp; OCR | **8. 15 Vektor-Markierungen &amp; Schmuckrahmen** | Snipaste PRO / ShareX / CleanShot X | 6 Pfeilstile, selbstheilende Schrittnummern, OpenCV-Radierer, direkte Textbearbeitung &amp; Canvas-/macOS-Fensterrahmen kostenlos (Kostenlos vs. Paywall) |
| Aufnahme &amp; OCR | **9. Scroll-Langscreenshot** | ShareX / FastStone Capture / Snagit | Automatisches + manuelles Stitching, Entfernen fixierter Kopfzeilen, Festplatten-OOM-Schutz &amp; verlustfreier Zuschnitt oben/unten (Direkter Ersatz) |
| Aufnahme &amp; OCR | **10. 120-Hz-Desktop-Pins &amp; 8-Wege-Größenänderung** | Snipaste / PowerToys Crop &amp; Lock | `F3` 120-Hz-Zoom + 8-Wege-Kanten-/Ecken-Skalierung, klickdurchlässiger Ghost-Modus, -94 % 4K-Kalt-RAM &amp; Live-Text (Direkter Ersatz) |
| Aufnahme &amp; OCR | **11. 32-Farben-Pin-Gruppen &amp; Auto-Kachelung** | Snipaste | Pins in 32 Farbgruppen organisieren mit Sofortumschaltung in der Kopfleiste &amp; 1-Klick-Magnetkachelung (Direkter Ersatz) |
| Aufnahme &amp; OCR | **12. 50-Sprachen-Offline-OCR** | PowerToys Text Extractor / Capture2Text | Lokales PP-OCRv6 (3-stufiges GPU/CPU-Failover) + Tabellenrekonstruktion kostenlos; Spezialtools für OCR-zu-Word oder LaTeX-Formeln behalten |
| Aufnahme &amp; OCR | **13. 1:1-Direkt- &amp; `Alt+X`-Schnellübersetzung** | DeepL Desktop / Crow Translate | Schlüsselfreie Dual-Kanäle + BYOK (OpenAI/DeepSeek/Ollama/DeepL), sauberes 1:1-Overlay mit Codeschutz &amp; `Alt+X` ohne WebView (Kostenlos vs. Paywall) |
| Studio &amp; Präsentation | **14. Bildschirmrekorder &amp; kompaktes GIF/WebP** | ShareX / ScreenToGif / LICEcap | Wasserzeichenfreies MP4, kompaktes GIF &amp; WebP für Discord/Slack/GitHub (beendet bei 5,1–10,5 MB); ShareX für 80+ Auto-Upload-Hosts kombinieren |
| Studio &amp; Präsentation | **15. Auto-Zoom-Bildschirmstudio** | FocuSee ($199) / Screen Studio | Kritisch gedämpfter Feder-Follow-Zoom, 3D-Neigung, 49 Hintergründe, Wellenform-Schnitt, Offline-SRT &amp; 0 MB VRAM-Leak; FocuSee für Webcam-PiP-KI-Freistellung/gehostete Links behalten |
| Studio &amp; Präsentation | **16. Live-Präsentationszoom (`Doppel-Ctrl`) &amp; Spotlight** | Sysinternals ZoomIt / Find My Mouse | Flüssiger 2,2x-Live-Zoom, bei dem Klicken &amp; Tippen weiter funktionieren + Spotlight &amp; Klickwellen in PowerPoint-Präsentationen (Direkter Ersatz) |
| Studio &amp; Präsentation | **17. Natives Direct2D-Keycast-OSD** | Keyviz / Carnac | Ultraleichtes natives D2D-OSD (vs. Keyviz 206 MB WebView2), dockt automatisch im Aufnahmebereich an &amp; PPT-sicher; Keyviz für mechanische 3D-Tastenkappen behalten |
| Gesten &amp; Eingabe | **18. Globale Mausgesten &amp; Rand-Mausrad** | WGestures 2 / StrokesPlus.net | Mehrtastengesten, Pause-zum-Abbrechen, Rand-Mausrad für Lautstärke/Helligkeit &amp; 0-ms-Rechtsklick-Bypass in 33 CAD/3D-Apps (Kostenlos vs. Paywall) |
| Gesten &amp; Eingabe | **19. Gesten-Lua-Automatisierung** | StrokesPlus.net / AutoHotkey | Vollständige lokale Lua-Skript-Engine direkt an Gesten gebunden für mehrstufige Makros &amp; CLI-Abläufe — 100 % kostenlos (Kostenlos vs. Paywall) |
| Gesten &amp; Eingabe | **20. Dauerhafte Zwischenablage (`Alt+V`)** | Ditto / CopyQ / Windows `Win+V` | Atomare Rust-Persistenz, saubere `Win+V`-Übernahme, Umbenennen-&amp;-Einfügen ohne Fokusverlust, Drag-Paste &amp; Bild-OCR; Ditto für LAN-P2P-Friends-Sync behalten |
| Gesten &amp; Eingabe | **21. Visuelle Texterweiterung (15 Makros)** | Espanso / Beeftext / TextExpander | Visuelle Oberfläche (ohne YAML), 15 dynamische Makros, Live-Sandbox &amp; Passwortmanager-Ausschluss; Espanso für Formulare/Shell-Stdout/Regex behalten |
| Gesten &amp; Eingabe | **22. Tastaturbelegung &amp; CapsLock-Ebene (Opt-in)** | AutoHotkey / PowerToys Keyboard | Visuelles Tasten-/Kürzel-Remapping, stiller CLI-/App-Starter &amp; `Caps+IJKL`-Ebene mit App-Profilen und 0 Hooks im Aus-Zustand (Direkter Ersatz) |
| Fenster-Suite | **23. Magnetische SnapZones-Kachelung** | PowerToys FancyZones / AquaSnap | Opt-in Rust+Slint (0 VRAM, 0 RAM aus): zweischichtige SnapZones, 30,2 MB nach Nutzung vs. FancyZones 247,1 MB (8,2x schlanker) (Direkter Ersatz) |
| Fenster-Suite | **24. Arbeitsbereiche-Snapshot &amp; Schnell-Hub** | PowerToys Workspaces | Ordner- &amp; IDE-projektbewusste Erfassung, anheftbarer Schnell-Hub &amp; Desktop-Verknüpfungen, 17,0 MB nach Nutzung (14,5x schlanker) (Direkter Ersatz) |
| Fenster-Suite | **25. Fluent `Alt+Tab` &amp; `Alt+`` Schnellwechsel** | AltTab / Window Hopper | Zweispalten-DWM-Live-Vorschau, Sofortsuche, `1–9`-Direktsprung, volle UWP-Unterstützung &amp; `Alt+`` innerhalb derselben App (Direkter Ersatz) |
| Betrachter &amp; System | **26. Eigenständiger `<2 MB` Bildbetrachter** | IrfanView / ImageGlass / FastStone / Picasa | Abhängigkeitsfreier Rust+D2D-Picasa-Nachbau, komplett eigenständig nutzbar — 4K-Schärfe &amp; 41 Formate (RAW/PSD/AVIF/SVG), werbefrei (Direkter Ersatz) |
| Betrachter &amp; System | **27. 0-RAM-Dateientsperrer** | LockHunter / PowerToys File Locksmith | 0 Leerlaufprozesse bis zum Rechtsklick, um blockierende Prozesse zu prüfen und hartnäckige Dateien sauber zu entsperren (Direkter Ersatz) |
| Betrachter &amp; System | **28. E2E-Cloud-Sync &amp; Remote-Tastenschutz** | Bezahlte Cloud-Konten / Dotfiles | Kontofreier AES-256-GCM-Sync für Konfiguration/Lua (OneDrive/WebDAV/S3) + Ein-Tasten-Freigabe hängender Remotedesktop-Modifikatoren |

</details>
---

## Standard-Tastenkürzel & wichtige Pfade

Alle Tastenkürzel lassen sich in den Einstellungen mit Echtzeit-Konflikterkennung anpassen:

| Tastenkürzel | Aktion |
| :--- | :--- |
| `Alt + Space` | Sofortsuche ein-/ausblenden (unterstützt `app:`, `cmd:`, `bm:`, `content:`; `Space` auf einem Treffer öffnet die Sofortvorschau) |
| `Alt + V` | Dauerhaften Zwischenablage-Verlauf ein-/ausblenden (`Shift / Ctrl` geordnetes Zusammenführen & `Alt + 1..9` Soforteinfügen; auch im Tray-Menü) |
| `F1` / `Shift + F1` | Bereichs-Screenshot, Markierung & 1-Klick-Übersetzung (`Shift + F1` wiederholt den letzten Bereich; `R` wechselt durch gespeicherte/aktuelle Bereiche) |
| `F3` | Bild oder Text aus der Zwischenablage immer im Vordergrund anheften |
| Zweimal `Ctrl` antippen | Cursor-Spotlight umschalten |
| `Ctrl + Alt + Backspace` | Hängende Remotedesktop-Modifikatortasten lösen (oder zweimal rechtes `Ctrl` antippen) |

### Wo sich Funktionen & lokale Daten befinden

Volle Kompatibilität mit Installationsordnern und Windows-Benutzernamen, die chinesische, japanische, koreanische, kyrillische oder akzentuierte Zeichen (z. B. Umlaute) enthalten:

| Funktion / Ressource | UI-Einstieg / Standard-Installer-Pfad | Portabler Archiv-Pfad |
| :--- | :--- | :--- |
| **Cloud- & Sync-Ordner-Backup** | `System -> Allgemein -> Cloud- & Sync-Ordner-Backup` (automatische Erkennung von OneDrive/Google Drive/Dropbox/iCloud/Nutstore, WebDAV & S3 mit optionaler AES-256-GCM-E2E-Verschlüsselung) | Gleich (lokale Zugangsdaten über Windows DPAPI geschützt; Sicherungs-Snapshot vor Wiederherstellung automatisch angelegt) |
| **Speicherrichtlinien-Zeitplan** | `Einblicke & Über -> Speicherrichtlinie` (schreibgeschützte 10-Regel-Übersicht zu bedarfsabhängigem Ruhezustand, Leerlauf-Entladung & automatischer Rückgewinnung) | Gleich |
| **Pin-Auto-OCR & Bereichsverwaltung** | `Produktivität -> Aufnahme & Rekorder -> Pins & Feste Bereiche` (Schalter `Text beim Anheften automatisch erkennen` & angeheftete Aufnahmebereiche) | Gleich |
| **Dateientsperrer** | `System -> Module` / `Produktivität -> Dateientsperrer` / `Tray-Kontrollzentrum`; außerdem per Rechtsklick im Explorer & in der Suche | Gleich (nur Benutzerebenen-Menü, 0 Hintergrund-RAM, beim Deaktivieren automatisch bereinigt) |
| **Such-Icons / Live Watch / RAM-Stufen** | `Produktivität -> Dateisuche` (Icon-Stil / Live Watch / Dienstspeicher); Live-Umschalter auch in der Such-Statusleiste | Gleich (Lesezeichen-Icons lokal offline gelesen, kein Netzwerkzugriff) |
| **50-Sprachen-Offline-OCR-Pakete** | `Produktivität -> OCR & Übersetzung` / Pin-Rechtsklick `OCR-Sprache`; `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<app-dir>\data\models\ocr\` |
| **Dauerhafte Zwischenablage-Daten** | Umschaltbar im Tray-Kontrollzentrum; `%LOCALAPPDATA%\Tools3000\clipboard\` | `<app-dir>\data\clipboard\` |
| **Konfiguration & Diagnose-Logs** | `%LOCALAPPDATA%\Tools3000\config\config.json` & `%LOCALAPPDATA%\Tools3000\logs\tools3000.log` (Schaltfläche **Feedback** in der Seitenleiste schwärzt Benutzernamen, IPs, E-Mails & Tokens lokal automatisch) | `<app-dir>\data\config\` & `<app-dir>\data\logs\` |
| **Eigenständige CLI & Bildbetrachter** | `C:\Program Files\Tools3000\tools3000-cli.exe` (CLI/MCP) & `Tools3000_Picasa_Viewer.exe` (eigenständiger Betrachter) | `<app-dir>\tools3000-cli.exe` & `Tools3000_Picasa_Viewer.exe` |

---

## Datenschutz & Netzwerktransparenz

- **Local-First, Kernfunktionen offline**: Dateiindizierung, Volltextsuche, dauerhafter Zwischenablage-Verlauf, Offline-OCR, Markierungen und Eingabestatistiken laufen strikt auf Ihrem Rechner — auch komplett offline. Ausgehende Verbindungen erfolgen nur für konfigurierbare Update-Prüfungen oder explizit von Ihnen ausgelöste Funktionen (Übersetzung, bedarfsgesteuerte OCR-Paket-Downloads, optionaler WebDAV/S3-Cloud-Sync).
- **Keine persönlichen Daten, kein Tracking, keine Konten**: Keine Werbung, keine Anmeldepflicht, **keine IP-Logs, keine Geräte-IDs/UUIDs, keine Cookies und keine Verhaltens-/Klickstream-Telemetrie**. Weder Ihre Dateien noch Dateinamen, Zwischenablage-Einträge, OCR-Texte oder Tastatureingaben werden jemals hochgeladen.
- **Transparentes Open-Source-Update-Gateway (3 entkoppelte Low-Entropy-Slots, live in der App einsehbar)**: Um anonyme GitHub-API-`403`-Ratenbegrenzungen zu vermeiden und reale Einsatzumgebungen ohne Geräte-Fingerprinting zu verstehen, nutzen Update-Prüfungen unser Open-Source-Gateway [`api.tools3000.org`](../../infra/update-worker/) mit 3 physisch entkoppelten, abwählbaren `GET`-Anfragen (es werden ausschließlich eindimensionale Ganzzahl-Zähler in D1 gespeichert, null IP/ID):
  ```http
  GET https://api.tools3000.org/v1/latest?v=1.6.4&a=x64&o=w11&l=en&p=setup&d=1&w=1&m=1
  GET https://api.tools3000.org/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1          # once/month, no version/OS/modules
  GET https://api.tools3000.org/v1/mod?f=cap,clp,sch,te&ocr=winml_gpu&idx=500k_2m&c=1     # once/month after 72h, no hardware/version
  ```
  Prüfen Sie Ihre exakten wortwörtlichen Anfragen live oder schalten Sie alle Zähler mit 1 Klick unter **`Einstellungen -> System -> Allgemein -> Datenschutz & Datentransparenz`** aus (sendet nur ein parameterfreies `GET /v1/latest` und 0 Traffic an `/v1/env` oder `/v1/mod`), oder deaktivieren Sie automatische Update-Prüfungen für 100 % null ausgehenden Netzwerkverkehr. Vollständige Feld-für-Feld-Prüfung in **[PRIVACY.md](../PRIVACY.md)**.
- **Standardmäßig leichtgewichtig**: Jedes Modul lässt sich unabhängig umschalten, und der Suchdienst startet strikt erst bei Bedarf (`DEMAND_START`), um den Leerlauf-Speicherbedarf minimal zu halten.
---

## Feedback & Mitwirkung

- **Fehler melden**: Am schnellsten geht es direkt in der App — klicken Sie unten links in der Einstellungs-Seitenleiste auf **`Feedback geben`** (oder **`Einstellungen -> Über -> Feedback geben`**). Sie können Screenshots per `Ctrl + V` einfügen, und Tools3000 schwärzt Benutzernamen, E-Mails, IPs und Tokens lokal, bevor ein Diagnosepaket (mit den letzten 1000 Logzeilen) exportiert oder ein GitHub-Issue vorausgefüllt wird. Alternativ können Sie direkt über die **[Bug-Report-Vorlage](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** einreichen.
- **Ideen teilen**: Schlagen Sie neue Funktionen über **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** vor oder beteiligen Sie sich an den **[GitHub Discussions](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Mitentwickeln**: Pull Requests (menschlich oder KI-gestützt) sind herzlich willkommen — siehe das **[Entwicklerhandbuch](../DEVELOPER.md)** und den **[Paketierungsleitfaden](../../packaging/README.md)**.

---

## Star-Verlauf

<a href="https://www.star-history.com/#yuan278501381/tools3000&Date">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date&theme=dark" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
   <img alt="Tools3000 Star-Verlaufsdiagramm" src="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
 </picture>
</a>

---

## Danksagungen

Tools3000 steht auf den Schultern herausragender Open-Source-Communities und -Projekte:

- **Code Signing**: Kostenloses Code Signing bereitgestellt durch **[SignPath.io](https://signpath.io/)**, Zertifikat von der **[SignPath Foundation](https://signpath.org/)**.
- **Zentrale Open-Source-Bibliotheken**: **[FFmpeg](https://ffmpeg.org/)** (mit `x264`, `libvpx`, `Opus`, `OpenH264`), **[OpenCV](https://opencv.org/)**, **[Slint](https://slint.dev/)**, **[Lua](https://www.lua.org/)** & **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[React](https://react.dev/)**, **[Lucide Icons](https://lucide.dev/)** und **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)** (vollständige Lizenztexte und SBOM liegen jedem Release als `THIRD_PARTY_NOTICES.txt` und `SBOM.spdx.json` bei).
- **Offene KI-Modelle (optionale Downloads bei Bedarf)**: **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** (`PP-OCRv6` / `PP-OCRv4`, Apache-2.0) & **[RapidOCR](https://github.com/RapidAI/RapidOCR)** (Apache-2.0) für 16-sprachige Benutzeroberfläche, lokale 50-Sprachen-Offline-OCR sowie **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** (`andraniksargsyan/migan`, MIT) für optionales intelligentes Inpainting.
- **Open-Source-Inspirationen**: **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)** (MIT) für Interaktionsideen hinter dem frei skalierbaren Zweispalten-Schnellwechsel (`Alt+Tab`).

---

## Dokumentation & Lizenz

- **Entwicklung, Datenschutz & Sicherheit**: Leitfaden für Beiträge in **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)**; Build & Architektur im **[Entwicklerhandbuch](../DEVELOPER.md)**; Datenschutz- & Netzwerktransparenz-Richtlinie in **[PRIVACY.md](../PRIVACY.md)**; Sicherheitsrichtlinie in **[SECURITY.md](../../.github/SECURITY.md)**; Release-Historie unter **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**.
- **Code Signing**: Kostenloses Code Signing bereitgestellt durch **[SignPath.io](https://signpath.io/)**, Zertifikat von der **[SignPath Foundation](https://signpath.org/)**.
- **Zulässige Nutzung**: Die integrierten Funktionen zur Textbearbeitung und Bildbereinigung sind ausschließlich für legitime Dokumentation, Übersetzung und Demo-Datenschutzschwärzung bestimmt — niemals zum Fälschen von Aufzeichnungen, Chats, Kontoauszügen, amtlichen Dokumenten oder zum Entfernen fremder Urheberrechts-Wasserzeichen (siehe **[SECURITY.md](../../.github/SECURITY.md)**).
- **Lizenz**: Veröffentlicht unter der **[GNU GPL v3.0](../../LICENSE)** (mit [Windows / WebView2 Linking Exception](../../LICENSE-EXCEPTION.md)).
- **Unterstützung & Sponsoring**: Tools3000 ist 100 % kostenlos, Open Source unter GPL-3.0, werbefrei und Offline-First. Wenn es dir täglich Zeit spart, kannst du Domain, Infrastruktur und Weiterentwicklung freiwillig auf **[Afdian](https://ifdian.net/a/tools3000)** unterstützen (internationale Karten, PayPal, Alipay & WeChat Pay).
- **Urheberrecht**: `Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors` · [@yuan278501381](https://github.com/yuan278501381)
