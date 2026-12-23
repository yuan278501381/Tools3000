<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Suite di produttività desktop all-in-one leggera e 100% puramente nativa per Windows — costruita in C++20 & Rust (GPUI 0.3 / Slint / Direct2D), zero Electron e zero WebView2**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · [Español](README.es.md)<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · **Italiano** · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#download-e-installazione)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#download-e-installazione)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[Sito ufficiale](https://tools3000.org/?lang=it)** · **[Confronto & Benchmark](https://tools3000.org/compare.html?lang=it)** · **[Scarica ultima versione](#download-e-installazione)** · **[Catalogo completo (28 strumenti & 15 demo)](../FEATURES.md)** · **[Domande frequenti FAQ](#domande-frequenti-faq)** · [Privacy](../PRIVACY.md) · [Guida per sviluppatori](../DEVELOPER.md)

</div>

<br />

Tools3000 unifica **ricerca istantanea su NTFS e condivisioni SMB/NAS/UNC & punti di montaggio per file, app, comandi, segnalibri, ricerca Web e Hub di Avvio Rapido (oltre a IPC Everything per Directory Opus 13, digitazione diretta per cercare in Esplora file, CLI e MCP IA locale), ricerca full-text nei documenti, anteprima QuickLook nativa (Esplora file / DOpus 13 / 360 Desktop), cronologia Appunti persistente con Cestino, To Do nativo con pianificazione IA, Traduttore indipendente multimotore, Flussi di Azione 2.0 e Super Pannello per app (attivazione diretta al rilascio della selezione area e trigger trasparenti `Alt + Trascinamento Sinistro`), Espansore di Testo con caratteri jolly/regex ed esecuzione di script, Gestore Finestre opzionale (SnapZones / Aree di lavoro / Fluent Alt+Tab), Rimappatura Mouse e Tastiera (con gruppi multi-app e `F13–F24`), salto rapido nei dialoghi File (incluso WPS), Sblocco File a zero residenti, Cattura a Scorrimento 2.0 (ritorno indietro e completamento bidirezionale/onnidirezionale) e Banco Collage, annotazione di precisione e pin a 120Hz (con riproduzione GIF e riannotazione sul posto), OCR offline in 50 lingue e traduzione 1:1 sul posto, Studio di registrazione schermo con auto-zoom, gesti globali del mouse/rocker e Angoli Attivi a 8 zone multi-monitor, oltre a un visualizzatore fotografico Picasa indipendente in Rust `<2 MB` opzionale** in un'unica suite nativa coesa per Windows. Sviluppata al 100% nativamente su **C++20 + Rust (GPUI 0.3 / Slint / Direct2D)** con **zero Electron e zero sovraccarico runtime WebView2**, hosting UI Medium-IL a privilegi minimi, isolamento fuori processo contro crash di Shell/COM, recupero automatico da crash per pin e Studio, vera Modalità Portatile senza perdite, interfaccia in 16 lingue (incluso arabo RTL) e pieno supporto `x64` / `ARM64` e Windows Server multi-sessione.

> **Installazione rapida** — Scarica **[Installer `.exe` / Portatile `.zip` (Ultima Release)](https://github.com/yuan278501381/Tools3000/releases/latest)** oppure installa via **Scoop** (manifest `winget install Yy1.Tools3000` incluso in [`packaging/winget/`](../../packaging/winget/)):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Panoramica

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Panoramica delle capacità principali di Tools3000" width="100%" />
</p>

## Punti di forza e demo dal vivo

| Dominio | Capacità puramente native incluse (ogni modulo si attiva/disattiva indipendentemente) |
| :--- | :--- |
| **Ricerca e Anteprima** | `Alt + Space` / `Win + S` ricerca di classe Everything su NTFS + **SMB/NAS/UNC & punti di montaggio**, **IPC Directory Opus 13**, Hub di Avvio Rapido, digitazione per cercare in Esplora file, scansione full-text `content:` Rust SIMD, segnalibri offline con Favicon reali, QuickLook nativo GPUI con `Space` (Esplora file / DOpus 13 / 360 Desktop), salto `Ctrl + G` nei dialoghi File (incl. WPS) e CLI MCP IA locale da 350 KB |
| **Cattura, Pin e Studio** | `F1` annotazione con aggancio intelligente (Frecce affusolate piene e vuote, Gomma intelligente, cornici Beauty Shells a linea sottile/bordo strappato, UI vetro smerigliato), **Cattura a Scorrimento 2.0** (verticale/orizzontale/onnidirezionale con ritorno-completamento + radar viewport) e **Banco Collage**, `F3` pin 120Hz senza bordi/raggruppati (riannotazione sul posto, zoom 1% con `Alt+Rotella`, riproduzione GIF, recupero crash e cestino `Shift+F3`), Studio auto-zoom senza filigrana (MP4 / GIF / WebP) |
| **OCR e Traduzione** | OCR offline locale PP-OCRv6 in 50 lingue (degradazione automatica su GPU lenta, tabelle Markdown/CSV, traduzione in 1 clic nel riquadro testo e Vision OCR multimodale opzionale), traduzione 1:1 pulita sul posto sugli screenshot, più Traduttore GPUI indipendente multimotore (`Alt + Shift + T`: Claude / BYOK / Ollama / Glossario / Anki) |
| **Flussi, Appunti e Input** | **Flussi di Azione 2.0** e **Super Pannello per app** (attivazione immediata al rilascio dell'area, trigger trasparenti `Alt + Trascinamento Sinistro` e sandbox dal vivo), `Alt + V` / `Win + V` appunti Rust da 5.000 voci (Cestino e densità per categoria), To Do nativo (`Alt + Shift + D`, pianificazione IA e sync MS To Do), **Espansore di Testo** (15 macro, caratteri jolly/regex ed esecuzione script), gesti globali mouse/rocker, **Angoli Attivi 8 zone**, **Rimappatura Mouse e Tastiera** (gruppi multi-app e `F13–F24`) |
| **Finestre, Resilienza e Visualizzatore** | Gestore Finestre opzionale Rust + Slint (SnapZones + cambio layout con rotella, Aree di lavoro verificate, Fluent `Alt+Tab` / ``Alt+` `` — 0 RAM se spento), **UI Medium-IL + isolamento Shell/COM fuori processo + vera Modalità Portatile**, Sblocco File a zero residenti, zoom presentatore 2,2x `Doppio Ctrl` e Keycast, Visualizzatore Picasa Rust indipendente `<2 MB` (con stampa nativa) |

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Ricerca istantanea e anteprima QuickLook con barra spaziatrice" width="100%" /><br />
      <sub><b>Ricerca Istantanea &amp; QuickLook Nativo</b> · File, app, segnalibri offline e Ricerca Web</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="OCR offline in 50 lingue e Live Text" width="100%" /><br />
      <sub><b>OCR Offline 50 Lingue &amp; Live Text</b> · Seleziona, annota, tabelle CSV e Vision OCR</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Traduzione 1:1 pulita sul posto degli screenshot" width="100%" /><br />
      <sub><b>Traduzione 1:1 sul Posto &amp; Multimotore</b> · Overlay sicuro per codice + finestra GPUI indipendente</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Registratore schermo e Studio con auto-zoom" width="100%" /><br />
      <sub><b>Registratore Schermo &amp; Studio Auto-Zoom</b> · Zoom elastico sul cursore, MP4, GIF compatta e WebP</sub>
    </td>
  </tr>
</table>

> **Esplora la vetrina completa**: Visualizza **tutte le 15 demo animate dal vivo, i dettagli di tutti i 17 moduli, le scorciatoie predefinite, i percorsi dati locali e la matrice completa di sostituzione delle 28 funzionalità** in **[docs/FEATURES.md](../FEATURES.md)**.

<details>
<summary><b>Riepilogo rapido: 10 utilità classiche sostituite &amp; Confini onesti</b> (Matrice completa di 28 voci in docs/FEATURES.md)</summary>
<br />

| Utilità classica | Coperto da Tools3000 (GPL-3.0) | Quando mantenere lo strumento dedicato |
| :--- | :--- | :--- |
| **Everything** | `Alt+Space` / `Win+S` indicizzazione NTFS MFT/USN + **SMB/NAS/UNC & punti di montaggio**, **IPC Directory Opus 13**, fonetica, `bm:`, `content:` e MCP 350 KB (`DEMAND_START`) | Server LAN HTTP/ETP, elenchi file EFU o pre-indicizzazione EXIF/hash |
| **Ditto / Win+V** | `Alt+V` / `Win+V` cronologia Rust da 5.000 voci, **ripristino da Cestino**, incolla unito, gruppi, densità per categoria e incolla durante rinomina senza perdita di focus | Sincronizzazione LAN P2P Friends o hook ChaiScript |
| **Snipaste / PixPin** | `F1` annotazione (Beauty Shells sottile/strappata), **Cattura a Scorrimento 2.0 (ritorno onnidirezionale)**, **Banco Collage**, `F3` pin 120Hz senza bordi/raggruppati (ri-modifica sul posto, GIF, recupero crash), OCR 50 lingue e traduzione 1:1 | Parità macOS/Linux, OCR verso Word/LaTeX o catene CLI di cattura personalizzate |
| **WGestures / StrokesPlus** | Trascinamento destro, **cattura riquadro del gesto** e gesti rocker a 3 posizioni, bypass 0ms in 33 app CAD/3D, **Angoli Attivi 8 zone**, rotella sul bordo e Lua `t3k.*` | Bordi di attrito multimodali urto/disegno |
| **ShareX / FocuSee** | Registrazione senza filigrana, Keycast e Studio auto-zoom fluido con **recupero crash** (MP4 / GIF / WebP) | 80+ host di caricamento automatico, ritaglio IA webcam PiP/gobbo o link video cloud |
| **Picasa / FastStone** | Visualizzatore indipendente Rust+D2D `<2 MB` opzionale (41 formati, 4K HiDPI, **stampa nativa**, OCR `Ctrl+Shift+O`) | Gestione completa cataloghi album, riconoscimento facciale o fotoritocco RAW in serie |
| **Listary / File Locksmith** | `Ctrl+G` / `Ctrl+Shift+G` salto Apri/Salva, **WPS** e WinRAR, **digitazione per cercare in Esplora file** e Hub di Avvio Rapido; Sblocco File a 0 RAM | Ecosistema completo di plugin esterni Listary o analisi forense handle a livello driver kernel |
| **Espanso / Snippet AHK** | Espansore di Testo visuale GUI (15 macro, **trigger jolly/regex ed esecuzione stdout script**, corrispondenza punteggiatura CJK, salto password manager) | Moduli YAML interattivi o sincronizzazione config multi-OS Linux/macOS |
| **PowerToys (Finestre/Peek)** | SnapZones opzionale Rust+Slint (cambio con rotella), Aree di lavoro verificate, Fluent `Alt+Tab` e GPUI QuickLook (**Esplora file / DOpus 13 / 360 Desktop**) | Strumenti operativi di nicchia PowerToys (MWB, Hosts/Env) o tiling WM stile i3 |
| **AutoHotkey / CapsLock+** | **Rimappatura visuale Mouse e Tastiera** opzionale (**gruppi multi-app**, `F13–F24`, livello `Caps+IJKL`) e **flussi diretti `Alt+Trascina`** (0 hook se spento) | Linguaggi completi di macro programmabili o rimappatura firmware QMK/VIA |

</details>

---

## Benchmark su hardware reale

Un unico microkernel nativo C++20 + Rust contro 8 utilità separate — misurato in **40 esecuzioni hardware isolate su Windows 11** su **3,08 milioni di file NTFS reali** con divulgazione completa di Private WS, Private Commit e GPU VRAM:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

> **Nota sull'architettura puramente nativa v1.7.0**: Le 40 esecuzioni isolate sopra sono conservate fedelmente dal nostro audit hardware **v1.5.7 / v1.6.x** (quando Tools3000 usava ancora un host WebView2 gestito) — non inventiamo mai numeri non misurati. Dalla **v1.7.0**, tutti i runtime WebView2 / Edge sono stati rimossi fisicamente a favore di **Rust GPUI 0.3 + Slint + Direct2D** puramente nativi, eliminando completamente i ~312 MB storici di commit nascosto WebView2 e l'attesa di chiusura di 155 s. Esplora in modo interattivo su **[tools3000.org/compare.html](https://tools3000.org/compare.html?lang=it)** o consulta il **[Report hardware completo su 40 esecuzioni](../BENCHMARK_AND_COMPARISON.md)**.

---

## Download e installazione

- **Scoop (Consigliato — vera modalità portatile con impostazioni salvate in `data/` tra gli aggiornamenti)**:
  ```powershell
  scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
  ```
- **WinGet**: I manifest ufficiali `Yy1.Tools3000` si trovano in [`packaging/winget/`](../../packaging/winget/) (verificati con `winget validate` a ogni release; dopo il merge in `microsoft/winget-pkgs`, esegui `winget install Yy1.Tools3000`).
- **GitHub Releases ([Ultima stabile](https://github.com/yuan278501381/Tools3000/releases/latest))**:
  - `Tools3000-vX.Y.Z-Setup.exe` — Installer standard con scelta componenti, avvio automatico e aggiornamenti fluidi (pulisce automaticamente i vecchi file WebView2).
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — Archivio portatile estrai-e-avvia che salva tutti i dati in `data/`, con aggiornamenti rapidi in-app da `Impostazioni -> Informazioni`.
  - `SHA256SUMS.txt` — Checksum crittografici per ogni artefatto.
  - **Canale Pre-release / Beta**: Le build di test anticipate sono pubblicate come GitHub Pre-releases (`vX.Y.Z-beta.N`) e attivabili a scelta in `Impostazioni -> Informazioni -> Canale aggiornamenti` senza disturbare gli utenti della versione stabile.

> **Requisiti di sistema**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025; supporto sorgente nativo `x64` e `ARM64` (GitHub Releases distribuisce `x64` precompilati; i dispositivi ARM64 possono compilare nativamente tramite la [Guida per sviluppatori](../DEVELOPER.md) o eseguire `x64`). **100% puramente nativo C++20 + Rust (GPUI 0.3 / Slint / Direct2D) — zero Electron e zero runtime WebView2 richiesti.** Include 16 lingue UI (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`, `de-DE`, `fr-FR`, `pl-PL`, `tr-TR`, `vi-VN`, `it-IT`, `id-ID`, `ar-SA`) abbinate automaticamente alla lingua di Windows.

### Verifica di sicurezza e affidabilità

Politica completa di audit in **[SECURITY.md](../../.github/SECURITY.md)**:

1. **Canali ufficiali e SHA-256**: Scarica solo da **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/?lang=it)** o **Scoop**, e verifica tramite `Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256` contro `SHA256SUMS.txt`.
2. **VirusTotal e SPDX SBOM**: Lo SHA-256 di ogni artefatto è ispezionabile pubblicamente su **[VirusTotal](https://www.virustotal.com/)**, e ogni release include `SBOM.spdx.json` e `THIRD_PARTY_NOTICES.txt`.
3. **Politica di firma del codice (SignPath Foundation)**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**. Le release firmate pubblicamente sono compilate in modo trasparente su runner GitHub-hosted Actions ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)); Committers, Reviewers & Approvers: [Yy1 (@yuan278501381)](https://github.com/yuan278501381). Mentre le nuove release accumulano reputazione SmartScreen, verifica `SHA256SUMS.txt` e clicca **Ulteriori informazioni -> Esegui comunque**, oppure compila dai sorgenti.
4. **Politica anti-commenti malevoli**: I manutentori non ti chiederanno **mai** in Issues o Discussions di premere `Win+R` o di eseguire un comando PowerShell esterno (`irm ... | iex`). Qualsiasi commento del genere è spam malware automatizzato — non eseguirlo mai e segnalalo subito.

---

## Domande frequenti (FAQ)

### 1. Con così tante funzioni integrate, non si rallenteranno a vicenda, gonfieranno la RAM o faranno crashare l'intera app insieme?
No. Tools3000 è progettato attorno a **isolamento modulare rigoroso e zero overhead a riposo**:
- **Spento significa costo zero**: Ogni modulo dispone di un interruttore indipendente. I moduli disattivati generano **0 processi, 0 hook e 0 MB di RAM** (ad esempio il Gestore Finestre / `Tools3000_WindowKit.exe` è spento per impostazione predefinita con zero processi finché non lo abiliti).
- **Isolamento processi, contenimento crash e recupero WAL**: I sottosistemi pesanti o ad alto rischio sono disaccoppiati fisicamente dal microkernel `Tools3000.exe` — le superfici UI girano in `Tools3000_GpuiHost.exe` con privilegi minimi Medium-IL (mantenendo il drag-and-drop globale anche se il core è elevato), la gestione finestre in `Tools3000_WindowKit.exe`, l'indicizzazione NTFS/SMB in `Tools3000_Service.exe`, mentre chiamate Shell/COM di terze parti ad alto rischio oltre a OCR / registrazione / codifica girano in worker isolati di breve durata (0 MB a riposo) che non possono mai bloccare o trascinare giù l'app principale. Pin sul desktop e Studio schermo salvano snapshot di recupero da crash così il lavoro sopravvive a chiusure inattese.
- **Puramente nativo senza WebView2, aggiornamenti Ed25519 e rilascio su percorso freddo**: Dalla v1.7.0 c'è zero Electron e zero WebView2; gli aggiornamenti in-app verificano le firme ufficiali Ed25519 del manifest, la modalità portatile resta al 100% senza perdite dentro `data/` e il recupero `trimWorkingSet` su percorso freddo restituisce la memoria fisica inattiva a Windows al termine di attività pesanti.

### 2. Perché Tools3000 consiglia l'esecuzione come Amministratore? Posso usarlo senza privilegi di amministratore?
Sì — la maggior parte delle funzioni quotidiane funziona benissimo con privilegi utente standard. L'elevazione serve solo per due confini di sicurezza specifici di Windows:
1. **Indicizzazione istantanea NTFS MFT / USN**: La lettura diretta della MFT richiede accesso elevato al volume, che Tools3000 già disaccoppia nel servizio Windows **`Tools3000_SearchService`** strettamente su richiesta (`DEMAND_START`) — non parte mai all'avvio di Windows e si avvia solo quando richiami esplicitamente la Ricerca.
2. **Windows UIPI (User Interface Privilege Isolation)**: Windows impedisce ai processi standard di inviare input o intercettare gesti/scorciatoie sopra finestre elevate (come Gestione attività, terminali o IDE amministratore). L'esecuzione elevata consente a gesti mouse, scorciatoie globali, rimappatura tastiera e Sblocco File di funzionare senza interruzioni sopra app elevate. Senza elevazione tutto il resto funziona normalmente tranne le azioni rivolte a finestre elevate.

### 3. Tools3000 modifica la configurazione di sistema di Windows o il Registro? Cosa tocca esattamente?
Tools3000 segue una rigorosa politica non invasiva: **non scrive mai in `C:\Windows\Fonts`, non inietta mai DLL in `explorer.exe` e non modifica Criteri di gruppo né `hosts`**. Lo **ZIP Portatile effettua zero scritture su `HKLM`**.
- **Scritture a runtime solo a livello utente (`HKCU`, tutte opzionali e ripulite automaticamente alla disattivazione)**: avvio automatico opzionale `HKCU\...\Run`, menu contestuali di Esplora file puramente statici per Sblocco File (`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`) e Fissa Immagine da Clic Destro (`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`), oltre ad associazioni/preferenze opzionali del Visualizzatore Picasa.
- **Solo Installer Standard**: registra i metadati standard di disinstallazione Windows, il servizio su richiesta `Tools3000_SearchService` (`DEMAND_START`) e un'Attività Pianificata opzionale di avvio automatico. Disattivare una funzione o disinstallare ripristina e rimuove in modo pulito ogni voce.

### 4. Come eseguire il backup o migrare impostazioni, gesti, liste To Do e cronologia Appunti su un nuovo PC?
Apri **`Impostazioni -> Sistema -> Generale -> Backup e Sincronizzazione`** per usare il formato di backup configurabile unificato **`.t3kpack` v2** (retrocompatibile con i precedenti snapshot `.t3kbak`):
- **Selezione granulare**: Scegli quali moduli includere (configurazione generale, scorciatoie, gesti mouse e script Lua, Espansore di Testo, liste To Do, layout/Aree di lavoro, ecc.) e filtra la cronologia Appunti persistente per **Testo / Colore / Immagine / File**.
- **Destinazioni flessibili e cifratura E2E**: Esporta/importa un singolo file locale `.t3kpack`, sincronizza tramite cartelle cloud locali (OneDrive, Google Drive, Dropbox, iCloud, Nutstore) o collega il tuo spazio **WebDAV** o **compatibile S3** con cifratura locale end-to-end **AES-256-GCM** opzionale. Le credenziali sono sigillate con Windows DPAPI e ogni ripristino salva prima automaticamente uno snapshot locale di sicurezza.

### 5. Quali richieste di rete effettua Tools3000 e può funzionare al 100% offline?
Le capacità principali (ricerca file/contenuti, appunti, To Do, OCR offline, annotazioni, registrazione, gesti, visualizzatore) funzionano **al 100% offline con zero account, zero pubblicità, zero log IP e zero ID/UUID dispositivo**. Null'altro dei tuoi file, appunti, screenshot o tasti digitati viene mai caricato. I controlli aggiornamenti opzionali usano il nostro edge gateway open-source [`api.tools3000.org`](../../infra/update-worker/) con tre contatori interi a bassa entropia fisicamente separati; puoi ispezionare dal vivo le richieste esatte e disattivare i contatori anonimi in un clic dentro **`Impostazioni -> Sistema -> Generale -> Privacy e Trasparenza Dati`**, oppure disattivare i controlli automatici per ottenere il 100% di traffico in uscita pari a zero. Audit completo campo per campo in **[PRIVACY.md](../PRIVACY.md)**.

---

## Feedback, Storia e Crediti Open-Source

<details>
<summary><b>Perché ho creato Tools3000</b> — Sostituire una barra affollata di utilità singole con un'unica suite nativa coesa</summary>
<br />
Dopo dieci anni con Everything saltando tra Snipaste, FastStone, ShareX, Ditto, WGestures, AutoHotkey, PowerToys e Picasa, ero stanco di tray affollate, conflitti tra hook, visualizzatori pieni di pubblicità e pesantezza Electron. Costruito da zero in C++20 + Rust e usato quotidianamente in prima persona, Tools3000 è oggi l'unica utilità di produttività rimasta nella mia area di notifica. Segnalazioni di bug e Pull Request (umane o assistite da IA) sono sempre benvenute.
</details>

- **Feedback e Co-creazione**: Fai clic su **`Invia feedback`** in basso a sinistra nelle Impostazioni per segnalazioni a doppio canale (**GitHub Issue** o **Invio Istantaneo senza Login**) con 10 regole automatiche locali di oscuramento privacy e allegati multi-immagine con `Ctrl+V`, oppure apri un **[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** / **[Discussion](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Supporto e Sponsorizzazione**: Tools3000 è 100% gratuito, open-source GPL-3.0, senza pubblicità e offline-first. Se ti fa risparmiare tempo ogni giorno, puoi contribuire facoltativamente ai costi di domini, infrastruttura e sviluppo IA su **[Afdian](https://ifdian.net/a/tools3000)** (supporta WeChat Pay, Alipay, carte internazionali e PayPal).
- **Ringraziamenti**: Free code signing provided by **[SignPath.io](https://signpath.io/)** / **[SignPath Foundation](https://signpath.org/)**. Realizzato con **[GPUI](https://www.gpui.rs/)**, **[Slint](https://slint.dev/)**, **[FFmpeg](https://ffmpeg.org/)**, **[OpenCV](https://opencv.org/)**, **[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[Lucide Icons](https://lucide.dev/)**, **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**, **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)**, **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** e ispirato da **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)**.
- **Documentazione e Licenza**: **[Tutte le funzioni](../FEATURES.md)** · **[Guida per sviluppatori](../DEVELOPER.md)** · **[Architettura puramente nativa](../ARCHITECTURE_V2_NATIVE.md)** · **[PRIVACY.md](../PRIVACY.md)** · **[SECURITY.md](../../.github/SECURITY.md)** · **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)** · Rilasciato sotto **[GNU GPL v3.0](../../LICENSE)** (con [Eccezione di collegamento di sistema Windows](../../LICENSE-EXCEPTION.md)).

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
