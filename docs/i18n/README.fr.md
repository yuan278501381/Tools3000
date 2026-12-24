<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Suite de productivité bureautique tout-en-un, légère et 100 % purement native pour Windows — bâtie en C++20 & Rust (GPUI 0.3 / Slint / Direct2D), zéro Electron et zéro WebView2**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · [Español](README.es.md)<br />
[Deutsch](README.de.md) · **Français** · [Polski](README.pl.md) · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#téléchargement-et-installation)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#téléchargement-et-installation)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[Site officiel](https://tools3000.org/?lang=fr)** · **[Comparatif & Benchmarks](https://tools3000.org/compare.html?lang=en)** · **[Télécharger la dernière version](#téléchargement-et-installation)** · **[Catalogue complet (28 outils & 15 démos)](../FEATURES.md)** · **[Questions fréquentes FAQ](#foire-aux-questions-faq)** · [Confidentialité](../PRIVACY.md) · [Guide du développeur](../DEVELOPER.md)

</div>

<br />

Tools3000 réunit **recherche instantanée sur NTFS et partages SMB/NAS/UNC & points de montage pour fichiers, applications, commandes, favoris, recherche Web et Hub de Lancement Rapide (avec IPC Everything pour Directory Opus 13, frappe directe pour rechercher dans l'Explorateur, CLI et MCP IA local), recherche plein texte dans les documents, aperçu QuickLook natif (Explorateur / DOpus 13 / 360 Desktop), historique persistant du presse-papiers avec Corbeille, liste de tâches To Do native avec planification IA, Traducteur autonome multi-moteurs, Flux d'Actions 2.0 et Super Panneau par application (déclenchement immédiat au relâchement de zone et déclencheurs transparents `Alt + Glisser Gauche`), Expanseur de Texte avec jokers/regex et exécution de scripts, Gestionnaire de fenêtres optionnel (SnapZones / Espaces de travail / Alt+Tab Fluent), Remappeur Souris et Clavier (avec groupes multi-applications et `F13–F24`), saut rapide dans les boîtes de dialogue Fichier (y compris WPS), Déverrouilleur de fichiers sans processus résident, Capture Défilante 2.0 (retour arrière et complétion bidirectionnelle/omnidirectionnelle) et Atelier Collage, annotation de précision et épingles 120 Hz (lecture GIF et ré-annotation sur place), OCR hors ligne en 50 langues et traduction 1:1 sur place, Studio d'enregistrement d'écran à zoom automatique, gestes globaux souris/bascules et Coins Actifs à 8 zones multi-écrans, ainsi qu'une visionneuse photo Picasa autonome en Rust `<2 Mo` optionnelle** dans une seule suite native cohérente pour Windows. Construit 100 % nativement sur **C++20 + Rust (GPUI 0.3 / Slint / Direct2D)** avec **zéro Electron et zéro surcharge WebView2**, hébergement d'interface Medium-IL à privilèges minimaux, isolation hors processus contre les plantages Shell/COM, récupération automatique après plantage des épingles et du Studio, véritable Mode Portable zéro fuite, interface en 16 langues (dont l'arabe RTL) et prise en charge complète `x64` / `ARM64` et Windows Server multi-session.

> **Installation rapide** — Téléchargez **[Installateur `.exe` / Portable `.zip` (Dernière version)](https://github.com/yuan278501381/Tools3000/releases/latest)** ou installez via **Scoop** (manifeste `winget install Yy1.Tools3000` inclus dans [`packaging/winget/`](../../packaging/winget/)) :
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Aperçu rapide

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Aperçu des capacités principales de Tools3000" width="100%" />
</p>

## Points forts et démonstrations en direct

| Domaine | Capacités purement natives incluses (chaque module s'active indépendamment) |
| :--- | :--- |
| **Recherche et aperçu** | `Alt + Space` / `Win + S` recherche niveau Everything sur NTFS + **SMB/NAS/UNC & points de montage**, **IPC Directory Opus 13**, Hub de Lancement Rapide, recherche à la frappe dans l'Explorateur, analyse plein texte `content:` Rust SIMD, favoris hors ligne avec vrais Favicons, QuickLook natif GPUI via `Space` (Explorateur / DOpus 13 / 360 Desktop), saut `Ctrl + G` dans les boîtes Fichier (incl. WPS) et CLI MCP IA local de 350 Ko |
| **Capture, épingles et Studio** | `F1` annotation à aimantation intelligente (Flèches pleines et creuses, Gomme intelligente, cadres Beauty Shells trait fin/bord déchiré, UI verre dépoli), **Capture Défilante 2.0** (verticale/horizontale/omnidirectionnelle avec retour arrière + radar de vue) et **Atelier Collage**, `F3` épingles 120 Hz sans bordure/groupées (ré-annotation sur place, zoom 1 % `Alt+Molette`, lecture GIF, récupération après plantage et corbeille `Shift+F3`), Studio auto-zoom sans filigrane (MP4 / GIF / WebP) |
| **OCR et traduction** | OCR hors ligne local PP-OCRv6 en 50 langues (rétrogradation automatique sur GPU lent, tableaux Markdown/CSV, traduction en 1 clic dans le volet texte et OCR Vision multimodal optionnel), traduction 1:1 propre sur place sur capture, plus Traducteur GPUI autonome multi-moteurs (`Alt + Shift + T` : Claude / BYOK / Ollama / Glossaire / Anki) |
| **Flux, presse-papiers et saisie** | **Flux d'Actions 2.0** et **Super Panneau par application** (déclenchement au relâchement de zone, déclencheurs transparents `Alt + Glisser Gauche` et bac à sable en direct), `Alt + V` / `Win + V` presse-papiers Rust de 5 000 éléments (Corbeille et densité par catégorie), To Do natif (`Alt + Shift + D`, planification IA et sync MS To Do), **Expanseur de Texte** (15 macros, jokers/regex et exécution de scripts), gestes globaux souris/bascules, **Coins Actifs 8 zones**, **Remappeur Souris et Clavier** (groupes multi-applications et `F13–F24`) |
| **Fenêtres, résilience et visionneuse** | Gestionnaire de fenêtres optionnel Rust + Slint (SnapZones + changement de grille à la molette, Espaces de travail vérifiés, Fluent `Alt+Tab` / ``Alt+` `` — 0 RAM désactivé), **UI Medium-IL + isolation Shell/COM hors processus + véritable Mode Portable**, Déverrouilleur sans processus résident, zoom présentateur 2,2x `Double Ctrl` et Keycast, Visionneuse Picasa Rust autonome `<2 Mo` (avec impression native) |

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Recherche instantanée et aperçu QuickLook par barre Espace" width="100%" /><br />
      <sub><b>Recherche instantanée et QuickLook natif</b> · Fichiers, applications, favoris hors ligne et recherche Web</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="OCR hors ligne en 50 langues et Live Text" width="100%" /><br />
      <sub><b>OCR hors ligne 50 langues et Live Text</b> · Sélection, annotation, tableaux CSV et OCR Vision</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Traduction 1:1 propre sur place des captures d'écran" width="100%" /><br />
      <sub><b>Traduction 1:1 sur place et multi-moteurs</b> · Surcouche respectant le code + fenêtre GPUI autonome</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Enregistreur d'écran et Studio à zoom automatique" width="100%" /><br />
      <sub><b>Enregistreur d'écran et Studio auto-zoom</b> · Zoom fluide à ressort, MP4, GIF compact et WebP</sub>
    </td>
  </tr>
</table>

> **Explorer la vitrine complète** : Consultez **les 15 démos animées en direct, le détail des 17 modules, les raccourcis par défaut, les chemins de données locales et la matrice granulaire complète des 28 fonctionnalités** dans **[docs/FEATURES.md](../FEATURES.md)**.

<details>
<summary><b>Résumé rapide : 10 utilitaires classiques remplacés et limites honnêtes</b> (Matrice complète de 28 éléments dans docs/FEATURES.md)</summary>
<br />

| Utilitaire classique | Couvert par Tools3000 (GPL-3.0) | Quand conserver l'outil dédié |
| :--- | :--- | :--- |
| **Everything** | `Alt+Space` / `Win+S` indexation NTFS MFT/USN + **SMB/NAS/UNC & points de montage**, **IPC Directory Opus 13**, phonétique, `bm:`, `content:` et MCP 350 Ko (`DEMAND_START`) | Serveur LAN HTTP/ETP, listes EFU ou pré-indexation EXIF/hash |
| **Ditto / Win+V** | `Alt+V` / `Win+V` historique Rust de 5 000 éléments, **restauration via Corbeille**, collage fusionné, groupes, densité par catégorie et collage lors du renommage sans perte de focus | Synchronisation LAN P2P Friends ou hooks ChaiScript |
| **Snipaste / PixPin** | `F1` annotation (Beauty Shells trait fin/déchiré), **Capture Défilante 2.0 (retour omnidirectionnel)**, **Atelier Collage**, `F3` épingles 120 Hz sans bordure/groupées (ré-édition sur place, GIF, récupération après plantage), OCR 50 langues et traduction 1:1 | Parité macOS/Linux, OCR vers Word/LaTeX ou chaînes CLI de capture sur mesure |
| **WGestures / StrokesPlus** | Glisser droit, **capture par cadre englobant** et gestes bascule à 3 positions, contournement 0 ms dans 33 apps CAD/3D, **Coins Actifs 8 zones**, molette de bord et Lua `t3k.*` | Bords de friction multimodaux heurt/tracé |
| **ShareX / FocuSee** | Enregistrement sans filigrane, Keycast et Studio auto-zoom fluide avec **récupération après plantage** (MP4 / GIF / WebP) | 80+ hébergeurs d'envoi auto, détourage webcam IA PiP/téléprompteur ou liens vidéo cloud |
| **Picasa / FastStone** | Visionneuse autonome Rust+D2D `<2 Mo` optionnelle (41 formats, 4K HiDPI, **impression native**, OCR `Ctrl+Shift+O`) | Gestion complète de catalogue d'albums, reconnaissance faciale ou traitement RAW par lots |
| **Listary / File Locksmith** | `Ctrl+G` / `Ctrl+Shift+G` saut dans Ouvrir/Enregistrer, **WPS** et WinRAR, **recherche à la frappe dans l'Explorateur** et Hub de Lancement Rapide ; Déverrouilleur à 0 RAM | Écosystème complet de plugins externes Listary ou analyse forensique de handles en pilote noyau |
| **Espanso / Snippets AHK** | Expanseur de Texte visuel GUI (15 macros, **déclencheurs jokers/regex et exécution stdout de scripts**, ponctuation CJK, pause gestionnaires de mots de passe) | Formulaires YAML interactifs ou synchronisation multi-OS Linux/macOS |
| **PowerToys (Fenêtres/Peek)** | SnapZones optionnel Rust+Slint (changement à la molette), Espaces de travail vérifiés, Fluent `Alt+Tab` et GPUI QuickLook (**Explorateur / DOpus 13 / 360 Desktop**) | Outils d'exploitation de niche PowerToys (MWB, Hosts/Env) ou gestionnaires tiling façon i3 |
| **AutoHotkey / CapsLock+** | **Remappeur visuel Souris et Clavier** optionnel (**groupes multi-applications**, `F13–F24`, couche `Caps+IJKL`) et **flux directs `Alt+Glisser`** (0 hook désactivé) | Langages complets de macros programmables ou remappage firmware QMK/VIA |

</details>

---

## Benchmarks en conditions réelles

Un micronoyau natif C++20 + Rust face à 8 utilitaires séparés — mesuré sur **40 exécutions matérielles isolées sous Windows 11** sur **3,08 millions de fichiers NTFS réels** avec publication intégrale de Private WS, Private Commit et VRAM GPU :

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

> **Note sur l'architecture purement native v1.7.0** : Les 40 mesures isolées ci-dessus sont conservées à l'identique de notre audit matériel **v1.5.7 / v1.6.x** (lorsque Tools3000 employait encore un hôte WebView2 géré) — nous n'inventons jamais de chiffres non mesurés. Depuis la **v1.7.0**, tous les runtimes WebView2 / Edge ont été physiquement retirés au profit d'un socle purement natif **Rust GPUI 0.3 + Slint + Direct2D**, éliminant complètement les ~312 Mo historiques de commit WebView2 caché et les 155 s d'attente de déchargement. Explorez interactivement sur **[tools3000.org/compare.html](https://tools3000.org/compare.html?lang=en)** ou consultez le **[Rapport matériel complet des 40 mesures](../BENCHMARK_AND_COMPARISON.md)**.

---

## Téléchargement et installation

- **Scoop (Recommandé — véritable mode portable avec paramètres préservés dans `data/` lors des mises à jour)** :
  ```powershell
  scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
  ```
- **WinGet** : Les manifestes officiels `Yy1.Tools3000` se trouvent dans [`packaging/winget/`](../../packaging/winget/) (validés par `winget validate` à chaque version ; une fois fusionnés dans `microsoft/winget-pkgs`, exécutez `winget install Yy1.Tools3000`).
- **GitHub Releases ([Dernière version stable](https://github.com/yuan278501381/Tools3000/releases/latest))** :
  - `Tools3000-vX.Y.Z-Setup.exe` — Installateur standard avec sélection des composants, démarrage automatique et mises à jour fluides (nettoie automatiquement les anciens fichiers WebView2).
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — Archive portable prête à l'emploi stockant toutes ses données dans `data/`, avec mises à jour à chaud depuis `Paramètres -> À propos`.
  - `SHA256SUMS.txt` — Empreintes cryptographiques de contrôle pour chaque artefact.
  - **Canal Pre-release / Bêta** : Les versions de test anticipées sont publiées en tant que GitHub Pre-releases (`vX.Y.Z-beta.N`) et activables à la demande dans `Paramètres -> À propos -> Canal de mise à jour` sans perturber la branche stable.

> **Configuration requise** : Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025 ; prise en charge native du code source `x64` et `ARM64` (GitHub Releases fournit les binaires `x64` précompilés ; les appareils ARM64 peuvent compiler nativement via le [Guide du développeur](../DEVELOPER.md) ou exécuter `x64`). **100 % purement natif C++20 + Rust (GPUI 0.3 / Slint / Direct2D) — zéro Electron et zéro runtime WebView2 requis.** Fourni avec 16 langues d'interface (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`, `de-DE`, `fr-FR`, `pl-PL`, `tr-TR`, `vi-VN`, `it-IT`, `id-ID`, `ar-SA`) s'alignant automatiquement sur votre langue Windows.

### Vérification de sécurité et confiance

Politique d'audit complète dans **[SECURITY.md](../../.github/SECURITY.md)** :

1. **Canaux officiels et SHA-256** : Téléchargez exclusivement depuis **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/?lang=fr)** ou **Scoop**, et vérifiez via `Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256` face à `SHA256SUMS.txt`.
2. **VirusTotal et SPDX SBOM** : Le SHA-256 de chaque artefact est vérifiable publiquement sur **[VirusTotal](https://www.virustotal.com/)**, et chaque version inclut `SBOM.spdx.json` et `THIRD_PARTY_NOTICES.txt`.
3. **Politique de signature de code (SignPath Foundation)** : Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**. Les versions signées publiquement sont compilées de façon transparente sur des runners GitHub-hosted Actions ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)) ; Committers, Reviewers & Approvers : [Yy1 (@yuan278501381)](https://github.com/yuan278501381). Tant qu'une nouvelle version bâtit sa réputation SmartScreen, vérifiez `SHA256SUMS.txt` puis cliquez sur **Informations complémentaires -> Exécuter quand même**, ou compilez depuis les sources.
4. **Politique anti-commentaires malveillants** : Les mainteneurs ne vous demanderont **jamais** dans les Issues ou Discussions d'appuyer sur `Win+R` ou d'exécuter une ligne de commande PowerShell externe (`irm ... | iex`). Un tel commentaire est un spam malveillant automatisé — ne l'exécutez jamais et signalez-le immédiatement.

---

## Foire aux questions (FAQ)

### 1. Avec autant de fonctionnalités intégrées, ne vont-elles pas se ralentir mutuellement, gonfler la RAM ou faire planter toute l'application d'un coup ?
Non. Tools3000 repose sur **une isolation modulaire stricte et une surcharge nulle au repos** :
- **Désactivé signifie coût nul** : Chaque module dispose d'un interrupteur indépendant. Les modules désactivés consomment **0 processus, 0 hook et 0 Mo de RAM** (par exemple, le Gestionnaire de fenêtres / `Tools3000_WindowKit.exe` est totalement désactivé par défaut avec zéro processus jusqu'à activation).
- **Isolation de processus, confinement des plantages et récupération WAL** : Les sous-systèmes lourds ou à risque sont physiquement découplés du micronoyau `Tools3000.exe` — l'interface tourne dans `Tools3000_GpuiHost.exe` à privilèges minimaux Medium-IL (préservant le glisser-déposer global même si le noyau tourne en mode élevé), la gestion de fenêtres dans `Tools3000_WindowKit.exe`, l'indexation NTFS/SMB dans `Tools3000_Service.exe`, et les appels Shell/COM tiers à haut risque ainsi que l'OCR / l'enregistrement / l'encodage s'exécutent dans des workers éphémères isolés (0 Mo au repos) qui ne peuvent jamais figer ni faire tomber l'application centrale. Les épingles de bureau et le Studio persistent des instantanés de récupération pour préserver votre travail en cas d'arrêt inattendu.
- **Purement natif sans WebView2, mises à jour Ed25519 et libération en chemin froid** : Depuis la v1.7.0, il y a zéro Electron et zéro WebView2 ; les mises à jour intégrées vérifient les signatures de manifeste officielles Ed25519, le mode portable reste 100 % sans fuite dans `data/` et le mécanisme `trimWorkingSet` en chemin froid restitue la mémoire physique inutilisée à Windows après chaque tâche lourde.

### 2. Pourquoi Tools3000 recommande-t-il l'exécution en Administrateur ? Puis-je l'utiliser sans droits administrateur ?
Oui — la plupart des fonctions quotidiennes marchent très bien sous compte utilisateur standard. L'élévation ne concerne que deux frontières de sécurité Windows précises :
1. **Indexation instantanée NTFS MFT / USN** : La lecture directe de la MFT requiert un accès élevé au volume, que Tools3000 découple déjà dans le service Windows **`Tools3000_SearchService`** strictement à la demande (`DEMAND_START`) — il ne démarre jamais au démarrage de Windows et ne se lance que lorsque vous ouvrez explicitement la Recherche.
2. **Windows UIPI (User Interface Privilege Isolation)** : Windows empêche les processus standard d'envoyer des entrées ou d'intercepter gestes/raccourcis au-dessus de fenêtres élevées (Gestionnaire des tâches, terminaux ou IDE élevés). L'exécution élevée permet aux gestes souris, raccourcis globaux, remappage clavier et Déverrouilleur de fichiers de fonctionner sans friction sur ces fenêtres. Sans élévation, tout le reste fonctionne normalement sauf les actions ciblant des fenêtres élevées.

### 3. Tools3000 modifie-t-il ma configuration système Windows ou le Registre ? Que touche-t-il exactement ?
Tools3000 suit une politique strictement non invasive : il **n'écrit jamais dans `C:\Windows\Fonts`, n'injecte jamais de DLL dans `explorer.exe` et ne modifie jamais les stratégies de groupe ni `hosts`**. Le **ZIP Portable n'effectue zéro écriture dans `HKLM`**.
- **Écritures en cours d'exécution limitées à l'utilisateur (`HKCU`, toutes optionnelles et nettoyées automatiquement à la désactivation)** : démarrage optionnel `HKCU\...\Run`, menus contextuels purement statiques dans l'Explorateur pour le Déverrouilleur de fichiers (`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`) et l'épinglage d'image par clic droit (`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`), ainsi que les associations/préférences optionnelles de la Visionneuse Picasa.
- **Installateur standard uniquement** : enregistre les métadonnées standard de désinstallation Windows, le service à la demande `Tools3000_SearchService` (`DEMAND_START`) et une Tâche planifiée optionnelle de démarrage automatique. Désactiver une fonction ou désinstaller nettoie proprement ses entrées.

### 4. Comment sauvegarder ou migrer tous mes paramètres, gestes, tâches To Do et mon historique du presse-papiers vers un nouveau PC ?
Ouvrez **`Paramètres -> Système -> Général -> Sauvegarde et Synchronisation`** pour utiliser le format unifié configurable **`.t3kpack` v2** (rétrocompatible avec les anciens instantanés `.t3kbak`) :
- **Sélection granulaire** : Choisissez précisément quels modules inclure (configuration générale, raccourcis, gestes souris et scripts Lua, Expanseur de Texte, listes To Do, dispositions/Espaces de travail, etc.) et filtrez l'historique persistant du presse-papiers par **Texte / Couleur / Image / Fichier**.
- **Destinations souples et chiffrement E2E** : Exportez/importez un seul fichier local `.t3kpack`, synchronisez via des dossiers cloud locaux (OneDrive, Google Drive, Dropbox, iCloud, Nutstore) ou connectez votre propre stockage **WebDAV** ou **compatible S3** avec chiffrement local de bout en bout **AES-256-GCM** optionnel. Les identifiants sont protégés par Windows DPAPI et chaque restauration enregistre d'abord un instantané local de sécurité.

### 5. Quelles requêtes réseau Tools3000 effectue-t-il, et peut-il tourner 100 % hors ligne ?
Les fonctions principales (recherche fichiers/contenu, presse-papiers, To Do, OCR hors ligne, annotation, enregistrement, gestes, visionneuse) marchent **100 % hors ligne sans compte, sans publicité, sans journaux IP et sans ID/UUID d'appareil**. Rien de vos fichiers, presse-papiers, captures ou frappes n'est jamais envoyé. Les vérifications optionnelles de mise à jour passent par notre passerelle open-source [`api.tools3000.org`](../../infra/update-worker/) dotée de trois compteurs entiers faible entropie physiquement découplés ; vous pouvez inspecter vos requêtes exactes en direct et désactiver les compteurs anonymes en 1 clic dans **`Paramètres -> Système -> Général -> Confidentialité et Transparence des Données`**, ou couper la vérification automatique des mises à jour pour 100 % zéro trafic sortant. Audit complet champ par champ dans **[PRIVACY.md](../PRIVACY.md)**.

---

## Retours, Histoire et Crédits Open-Source

<details>
<summary><b>Pourquoi j'ai créé Tools3000</b> — Remplacer une zone de notification encombrée d'outils isolés par une seule suite native cohérente</summary>
<br />
Après dix ans sur Everything à jongler entre Snipaste, FastStone, ShareX, Ditto, WGestures, AutoHotkey, PowerToys et Picasa, j'en avais assez de la barre surchargée, des conflits de hooks, des visionneuses bourrées de pub et de la lourdeur d'Electron. Construit de zéro en C++20 + Rust et utilisé au quotidien, Tools3000 est désormais le seul utilitaire de productivité qui reste dans ma zone de notification. Les rapports de bugs et Pull Requests (humains ou assistés par IA) sont toujours les bienvenus.
</details>

- **Retours et co-création** : Cliquez sur **`Donner un avis`** en bas à gauche des Paramètres pour un envoi double canal (**GitHub Issue** ou **Envoi instantané sans connexion**) avec 10 règles locales d'anonymisation automatique et pièces jointes multi-images via `Ctrl+V`, ou ouvrez directement un **[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** / **[Discussion](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Soutien et parrainage** : Tools3000 est 100 % gratuit, open-source GPL-3.0, sans publicité et hors-ligne d'abord. S'il vous fait gagner du temps chaque jour, vous pouvez aider facultativement à couvrir domaines, infrastructure et coûts de développement IA sur **[Afdian](https://ifdian.net/a/tools3000)** (WeChat Pay, Alipay, cartes internationales et PayPal).
- **Remerciements** : Free code signing provided by **[SignPath.io](https://signpath.io/)** / **[SignPath Foundation](https://signpath.org/)**. Développé avec **[GPUI](https://www.gpui.rs/)**, **[Slint](https://slint.dev/)**, **[FFmpeg](https://ffmpeg.org/)**, **[OpenCV](https://opencv.org/)**, **[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[Lucide Icons](https://lucide.dev/)**, **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**, **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)**, **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** et inspiré de **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)**.
- **Documentation et licence** : **[Toutes les fonctionnalités](../FEATURES.md)** · **[Guide du développeur](../DEVELOPER.md)** · **[Architecture purement native](../ARCHITECTURE_V2_NATIVE.md)** · **[PRIVACY.md](../PRIVACY.md)** · **[SECURITY.md](../../.github/SECURITY.md)** · **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)** · Publié sous **[GNU GPL v3.0](../../LICENSE)** (avec [Exception de liaison système Windows](../../LICENSE-EXCEPTION.md)).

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
