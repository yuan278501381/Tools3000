<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Leichtgewichtige, zu 100 % rein native All-in-One-Produktivitätssuite für Windows — entwickelt mit C++20 & Rust (GPUI 0.3 / Slint / Direct2D), ohne Electron und ohne WebView2**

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

**[Offizielle Website](https://tools3000.org/?lang=de)** · **[Vergleich & Benchmarks](https://tools3000.org/compare.html?lang=de)** · **[Neueste Version herunterladen](#download--installation)** · **[Vollständiger Funktionskatalog (28 Tools & 15 Demos)](../FEATURES.md)** · **[Häufige Fragen FAQ](#häufig-gestellte-fragen-faq)** · [Datenschutz](../PRIVACY.md) · [Entwicklerhandbuch](../DEVELOPER.md)

</div>

<br />

Tools3000 vereint **blitzschnelle Suche auf NTFS sowie SMB/NAS/UNC-Freigaben & Bereitstellungspunkten für Dateien, Apps, Befehle, Lesezeichen, Websuche und Schnellstart-Hub (inkl. Directory Opus 13 Everything-IPC, Direkt-Tippsuche im Explorer, CLI & lokalem KI-MCP), Dokument-Volltextsuche, native QuickLook-Vorschau (Explorer / DOpus 13 / 360 Desktop), dauerhaften Zwischenablage-Verlauf mit Papierkorb, natives To Do mit KI-Planung, eigenständigen Multi-Engine-Übersetzer, Aktions-Workflows 2.0 & anwendungsspezifisches Super-Panel (Ein-Schritt-Auslösung beim Loslassen der Bereichsauswahl & transparente `Alt + Links-Ziehen`-Trigger), Texterweiterung mit Platzhaltern/Regex & Skriptausführung, optionalen Fenster-Manager (SnapZones / Arbeitsbereiche / Fluent Alt+Tab), Maus- & Tastatur-Remapper (mit Multi-App-Gruppen & `F13–F24`), Dateidialog-Schnellsprung (inkl. WPS), hintergrundfreien Dateientsperrer, Scroll-Screenshot 2.0 (bidirektionales/omnidirektionales Zurückfahren-und-Auffüllen) & Collagen-Werkbank, präzise Markierungen & 120-Hz-Pins (mit GIF-Wiedergabe & direkter Nachbearbeitung), Offline-OCR für 50 Sprachen & 1:1-Direktübersetzung, Auto-Zoom-Bildschirmstudio, globale Maus-/Wippgesten & 8-Zonen-Multi-Monitor-Hot-Corners sowie einen optionalen `<2 MB` eigenständigen Rust-Picasa-Bildbetrachter** in einer einzigen, in sich geschlossenen nativen Windows-Suite. Zu 100 % nativ gebaut auf **C++20 + Rust (GPUI 0.3 / Slint / Direct2D)** mit **null Electron- und null WebView2-Laufzeit-Overhead**, Medium-IL-UI-Hosting mit minimalen Rechten, prozessübergreifender Shell/COM-Absturzisolierung, automatischer Pin-/Studio-Absturzwiederherstellung, echtem leckfreiem Portable-Modus, 16-sprachiger Oberfläche (inkl. Arabisch RTL) sowie voller Unterstützung für `x64` / `ARM64` und Mehrbenutzer-Windows-Server.

> **Schnellinstallation** — Laden Sie **[Setup `.exe` / Portables `.zip` (Neueste Version)](https://github.com/yuan278501381/Tools3000/releases/latest)** herunter oder installieren Sie über **Scoop** (`winget install Yy1.Tools3000`-Manifest in [`packaging/winget/`](../../packaging/winget/)):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Auf einen Blick

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Tools3000 Übersicht der Kernfunktionen" width="100%" />
</p>

## Kern-Highlights & Live-Demos

| Bereich | Enthaltene rein native Funktionen (jedes Modul unabhängig schaltbar) |
| :--- | :--- |
| **Suche & Vorschau** | `Alt + Space` / `Win + S` Everything-schnelle Suche über NTFS + **SMB/NAS/UNC & Bereitstellungspunkte**, **Directory Opus 13 IPC**, Schnellstart-Hub, Explorer-Tippsuche, `content:` Rust-SIMD-Volltextscan, Offline-Lesezeichen mit echtem Favicon, natives GPUI-QuickLook per `Space` (Explorer / DOpus 13 / 360 Desktop), `Ctrl + G` Dateidialog-Sprung (inkl. WPS) & 350-KB-Lokal-KI-MCP-CLI |
| **Aufnahme, Pins & Studio** | `F1` smarte Markierungen mit Einrasten (Gefüllte & hohle Pfeile, Smarter Radierer, feine/gerissene Beauty Shells, Milchglas-UI), **Scroll-Screenshot 2.0** (vertikal/horizontal/omnidirektional mit Zurück-Auffüllen + Viewport-Radar) & **Collagen-Werkbank**, `F3` rahmenlose/gruppierte 120-Hz-Pins (Nachbearbeitung vor Ort, `Alt+Rad` 1-%-Zoom, GIF-Wiedergabe, Absturzwiederherstellung & Papierkorb `Shift+F3`), wasserzeichenfreies Auto-Zoom-Studio (MP4 / GIF / WebP) |
| **OCR & Übersetzung** | Lokale PP-OCRv6-Offline-OCR für 50 Sprachen (automatisches Herabstufen langsamer GPUs, Tabellen als Markdown/CSV, 1-Klick-Übersetzung im Textbereich & optionale multimodale Vision-OCR), saubere 1:1-Screenshot-Direktübersetzung sowie eigenständiger Multi-Engine-GPUI-Übersetzer (`Alt + Shift + T`: Claude / BYOK / Ollama / Glossar / Anki) |
| **Workflows, Zwischenablage & Eingabe** | **Aktions-Workflows 2.0** & **anwendungsspezifisches Super-Panel** (Ein-Schritt-Auslösung beim Loslassen, transparente `Alt + Links-Ziehen`-Trigger & Live-Sandbox), `Alt + V` / `Win + V` 5.000-Einträge-Rust-Zwischenablage (Papierkorb & Dichte pro Kategorie), natives To Do (`Alt + Shift + D`, KI-Planung & MS-To-Do-Sync), **Texterweiterung** (15 Makros, Platzhalter/Regex & Skriptausführung), globale Maus-/Wippgesten, **8-Zonen-Hot-Corners**, **Maus- & Tastatur-Remapper** (Multi-App-Gruppen & `F13–F24`) |
| **Fenster, Stabilität & Betrachter** | Optionaler Rust + Slint Fenster-Manager (SnapZones + Layoutwechsel per Mausrad, geprüfte Arbeitsbereiche, Fluent `Alt+Tab` / ``Alt+` `` — 0 RAM wenn aus), **Medium-IL-UI + prozessübergreifende Shell/COM-Isolierung + echter Portable-Modus**, hintergrundfreier Dateientsperrer, `Doppel-Ctrl` 2,2x Live-Präsentationszoom & Keycast, `<2 MB` eigenständiger Rust-Picasa-Betrachter (mit nativem Druck) |

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Sofortsuche und Leertasten-QuickLook-Vorschau" width="100%" /><br />
      <sub><b>Sofortsuche &amp; Natives QuickLook</b> · Dateien, Apps, Offline-Lesezeichen &amp; Websuche</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="50-Sprachen-Offline-OCR und Live-Text" width="100%" /><br />
      <sub><b>50-Sprachen-Offline-OCR &amp; Live-Text</b> · Auswählen, kommentieren, Tabellen-CSV &amp; Vision-OCR</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Saubere 1:1-Screenshot-Direktübersetzung" width="100%" /><br />
      <sub><b>1:1-Direkt- &amp; Multi-Engine-Übersetzung</b> · Code-schonendes Overlay + eigenständiges GPUI-Fenster</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Bildschirmrekorder und Auto-Zoom-Studio" width="100%" /><br />
      <sub><b>Bildschirmrekorder &amp; Auto-Zoom-Studio</b> · Feder-Folgezoom, MP4, kompaktes GIF &amp; WebP</sub>
    </td>
  </tr>
</table>

> **Vollständige Übersicht entdecken**: Alle **15 animierten Live-Demos, Details zu allen 17 Modulen, Standard-Tastenkürzel, lokale Datenpfade und die vollständige 28-Funktionen-Ersatzmatrix** finden Sie in **[docs/FEATURES.md](../FEATURES.md)**.

<details>
<summary><b>Kurzübersicht: 10 ersetzte Klassiker &amp; ehrliche Grenzen</b> (Vollständige 28-Punkte-Matrix in docs/FEATURES.md)</summary>
<br />

| Klassisches Tool | Durch Tools3000 abgedeckt (GPL-3.0) | Wann das Spezialtool sinnvoll bleibt |
| :--- | :--- | :--- |
| **Everything** | `Alt+Space` / `Win+S` NTFS MFT/USN + Indizierung für **SMB/NAS/UNC & Bereitstellungspunkte**, **Directory Opus 13 IPC**, Phonetik, `bm:`, `content:` & 350-KB-MCP (`DEMAND_START`) | HTTP/ETP-LAN-Server, EFU-Dateilisten oder EXIF-/Hash-Vorindizierung |
| **Ditto / Win+V** | `Alt+V` / `Win+V` 5.000-Einträge-Rust-Verlauf, **Papierkorb-Wiederherstellung**, Zusammenführen, Gruppen, Dichte pro Kategorie & Umbenennen-Einfügen ohne Fokusverlust | LAN-P2P-Friends-Sync oder ChaiScript-Hooks |
| **Snipaste / PixPin** | `F1` Markierung (feine/gerissene Beauty Shells), **Scroll-Screenshot 2.0 (omnidirektionales Zurück-Auffüllen)**, **Collagen-Werkbank**, `F3` 120-Hz-Pins rahmenlos/gruppiert (Nachbearbeitung vor Ort, GIF, Absturzwiederherstellung), 50-Sprachen-OCR & 1:1-Übersetzung | macOS-/Linux-Parität, OCR-zu-Word/LaTeX oder eigene CLI-Capture-Ketten |
| **WGestures / StrokesPlus** | Rechts-Ziehen, **Bounding-Box-Aufnahme** & 3-Positionen-Wippgesten, 0-ms-Bypass in 33 CAD/3D-Apps, **8-Zonen-Hot-Corners**, Rand-Mausrad & `t3k.*` Lua | Multimodale Anstoß-/Zeichen-Reibungskanten |
| **ShareX / FocuSee** | Wasserzeichenfreie Aufnahme, Keycast & nahtloses Auto-Zoom-Studio mit **Absturzwiederherstellung** (MP4 / GIF / WebP) | 80+ Auto-Upload-Hosts, Webcam-PiP-KI-Freistellung/Teleprompter oder Cloud-Videolinks |
| **Picasa / FastStone** | Optionaler `<2 MB` eigenständiger Rust+D2D-Betrachter (41 Formate, 4K HiDPI, **nativer Druck**, `Ctrl+Shift+O` OCR) | Vollständige Albenkatalog-Verwaltung, Gesichtserkennung oder Stapel-RAW-Bearbeitung |
| **Listary / File Locksmith** | `Ctrl+G` / `Ctrl+Shift+G` Sprung in Öffnen/Speichern-, **WPS**- & WinRAR-Dialogen, **Explorer-Tippsuche** & Schnellstart-Hub; 0-RAM-Dateientsperrer | Komplettes externes Listary-Plugin-Ökosystem oder Kernel-Treiber-Handle-Forensik |
| **Espanso / AHK Snippets** | Visuelle GUI-Texterweiterung (15 Makros, **Platzhalter-/Regex-Trigger & Skript-stdout-Ausführung**, CJK-Zeichensetzung, Passwortmanager-Ausschluss) | Interaktive YAML-Formulare oder plattformübergreifender Linux-/macOS-Konfigurationssync |
| **PowerToys (Fenster/Peek)** | Optionales Rust+Slint SnapZones (Mausrad-Wechsel), geprüfte Arbeitsbereiche, Fluent `Alt+Tab` & GPUI QuickLook (**Explorer / DOpus 13 / 360 Desktop**) | Spezielle PowerToys-Ops-Tools (MWB, Hosts/Env) oder i3-ähnliche Tiling-WMs |
| **AutoHotkey / CapsLock+** | Optionaler visueller **Maus- & Tastatur-Remapper** (**Multi-App-Gruppen**, `F13–F24`, `Caps+IJKL`-Ebene) & **Ein-Schritt-`Alt+Ziehen`-Workflows** (0 Hooks wenn aus) | Vollständige programmierbare Makrosprachen oder QMK/VIA-Firmware-Remapping |

</details>

---

## Praxis-Benchmarks

Ein nativer C++20- + Rust-Mikrokernel gegen 8 einzelne Tools — gemessen in **40 isolierten Windows-11-Hardwareläufen** auf **3,08 Mio. echten NTFS-Dateien** mit vollständiger Offenlegung von Private WS, Private Commit und GPU-VRAM:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

> **Hinweis zur rein nativen v1.7.0-Architektur**: Die 40 isolierten Läufe oben stammen unverändert aus unserem **v1.5.7 / v1.6.x**-Hardware-Audit (als Tools3000 noch einen verwalteten WebView2-Host nutzte) — wir erfinden niemals ungemessene Zahlen. In **v1.7.0** wurden sämtliche WebView2-/Edge-Laufzeiten physisch entfernt und durch rein natives **Rust GPUI 0.3 + Slint + Direct2D** ersetzt, wodurch die früheren ~312 MB versteckter WebView2-Commit-Belegung und 155 s Wartezeit beim Abbau komplett entfallen. Interaktiv erkunden unter **[tools3000.org/compare.html](https://tools3000.org/compare.html?lang=de)** oder im **[vollständigen 40-Läufe-Hardwarebericht](../BENCHMARK_AND_COMPARISON.md)** prüfen.

---

## Download & Installation

- **Scoop (Empfohlen — echter Portable-Modus mit dauerhaften Einstellungen in `data/` über Updates hinweg)**:
  ```powershell
  scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
  ```
- **WinGet**: Offizielle `Yy1.Tools3000`-Manifeste liegen in [`packaging/winget/`](../../packaging/winget/) (bei jedem Release mit `winget validate` geprüft; nach Merge in `microsoft/winget-pkgs` direkt per `winget install Yy1.Tools3000`).
- **GitHub Releases ([Neueste stabile Version](https://github.com/yuan278501381/Tools3000/releases/latest))**:
  - `Tools3000-vX.Y.Z-Setup.exe` — Standard-Installer mit Komponentenauswahl, Autostart und nahtlosen Upgrades (entfernt automatisch alte WebView2-Dateien).
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — Entpacken-und-starten-Archiv, das alle Daten in `data/` speichert, mit In-App-Hot-Updates über `Einstellungen -> Über`.
  - `SHA256SUMS.txt` — Kryptografische Prüfsummen für jedes Artefakt.
  - **Pre-release-/Beta-Kanal**: Frühe Testbuilds erscheinen als GitHub Pre-releases (`vX.Y.Z-beta.N`) und lassen sich in `Einstellungen -> Über -> Update-Kanal` optional zuschalten, ohne Nutzer der stabilen Version zu stören.

> **Systemanforderungen**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025; native Quellcode-Unterstützung für `x64` & `ARM64` (GitHub Releases liefert vorgebautes `x64`; ARM64-Geräte können anhand des [Entwicklerhandbuchs](../DEVELOPER.md) nativ kompilieren oder `x64` ausführen). **100 % rein natives C++20 + Rust (GPUI 0.3 / Slint / Direct2D) — kein Electron und keine WebView2-Laufzeit erforderlich.** Enthält 16 UI-Sprachen (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`, `de-DE`, `fr-FR`, `pl-PL`, `tr-TR`, `vi-VN`, `it-IT`, `id-ID`, `ar-SA`), automatisch passend zur Windows-Sprache.

### Sicherheitsprüfung & Vertrauen

Vollständige Audit-Richtlinie in **[SECURITY.md](../../.github/SECURITY.md)**:

1. **Offizielle Kanäle & SHA-256**: Laden Sie ausschließlich über **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/?lang=de)** oder **Scoop** herunter und prüfen Sie via `Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256` gegen `SHA256SUMS.txt`.
2. **VirusTotal & SPDX SBOM**: Die SHA-256-Summe jedes Artefakts lässt sich öffentlich auf **[VirusTotal](https://www.virustotal.com/)** prüfen; jedes Release enthält `SBOM.spdx.json` und `THIRD_PARTY_NOTICES.txt`.
3. **Code-Signing-Richtlinie (SignPath Foundation)**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**. Öffentlich signierte Releases werden transparent auf GitHub-hosted Actions-Runnern gebaut ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)); Committers, Reviewers & Approvers: [Yy1 (@yuan278501381)](https://github.com/yuan278501381). Solange frische Releases noch SmartScreen-Reputation aufbauen, prüfen Sie `SHA256SUMS.txt` und klicken Sie auf **Weitere Informationen -> Trotzdem ausführen**, oder kompilieren Sie selbst aus den Quellen.
4. **Anti-Malware-Kommentarrichtlinie**: Maintainer werden Sie in Issues oder Discussions **niemals** auffordern, `Win+R` zu drücken oder einen externen PowerShell-Einzeiler (`irm ... | iex`) auszuführen. Jeder solche Kommentar ist automatisierter Malware-Spam — niemals ausführen und sofort melden.

---

## Häufig gestellte Fragen (FAQ)

### 1. Bremsen sich so viele integrierte Funktionen nicht gegenseitig aus, blähen den RAM auf oder lassen die ganze App zusammen abstürzen?
Nein. Tools3000 ist konsequent auf **strikte modulare Isolierung und null Leerlauf-Overhead** ausgelegt:
- **Aus heißt null Kosten**: Jedes Modul hat einen eigenen Schalter. Deaktivierte Module erzeugen **0 Prozesse, 0 Hooks und 0 MB RAM** (der Fenster-Manager / `Tools3000_WindowKit.exe` ist beispielsweise standardmäßig komplett ausgeschaltet, ohne laufende Prozesse bis zur Aktivierung).
- **Prozessisolierung, Absturz-Eindämmung & WAL-Wiederherstellung**: Schwere oder risikoreiche Subsysteme sind physisch vom `Tools3000.exe`-Mikrokernel entkoppelt — UI-Oberflächen laufen mit minimalen Rechten im Medium-IL-Prozess `Tools3000_GpuiHost.exe` (sodass globales Drag-and-Drop auch bei erhöhtem Kern erhalten bleibt), Fensterverwaltung in `Tools3000_WindowKit.exe`, NTFS/SMB-Indizierung in `Tools3000_Service.exe`, und risikoreiche Shell/COM-Aufrufe von Drittanbietern sowie OCR-/Aufnahme-/Codierungsjobs laufen in isolierten kurzlebigen Workern (0 MB im Leerlauf), die die Haupt-App niemals einfrieren oder mitreißen können. Desktop-Pins und Bildschirmstudio sichern Absturz-Wiederherstellungs-Snapshots, sodass Arbeit auch unerwartete Beendigungen überlebt.
- **Rein nativ ohne WebView2, Ed25519-Updates & Cold-Path-Trimming**: Seit v1.7.0 gibt es weder Electron noch WebView2; In-App-Updates prüfen offizielle Ed25519-Manifestsignaturen, der Portable-Modus bleibt zu 100 % leckfrei in `data/`, und die Cold-Path-Rückgewinnung `trimWorkingSet` gibt ungenutzten physischen Speicher nach schweren Aufgaben an Windows zurück.

### 2. Warum empfiehlt Tools3000 die Ausführung als Administrator? Kann ich es auch ohne Admin-Rechte nutzen?
Ja — die meisten Alltagsfunktionen arbeiten problemlos unter normalen Benutzerrechten. Erhöhte Rechte sind nur für zwei konkrete Windows-Sicherheitsgrenzen erforderlich:
1. **Sofortige NTFS-MFT/USN-Indizierung**: Direktes Lesen der MFT erfordert erhöhten Volume-Zugriff, den Tools3000 bereits in den strikt bedarfsgesteuerten (`DEMAND_START`) Windows-Dienst **`Tools3000_SearchService`** ausgelagert hat — er startet niemals beim Windows-Boot, sondern nur bei explizitem Aufruf der Suche.
2. **Windows UIPI (User Interface Privilege Isolation)**: Windows blockiert Standardprozesse beim Senden von Eingaben oder Abfangen von Gesten/Hotkeys über erhöhten Fenstern (etwa Task-Manager, Admin-Terminals oder erhöhte IDEs). Mit Admin-Rechten funktionieren Mausgesten, globale Hotkeys, Tastatur-Remapping und der Dateientsperrer nahtlos auch über erhöhten Apps. Ohne Erhöhung läuft alles Übrige normal, außer Aktionen auf erhöhten Fenstern.

### 3. Verändert Tools3000 meine Windows-Systemkonfiguration oder Registry? Was genau wird berührt?
Tools3000 verfolgt eine strikt nicht-invasive Politik: Es **schreibt niemals nach `C:\Windows\Fonts`, injiziert niemals DLLs in `explorer.exe` und ändert niemals Gruppenrichtlinien oder `hosts`**. Das **Portable-ZIP führt null Schreibvorgänge in `HKLM` aus**.
- **Benutzerbezogene Laufzeit-Einträge (nur `HKCU`, sämtlich optional und beim Deaktivieren automatisch bereinigt)**: optionaler Autostart `HKCU\...\Run`, rein statische Explorer-Kontextmenüs für Dateientsperrer (`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`) und Rechtsklick-Bild-Pin (`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`) sowie optionale Dateizuordnungen/Einstellungen des Picasa-Betrachters.
- **Nur Standard-Installer**: registriert reguläre Windows-Deinstallationsmetadaten, den On-Demand-Dienst `Tools3000_SearchService` (`DEMAND_START`) und optional eine geplante Autostart-Aufgabe. Beim Deaktivieren oder Deinstallieren werden alle Einträge sauber wiederhergestellt bzw. entfernt.

### 4. Wie sichere oder migriere ich alle Einstellungen, Gesten, To-Do-Listen und den Zwischenablage-Verlauf auf einen neuen PC?
Öffnen Sie **`Einstellungen -> System -> Allgemein -> Backup & Synchronisation`** für das einheitliche, konfigurierbare Backup-Format **`.t3kpack` v2** (abwärtskompatibel zu älteren `.t3kbak`-Snapshots):
- **Granulare Auswahl**: Wählen Sie genau die gewünschten Module (allgemeine Konfiguration, Tastenkürzel, Mausgesten & Lua-Skripte, Texterweiterung, To-Do-Listen, Fenster-Layouts/Arbeitsbereiche usw.) und filtern Sie den Zwischenablage-Verlauf gezielt nach **Text / Farbe / Bild / Datei**.
- **Flexible Ziele & E2E-Verschlüsselung**: Exportieren/importieren Sie eine einzelne lokale `.t3kpack`-Datei, synchronisieren Sie über lokale Cloud-Ordner (OneDrive, Google Drive, Dropbox, iCloud, Nutstore) oder verbinden Sie eigenen **WebDAV**- oder **S3-kompatiblen** Speicher mit optionaler lokaler Ende-zu-Ende-Verschlüsselung via **AES-256-GCM**. Zugangsdaten werden mit Windows DPAPI geschützt, und vor jeder Wiederherstellung wird automatisch ein lokaler Sicherheits-Snapshot angelegt.

### 5. Welche Netzwerkanfragen sendet Tools3000, und läuft es zu 100 % offline?
Alle Kernfunktionen (Datei-/Volltextsuche, Zwischenablage, To Do, Offline-OCR, Markierungen, Aufnahme, Gesten, Bildbetrachter) arbeiten **zu 100 % offline ohne Konten, ohne Werbung, ohne IP-Logs und ohne Geräte-IDs/UUIDs**. Weder Ihre Dateien noch Zwischenablage, Screenshots oder Tastatureingaben werden jemals hochgeladen. Optionale Update-Prüfungen nutzen unser quelloffenes Edge-Gateway [`api.tools3000.org`](../../infra/update-worker/) mit drei physisch entkoppelten Ganzzahl-Zählerslots niedriger Entropie; unter **`Einstellungen -> System -> Allgemein -> Datenschutz & Datentransparenz`** können Sie Ihre exakten Anfragen live einsehen und anonyme Zähler mit einem Klick abschalten oder automatische Update-Prüfungen für 100 % null ausgehenden Datenverkehr deaktivieren. Vollständiges Feld-für-Feld-Audit in **[PRIVACY.md](../PRIVACY.md)**.

---

## Feedback, Hintergrund & Open-Source-Dank

<details>
<summary><b>Warum ich Tools3000 entwickelt habe</b> — Eine überladene Taskleiste voller Einzeltools durch eine geschlossene native Suite ersetzen</summary>
<br />
Nach zehn Jahren mit Everything und ständigem Wechsel zwischen Snipaste, FastStone, ShareX, Ditto, WGestures, AutoHotkey, PowerToys und Picasa hatte ich genug von vollgestopftem Infobereich, Hook-Konflikten, Werbe-Viewern und Electron-Ballast. Von Grund auf in C++20 + Rust entwickelt und täglich selbst im Produktiveinsatz genutzt, ist Tools3000 heute das einzige Produktivitätstool, das in meinem Infobereich übrig ist. Fehlerberichte und Pull Requests (menschlich oder KI-unterstützt) sind jederzeit herzlich willkommen.
</details>

- **Feedback & Mitwirkung**: Klicken Sie unten links in den Einstellungen auf **`Feedback senden`** für eine Dual-Channel-Meldung (**GitHub Issue** oder **Sofortmeldung ohne Login**) mit 10 lokalen Regeln zur automatischen Privatsphäre-Schwärzung und `Ctrl+V`-Mehrfachbildanhängen, oder eröffnen Sie direkt **[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** / **[Discussion](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Unterstützung & Sponsoring**: Tools3000 ist zu 100 % kostenlos, GPL-3.0-Open-Source, werbefrei und Offline-First. Wenn es Ihnen täglich Zeit spart, können Sie optional Domains, Infrastruktur und KI-Entwicklungskosten auf **[Afdian](https://ifdian.net/a/tools3000)** unterstützen (WeChat Pay, Alipay, internationale Karten & PayPal).
- **Danksagung**: Free code signing provided by **[SignPath.io](https://signpath.io/)** / **[SignPath Foundation](https://signpath.org/)**. Entwickelt mit **[GPUI](https://www.gpui.rs/)**, **[Slint](https://slint.dev/)**, **[FFmpeg](https://ffmpeg.org/)**, **[OpenCV](https://opencv.org/)**, **[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[Lucide Icons](https://lucide.dev/)**, **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**, **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)**, **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** und inspiriert von **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)**.
- **Dokumentation & Lizenz**: **[Alle Funktionen](../FEATURES.md)** · **[Entwicklerhandbuch](../DEVELOPER.md)** · **[Rein native Architektur](../ARCHITECTURE_V2_NATIVE.md)** · **[PRIVACY.md](../PRIVACY.md)** · **[SECURITY.md](../../.github/SECURITY.md)** · **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)** · Veröffentlicht unter **[GNU GPL v3.0](../../LICENSE)** (mit [Windows-System-Link-Ausnahme](../../LICENSE-EXCEPTION.md)).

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
