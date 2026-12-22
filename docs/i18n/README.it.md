<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Suite di produttività desktop all-in-one nativa e ultraleggera per Windows**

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

**[Sito ufficiale](https://tools3000.org/?lang=it)** · **[Confronto e benchmark](https://tools3000.org/compare.html?lang=it)** · **[Scarica l'ultima versione](#download-e-installazione)** · [Panoramica](#panoramica) · [Demo dal vivo](#demo-dal-vivo) · [Sicurezza e affidabilità](#verifica-di-sicurezza-e-affidabilità) · [Perché Tools3000](#perché-ho-creato-tools3000) · [Cosa sostituisce](#cosa-sostituisce-tools3000) · [Contribuisci](#feedback-e-co-creazione) · [Guida per sviluppatori](../DEVELOPER.md)

</div>

<br />

Tools3000 riunisce in un'unica applicazione nativa per Windows gli strumenti essenziali di ogni giorno: **ricerca istantanea di file, app, comandi di sistema e segnalibri del browser con Favicon reali (con Live Watch, 3 livelli di RAM e CLI / MCP), ricerca nel contenuto dei documenti, cronologia degli Appunti persistente, Espansore di testo nativo, Gestore finestre nativo (SnapZones, Aree di lavoro e Fluent Alt+Tab), Rimappatura tastiera, ricerca inline nelle finestre di dialogo File, Sblocco file, Cattura a scorrimento, annotazioni di precisione, pin raggruppati sul desktop, interfaccia in 16 lingue, OCR locale offline in 50 lingue e Traduzione sul posto 1:1 opzionale (online o BYOK / Ollama locale), Registrazione schermo con Studio auto-zoom (esportazione MP4, GIF compatta per Discord/Slack/GitHub e WebP animato), Gesti del mouse globali, backup cifrato della configurazione e un visualizzatore fotografico Picasa in Rust**. Le funzionalità principali vengono eseguite al 100% in locale con pieno supporto per cartelle di installazione e nomi utente Windows non inglesi, mantengono il processo host residente intorno a **2–6 MB** (**~7,6 MB** l'intero albero di processi predefinito, con sospensione opzionale a 0 MB del servizio di ricerca inattivo) e supportano sia PC personali (`x64` e `ARM64`) sia desktop Windows Server multiutente simultanei.

> **Installazione rapida** — Scarica **[Installer `.exe` / Portatile `.zip` (Ultima release)](https://github.com/yuan278501381/Tools3000/releases/latest)** oppure installa tramite **Scoop** (PR `winget install Yy1.Tools3000` `#487469` in attesa di merge):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Panoramica

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Panoramica delle quindici funzionalità principali di Tools3000" width="100%" />
</p>

---

## Benchmark su hardware reale

Un unico microkernel nativo C++20 + Rust contro 8 utilità separate — misurato su **40 esecuzioni hardware isolate su Windows 11** con **3,08 milioni di file NTFS reali** e pubblicazione trasparente di Private WS, Private Commit e GPU VRAM:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 utilità separate: benchmark isolato della memoria su macchina reale e cronologia in tempo reale" width="100%" />
</p>

> **Esplora in modo interattivo**: apri **[Confronta tutti gli 11 strumenti e calcola la RAM dello stack (tools3000.org/compare.html)](https://tools3000.org/compare.html?lang=it)**, vai alla **[Matrice di sostituzione e confronto dei picchi attivi su 8 tracce](#cosa-sostituisce-tools3000)** oppure verifica il **[Report hardware completo su 40 esecuzioni](../BENCHMARK_AND_COMPARISON.md)**.

---

## Demo dal vivo

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Ricerca in millisecondi tra file, app, comandi e segnalibri con Favicon reali e anteprima QuickLook con Barra spaziatrice" width="100%" /><br />
      <sub><b>Ricerca istantanea e anteprima QuickLook</b> · Icone native delle app, Favicon reali offline dei segnalibri, Live Watch e anteprima di archivi e font</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="OCR offline in 50 lingue, selezione Live Text e modifica del testo sul posto" width="100%" /><br />
      <sub><b>OCR offline in 50 lingue e Live Text</b> · Rileva localmente EN/CJK/JA/KO/RU/ES/PT in automatico; seleziona, annota o modifica sul posto</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Traduzione sul posto 1:1 degli Screenshot con protezione del codice" width="100%" /><br />
      <sub><b>Traduzione sul posto 1:1 degli Screenshot</b> · Doppio canale gratuito senza configurazione + LLM BYOK, sovrapposizione 1:1 pulita, protezione codice e attivazione in 0 ms</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Registrazione schermo e Studio con auto-zoom" width="100%" /><br />
      <sub><b>Registrazione schermo e Studio auto-zoom</b> · Zoom intelligente che segue il cursore, esportazione MP4, GIF compatta per Discord/Slack/GitHub e WebP animato</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/clipboard_demo.webp" alt="Cronologia Appunti persistente con trascinamento e incolla ordinato con Shift/Ctrl" width="100%" /><br />
      <sub><b>Cronologia Appunti persistente (Alt + V)</b> · Sopravvive ai riavvii, icone a colori delle app, trascinamento universale su browser/CLI e incolla unito ordinato</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/text_expander_demo.webp" alt="Espansore di testo di sistema: espansione istantanea degli snippet, macro dinamiche e zero inquinamento degli Appunti" width="100%" /><br />
      <sub><b>Espansore di testo nativo</b> · Digita <code>;date</code> o <code>;sig</code> ovunque per espandere all'istante con 15 macro dinamiche e protezione per i password manager</sub>
    </td>
  </tr>
</table>

<details>
<summary><b>Mostra altre 9 demo dal vivo</b> — Ricerca inline nelle finestre File, Sblocco file, Cattura a scorrimento, Annotazioni di precisione, Gruppi di pin a 120 Hz, Ricerca full-text nei documenti, Gesti del mouse globali, Gestore finestre nativo e Rimappatura tastiera</summary>
<br />
<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/dialog_enhancer_demo.webp" alt="Assistente finestre di dialogo File con ricerca inline e salto cartelle in stile Listary" width="100%" /><br />
      <sub><b>Assistente finestre di dialogo File</b> · Ricerca cartelle inline in stile Listary nelle finestre Windows e Tools3000 senza sovrascrivere i nomi in Salva con nome</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/file_locksmith_demo.webp" alt="Sblocco file con menu contestuale a zero RAM e pagina dedicata" width="100%" /><br />
      <sub><b>Sblocco file</b> · Menu contestuale a zero RAM, selettore dedicato e rilascio del blocco con un clic</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/scroll_capture_demo.webp" alt="Cattura a scorrimento con anteprima dal vivo e ritaglio senza perdita" width="100%" /><br />
      <sub><b>Cattura a scorrimento</b> · Unione automatica fluida durante lo scorrimento con anteprima laterale dal vivo e ritaglio testa/coda senza perdita</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/capture_markup_demo.webp" alt="Annotazione di precisione degli Screenshot e lente d'ingrandimento tratteggiata" width="100%" /><br />
      <sub><b>Annotazioni di precisione per Screenshot</b> · Aggancio intelligente agli elementi, lente ottica tratteggiata, mosaico privacy e aree predefinite salvate</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/pin_groups_demo.webp" alt="Pin desktop raggruppati con cambio rapido e affiancamento magnetico" width="100%" /><br />
      <sub><b>Pin desktop e gruppi di pin</b> · F3 fissa sempre in primo piano con gruppi per colore, compressione RAM 4K senza perdita e affiancamento in un clic</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/content_search_demo.webp" alt="Ricerca full-text nel contenuto dei documenti con copia della riga in un clic" width="100%" /><br />
      <sub><b>Ricerca nel contenuto dei documenti</b> · Cerca dentro PDF, Word, Excel e codice sorgente con contesto evidenziato</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/mouse_gesture_demo.webp" alt="Gesti del mouse globali e controllo volume con rotella sul bordo dello schermo" width="68%" /><br />
      <sub><b>Gesti del mouse globali</b> · Pausa per annullare attiva di default, cambio finestra per profilo, attivazione immediata e rotella sul bordo</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/window_manager_demo.webp" alt="Suite Gestore finestre nativo: affiancamento SnapZones, acquisizione Aree di lavoro con bordo rosso e Cambio rapido Fluent Alt+Tab" width="100%" /><br />
      <sub><b>Gestore finestre nativo (opzionale)</b> · Affiancamento magnetico 1:1 SnapZones, acquisizione Aree di lavoro con cornice rossa da 4 px e Fluent Alt+Tab / Alt+` (0 VRAM, 0 RAM se disattivato)</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/caps_layer_demo.webp" alt="Rimappatura tastiera unificata per tasti e scorciatoie, avvio CLI silenzioso e navigazione leader con CapsLock" width="100%" /><br />
      <sub><b>Rimappatura tastiera (opzionale)</b> · Rimappatura di tasti e scorciatoie, avvio silenzioso di app/CLI e leader CapsLock + IJKL con profili per app (0 hook se disattivato)</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/picasa_viewer_demo.webp" alt="Visualizzatore fotografico autonomo sotto i 2 MB (remake di Picasa in Rust)" width="100%" /><br />
      <sub><b>Visualizzatore fotografico autonomo &lt;2 MB</b> · Visualizzatore Rust+Direct2D senza dipendenze vs IrfanView/ImageGlass · Nitidezza 4K e 41 formati (RAW/PSD/AVIF/SVG), zero pubblicità</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/presenter_zoom_demo.webp" alt="Zoom interattivo dal vivo con doppio Ctrl, riflettore e overlay tasti nativo Direct2D" width="100%" /><br />
      <sub><b>Zoom presentatore dal vivo e Keycast (doppio Ctrl)</b> · Zoom interattivo fluido 2,2x in cui clic e digitazione continuano a funzionare + riflettore e Keycast D2D sicuro in PowerPoint</sub>
    </td>
  </tr>
</table>
</details>

| Modulo | Esperienza principale |
| :--- | :--- |
| **Ricerca file istantanea** | `Alt + Space` cerca milioni di file in millisecondi insieme alle app desktop/UWP (`app:`), 37 strumenti di sistema (`cmd:env`, ecc.) e segnalibri Chrome/Edge/Brave/Vivaldi (`bm:`/`b:`, mostrando le icone reali dei siti completamente offline); include aggiornamenti **Live Watch**, **3 livelli di RAM** (fino a 0 MB in sospensione), conteggio aperture, schede categoria trascinabili, QuickLook con `Space` (anteprima di Office, PDF, codice, CAD, PSD, 3D, archivi ZIP/7Z/RAR, font TTF/OTF e file multimediali) e un leggero strumento CLI e MCP da 350 KB `tools3000-cli.exe`. |
| **Ricerca nel contenuto dei documenti** | Usa il prefisso `content:` per cercare direttamente dentro Word, Excel, PDF, PowerPoint, CAD e codice sorgente con estratti evidenziati e copia della riga in un clic. |
| **Cronologia Appunti persistente** | Premi `Alt + V` (accessibile anche dal menu dell'area di notifica con interruttore rapido) per una cronologia degli Appunti che sopravvive ai riavvii; mostra icone a colori e nomi leggibili delle app di origine, supporta il trascinamento per incollare su browser moderni, terminali CLI, app senza bordi e IDE AI, incolla unito ordinato ed eliminazione in blocco con `Shift / Ctrl`, testo formattato HTML/RTF, gruppi di raccolte, modifica inline, incolla immediato `Alt + 1..9`, campioni colore, nascondimento in un clic dei pin nelle altre categorie ed esclusione delle app sensibili. |
| **Espansore di testo** | Digita brevi trigger (es. `;date`, `;now`, `;sig`) in qualsiasi app Windows per espandere frasi complete e 15 macro dinamiche (scostamenti data `{{date+Nd}}`, `{{weekday}}` localizzato, `{{uuid}}`, `{{timestamp}}`, `{{user}}`, contenuto degli Appunti e posizionamento cursore `{{cursor}}`); include compatibilità automatica con trigger CJK a larghezza piena/mezza, mantenimento opzionale del delimitatore, anteprima dal vivo, pausa automatica nei gestori password, marcatori di privacy Windows (zero tracce in cronologia / `Win + V`) e zero hook o RAM quando disattivato. |
| **Suite Gestore finestre (opzionale · 0 RAM se spento)** | Motore standalone Rust + Slint Fluent (zero WebView2, zero VRAM GPU; completamente disattivato di default con 0 processi e 0 RAM finché non viene abilitato): **SnapZones** a doppio livello con tela magnetica proporzionale 1:1 e tasti rapidi 0–9, **Aree di lavoro** con acquisizione desktop tramite cornice cremisi da 4 px + collegamenti `.lnk`, **Cambio rapido** liberamente ridimensionabile (`Alt+Tab` e `Alt+`` autonomo) con salto `1–9` e ricerca, oltre a bordi di messa a fuoco/sempre in primo piano senza latenza. |
| **Rimappatura tastiera (opzionale)** | Rimappa singoli tasti o scorciatoie, avvia eseguibili o strumenti CLI in silenzio con argomenti personalizzati, oppure tieni premuto `CapsLock` per frecce ergonomiche sulla riga home (`I/J/K/L`) e modifica rapida — con profili per applicazione, protezioni sicure per il sistema operativo e zero hook quando disattivato. |
| **Assistente finestre di dialogo File** | Aggancia una barra di salto rapido con ricerca cartelle inline in stile Listary direttamente alle finestre di dialogo Windows Apri / Salva con nome / Sfoglia cartella (incluse le finestre di Tools3000), proteggendo rigorosamente i nomi file in Salva con nome dalla sovrascrittura. |
| **Sblocco file** | Scopri quale processo sta bloccando un file ostinato e sbloccalo in sicurezza — tramite clic destro in Esplora file (opzionale `Shift + Clic destro`), clic destro nella Ricerca o dalla pagina dedicata Sblocco file. Consuma zero RAM in background, non tocca i file di sistema e rimuove automaticamente la propria voce dal menu quando disattivato. |
| **Cattura a scorrimento** | Unione continua con scorrimento automatico per pagine web, documenti e chat con anteprima laterale dal vivo, ritaglio testa/coda senza perdita e annotazione sul posto. |
| **Annotazioni di precisione per Screenshot** | `F1` si aggancia direttamente a finestre ed elementi UI con selettore colore al pixel, lente ottica tratteggiata predefinita, 6 stili di freccia, badge numerati autoriparanti, mosaico, cornici di condivisione, azioni finali disaccoppiate di copia/salvataggio automatico, più `Shift + F1` / `R` per riutilizzare aree salvate e recenti. |
| **Pin desktop e gruppi di pin** | `F3` fissa Screenshot o contenuti degli Appunti sempre in primo piano con zoom GPU fluido a 120 Hz, opacità, click-through, gruppi per colore e affiancamento magnetico in un clic; include compressione a freddo senza perdita e scaricamento delle texture GPU così anche decine di pin 4K o a scorrimento restano leggeri, con riconoscimento automatico Live Text configurabile. |
| **OCR offline in 50 lingue e Traduzione sul posto** | OCR locale con rilevamento automatico su 50 lingue (rileva automaticamente latino/CJK/giapponese più pacchetti on-demand per coreano, cirillico, arabo e thailandese — pacchetti linguistici leggeri su richiesta più cambio lingua per immagine dal clic destro); seleziona/copia, evidenzia/sottolinea, modifica sul posto, estrai tabelle e codici QR; più **Traduzione sul posto 1:1 pulita degli Screenshot** (doppio canale gratuito + LLM BYOK) con protezione del codice e attivazione in 0 ms. |
| **Registrazione schermo e Studio auto-zoom** | La Registrazione schermo con overlay dei tasti entra direttamente in Studio — zoom automatico centrato sui clic, sfondi curati, timeline con forma d'onda audio ed esportazione in un clic in **MP4**, **GIF compatta per Discord / Slack / GitHub** e **WebP animato**. |
| **Gesti del mouse globali** | Trascina col tasto destro per cambiare scheda, tornare indietro o chiudere finestre; pausa per annullare attiva di default, cambio finestra intelligente senza avvii duplicati (anche tra profili Chrome), attivazione immediata senza rilasciare il tasto, volume/luminosità con rotella sul bordo dello schermo, easter egg da 8 secondi, bypass automatico per giochi a schermo intero e scripting Lua. |
| **Presentatore, Boost remoto e Feedback** | Overlay nitido dei tasti e riflettore con doppio `Ctrl`; passthrough delle scorciatoie per desktop remoto (`mstsc`, RustDesk, ToDesk) e sblocco con un tasto dei modificatori incastrati; pulsante **Feedback** integrato nella barra laterale con oscuramento locale automatico della privacy prima di esportare la diagnostica. |
| **Visualizzatore fotografico Picasa (ricreato in Rust · opzionale)** | Visualizzatore di immagini leggero in stile Picasa ricreato in Rust + Direct2D (**solo visualizzatore, non l'intera suite Google Picasa**). **Meno di 2 MB in un singolo eseguibile autonomo senza dipendenze**, utilizzabile sia dentro Tools3000 sia in modo completamente indipendente su qualsiasi PC Windows. Deselezionato per impostazione predefinita nell'installer; abilitandolo si associano automaticamente tutti i 41 formati supportati con le classiche icone Polaroid e un gestore formati nativo Direct2D chiaro/scuro. Oltre alle fedeli animazioni di zoom smorzato ancorato al cursore, onda della pellicola, chiusura fluida e presentazione in dissolvenza incrociata, **aggiunge funzioni moderne assenti nell'originale**: nitidezza nativa 4K High-DPI (100%–250%+), rendering VSync a 60–240 Hz, decodifica WebP / AVIF / HEIC / SVG / QOI / DDS / RAW fotografici, scorrimento fotogrammi per GIF/WebP/APNG animati, capovolgimento orizzontale/verticale senza perdita e interfaccia in 16 lingue. |

---

## Download e installazione

### Opzione 1: Gestori di pacchetti (consigliata)

- **Scoop (disponibile ora — viene eseguito in vera modalità portatile con impostazioni salvate in `data/` tra gli aggiornamenti)**:

```powershell
scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000
scoop install tools3000/tools3000
```

- **Winget (manifest ufficiali inclusi)**: i manifest per `Yy1.Tools3000` in [`packaging/winget/`](../../packaging/winget/) vengono generati automaticamente e verificati con `winget validate` a ogni release. Una volta integrati in `microsoft/winget-pkgs`, potrai installare direttamente con `winget install Yy1.Tools3000` (oppure validare in locale con `winget install -m packaging/winget`).

### Opzione 2: Download diretto da GitHub Releases

Scarica l'ultima versione da **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases/latest)**:

- **Installer standard (`Tools3000-vX.Y.Z-Setup.exe`)** — Consigliato per l'uso quotidiano, con componenti opzionali, avvio automatico e aggiornamenti fluidi sul posto.
- **Archivio portatile (`Tools3000-vX.Y.Z-win-x64-portable.zip`)** — Estrai ed esegui mantenendo configurazione e dati nella cartella locale, con supporto agli aggiornamenti rapidi sul posto in `Impostazioni -> Informazioni`.
- **Checksum (`SHA256SUMS.txt`)** — Hash di verifica SHA-256 per ogni artefatto rilasciato.

> **Requisiti di sistema**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025, con supporto nativo di sorgenti e compilazione per `x64` e `ARM64` (GitHub Releases distribuisce attualmente l'installer e i pacchetti portatili precompilati `x64`; i dispositivi ARM64 possono compilare nativamente tramite la [Guida per sviluppatori](../DEVELOPER.md) o eseguire direttamente la build `x64`), con Microsoft Edge WebView2 Runtime integrato. L'interfaccia dell'app supporta nativamente 8 lingue (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`), adottando automaticamente la modalità Segui il sistema per la lingua di visualizzazione di Windows.

### Verifica di sicurezza e affidabilità

Tools3000 è progettato per una trasparenza totale senza scatole nere (dettagli completi in **[SECURITY.md](../../.github/SECURITY.md)**):

1. **Distribuzione ufficiale e verifica SHA-256**: scarica esclusivamente dai canali ufficiali (**[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/?lang=it)** o **Scoop** — evita mirror o cloud drive di terze parti ricompressi) e verifica rispetto a `SHA256SUMS.txt` in PowerShell:
   ```powershell
   Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256
   ```
2. **Ispezione pubblica su VirusTotal**: incolla lo SHA-256 di qualsiasi artefatto su **[VirusTotal](https://www.virustotal.com/)** (o apri i link diretti agli hash nelle note di release) per consultare pubblicamente i risultati di scansione multi-motore.
3. **Politica di firma del codice (SignPath Foundation)**:
   - Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)** (firma del codice gratuita fornita da SignPath.io, certificato emesso da SignPath Foundation).
   - **Provenienza delle build**: le release firmate pubblicamente sono compilate in modo trasparente dal codice sorgente di questo repository su runner GitHub-hosted Actions ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)).
   - **Ruoli del team**:
     - **Committer e revisori**: [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
     - **Approvatori**: [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
   - **Informativa sulla privacy**: consulta **[PRIVACY.md](../PRIVACY.md)** — le funzionalità principali girano rigorosamente in locale con zero dati personali (PII), zero ID dispositivo e zero tracciamento comportamentale; tutte le richieste in uscita opzionali (controlli aggiornamenti, download su richiesta di modelli OCR/traduzione, sincronizzazione opzionale WebDAV/S3) sono pienamente documentate e disattivabili nelle Impostazioni per un funzionamento offline al 100%.
   - *Avviso SmartScreen*: finché il rollout del certificato di produzione SignPath è in completamento o subito dopo una nuova release prima che si accumuli la reputazione SmartScreen, Windows può mostrare "Autore sconosciuto". Verifica `SHA256SUMS.txt` e VirusTotal, poi clicca su **Ulteriori informazioni -> Esegui comunque**, oppure compila dai sorgenti seguendo la **[Guida per sviluppatori](../DEVELOPER.md)**.
4. **SPDX SBOM integrato**: sia l'installer sia l'archivio portatile includono `SBOM.spdx.json` e `THIRD_PARTY_NOTICES.txt` con l'elenco di ogni dipendenza e licenza.

---

## Perché ho creato Tools3000

Sono un utente assiduo di **Everything** da oltre dieci anni. Per gli Screenshot e i pin sul desktop ho rimbalzato tra **Greenshot**, **FastStone Capture**, **ShareX** e **Snipaste** in base alle esigenze di aggancio agli elementi, Cattura a scorrimento, lente d'ingrandimento e OCR offline veloce. Per cronologia Appunti e snippet ho usato **Ditto** e **AutoHotkey**, per i Gesti del mouse sono passato da **WGestures** a **StrokesPlus** e nel frattempo ho provato numerosi programmi di Registrazione schermo — provando seriamente anche Microsoft **PowerToys**, ma mancavano comunque diversi strumenti essenziali di ogni giorno, finendo di nuovo con una fila affollata di app separate in background.

I visualizzatori di immagini erano un'altra frustrazione storica: i programmi gratuiti di terze parti erano sempre più pieni di pop-up pubblicitari o framework pesanti e, dopo che Google ha dismesso **Picasa**, ho provato **FastStone Image Viewer** e persino **Void Image Viewer** (dello stesso autore di Everything) — eppure nessuno risultava fluido e immediato come il classico Picasa sui moderni schermi 4K. Mentre sviluppavo Tools3000, ho deciso di ricreare il leggero Picasa Photo Viewer in Rust + Direct3D 11 (sotto i 2 MB, zero dipendenze esterne, utilizzabile in totale autonomia) colmando i formati moderni (AVIF, HEIC, WebP, SVG, RAW) e il supporto High-DPI che l'originale non aveva mai avuto.

Un giorno ho guardato la fila di icone nella barra di sistema di Windows e ho pensato: **e se tutto questo vivesse in una sola app nativa senza il peso di Electron?** Oltre al disordine nella tray e ai conflitti tra hook globali, piccoli fastidi quotidiani continuavano a ripresentarsi — l'OCR integrato di Windows faticava sugli Screenshot tecnici multilingua e il mio strumento per i gesti lasciava ogni tanto sovrapposizioni bloccate sullo schermo fino al riavvio. Con gli strumenti moderni che rendono praticabili ambiziosi progetti di sistema in solitaria, mi sono rimboccato le maniche e ho costruito **Tools3000** come una suite coesa in C++20 + Rust.

Per essere del tutto trasparente con i nuovi utenti: utilizzo **Tools3000 in prima persona ogni giorno da 4 mesi**, aggiungendo funzioni e correggendo problemi man mano che emergevano. All'inizio tenevo aperte le vecchie app come riserva nel caso qualcosa si rompesse; **oggi la mia barra di sistema è finalmente pulita — Tools3000 è l'unica rimasta in esecuzione.**

Naturalmente le configurazioni Windows reali sono infinite e prima o poi emergeranno nuovi casi limite. Nell'era dell'IA migliorare insieme gli strumenti open source è più facile che mai — che tu voglia **[aprire una issue](https://github.com/yuan278501381/Tools3000/issues)** per segnalare un bug o **co-creare tramite Pull Request**, ogni feedback e contributo è il benvenuto.

---

## Cosa sostituisce Tools3000

Ogni strumento monoscopo eccelle nei flussi di nicchia più approfonditi. Tools3000 è progettato per coprire oltre il 90% delle attività desktop quotidiane dentro **un'unica app nativa coerente, senza pubblicità e open source GPL-3.0**, restando onesto su dove gli strumenti specializzati mantengono un vantaggio:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-workload-3state-en.svg" alt="Tools3000 vs concorrenti: ciclo di vita della memoria in 3 stati sotto carico attivo (T0 -> Picco -> +30s e +60s)" width="100%" />
</p>

> **Esplora in modo interattivo**: apri l'**[Hub di confronto tra 11 app e calcolatore RAM dello stack](https://tools3000.org/compare.html?lang=it)** (supporta metriche doppie Private WS / Commit, sfide 1v1 testa a testa e filtro in un clic per i punti di forza unici dei concorrenti), oppure leggi il **[Report completo dei benchmark hardware e della matrice a 11 app](../BENCHMARK_AND_COMPARISON.md)**.
>
> <details>
> <summary><b>Mostra mappa visiva della copertura su 8 categorie e confini onesti</b></summary>
> <br />
> <img src="https://assets.tools3000.org/images/compare/feature-landscape-en.svg" alt="Mappa delle funzionalità di Tools3000 su 8 categorie e confini onesti" width="100%" />
> </details>

| Utilità classica | Flussi quotidiani coperti da Tools3000 | Quando conviene mantenere lo strumento dedicato |
| :--- | :--- | :--- |
| **Everything** | `Alt + Space` per ricerca istantanea su NTFS per nome file, fonetica, segnalibri browser `bm:` e ricerca full-text nei documenti `content:`, oltre a un CLI / MCP in puro Rust da 350 KB — avviato rigorosamente su richiesta | Quando ti servono server di rete HTTP/ETP, indicizzazione completa delle colonne EXIF/multimediali o vecchi script legati alla sintassi di `es.exe` |
| **Ditto / Appunti Windows `Win + V`** | `Alt + V` cronologia Appunti atomica persistente in puro Rust (sopravvive ai riavvii) con incolla unito ordinato ed eliminazione in blocco `Shift / Ctrl`, testo ricco HTML/RTF, gruppi personalizzati, modifica inline e incolla istantaneo `Alt + 1..9` | Quando hai bisogno di sincronizzazione degli Appunti in tempo reale su LAN tra più PC o roaming cloud degli Appunti |
| **Snipaste / Greenshot / PowerToys Text Extractor** | `F1` cattura area e annotazioni, lente tratteggiata, Cattura a scorrimento, `F3` pin raggruppati a 120 Hz (tetto RAM 4K senza perdita), Traduzione sul posto 1:1 degli Screenshot, interfaccia in 16 lingue e OCR locale offline veloce in 50 lingue con modifica del testo sul posto (per traduzione e oscuramento in demo) | Quando dipendi dall'aggancio ultra-specializzato ai vecchi controlli GUI di Snipaste o da catene CLI personalizzate per gli Screenshot |
| **WGestures / StrokesPlus** | Gesti col tasto destro per schede/indietro/chiudi, attivazione immediata senza rilascio, volume con rotella sul bordo dello schermo, angoli attivi, bypass giochi a schermo intero e scripting Lua | Quando usi gesti combinati con più pulsanti simultanei (es. tieni sinistro + gesto destro), condizioni complesse su regioni delle finestre o anni di macro registrate |
| **ShareX / Screen Studio** | Registrazione schermo, overlay dei tasti, Studio auto-zoom istantaneo (taglio su forma d'onda e auto-zoom cursore), esportazione MP4, GIF compatta per Discord/Slack/GitHub e WebP animato | Quando ti servono flussi di caricamento automatico su oltre 80 cloud/S3/FTP/Webhook o pipeline FFmpeg post-cattura fortemente personalizzate |
| **Picasa Photo Viewer / FastStone / Foto di Windows** | Ricreazione opzionale in Rust sotto i 2 MB senza dipendenze del classico visualizzatore leggero Picasa (funziona anche in modo autonomo), con animazioni fedeli più 4K High-DPI, WebP/AVIF/HEIC/SVG/RAW e capovolgimento senza perdita | Quando ti serve la gestione completa degli album di Google Picasa, il riconoscimento facciale o il fotoritocco RAW in serie dedicato |
| **Listary Dialog Jump / PowerToys File Locksmith** | Ricerca cartelle inline in stile Listary nelle finestre Apri/Salva di Windows e interne (proteggendo i nomi in Salva con nome); Sblocco file a zero RAM dal menu contestuale di Esplora file o pagina integrata | Flussi di azioni launcher personalizzate complete di Listary o analisi forense approfondita degli handle del kernel |
| **Espanso / Beeftext / Snippet AutoHotkey** | Espansore di testo nativo integrato (pronto all'uso, zero hook se spento) con trigger immediati o a delimitatore, macro data/Appunti/cursore, salto automatico nei gestori password, sandbox dal vivo e import/export JSON | Finestre di moduli YAML complessi, output dinamico di comandi shell o sincronizzazione config multipiattaforma Linux/macOS |
| **PowerToys FancyZones & Workspaces / AltTab** | Gestore finestre nativo opzionale Rust + Slint Fluent (0 VRAM, 0 RAM se spento): SnapZones a doppio livello + tela magnetica 1:1, acquisizione Aree di lavoro con cornice rossa e collegamenti desktop, `Alt+Tab` ridimensionabile (`1–9` e ricerca) + `Alt+`` autonomo, e bordi di fissaggio/focus a latenza zero | Altre utilità dell'ecosistema PowerToys oltre alle finestre, o scripting avanzato da tiling WM come GlazeWM / Komorebi |
| **AutoHotkey / SharpKeys / CapsLock+** | Rimappatura tastiera visuale opzionale (rimappatura tasti/scorciatoie, avvio silenzioso programma+argomenti e leader `Caps+IJKL`) con profili per app (0 hook se spento) | Linguaggi completi di macro programmatiche da tastiera o rimappatura firmware QMK/VIA |


<details>
<summary><b>Espandi la matrice dettagliata di sostituzione su 28 funzionalità e i confini onesti (clicca per aprire)</b></summary>
<br />

> Ognuna di queste 28 funzionalità si attiva o disattiva in modo indipendente (spento = 0 processi, 0 hook, 0 RAM). Puoi anche cercare e filtrare in modo interattivo nel **[Banco di prova a 28 funzionalità](https://tools3000.org/compare.html?lang=it#atomic)**.

| Dominio | Funzionalità granulare | Strumenti autonomi comuni | Implementazione in Tools3000 e verdetto onesto (Gratuito & GPL-3.0) |
| :--- | :--- | :--- | :--- |
| Ricerca e anteprima | **1. Ricerca file su disco istantanea** | Everything / Listary | `Alt+Space` ricerca live su 3,08M di file NTFS MFT (190 MB Commit, 0 MB a riposo); mantieni Everything per server LAN HTTP/ETP o dischi non NTFS |
| Ricerca e anteprima | **2. Ricerca full-text nei documenti** | Agent Ransack / Everything 1.5 | `content:` scansione Rust SIMD dentro PDF, Office e codice senza idratazione cloud (Sostituzione diretta) |
| Ricerca e anteprima | **3. Launcher app, segnalibri e comandi** | Flow Launcher / PowerToys Run / Listary | `app:` / `bm:` / `cmd:` app unificate, 37 comandi di sistema e segnalibri Chromium offline con Favicon reali (Sostituzione diretta) |
| Ricerca e anteprima | **4. Salto rapido `Ctrl+G` nelle finestre File** | Listary Pro / QuickSwitch | Salta alle cartelle attive (`Ctrl+G`) o cerca directory inline (`Ctrl+Shift+G`) in Apri/Salva senza sovrascrivere i nomi file (Gratuito vs Paywall) |
| Ricerca e anteprima | **5. Anteprima QuickLook con Barra spaziatrice** | QuickLook / PowerToys Peek | Senza plugin: RAW/PSD/CAD/3D/Font/ZIP/PDF, esce a 14,5 MB (42,8x più snello di Peek); tieni QuickLook per `.qlplugin` o hook DOpus/TC |
| Ricerca e anteprima | **6. Server locale AI MCP e CLI da 350 KB** | `es.exe` / Node.js MCP | Binario Rust senza dipendenze che collega Claude, Cursor e Windsurf a file e testi locali bloccando `.ssh`/`.env` (Opzionale) |
| Cattura e OCR | **7. Cattura di precisione e aree fissate** | ShareX / Greenshot / Snipaste | `F1` aggancio UI intelligente, 8 formati colore, lente tratteggiata, ripetizione `Shift+F1` e preset di aree fissate (Sostituzione diretta) |
| Cattura e OCR | **8. 15 annotazioni vettoriali e cornici estetiche** | Snipaste PRO / ShareX / CleanShot X | 6 stili freccia, passaggi autoriparanti, gomma OpenCV, modifica testo sul posto e cornici Canvas/macOS gratuite (Gratuito vs Paywall) |
| Cattura e OCR | **9. Screenshot lungo a scorrimento** | ShareX / FastStone Capture / Snagit | Unione automatica + manuale, rimozione intestazioni fisse, protezione OOM su disco e taglio testa/coda senza perdita (Sostituzione diretta) |
| Cattura e OCR | **10. Pin desktop 120 Hz e ridimensionamento 8 lati** | Snipaste | `F3` zoom 120 Hz + ridimensionamento su 8 lati/angoli, modalità fantasma click-through, -94% RAM 4K a freddo e Live Text (Sostituzione diretta) |
| Cattura e OCR | **11. 32 colori per gruppi di pin e affiancamento** | Snipaste | Organizza i pin in 32 gruppi cromatici con commutazione rapida dalla barra superiore e affiancamento magnetico in 1 clic (Sostituzione diretta) |
| Cattura e OCR | **12. OCR offline in 50 lingue** | PowerToys Text Extractor / Capture2Text | PP-OCRv6 locale (failover a 3 livelli GPU/CPU) + ricostruzione tabelle gratis; mantieni strumenti dedicati per OCR-to-Word o formule LaTeX |
| Cattura e OCR | **13. Traduzione 1:1 sul posto e rapida `Alt+X`** | DeepL Desktop / Crow Translate | Doppio canale senza chiave + BYOK (OpenAI/DeepSeek/Ollama/DeepL), overlay 1:1 pulito con protezione codice e `Alt+X` senza WebView (Gratuito vs Paywall) |
| Studio e presentatore | **14. Registrazione schermo e GIF/WebP compatti** | ShareX / ScreenToGif / LICEcap | MP4 senza filigrana, GIF compatta per Discord/Slack/GitHub e WebP (esce a 5,1–10,5 MB); affianca ShareX per oltre 80 host di upload automatico |
| Studio e presentatore | **15. Studio schermo con auto-zoom** | FocuSee ($199) / Screen Studio | Inseguimento a molla smorzata criticamente, inclinazione 3D, 49 sfondi, taglio su forma d'onda, SRT offline e 0 MB leak VRAM; tieni FocuSee per ritaglio AI webcam PiP/link ospitati |
| Studio e presentatore | **16. Zoom presentatore dal vivo (`Doppio Ctrl`) e riflettore** | Sysinternals ZoomIt / Find My Mouse | Zoom fluido 2,2x in cui clic e digitazione restano attivi + riflettore e onde clic preservate nelle presentazioni PowerPoint (Sostituzione diretta) |
| Studio e presentatore | **17. OSD Keycast nativo Direct2D** | Keyviz / Carnac | OSD D2D ultraleggero (vs Keyviz 206 MB WebView2), si aggancia automaticamente nell'area di registrazione ed è sicuro per PPT; tieni Keyviz per tasti meccanici 3D |
| Gesti e input | **18. Gesti del mouse globali e rotella sul bordo** | WGestures 2 / StrokesPlus.net | Gesti multi-tasto, pausa per annullare, volume/luminosità con rotella sul bordo e bypass clic destro 0 ms in 33 app CAD/3D (Gratuito vs Paywall) |
| Gesti e input | **19. Scripting Lua per automazione gesti** | StrokesPlus.net / AutoHotkey | Motore completo di scripting Lua locale legato direttamente ai gesti per macro multi-step e flussi CLI — 100% gratis (Gratuito vs Paywall) |
| Gesti e input | **20. Cronologia Appunti persistente (`Alt+V`)** | Ditto / CopyQ / Windows `Win+V` | Persistenza atomica in Rust, sostituzione pulita di `Win+V`, incolla durante rinomina senza perdita di focus, trascinamento e OCR immagini; tieni Ditto per sync LAN P2P |
| Gesti e input | **21. Espansore di testo visuale (15 macro)** | Espanso / Beeftext / TextExpander | GUI visuale (zero YAML), 15 macro dinamiche, sandbox dal vivo e salto gestori password; tieni Espanso per moduli/stdout shell/regex |
| Gesti e input | **22. Rimappatura tastiera e livello CapsLock (opzionale)** | AutoHotkey / PowerToys Keyboard | Rimappatura visuale tasti/scorciatoie, launcher silenzioso CLI/app e leader `Caps+IJKL` con profili per app e 0 hook se spento (Sostituzione diretta) |
| Suite finestre | **23. Affiancamento magnetico SnapZones** | PowerToys FancyZones / AquaSnap | Opzionale Rust+Slint (0 VRAM, 0 RAM spento): SnapZones a doppio livello, uscita a 30,2 MB vs FancyZones 247,1 MB (8,2x più snello) (Sostituzione diretta) |
| Suite finestre | **24. Istantanee Aree di lavoro e hub rapido** | PowerToys Workspaces | Acquisizione consapevole di cartelle e progetti IDE, hub rapido fissabile e collegamenti sul desktop, uscita a 17,0 MB (14,5x più snello) (Sostituzione diretta) |
| Suite finestre | **25. Selettore Fluent `Alt+Tab` e `Alt+``** | AltTab / Window Hopper | Anteprima DWM dal vivo a doppio pannello, ricerca istantanea, salto `1–9`, pieno supporto UWP e `Alt+`` nella stessa app (Sostituzione diretta) |
| Visualizzatore e sistema | **26. Visualizzatore foto autonomo `<2 MB`** | IrfanView / ImageGlass / FastStone / Picasa | Remake Picasa Rust+D2D senza dipendenze usabile in autonomia — nitidezza 4K e 41 formati (RAW/PSD/AVIF/SVG), zero pubblicità (Sostituzione diretta) |
| Visualizzatore e sistema | **27. Sblocco file a zero residenti** | LockHunter / PowerToys File Locksmith | 0 processi inattivi finché non usi il clic destro per ispezionare i processi bloccanti e sbloccare file ostinati in modo pulito (Sostituzione diretta) |
| Visualizzatore e sistema | **28. Sync cloud E2E e protezione tasti remoti** | Account cloud a pagamento / dotfiles | Sync AES-256-GCM senza account per config/Lua (OneDrive/WebDAV/S3) + rilascio in 1 tasto dei modificatori incastrati in desktop remoto |

</details>
---

## Scorciatoie predefinite e percorsi chiave

Tutte le scorciatoie possono essere personalizzate nelle Impostazioni con rilevamento dei conflitti in tempo reale:

| Scorciatoia | Azione |
| :--- | :--- |
| `Alt + Space` | Attiva/disattiva la ricerca istantanea (supporta `app:`, `cmd:`, `bm:`, `content:`; `Space` su un risultato apre l'anteprima istantanea) |
| `Alt + V` | Attiva/disattiva la cronologia degli Appunti persistente (incolla unito ordinato con `Shift / Ctrl` e incolla istantaneo `Alt + 1..9`; disponibile anche dal menu dell'area di notifica) |
| `F1` / `Shift + F1` | Screenshot di area, annotazioni e traduzione in 1 clic (`Shift + F1` ripete l'ultima area; `R` scorre le aree salvate e recenti) |
| `F3` | Fissa l'immagine o il testo dagli Appunti sempre in primo piano |
| Doppio tocco su `Ctrl` | Attiva/disattiva il riflettore sul cursore |
| `Ctrl + Alt + Backspace` | Rilascia i tasti modificatori bloccati nel desktop remoto (oppure doppio tocco su `Ctrl` destro) |

### Dove trovare funzionalità e dati locali

Piena compatibilità con cartelle di installazione e nomi utente Windows contenenti caratteri cinesi, giapponesi, coreani, cirillici o accentati:

| Funzionalità / Risorsa | Voce UI / Percorso installer standard | Percorso archivio portatile |
| :--- | :--- | :--- |
| **Backup su cloud e cartella di sincronizzazione** | `Sistema -> Generale -> Backup cloud e cartella di sincronizzazione` (rilevamento automatico OneDrive/Google Drive/Dropbox/iCloud/Nutstore, WebDAV e S3 con cifratura E2E AES-256-GCM opzionale) | Uguale (credenziali locali protette tramite Windows DPAPI; snapshot di sicurezza pre-ripristino salvato automaticamente) |
| **Pianificazione criteri di memoria** | `Statistiche e Informazioni -> Criteri di memoria` (tabella di sola lettura a 10 regole di sospensione su richiesta, scaricamento per inattività e recupero automatico) | Uguale |
| **Auto-OCR sui pin e gestione aree** | `Produttività -> Cattura e registrazione -> Pin e aree fisse` (interruttore `Riconosci automaticamente il testo al fissaggio` e aree di cattura fissate) | Uguale |
| **Sblocco file** | `Sistema -> Moduli` / `Produttività -> Sblocco file` / `Centro di controllo nell'area di notifica`; anche via clic destro in Esplora file e nella Ricerca | Uguale (solo menu a livello utente, zero RAM in background, ripulito automaticamente alla disattivazione) |
| **Icone ricerca / Live Watch / Livelli RAM** | `Produttività -> Ricerca file` (Stile icone / Live Watch / Memoria del servizio); interruttore Live anche nella barra di stato della Ricerca | Uguale (icone dei segnalibri lette localmente offline, zero rete) |
| **Pacchetti OCR offline in 50 lingue** | `Produttività -> OCR e Traduzione` / clic destro sul pin `Lingua OCR`; `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<app-dir>\data\models\ocr\` |
| **Dati persistenti degli Appunti** | Attivabile dal Centro di controllo nell'area di notifica; `%LOCALAPPDATA%\Tools3000\clipboard\` | `<app-dir>\data\clipboard\` |
| **Configurazione e log diagnostici** | `%LOCALAPPDATA%\Tools3000\config\config.json` e `%LOCALAPPDATA%\Tools3000\logs\tools3000.log` (**Feedback** nella barra laterale oscura automaticamente nomi utente, IP, email e token in locale) | `<app-dir>\data\config\` e `<app-dir>\data\logs\` |
| **CLI e visualizzatore fotografico autonomi** | `C:\Program Files\Tools3000\tools3000-cli.exe` (CLI/MCP) e `Tools3000_Picasa_Viewer.exe` (visualizzatore autonomo) | `<app-dir>\tools3000-cli.exe` e `Tools3000_Picasa_Viewer.exe` |

---

## Privacy e trasparenza di rete

- **Locale prima di tutto, funzioni principali offline**: indicizzazione dei file, ricerca full-text, cronologia Appunti persistente, OCR offline, annotazioni e statistiche di input girano rigorosamente sul tuo computer — anche offline. Le connessioni in uscita avvengono solo per i controlli aggiornamenti configurabili o per funzioni che attivi esplicitamente (traduzione, download su richiesta dei pacchetti OCR, sincronizzazione cloud WebDAV/S3 opzionale).
- **Zero dati personali, nessun tracciamento, nessun account**: nessuna pubblicità, nessuna richiesta di accesso, **nessun log di IP, nessun ID dispositivo o UUID, nessun cookie e nessuna telemetria comportamentale o di clic**. Nessuno dei tuoi file, nomi di file, elementi negli Appunti, testi OCR o sequenze di tasti viene mai caricato.
- **Gateway di aggiornamento open source trasparente (3 slot disaccoppiati a bassa entropia, ispezionabili dal vivo nell'app)**: per evitare i limiti di frequenza `403` dell'API anonima di GitHub comprendendo al contempo gli ambienti reali senza fingerprinting del dispositivo, i controlli aggiornamenti usano il nostro gateway open source [`api.tools3000.org`](../../infra/update-worker/) con 3 richieste `GET` disattivabili e fisicamente disaccoppiate (memorizzando solo contatori interi monodimensionali in D1, zero IP o ID):
  ```http
  GET https://api.tools3000.org/v1/latest?v=1.6.4&a=x64&o=w11&l=en&p=setup&d=1&w=1&m=1
  GET https://api.tools3000.org/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1          # once/month, no version/OS/modules
  GET https://api.tools3000.org/v1/mod?f=cap,clp,sch,te&ocr=winml_gpu&idx=500k_2m&c=1     # once/month after 72h, no hardware/version
  ```
  Ispeziona dal vivo le richieste esatte alla lettera oppure disattiva tutti i contatori in 1 clic in **`Impostazioni -> Sistema -> Generale -> Privacy e trasparenza dei dati`** (invia solo `GET /v1/latest` senza parametri e zero traffico verso `/v1/env` o `/v1/mod`), oppure disabilita il controllo automatico degli aggiornamenti per avere il 100% di traffico in uscita nullo. Verifica campo per campo completa in **[PRIVACY.md](../PRIVACY.md)**.
- **Leggero per impostazione predefinita**: ogni modulo si attiva e disattiva in modo indipendente e il servizio di ricerca si avvia rigorosamente su richiesta (`DEMAND_START`) per mantenere minimo l'impatto a riposo.
---

## Feedback e co-creazione

- **Segnala un bug**: il modo più rapido è direttamente dall'app — clicca su **`Invia feedback`** in basso a sinistra nella barra laterale delle Impostazioni (oppure **`Impostazioni -> Informazioni -> Invia feedback`**). Puoi incollare Screenshot con `Ctrl + V` e Tools3000 oscura localmente nomi utente, email, IP e token prima di esportare il pacchetto diagnostico (con le ultime 1000 righe di log) o precompilare una issue su GitHub. Puoi anche inviare una segnalazione diretta tramite il **[modello Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)**.
- **Proponi idee**: suggerisci nuove funzionalità tramite **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** o partecipa alle **[GitHub Discussions](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Co-crea**: le Pull Request (umane o assistite da IA) sono benvenute — consulta la **[Guida per sviluppatori](../DEVELOPER.md)** e la **[Guida al packaging](../../packaging/README.md)**.

---

## Star History

<a href="https://www.star-history.com/#yuan278501381/tools3000&Date">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date&theme=dark" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
   <img alt="Tools3000 Star History Chart" src="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
 </picture>
</a>

---

## Ringraziamenti

Tools3000 si poggia sulle spalle di straordinarie comunità e progetti open source:

- **Firma del codice**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)** (firma del codice gratuita fornita da SignPath.io, certificato emesso da SignPath Foundation).
- **Librerie open source principali**: **[FFmpeg](https://ffmpeg.org/)** (con `x264`, `libvpx`, `Opus`, `OpenH264`), **[OpenCV](https://opencv.org/)**, **[Slint](https://slint.dev/)**, **[Lua](https://www.lua.org/)** e **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[React](https://react.dev/)**, **[Lucide Icons](https://lucide.dev/)** e **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)** (i testi completi delle licenze e lo SBOM sono inclusi in ogni release come `THIRD_PARTY_NOTICES.txt` e `SBOM.spdx.json`).
- **Modelli IA aperti (download opzionali su richiesta)**: **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** (`PP-OCRv6` / `PP-OCRv4`, Apache-2.0) e **[RapidOCR](https://github.com/RapidAI/RapidOCR)** (Apache-2.0) per l'interfaccia in 16 lingue e l'OCR locale offline in 50 lingue, e **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** (`andraniksargsyan/migan`, MIT) per il riempimento intelligente opzionale.
- **Ispirazioni open source**: **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)** (MIT) per le idee di interazione dietro Cambio rapido ridimensionabile a doppio pannello (`Alt+Tab`).

---

## Documentazione e licenza

- **Sviluppo, privacy e sicurezza**: guida ai contributi in **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)**; compilazione e architettura nella **[Guida per sviluppatori](../DEVELOPER.md)**; informativa sulla privacy e trasparenza di rete in **[PRIVACY.md](../PRIVACY.md)**; politica di sicurezza in **[SECURITY.md](../../.github/SECURITY.md)**; cronologia delle versioni su **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**.
- **Uso accettabile**: le funzioni integrate di modifica del testo e pulizia delle immagini sono destinate esclusivamente a documentazione legittima, traduzione e oscuramento della privacy nelle demo — mai per falsificare ricevute, chat, estratti conto, documenti ufficiali o rimuovere filigrane di copyright di terze parti (vedi **[SECURITY.md](../../.github/SECURITY.md)**).
- **Licenza**: rilasciato sotto licenza **[GNU GPL v3.0](../../LICENSE)** (con [eccezione di collegamento Windows / WebView2](../../LICENSE-EXCEPTION.md)).
- **Supporto e Sponsorizzazione**: Tools3000 è 100% gratuito, open source GPL-3.0, senza pubblicità e offline-first. Se ti fa risparmiare tempo ogni giorno, puoi sostenere volontariamente dominio, infrastruttura e sviluppo continuo su **[Afdian](https://ifdian.net/a/tools3000)** (carte internazionali, PayPal, Alipay e WeChat Pay).
- **Copyright**: `Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors` · [@yuan278501381](https://github.com/yuan278501381)
