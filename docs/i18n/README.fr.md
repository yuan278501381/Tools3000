<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Suite bureautique tout-en-un, native et ultralégère pour Windows**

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

**[Site officiel](https://tools3000.org/?lang=fr)** · **[Comparatif et benchmarks](https://tools3000.org/compare.html?lang=en)** · **[Télécharger la dernière version](#téléchargement-et-installation)** · [Aperçu](#aperçu-rapide) · [Démonstrations](#démonstrations-en-direct) · [Sécurité et confiance](#vérification-de-sécurité-et-confiance) · [Pourquoi Tools3000](#pourquoi-jai-créé-tools3000) · [Ce qu'il remplace](#ce-que-remplace-tools3000) · [Contribuer](#retours-et-co-création) · [Guide du développeur](../DEVELOPER.md)

</div>

<br />

Tools3000 réunit dans une seule application Windows native l'ensemble de vos outils du quotidien : **recherche instantanée de fichiers, d'applications, de commandes système et de favoris de navigateur avec véritable Favicon (avec Live Watch, 3 paliers de RAM et CLI / MCP), recherche plein texte dans les documents, historique du Presse-papiers persistant, Expanseur de texte natif, Gestionnaire de fenêtres natif (SnapZones, Espaces de travail et Alt+Tab Fluent), Remappage clavier, recherche intégrée dans les boîtes de dialogue Fichier, Déverrouilleur de fichiers, Capture défilante, annotation de précision, épingles de bureau groupées, interface en 16 langues, OCR hors ligne en 50 langues et Traduction sur place 1:1 optionnelle (en ligne ou BYOK / Ollama local), Enregistrement d'écran avec Studio à zoom automatique (exportation MP4, GIF compact prêt pour Discord/Slack/GitHub et WebP animé), Gestes de souris globaux, sauvegarde chiffrée de la configuration et visionneuse photo Picasa en Rust**. Les fonctionnalités principales fonctionnent 100 % en local avec prise en charge complète des dossiers d'installation et des noms d'utilisateur non anglophones, maintiennent le processus hôte résident autour de **2–6 Mo** (**~7,6 Mo** pour l'arborescence complète par défaut, avec mise en veille optionnelle de la recherche à 0 Mo), et prennent en charge les PC personnels (`x64` & `ARM64`) ainsi que les bureaux Windows Server multi-utilisateurs simultanés.

> **Installation rapide** — Téléchargez **[Installateur `.exe` / Archive portable `.zip` (Dernière version)](https://github.com/yuan278501381/Tools3000/releases/latest)**, ou installez via **Scoop** (`winget install Yy1.Tools3000` PR `#487469` en attente de fusion) :
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Aperçu rapide

<p align="center">
  <img src="https://assets.tools3000.org/images/en-US/feature_bento_overview.png" alt="Vue d'ensemble des quinze capacités principales de Tools3000" width="100%" />
</p>

---

## Benchmarks en conditions réelles

Un micronoyau natif C++20 + Rust face à 8 utilitaires distincts — mesuré sur **40 exécutions matérielles isolées sous Windows 11** avec **3,08 millions de fichiers NTFS réels** et divulgation complète des métriques Private WS, Private Commit et VRAM GPU :

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 utilitaires distincts : benchmark mémoire isolé sur machine réelle et chronologie en direct" width="100%" />
</p>

> **Explorer de manière interactive** : Ouvrez le **[Comparatif des 11 outils et calculateur de RAM (tools3000.org/compare.html)](https://tools3000.org/compare.html?lang=en)**, consultez le **[Comparatif des pics actifs sur 8 axes et matrice de remplacement](#ce-que-remplace-tools3000)** ou auditez le **[Rapport matériel complet des 40 tests](../BENCHMARK_AND_COMPARISON.md)**.

---

## Démonstrations en direct

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/search_demo.webp" alt="Recherche à la milliseconde parmi fichiers, applications, commandes et favoris avec véritable Favicon et aperçu QuickLook par barre Espace" width="100%" /><br />
      <sub><b>Recherche instantanée et aperçu Espace</b> · Icônes d'applications natives, véritables Favicons de favoris hors ligne, Live Watch et aperçu d'archives/polices</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/ocr_live_text_demo.webp" alt="OCR hors ligne en 50 langues, Live Text et édition de texte sur place" width="100%" /><br />
      <sub><b>OCR hors ligne en 50 langues et Live Text</b> · Détection locale EN/CJK/JA/KO/RU/ES/PT ; sélectionnez, annotez ou modifiez sur place</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/translate_demo.webp" alt="Traduction sur place 1:1 de capture d'écran avec protection du code" width="100%" /><br />
      <sub><b>Traduction sur place 1:1 de capture d'écran</b> · Deux canaux gratuits sans configuration + LLM BYOK, superposition 1:1 épurée, protection du code et bascule en 0 ms</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/screen_recording_demo.webp" alt="Enregistrement d'écran et Studio à zoom automatique" width="100%" /><br />
      <sub><b>Enregistreur d'écran et Studio à zoom automatique</b> · Suivi intelligent du curseur, export MP4, GIF compact Discord/Slack/GitHub et WebP animé</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/clipboard_demo.webp" alt="Historique du Presse-papiers persistant avec glisser-coller et collage fusionné ordonné Shift/Ctrl" width="100%" /><br />
      <sub><b>Historique du Presse-papiers persistant (Alt + V)</b> · Survit aux redémarrages, icônes d'applications en couleur, glisser-coller universel navigateur/CLI et collage fusionné ordonné</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/text_expander_demo.webp" alt="Expanseur de texte système : expansion instantanée, macros dynamiques et zéro pollution du Presse-papiers" width="100%" /><br />
      <sub><b>Expanseur de texte natif</b> · Tapez <code>;date</code> ou <code>;sig</code> n'importe où pour une expansion instantanée avec 15 macros dynamiques et protection des gestionnaires de mots de passe</sub>
    </td>
  </tr>
</table>

<details>
<summary><b>Voir 9 autres démonstrations en direct</b> — Recherche intégrée dans les boîtes de dialogue Fichier, Déverrouilleur de fichiers, Capture défilante, Annotation de précision, Groupes d'épingles 120 Hz, Recherche plein texte dans les documents, Gestes de souris globaux, Gestionnaire de fenêtres natif et Remappage clavier</summary>
<br />
<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/dialog_enhancer_demo.webp" alt="Assistant de boîte de dialogue Fichier avec recherche intégrée façon Listary et saut rapide" width="100%" /><br />
      <sub><b>Assistant de boîte de dialogue Fichier</b> · Recherche de dossiers intégrée façon Listary dans les boîtes Windows et Tools3000 sans écraser les noms Enregistrer sous</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/file_locksmith_demo.webp" alt="Déverrouilleur de fichiers avec clic droit à zéro RAM et commutateur dans la zone de notification" width="100%" /><br />
      <sub><b>Déverrouilleur de fichiers</b> · Clic droit à zéro RAM, sélecteur sur page dédiée et libération du verrou en un clic</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/scroll_capture_demo.webp" alt="Capture défilante avec aperçu en direct et rognage sans perte" width="100%" /><br />
      <sub><b>Capture défilante</b> · Assemblage fluide par défilement automatique avec aperçu latéral en direct et rognage début/fin sans perte</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/capture_markup_demo.webp" alt="Annotation de précision sur capture d'écran et loupe pointillée" width="100%" /><br />
      <sub><b>Annotation de précision</b> · Aimantation intelligente sur les éléments, loupe optique pointillée, mosaïque de confidentialité et préréglages de zones enregistrées</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/pin_groups_demo.webp" alt="Épingles de bureau groupées avec basculement rapide et mosaïque magnétique" width="100%" /><br />
      <sub><b>Épingles de bureau et groupes d'épingles</b> · Épingles toujours au premier plan via F3 avec groupes par couleur, compression RAM 4K sans perte et mosaïque en un clic</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/content_search_demo.webp" alt="Recherche plein texte dans les documents avec copie de ligne en un clic" width="100%" /><br />
      <sub><b>Recherche de contenu documentaire</b> · Recherchez à l'intérieur de PDF, Word, Excel et du code source avec contexte surligné</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/mouse_gesture_demo.webp" alt="Gestes de souris globaux et contrôle du volume par molette en bord d'écran" width="68%" /><br />
      <sub><b>Gestes de souris globaux</b> · Pause-pour-annuler activée par défaut, basculement de fenêtre sensible au profil, déclenchement instantané et molette en bord d'écran</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/window_manager_demo.webp" alt="Suite Gestionnaire de fenêtres natif : mosaïque SnapZones, capture d'Espaces de travail à cadre rouge et sélecteur Alt+Tab Fluent" width="100%" /><br />
      <sub><b>Gestionnaire de fenêtres natif (Optionnel)</b> · Mosaïque magnétique 1:1 SnapZones, capture d'Espaces de travail à cadre rouge 4 px et Alt+Tab / Alt+` Fluent (0 VRAM, 0 RAM désactivé)</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/caps_layer_demo.webp" alt="Remappage clavier unifié de touches et raccourcis, lanceur CLI silencieux et navigation leader CapsLock" width="100%" /><br />
      <sub><b>Remappage clavier (Optionnel)</b> · Remappage touches/raccourcis, lancement CLI/app silencieux et couche leader CapsLock + IJKL avec profils par application (0 hook désactivé)</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/picasa_viewer_demo.webp" alt="Visionneuse photo autonome de moins de 2 Mo (refonte Picasa en Rust)" width="100%" /><br />
      <sub><b>Visionneuse photo autonome &lt; 2 Mo</b> · Visionneuse Rust + Direct2D sans dépendance face à IrfanView/ImageGlass · netteté 4K et 41 formats (RAW/PSD/AVIF/SVG), zéro publicité</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/en-US/presenter_zoom_demo.webp" alt="Zoom interactif en direct par double Ctrl, projecteur et incrustation de frappes Direct2D native" width="100%" /><br />
      <sub><b>Zoom présentateur et Keycast en direct (Double Ctrl)</b> · Zoom interactif fluide 2,2x où clics et saisies restent actifs + projecteur et Keycast Direct2D compatible PowerPoint</sub>
    </td>
  </tr>
</table>
</details>

| Module | Expérience principale |
| :--- | :--- |
| **Recherche instantanée de fichiers** | `Alt + Space` recherche parmi des millions de fichiers en quelques millisecondes aux côtés des applications bureau/UWP (`app:`), de 37 outils système (`cmd:env`, etc.) et des favoris Chrome/Edge/Brave/Vivaldi (`bm:`/`b:`, affichant les vraies icônes de site 100 % hors ligne) ; intègre les mises à jour **Live Watch**, **3 paliers de RAM** (jusqu'à 0 Mo en veille), le suivi de fréquence d'ouverture, des onglets de catégorie déplaçables, `Space` QuickLook (Office, PDF, code, CAD, PSD, 3D, archives ZIP/7Z/RAR, polices TTF/OTF et aperçu média) ainsi qu'un outil CLI et MCP léger de 350 Ko `tools3000-cli.exe`. |
| **Recherche de contenu documentaire** | Préfixez par `content:` pour chercher directement dans Word, Excel, PDF, PowerPoint, CAD et le code source avec extraits surlignés et copie de ligne en un clic. |
| **Historique du Presse-papiers persistant** | Appuyez sur `Alt + V` (également accessible depuis le menu de la zone de notification et son commutateur rapide) pour retrouver un historique du Presse-papiers qui survit aux redémarrages ; affiche les vraies icônes en couleur et les noms des applications sources, prend en charge le glisser-coller universel dans les navigateurs modernes, terminaux CLI, apps sans bordure et IDE IA, le collage fusionné ordonné et la suppression par lot via `Shift / Ctrl`, le texte enrichi HTML/RTF, les groupes de collection, l'édition en ligne, le collage instantané `Alt + 1..9`, les pastilles de couleur, le masquage en 1 clic des éléments épinglés dans les autres catégories et l'exclusion des applications sensibles. |
| **Expanseur de texte** | Saisissez des déclencheurs courts (ex. `;date`, `;now`, `;sig`) dans n'importe quelle application Windows pour développer des phrases complètes et 15 macros dynamiques (décalages de date `{{date+Nd}}`, `{{weekday}}` localisé, `{{uuid}}`, `{{timestamp}}`, `{{user}}`, Presse-papiers et positionnement `{{cursor}}`) ; inclut la compatibilité automatique des déclencheurs pleine/demi-chasse CJK, la conservation optionnelle du délimiteur, l'aperçu en direct, la mise en pause automatique dans les gestionnaires de mots de passe, les marqueurs de confidentialité Windows (zéro pollution de l'historique / `Win + V`) et zéro hook/RAM lorsqu'il est désactivé. |
| **Suite Gestionnaire de fenêtres (Optionnel · 0 RAM désactivé)** | Moteur Fluent autonome Rust + Slint (zéro WebView2, zéro VRAM GPU ; totalement désactivé par défaut avec 0 processus et 0 RAM jusqu'à activation) : **SnapZones** double couche avec canevas magnétique proportionnel 1:1 et raccourcis 0–9, capture de bureau **Espaces de travail** à cadre cramoisi de 4 px + raccourcis `.lnk`, **Basculement rapide (`Alt+Tab` et `Alt+`` autonome)** librement redimensionnable avec saut `1–9` et recherche, plus bordures de focus/premier plan sans latence. |
| **Remappage clavier (Optionnel)** | Remappez des touches simples, des raccourcis, lancez des exécutables ou outils CLI silencieusement avec arguments personnalisés, ou maintenez `CapsLock` pour disposer de flèches ergonomiques sur la rangée de repos (`I/J/K/L`) et de touches d'édition — avec profils par application, garde-fous système et zéro hook lorsque désactivé. |
| **Assistant de boîte de dialogue Fichier** | Ancre une barre de saut rapide avec recherche de dossier intégrée façon Listary directement sur les boîtes de dialogue Windows Ouvrir / Enregistrer sous / Dossier (y compris celles de Tools3000), en protégeant strictement les noms de fichiers Enregistrer sous contre l'écrasement. |
| **Déverrouilleur de fichiers** | Identifiez ce qui verrouille un fichier récalcitrant et déverrouillez-le en toute sécurité — via le clic droit dans l'Explorateur (option `Shift + Clic droit`), le clic droit dans la Recherche ou la page dédiée Déverrouilleur de fichiers. Consomme zéro RAM en arrière-plan, ne touche pas aux fichiers système et nettoie son menu automatiquement à la désactivation. |
| **Capture défilante** | Assemblage fluide par défilement automatique pour pages web, documents et conversations avec aperçu latéral en direct, rognage début/fin sans perte et annotation sur place. |
| **Annotation de précision sur Capture d'écran** | `F1` s'aimante directement aux fenêtres et éléments d'interface avec pipette couleur par pixel, loupe optique pointillée par défaut, 6 styles de flèches, pastilles d'étapes auto-cicatrisantes, mosaïque, cadres de partage, actions de fin découplées copie auto / enregistrement auto, ainsi que `Shift + F1` / `R` pour réutiliser les zones enregistrées et récentes. |
| **Épingles de bureau et groupes d'épingles** | `F3` épingle des captures d'écran ou le contenu du Presse-papiers toujours au premier plan avec zoom GPU fluide 120 Hz, opacité, clic traversant, groupes par couleur et mosaïque magnétique en un clic ; inclut compression à froid sans perte et déchargement des textures GPU afin que même des dizaines d'épingles 4K ou défilantes restent légères, avec reconnaissance automatique configurable Live Text. |
| **OCR hors ligne en 50 langues et Traduction sur place** | OCR purement local à détection automatique sur 50 langues (détection auto Latin/CJK/Japonais plus packs légers à la demande pour coréen, cyrillique, arabe et thaï avec changement de langue par image au clic droit) ; sélectionnez/copiez, surlignez/soulignez, modifiez sur place, extrayez tableaux et QR codes ; plus **Traduction sur place 1:1 épurée** (deux canaux gratuits + LLM BYOK) avec protection du code et bascule en 0 ms. |
| **Enregistreur d'écran et Studio à zoom automatique** | L'enregistrement d'écran avec incrustation de frappes enchaîne directement dans le Studio — zoom automatique centré sur le clic, fonds d'écran sélectionnés, timeline à forme d'onde audio et exportation en un clic vers **MP4**, **GIF compact prêt pour Discord / Slack / GitHub** et **WebP animé**. |
| **Gestes de souris globaux** | Glisser-droit pour changer d'onglet, revenir en arrière ou fermer une fenêtre ; pause-pour-annuler activée par défaut, basculement intelligent entre fenêtres d'application sans lancements en double (même entre profils Chrome), déclenchement instantané sans relâcher, volume/luminosité par molette en bord d'écran, easter egg de 8 secondes, contournement des jeux plein écran et scripting Lua. |
| **Présentateur, Bureau à distance et Retours** | OSD de frappes net et projecteur par double-`Ctrl` ; transfert de raccourcis bureau à distance (`mstsc`, RustDesk, ToDesk) et libération en une touche des modificateurs bloqués ; bouton **Donner un avis** intégré dans la barre latérale avec caviardage automatique local de la vie privée avant exportation des diagnostics. |
| **Visionneuse photo Picasa (Refonte Rust · Optionnelle)** | Visionneuse d'images légère de style Picasa recréée en Rust + Direct2D (**visionneuse uniquement, pas la suite Google Picasa complète**). **Moins de 2 Mo en exécutable autonome sans dépendance**, utilisable aussi bien dans Tools3000 qu'en autonomie complète sur n'importe quel PC Windows. Décochée par défaut dans l'installateur ; son activation associe automatiquement les 41 formats d'image pris en charge avec les icônes Polaroid classiques et un gestionnaire de formats Direct2D natif clair/sombre. En plus du zoom amorti ancré sur le curseur, du ruban en vague, de la fermeture fluide et des diaporamas en fondu enchaîné fidèles à l'original, elle **ajoute les capacités modernes qui lui manquaient** : netteté native 4K High-DPI (100 %–250 %+), rendu VSync 60–240 Hz, décodage WebP / AVIF / HEIC / SVG / QOI / DDS / RAW appareil photo, défilement image par image GIF/WebP/APNG animés, retournement horizontal/vertical sans perte et interface en 16 langues. |

---

## Téléchargement et installation

### Option 1 : Gestionnaires de paquets (recommandé)

- **Scoop (Disponible dès maintenant — fonctionne en véritable mode portable avec paramètres conservés dans `data/` lors des mises à jour)** :

```powershell
scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000
scoop install tools3000/tools3000
```

- **Winget (Manifestes officiels inclus)** : Les manifestes pour `Yy1.Tools3000` dans [`packaging/winget/`](../../packaging/winget/) sont générés automatiquement et validés avec `winget validate` à chaque version. Une fois fusionnés dans `microsoft/winget-pkgs`, installez directement via `winget install Yy1.Tools3000` (ou validez localement avec `winget install -m packaging/winget`).

### Option 2 : Téléchargement direct depuis GitHub Releases

Récupérez la dernière version depuis **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases/latest)** :

- **Installateur standard (`Tools3000-vX.Y.Z-Setup.exe`)** — Recommandé au quotidien, avec composants optionnels, démarrage automatique et mises à jour fluides sur place.
- **Archive portable (`Tools3000-vX.Y.Z-win-x64-portable.zip`)** — Décompressez et lancez en conservant toute la configuration et les données dans le dossier local, avec mise à jour à chaud en un clic depuis `Paramètres -> À propos`.
- **Sommes de contrôle (`SHA256SUMS.txt`)** — Empreintes de vérification SHA-256 pour chaque fichier publié.

> **Configuration requise** : Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025, avec prise en charge native des sources et builds `x64` et `ARM64` (GitHub Releases fournit actuellement l'installateur et l'archive portable précompilés `x64` ; les machines ARM64 peuvent compiler nativement via le [Guide du développeur](../DEVELOPER.md) ou exécuter directement la version `x64`), nécessitant le runtime Microsoft Edge WebView2 intégré. L'interface de l'application prend en charge nativement 8 langues (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`), en suivant par défaut la langue d'affichage de Windows (`Langue du système`).

### Vérification de sécurité et confiance

Tools3000 est conçu pour une transparence totale sans boîte noire (détails complets dans **[SECURITY.md](../../.github/SECURITY.md)**) :

1. **Distribution officielle et vérification SHA-256** : Téléchargez uniquement depuis les canaux officiels (**[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/?lang=fr)** ou **Scoop** — évitez les miroirs reconditionnés ou stockages tiers) et vérifiez l'empreinte avec `SHA256SUMS.txt` dans PowerShell :
   ```powershell
   Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256
   ```
2. **Inspection publique VirusTotal** : Collez l'empreinte SHA-256 de n'importe quel binaire sur **[VirusTotal](https://www.virustotal.com/)** (ou ouvrez les liens directs présents dans les notes de version) pour consulter publiquement les résultats d'analyse multi-moteurs.
3. **Politique de signature de code (SignPath Foundation)** :
   - Signature de code gratuite fournie par **[SignPath.io](https://signpath.io/)**, certificat délivré par **[SignPath Foundation](https://signpath.org/)**.
   - **Provenance de compilation** : Les versions signées publiquement sont compilées en toute transparence à partir du code source de ce dépôt sur des exécuteurs GitHub Actions hébergés ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)).
   - **Rôles de l'équipe** :
     - **Committeurs et relecteurs** : [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
     - **Approbateurs** : [Yy1 (@yuan278501381)](https://github.com/yuan278501381)
   - **Politique de confidentialité** : Consultez **[PRIVACY.md](../PRIVACY.md)** — les fonctions principales s'exécutent strictement en local sans données personnelles, sans identifiant d'appareil et sans suivi comportemental ; toutes les requêtes sortantes optionnelles (vérification de mise à jour, téléchargement à la demande de modèles de traduction/OCR, synchronisation WebDAV/S3 optionnelle) sont intégralement documentées et désactivables dans les Paramètres pour un fonctionnement 100 % hors ligne.
   - *Avis SmartScreen* : Pendant le déploiement complet du certificat de production SignPath ou juste après une nouvelle publication avant que la réputation SmartScreen ne s'accumule, Windows peut afficher un message « Éditeur inconnu ». Vérifiez `SHA256SUMS.txt` et VirusTotal, puis cliquez sur **Informations complémentaires -> Exécuter quand même**, ou compilez depuis les sources via le **[Guide du développeur](../DEVELOPER.md)**.
4. **SBOM SPDX intégré** : L'installateur comme l'archive portable incluent `SBOM.spdx.json` et `THIRD_PARTY_NOTICES.txt` documentant chaque dépendance et licence.

---

## Pourquoi j'ai créé Tools3000

J'utilise intensivement **Everything** depuis plus de dix ans. Pour la Capture d'écran et les épingles de bureau, j'ai navigué entre **Greenshot**, **FastStone Capture**, **ShareX** et **Snipaste** selon mes besoins d'aimantation d'éléments, de Capture défilante, de loupes d'annotation et d'OCR hors ligne rapide. Pour l'historique du Presse-papiers et les extraits de texte, j'utilisais **Ditto** et **AutoHotkey**, pour les Gestes de souris je suis passé de **WGestures** à **StrokesPlus**, et j'ai essayé de nombreux outils d'Enregistrement d'écran — en donnant même sa chance à Microsoft **PowerToys** entre-temps, mais il manquait toujours plusieurs indispensables du quotidien, ce qui me ramenait à une rangée encombrée d'applications en arrière-plan.

Les visionneuses d'images étaient une autre frustration de longue date : les visionneuses gratuites tierces étaient de plus en plus envahies de fenêtres publicitaires ou de frameworks lourds, et après l'arrêt de **Picasa** par Google, j'ai testé **FastStone Image Viewer** et même **Void Image Viewer** (par l'auteur d'Everything) — mais aucune ne retrouvait la fluidité et la légèreté naturelles du Picasa classique sur les écrans 4K modernes. En développant Tools3000, j'ai décidé de recréer la visionneuse photo Picasa légère en Rust + Direct3D 11 (moins de 2 Mo, zéro dépendance externe, utilisable de façon totalement autonome) tout en ajoutant les formats modernes (AVIF, HEIC, WebP, SVG, RAW) et la gestion High-DPI que l'original n'avait jamais eus.

Un jour, en regardant la file d'icônes dans ma zone de notification Windows, je me suis demandé : **et si tout cela vivait dans une seule application native, sans lourdeur Electron ?** Au-delà de l'encombrement de la barre et des conflits de hooks globaux, de petits irritants quotidiens revenaient sans cesse — l'OCR intégré de Windows peinait sur les captures techniques multilingues, et mon outil de gestes laissait parfois des artefacts d'incrustation figés à l'écran jusqu'au redémarrage. Les outils de développement actuels rendant réalistes des projets système ambitieux en solo, j'ai retroussé mes manches et bâti **Tools3000** comme une suite unifiée en C++20 + Rust.

En toute transparence avec les nouveaux utilisateurs : j'utilise **Tools3000 au quotidien depuis 4 mois**, en ajoutant des fonctionnalités et en corrigeant des cas limites au fil de l'eau. Au début, je gardais les anciens utilitaires lancés en secours en cas de souci ; **aujourd'hui, ma zone de notification est enfin épurée — Tools3000 est le seul qui reste actif.**

Bien entendu, les configurations Windows réelles sont infiniment variées et de nouveaux cas particuliers apparaîtront inévitablement. À l'ère de l'IA, améliorer ensemble les logiciels open source est plus simple que jamais — que vous **[ouvriez une issue](https://github.com/yuan278501381/Tools3000/issues)** pour signaler un bug ou que vous **co-créiez via des Pull Requests**, vos retours et contributions sont chaleureusement les bienvenus.

---

## Ce que remplace Tools3000

Chaque utilitaire spécialisé excelle dans ses workflows avancés de niche. Tools3000 est conçu pour couvrir plus de 90 % des tâches bureautiques quotidiennes dans **une application native cohérente, sans publicité et open source sous licence GPL-3.0**, tout en restant honnête sur les cas où un outil dédié garde l'avantage :

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-workload-3state-en.svg" alt="Tools3000 face à ses concurrents : cycle de vie mémoire sur charge active en 3 états (T0 -> Pic -> +30 s & +60 s)" width="100%" />
</p>

> **Explorer de manière interactive** : Ouvrez le **[Hub comparatif 11 applications et calculateur de RAM](https://tools3000.org/compare.html?lang=en)** (prend en charge les doubles métriques Private WS / Commit, les duels 1v1 et le filtrage en un clic des atouts exclusifs des concurrents), ou lisez le **[Rapport complet de benchmark matériel et matrice 11 applications](../BENCHMARK_AND_COMPARISON.md)**.
>
> <details>
> <summary><b>Voir la carte visuelle de remplacement en 8 catégories et ses limites assumées</b></summary>
> <br />
> <img src="https://assets.tools3000.org/images/compare/feature-landscape-en.svg" alt="Panorama fonctionnel en 8 catégories de Tools3000 et limites assumées" width="100%" />
> </details>

| Utilitaire classique | Usages quotidiens couverts par Tools3000 | Quand conserver l'outil dédié |
| :--- | :--- | :--- |
| **Everything** | `Alt + Space` recherche NTFS à la milliseconde par nom, phonétique, favoris `bm:` et plein texte `content:`, plus un serveur CLI / MCP pur Rust de 350 Ko — démarré strictement à la demande | Si vous avez besoin de serveurs de fichiers réseau HTTP/ETP, d'indexation complète de colonnes EXIF/média ou d'anciens scripts liés à la syntaxe `es.exe` |
| **Ditto / Presse-papiers Windows `Win + V`** | `Alt + V` historique du Presse-papiers persistant atomique en pur Rust (survit aux redémarrages) avec collage fusionné ordonné et suppression par lot `Shift / Ctrl`, texte enrichi HTML/RTF, groupes personnalisés, édition en ligne et collage instantané `Alt + 1..9` | Si vous avez besoin d'une synchronisation réseau local en temps réel du Presse-papiers entre plusieurs PC ou d'une itinérance cloud |
| **Snipaste / Greenshot / PowerToys Text Extractor** | `F1` capture de zone et annotation, loupe pointillée, Capture défilante, `F3` épingles de bureau groupées 120 Hz (plafond RAM 4K sans perte), Traduction sur place 1:1 de capture d'écran, interface en 16 langues et OCR local hors ligne en 50 langues avec édition de texte sur place (pour traduction et masquage de démo) | Si vous dépendez de l'aimantation ultra-spécialisée d'anciens éléments GUI de Snipaste ou de chaînes CLI de capture sur mesure |
| **WGestures / StrokesPlus** | Gestes par glisser-droit pour onglets/retour/fermeture, déclenchement instantané sans relâcher, molette de volume en bord d'écran, coins actifs, contournement des jeux plein écran et scripting Lua | Si vous avez besoin de gestes combinés multi-boutons (ex. maintien gauche + geste droit), de conditions complexes de zone de fenêtre ou d'années de macros enregistrées |
| **ShareX / Screen Studio** | Enregistrement d'écran, incrustation de frappes, Studio instantané à zoom automatique (découpe sur forme d'onde et zoom auto curseur), exportation MP4, GIF compact Discord/Slack/GitHub et WebP animé | Si vous avez besoin de plus de 80 workflows d'envoi automatique cloud/S3/FTP/Webhook ou de pipelines FFmpeg post-capture très personnalisés |
| **Picasa Photo Viewer / FastStone / Photos Windows** | Refonte optionnelle en Rust de moins de 2 Mo sans dépendance de la visionneuse légère Picasa classique (également 100 % autonome), avec animations fidèles plus High-DPI 4K, WebP/AVIF/HEIC/SVG/RAW et retournement sans perte | Si vous avez besoin de la gestion complète de catalogue d'albums Google Picasa, de la reconnaissance faciale ou d'un traitement RAW par lots dédié |
| **Listary Dialog Jump / PowerToys Déverrouilleur de fichiers** | Recherche de dossiers intégrée façon Listary dans les boîtes Windows Ouvrir/Enregistrer et les dialogues internes (avec protection des noms Enregistrer sous) ; Déverrouilleur de fichiers sans RAM résidente via le clic droit Explorateur ou la page intégrée | Pour les workflows complets d'actions de lanceur Listary ou l'analyse forensique bas niveau des handles noyau |
| **Espanso / Beeftext / Snippets AutoHotkey** | Expanseur de texte natif intégré (prêt à l'emploi, zéro hook lorsque désactivé) avec déclencheurs immédiats/délimités, macros date/Presse-papiers/curseur, mise en pause auto sur gestionnaires de mots de passe, bac à sable en direct et import/export JSON | Pour les boîtes de dialogue YAML complexes, la sortie dynamique de commandes shell ou la synchronisation multiplateforme Linux/macOS |
| **PowerToys FancyZones & Workspaces / AltTab** | Gestionnaire de fenêtres Fluent natif Rust + Slint optionnel (0 VRAM, 0 RAM désactivé) : SnapZones double couche + canevas magnétique 1:1, capture Espaces de travail à cadre rouge avec raccourcis bureau, `Alt+Tab` redimensionnable librement (`1–9` et recherche) + `Alt+`` autonome, et bordures d'épinglage/focus sans latence | Pour les utilitaires étendus de l'écosystème PowerToys hors fenêtrage, ou le tiling avancé scripté façon GlazeWM / Komorebi |
| **AutoHotkey / SharpKeys / CapsLock+** | Remappage clavier visuel optionnel (remappage touche/raccourci, lanceur silencieux programme+arguments et couche leader `Caps+IJKL`) avec profils par application (0 hook désactivé) | Pour les langages complets de macros clavier programmables ou le remappage matériel QMK/VIA |


<details>
<summary><b>Déplier la matrice complète des 28 fonctionnalités granulaires et limites assumées (Cliquer pour afficher)</b></summary>
<br />

> Chacune de ces 28 capacités s'active et se désactive indépendamment (désactivée = 0 processus, 0 hook, 0 RAM). Vous pouvez également chercher et filtrer de façon interactive dans l'**[Atelier de parité des 28 fonctionnalités](https://tools3000.org/compare.html?lang=en#atomic)**.

| Domaine | Capacité granulaire | Outils autonomes courants | Implémentation Tools3000 et verdict honnête (Gratuit et GPL-3.0) |
| :--- | :--- | :--- | :--- |
| Recherche et aperçu | **1. Recherche disque instantanée** | Everything / Listary | `Alt+Space` recherche en direct MFT NTFS sur 3,08 M de fichiers (190 Mo Commit, 0 Mo en veille) ; gardez Everything pour serveur LAN HTTP/ETP ou disques non-NTFS |
| Recherche et aperçu | **2. Recherche plein texte dans les documents** | Agent Ransack / Everything 1.5 | `content:` analyse SIMD Rust dans PDF, Office et code sans hydratation cloud (Remplacement direct) |
| Recherche et aperçu | **3. Lanceur d'applications, favoris et commandes** | Flow Launcher / PowerToys Run / Listary | `app:` / `bm:` / `cmd:` unifiant applications, 37 commandes système et favoris Chromium hors ligne avec véritables Favicons (Remplacement direct) |
| Recherche et aperçu | **4. Saut rapide `Ctrl+G` dans les boîtes de dialogue** | Listary Pro / QuickSwitch | Sautez vers les dossiers actifs (`Ctrl+G`) ou recherchez des répertoires en ligne (`Ctrl+Shift+G`) dans Ouvrir/Enregistrer sans écraser les noms de fichiers (Gratuit vs Paywall) |
| Recherche et aperçu | **5. Aperçu QuickLook par barre Espace** | QuickLook / PowerToys Peek | Sans plugin pour RAW/PSD/CAD/3D/Polices/ZIP/PDF, redescend à 14,5 Mo (42,8x plus sobre que Peek) ; gardez QuickLook pour `.qlplugin` ou hooks DOpus/TC |
| Recherche et aperçu | **6. Serveur MCP IA local et CLI de 350 Ko** | `es.exe` / MCP Node.js | Binaire Rust sans dépendance reliant Claude, Cursor et Windsurf aux fichiers/textes locaux tout en bloquant `.ssh`/`.env` (Optionnel) |
| Capture et OCR | **7. Capture de précision et zones épinglées** | ShareX / Greenshot / Snipaste | `F1` aimantation UI intelligente, 8 formats couleur, loupe pointillée, répétition `Shift+F1` et préréglages de zones épinglées (Remplacement direct) |
| Capture et OCR | **8. 15 annotations vectorielles et cadres esthétiques** | Snipaste PRO / ShareX / CleanShot X | 6 styles de flèches, étapes auto-cicatrisantes, effacement OpenCV, édition de texte sur place et cadres Canvas/macOS gratuits (Gratuit vs Paywall) |
| Capture et OCR | **9. Capture défilante longue** | ShareX / FastStone Capture / Snagit | Assemblage auto + manuel, suppression des en-têtes fixes, protection OOM sur disque et rognage haut/bas sans perte (Remplacement direct) |
| Capture et OCR | **10. Épingles de bureau 120 Hz et redimensionnement 8 directions** | Snipaste / PowerToys Crop & Lock | `F3` zoom 120 Hz + redimensionnement 8 bords/coins, mode fantôme clic traversant, -94 % de RAM à froid en 4K et Live Text (Remplacement direct) |
| Capture et OCR | **11. Groupes d'épingles 32 couleurs et mosaïque auto** | Snipaste | Classez vos épingles en 32 groupes de couleur avec bascule instantanée en barre supérieure et mosaïque magnétique en 1 clic (Remplacement direct) |
| Capture et OCR | **12. OCR hors ligne en 50 langues** | PowerToys Text Extractor / Capture2Text | PP-OCRv6 local (bascule 3 niveaux GPU/CPU) + reconstruction de tableaux gratuite ; gardez un outil dédié pour OCR vers Word ou formules LaTeX |
| Capture et OCR | **13. Traduction sur place 1:1 et rapide `Alt+X`** | DeepL Desktop / Crow Translate | Deux canaux sans clé + BYOK (OpenAI/DeepSeek/Ollama/DeepL), superposition 1:1 épurée avec protection du code et `Alt+X` sans WebView (Gratuit vs Paywall) |
| Studio et présentateur | **14. Enregistreur d'écran et GIF/WebP compacts** | ShareX / ScreenToGif / LICEcap | MP4 sans filigrane, GIF compact prêt pour Discord/Slack/GitHub et WebP (retombe à 5,1–10,5 Mo) ; associez ShareX pour plus de 80 hébergeurs auto-upload |
| Studio et présentateur | **15. Studio d'écran à zoom automatique** | FocuSee ($199) / Screen Studio | Suivi par ressort à amortissement critique, inclinaison 3D, 49 arrière-plans, découpe sur forme d'onde, SRT hors ligne et 0 Mo de fuite VRAM ; gardez FocuSee pour détourage webcam IA/liens hébergés |
| Studio et présentateur | **16. Zoom présentateur en direct (`Double Ctrl`) et projecteur** | Sysinternals ZoomIt / Find My Mouse | Zoom fluide 2,2x où clics et saisies restent actifs + projecteur et ondes de clic préservés dans les diaporamas PowerPoint (Remplacement direct) |
| Studio et présentateur | **17. Keycast OSD natif Direct2D** | Keyviz / Carnac | OSD D2D natif ultraléger (face aux 206 Mo WebView2 de Keyviz), ancrage auto dans la zone d'enregistrement et compatible PowerPoint ; gardez Keyviz pour touches mécaniques 3D |
| Gestes et saisie | **18. Gestes de souris globaux et molette en bord d'écran** | WGestures 2 / StrokesPlus.net | Gestes multi-boutons, pause-pour-annuler, volume/luminosité par molette en bord d'écran et contournement clic droit 0 ms dans 33 apps CAD/3D (Gratuit vs Paywall) |
| Gestes et saisie | **19. Scripting d'automatisation Lua sur gestes** | StrokesPlus.net / AutoHotkey | Moteur de script Lua local complet lié directement aux gestes pour macros multi-étapes et flux CLI — 100 % gratuit (Gratuit vs Paywall) |
| Gestes et saisie | **20. Historique du Presse-papiers persistant (`Alt+V`)** | Ditto / CopyQ / Windows `Win+V` | Persistance Rust atomique, reprise propre de `Win+V`, collage sans perte de focus, glisser-coller et OCR d'image ; gardez Ditto pour synchro LAN P2P entre postes |
| Gestes et saisie | **21. Expanseur de texte visuel (15 macros)** | Espanso / Beeftext / TextExpander | Interface visuelle (zéro YAML), 15 macros dynamiques, bac à sable en direct et exclusion des gestionnaires de mots de passe ; gardez Espanso pour Forms/Shell stdout/regex |
| Gestes et saisie | **22. Remappage clavier et couche CapsLock (Optionnel)** | AutoHotkey / Clavier PowerToys | Remappage visuel touches/raccourcis, lanceur CLI/app silencieux et couche leader `Caps+IJKL` avec profils par app et 0 hook désactivé (Remplacement direct) |
| Suite fenêtres | **23. Mosaïque magnétique SnapZones** | PowerToys FancyZones / AquaSnap | Optionnel Rust+Slint (0 VRAM, 0 RAM désactivé) : SnapZones double couche, 30,2 Mo en sortie vs 247,1 Mo pour FancyZones (8,2x plus sobre) (Remplacement direct) |
| Suite fenêtres | **24. Instantané Espaces de travail et hub rapide** | PowerToys Workspaces | Capture consciente des dossiers et projets IDE, hub rapide épinglable et raccourcis bureau, 17,0 Mo en sortie (14,5x plus sobre) (Remplacement direct) |
| Suite fenêtres | **25. Basculement rapide Fluent `Alt+Tab` et `Alt+``** | AltTab / Window Hopper | Aperçu DWM en direct double panneau, recherche instantanée, saut `1–9`, support UWP complet et `Alt+`` intra-application (Remplacement direct) |
| Visionneuse et système | **26. Visionneuse photo autonome `< 2 Mo`** | IrfanView / ImageGlass / FastStone / Picasa | Refonte Picasa Rust+Direct2D sans dépendance utilisable de façon autonome — netteté 4K et 41 formats (RAW/PSD/AVIF/SVG), zéro publicité (Remplacement direct) |
| Visionneuse et système | **27. Déverrouilleur de fichiers sans résident** | LockHunter / PowerToys Déverrouilleur de fichiers | 0 processus en veille jusqu'au clic droit pour inspecter les processus verrouilleurs et libérer proprement les fichiers bloqués (Remplacement direct) |
| Visionneuse et système | **28. Synchro cloud E2E et garde de touches distantes** | Comptes cloud payants / dotfiles | Synchro AES-256-GCM sans compte de la config et des scripts Lua (OneDrive/WebDAV/S3) + libération en 1 touche des modificateurs bloqués en bureau à distance |

</details>
---

## Raccourcis par défaut et chemins clés

Tous les raccourcis sont personnalisables dans les Paramètres avec détection de conflits en temps réel :

| Raccourci | Action |
| :--- | :--- |
| `Alt + Space` | Afficher/masquer la recherche instantanée (prend en charge `app:`, `cmd:`, `bm:`, `content:` ; `Space` sur un résultat ouvre l'aperçu instantané) |
| `Alt + V` | Afficher/masquer l'historique du Presse-papiers persistant (collage fusionné ordonné `Shift / Ctrl` et collage instantané `Alt + 1..9` ; également dans le menu de la zone de notification) |
| `F1` / `Shift + F1` | Capture d'écran de zone, annotation et traduction en 1 clic (`Shift + F1` répète la dernière zone ; `R` parcourt les zones enregistrées/récentes) |
| `F3` | Épingler l'image ou le texte du Presse-papiers toujours au premier plan |
| Double appui sur `Ctrl` | Activer/désactiver le projecteur du curseur |
| `Ctrl + Alt + Backspace` | Libérer les touches modificatrices bloquées en bureau à distance (ou double appui sur `Ctrl` droit) |

### Où trouver les fonctionnalités et les données locales

Compatibilité totale avec les dossiers d'installation et noms d'utilisateur Windows contenant des caractères accentués, cyrilliques, chinois, japonais ou coréens :

| Fonctionnalité / Ressource | Entrée UI / Chemin installateur standard | Chemin archive portable |
| :--- | :--- | :--- |
| **Sauvegarde cloud et dossier synchronisé** | `Système -> Général -> Sauvegarde cloud et dossier synchronisé` (détection auto OneDrive/Google Drive/Dropbox/iCloud/Nutstore, WebDAV et S3 avec chiffrement E2E AES-256-GCM optionnel) | Identique (identifiants locaux protégés via Windows DPAPI ; instantané de sécurité avant restauration enregistré automatiquement) |
| **Calendrier de politique mémoire** | `Informations et à propos -> Politique mémoire` (tableau en lecture seule des 10 règles de suspension à la demande, déchargement en veille et récupération automatique) | Identique |
| **Auto-OCR d'épingle et gestionnaire de zones** | `Productivité -> Capture et enregistrement -> Épingles et zones fixes` (option `Reconnaître automatiquement le texte lors de l'épinglage` et zones de capture épinglées) | Identique |
| **Déverrouilleur de fichiers** | `Système -> Modules` / `Productivité -> Déverrouilleur de fichiers` / `Centre de contrôle de la zone de notification` ; également via clic droit Explorateur et Recherche | Identique (menu au niveau utilisateur uniquement, zéro RAM en arrière-plan, nettoyé automatiquement à la désactivation) |
| **Icônes de recherche / Live Watch / Paliers de RAM** | `Productivité -> Recherche de fichiers` (Style d'icône / Live Watch / Mémoire du service) ; bascule en direct également dans la barre d'état de Recherche | Identique (icônes de favoris lues localement hors ligne, zéro réseau) |
| **Packs OCR hors ligne en 50 langues** | `Productivité -> OCR et traduction` / Clic droit sur épingle `Langue OCR` ; `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<app-dir>\data\models\ocr\` |
| **Données du Presse-papiers persistant** | Activé/désactivé dans le Centre de contrôle de la zone de notification ; `%LOCALAPPDATA%\Tools3000\clipboard\` | `<app-dir>\data\clipboard\` |
| **Configuration et journaux de diagnostic** | `%LOCALAPPDATA%\Tools3000\config\config.json` et `%LOCALAPPDATA%\Tools3000\logs\tools3000.log` (le bouton **Donner un avis** de la barre latérale caviarde localement noms d'utilisateur, IP, e-mails et jetons) | `<app-dir>\data\config\` et `<app-dir>\data\logs\` |
| **CLI autonome et visionneuse photo** | `C:\Program Files\Tools3000\tools3000-cli.exe` (CLI/MCP) et `Tools3000_Picasa_Viewer.exe` (visionneuse autonome) | `<app-dir>\tools3000-cli.exe` et `Tools3000_Picasa_Viewer.exe` |

---

## Confidentialité et transparence réseau

- **Local d'abord, fonctions clés hors ligne** : L'indexation des fichiers, la recherche plein texte, l'historique du Presse-papiers persistant, l'OCR hors ligne, les annotations et les statistiques de saisie s'exécutent strictement sur votre machine — même sans connexion. Les connexions sortantes n'ont lieu que pour les vérifications de mise à jour configurables ou les fonctions que vous déclenchez explicitement (traduction, téléchargement à la demande de packs OCR, synchronisation cloud WebDAV/S3 optionnelle).
- **Zéro donnée personnelle, aucun pistage, aucun compte** : Aucune publicité, aucune barrière de connexion, **aucun journal d'IP, aucun identifiant d'appareil/UUID, aucun cookie et aucune télémétrie comportementale ou de flux de clics**. Aucun de vos fichiers, noms de fichiers, éléments du Presse-papiers, textes OCR ou frappes clavier n'est jamais envoyé.
- **Passerelle de mise à jour open source transparente (3 emplacements découplés à faible entropie, inspectables en direct dans l'application)** : Pour éviter les limites de débit `403` de l'API GitHub anonyme tout en comprenant les environnements réels sans prise d'empreinte d'appareil, les vérifications de mise à jour utilisent notre passerelle open source [`api.tools3000.org`](../../infra/update-worker/) avec 3 requêtes `GET` physiquement découplées et désactivables (ne stockant que des compteurs entiers unidimensionnels dans D1, zéro IP/ID) :
  ```http
  GET https://api.tools3000.org/v1/latest?v=1.6.4&a=x64&o=w11&l=en&p=setup&d=1&w=1&m=1
  GET https://api.tools3000.org/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1          # once/month, no version/OS/modules
  GET https://api.tools3000.org/v1/mod?f=cap,clp,sch,te&ocr=winml_gpu&idx=500k_2m&c=1     # once/month after 72h, no hardware/version
  ```
  Inspectez vos requêtes exactes en direct ou coupez tous les compteurs en 1 clic dans **`Paramètres -> Système -> Général -> Confidentialité et transparence des données`** (n'envoie alors que `GET /v1/latest` sans paramètres et 0 trafic `/v1/env` ou `/v1/mod`), ou désactivez la vérification automatique des mises à jour pour un trafic sortant strictement nul (0 %). Audit complet champ par champ dans **[PRIVACY.md](../PRIVACY.md)**.
- **Léger par défaut** : Chaque module s'active indépendamment et le service de recherche démarre strictement à la demande (`DEMAND_START`) afin de garder une empreinte au repos minimale.
---

## Retours et co-création

- **Signaler un bug** : Le moyen le plus rapide se trouve dans l'application — cliquez sur **`Donner un avis`** en bas à gauche de la barre latérale des Paramètres (ou **`Paramètres -> À propos -> Donner un avis`**). Vous pouvez coller des captures d'écran avec `Ctrl + V`, et Tools3000 caviarde localement noms d'utilisateur, adresses e-mail, IP et jetons avant d'exporter un paquet de diagnostic (contenant les 1 000 dernières lignes de journal) ou de pré-remplir une Issue GitHub. Vous pouvez aussi soumettre directement via le **[modèle de rapport de bug](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)**.
- **Partager des idées** : Proposez des fonctionnalités via **[Demande de fonctionnalité](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** ou rejoignez les **[GitHub Discussions](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Co-créer** : Les Pull Requests (humaines ou assistées par IA) sont chaleureusement les bienvenues — consultez le **[Guide du développeur](../DEVELOPER.md)** et le **[Guide d'empaquetage](../../packaging/README.md)**.

---

## Historique des étoiles

<a href="https://www.star-history.com/#yuan278501381/tools3000&Date">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date&theme=dark" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
   <img alt="Graphique de l'historique des étoiles de Tools3000" src="https://api.star-history.com/svg?repos=yuan278501381/tools3000&type=Date" />
 </picture>
</a>

---

## Remerciements

Tools3000 s'appuie sur des communautés et projets open source remarquables :

- **Signature de code** : Signature de code gratuite fournie par **[SignPath.io](https://signpath.io/)**, certificat délivré par **[SignPath Foundation](https://signpath.org/)**.
- **Bibliothèques open source principales** : **[FFmpeg](https://ffmpeg.org/)** (avec `x264`, `libvpx`, `Opus`, `OpenH264`), **[OpenCV](https://opencv.org/)**, **[Slint](https://slint.dev/)**, **[Lua](https://www.lua.org/)** & **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[React](https://react.dev/)**, **[Lucide Icons](https://lucide.dev/)** et **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)** (les textes complets des licences et le SBOM sont inclus dans chaque version sous `THIRD_PARTY_NOTICES.txt` et `SBOM.spdx.json`).
- **Modèles IA ouverts (téléchargements optionnels à la demande)** : **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** (`PP-OCRv6` / `PP-OCRv4`, Apache-2.0) & **[RapidOCR](https://github.com/RapidAI/RapidOCR)** (Apache-2.0) pour l'interface en 16 langues, l'OCR local hors ligne en 50 langues et **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** (`andraniksargsyan/migan`, MIT) pour le remplissage intelligent optionnel.
- **Inspirations open source** : **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)** (MIT) pour les idées d'interaction derrière le Basculement rapide (`Alt+Tab`) redimensionnable à double panneau.

---

## Documentation et licence

- **Développement, confidentialité et sécurité** : Guide de contribution dans **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)** ; compilation et architecture dans le **[Guide du développeur](../DEVELOPER.md)** ; politique de confidentialité et de transparence réseau dans **[PRIVACY.md](../PRIVACY.md)** ; politique de sécurité dans **[SECURITY.md](../../.github/SECURITY.md)** ; historique des versions sur **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**.
- **Signature de code** : Signature de code gratuite fournie par **[SignPath.io](https://signpath.io/)**, certificat délivré par **[SignPath Foundation](https://signpath.org/)**.
- **Usage acceptable** : Les fonctions intégrées d'édition de texte et de nettoyage d'image sont destinées uniquement à la documentation légitime, à la traduction et au caviardage de confidentialité pour démonstrations — jamais à la falsification de documents, discussions, relevés financiers, pièces officielles ou à la suppression de filigranes de droits d'auteur tiers (voir **[SECURITY.md](../../.github/SECURITY.md)**).
- **Licence** : Publié sous licence **[GNU GPL v3.0](../../LICENSE)** (avec [Exception de liaison Windows / WebView2](../../LICENSE-EXCEPTION.md)).
- **Soutien et Sponsoring** : Tools3000 est 100 % gratuit, open source sous GPL-3.0, sans publicité et hors ligne par défaut. S'il vous fait gagner du temps chaque jour, vous pouvez soutenir volontairement le domaine, l'infrastructure et le développement sur **[Afdian](https://ifdian.net/a/tools3000)** (cartes internationales, PayPal, Alipay et WeChat Pay).
- **Copyright** : `Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors` · [@yuan278501381](https://github.com/yuan278501381)
