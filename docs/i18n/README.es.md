<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Suite de productividad de escritorio todo-en-uno, ligera y 100% puramente nativa para Windows — construida en C++20 y Rust (GPUI 0.3 / Slint / Direct2D), cero Electron y cero WebView2**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · **Español**<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#descarga-e-instalación)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#descarga-e-instalación)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[Sitio Web Oficial](https://tools3000.org/)** · **[Comparativa y Benchmarks](https://tools3000.org/compare.html?lang=en)** · **[Descargar Última Versión](#descarga-e-instalación)** · **[Catálogo Completo (28 Herramientas y 15 Demos)](../FEATURES.md)** · **[Preguntas Frecuentes FAQ](#preguntas-frecuentes-faq)** · [Privacidad](../PRIVACY.md) · [Guía para Desarrolladores](../DEVELOPER.md)

</div>

<br />

Tools3000 unifica **búsqueda instantánea en NTFS y recursos compartidos SMB/NAS/UNC y puntos de montaje para archivos, apps, comandos, marcadores, búsqueda Web y Centro de Inicio Rápido (además de IPC de Everything en Directory Opus 13, escritura directa para buscar en el Explorador, CLI y MCP de IA local), búsqueda de contenido en documentos, vista previa QuickLook nativa (Explorador / DOpus 13 / 360 Desktop), historial persistente del portapapeles con Papelera, To Do nativo con planificación por IA, Traductor independiente multimotor, Flujos de Acción 2.0 y Super Panel por aplicación (disparo directo al soltar la selección de región y disparadores transparentes `Alt + Arrastre Izquierdo`), Expansor de Texto con comodines/regex y ejecución de scripts, Gestor de Ventanas opcional (SnapZones / Workspaces / Alt+Tab Fluent), Remapeador de Ratón y Teclado (con grupos multi-app y `F13–F24`), salto rápido en cuadros de diálogo de archivo (incluido WPS), Desbloqueo de Archivos sin residencia en memoria, Captura con Desplazamiento 2.0 (retroceso y relleno bidireccional/omnidireccional) y Mesa de Collage, anotación precisa y pines de 120Hz (con reproducción GIF y reanotación in situ), OCR sin conexión en 50 idiomas y traducción 1:1 in situ, Estudio de grabación con zoom automático, gestos globales de ratón/rocker y Esquinas Activas de 8 zonas en varios monitores, y un visor de fotos Picasa independiente en Rust `<2 MB` opcional** en una sola suite nativa cohesionada para Windows. Construido 100% de forma nativa sobre **C++20 + Rust (GPUI 0.3 / Slint / Direct2D)** con **cero Electron y cero sobrecarga de WebView2**, alojamiento de UI Medium-IL con privilegios mínimos, aislamiento fuera de proceso ante fallos de Shell/COM, recuperación automática ante cierres en pines y Estudio, Modo Portátil real sin fugas, interfaz en 16 idiomas (incluido árabe RTL) y soporte total para `x64` / `ARM64` y Windows Server multisesión.

> **Instalación Rápida** — Descarga **[Instalador `.exe` / Portátil `.zip` (Última Versión)](https://github.com/yuan278501381/Tools3000/releases/latest)** o instala mediante **Scoop** (manifiesto `winget install Yy1.Tools3000` incluido en [`packaging/winget/`](../../packaging/winget/)):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## De un Vistazo

<p align="center">
  <img src="https://assets.tools3000.org/images/es-ES/feature_bento_overview.png" alt="Resumen de Capacidades Clave de Tools3000" width="100%" />
</p>

## Capacidades Clave y Demos en Vivo

| Dominio | Capacidades Puramente Nativas Incluidas (Cada Módulo Se Activa/Desactiva por Separado) |
| :--- | :--- |
| **Búsqueda y Vista Previa** | `Alt + Space` / `Win + S` búsqueda nivel Everything en NTFS + **SMB/NAS/UNC y puntos de montaje**, **IPC de Directory Opus 13**, Centro de Inicio Rápido, escribir para buscar en el Explorador, escaneo de texto completo `content:` en Rust SIMD, marcadores offline con Favicon real, QuickLook nativo GPUI con `Space` (Explorador / DOpus 13 / 360 Desktop), salto `Ctrl + G` en diálogos de archivo (incl. WPS) y CLI MCP de IA local de 350 KB |
| **Captura, Pines y Estudio** | `F1` anotación con ajuste inteligente (Flechas Sólidas y Huecas, Borrador Inteligente, marcos Beauty Shells de línea fina/borde rasgado, UI de cristal esmerilado), **Captura con Desplazamiento 2.0** (vertical/horizontal/omnidireccional con retroceso y radar de vista) y **Mesa de Collage**, `F3` pines 120Hz sin bordes/agrupados (reanotación in situ, zoom 1% con `Alt+Rueda`, reproducción GIF, recuperación tras fallos y papelera `Shift+F3`), Estudio auto-zoom sin marca de agua (MP4 / GIF / WebP) |
| **OCR y Traducción** | OCR offline local PP-OCRv6 en 50 idiomas (degradación automática en GPU lenta, tablas Markdown/CSV, traducción en 1 clic en el panel de texto y OCR Vision multimodal opcional), traducción limpia 1:1 in situ sobre la captura, más Traductor GPUI independiente multimotor (`Alt + Shift + T`: Claude / BYOK / Ollama / Glosario / Anki) |
| **Flujos, Portapapeles y Entrada** | **Flujos de Acción 2.0** y **Super Panel por aplicación** (disparo directo al soltar la región, disparadores transparentes `Alt + Arrastre Izquierdo` y sandbox en vivo), `Alt + V` / `Win + V` portapapeles Rust de 5.000 elementos (Papelera y densidad por categoría), To Do nativo (`Alt + Shift + D`, planificación IA y sincronización MS To Do), **Expansor de Texto** (15 macros, comodines/regex y ejecución de scripts), gestos globales de ratón/rocker, **Esquinas Activas de 8 zonas**, **Remapeador de Ratón y Teclado** (grupos multi-app y `F13–F24`) |
| **Ventanas, Resiliencia y Visor** | Gestor de Ventanas opcional Rust + Slint (SnapZones + cambio de diseño con rueda, Workspaces verificados, Fluent `Alt+Tab` / ``Alt+` `` — 0 RAM apagado), **UI Medium-IL + aislamiento Shell/COM fuera de proceso + Modo Portátil real**, Desbloqueo de Archivos sin proceso residente, zoom en vivo 2.2x `Doble Ctrl` y Keycast, Visor Picasa Rust independiente `<2 MB` (con impresión nativa) |

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/search_demo.webp" alt="Búsqueda instantánea y vista previa QuickLook con Espacio" width="100%" /><br />
      <sub><b>Búsqueda Instantánea y QuickLook Nativo</b> · Archivos, apps, marcadores offline y Búsqueda Web</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/ocr_live_text_demo.webp" alt="OCR sin conexión en 50 idiomas y Texto Vivo" width="100%" /><br />
      <sub><b>OCR Sin Conexión en 50 Idiomas y Texto Vivo</b> · Selecciona, anota, CSV de tablas y OCR Vision</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/translate_demo.webp" alt="Traducción 1:1 limpia in situ sobre capturas de pantalla" width="100%" /><br />
      <sub><b>Traducción 1:1 In Situ y Multimotor</b> · Superposición segura para código + ventana GPUI independiente</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/screen_recording_demo.webp" alt="Grabador de pantalla y Estudio con zoom automático" width="100%" /><br />
      <sub><b>Grabador de Pantalla y Estudio Auto-Zoom</b> · Zoom elástico al cursor, MP4, GIF compacto y WebP</sub>
    </td>
  </tr>
</table>

> **Explora el Escaparate Completo**: Consulta **las 15 demos animadas en vivo, los detalles de los 17 módulos, atajos predeterminados, rutas de datos locales y la matriz completa de sustitución de 28 funciones** en **[docs/FEATURES.md](../FEATURES.md)**.

<details>
<summary><b>Resumen Rápido: 10 Utilidades Clásicas Reemplazadas y Límites Honestos</b> (Matriz completa de 28 elementos en docs/FEATURES.md)</summary>
<br />

| Utilidad Clásica | Cubierto por Tools3000 (GPL-3.0) | Cuándo Conservar la Herramienta Dedicada |
| :--- | :--- | :--- |
| **Everything** | `Alt+Space` / `Win+S` indexación NTFS MFT/USN + **SMB/NAS/UNC y puntos de montaje**, **IPC Directory Opus 13**, fonética, `bm:`, `content:` y MCP de 350 KB (`DEMAND_START`) | Servidor LAN HTTP/ETP, listas EFU o preindexación de EXIF/hashes |
| **Ditto / Win+V** | `Alt+V` / `Win+V` historial Rust de 5.000 elementos, **deshacer con Papelera**, pegado combinado, grupos, densidad por categoría y pegado al renombrar sin perder foco | Sincronización LAN P2P Friends o hooks ChaiScript |
| **Snipaste / PixPin** | `F1` anotación (Beauty Shells fina/rasgada), **Captura con Desplazamiento 2.0 (retroceso omnidireccional)**, **Mesa de Collage**, `F3` pines 120Hz sin bordes/agrupados (reedición in situ, GIF, recuperación tras fallos), OCR de 50 idiomas y traducción 1:1 | Paridad macOS/Linux, OCR a Word/LaTeX o cadenas CLI personalizadas de captura |
| **WGestures / StrokesPlus** | Arrastre con botón derecho, **captura de caja delimitadora** y gestos rocker de 3 posiciones, bypass 0ms en 33 apps CAD/3D, **Esquinas Activas de 8 zonas**, rueda en borde y Lua `t3k.*` | Bordes de fricción multimodales por toque/trazo |
| **ShareX / FocuSee** | Grabación sin marcas de agua, Keycast y Estudio auto-zoom fluido con **recuperación ante fallos** (MP4 / GIF / WebP) | 80+ hosts de subida automática, recorte IA de cámara web PiP/teleprompter o enlaces de vídeo en la nube |
| **Picasa / FastStone** | Visor independiente Rust+D2D `<2 MB` opcional (41 formatos, 4K HiDPI, **impresión nativa**, OCR `Ctrl+Shift+O`) | Gestión completa de catálogos de álbumes, reconocimiento facial o edición RAW por lotes |
| **Listary / File Locksmith** | `Ctrl+G` / `Ctrl+Shift+G` salto en Abrir/Guardar, **WPS** y WinRAR, **escribir para buscar en el Explorador** y Centro de Inicio Rápido; Desbloqueo de Archivos con 0 RAM | Ecosistema completo de plugins externos de Listary o forense de handles en controlador de kernel |
| **Espanso / Snippets AHK** | Expansor de Texto visual GUI (15 macros, **disparadores comodín/regex y ejecución stdout de scripts**, equivalencia de puntuación CJK, omisión en gestores de contraseñas) | Formularios YAML interactivos o sincronización de configuración entre Linux/macOS |
| **PowerToys (Ventanas/Peek)** | SnapZones opcional Rust+Slint (cambio por rueda), Workspaces verificados, Fluent `Alt+Tab` y GPUI QuickLook (**Explorador / DOpus 13 / 360 Desktop**) | Herramientas operativas de nicho de PowerToys (MWB, Hosts/Env) o gestores tiling tipo i3 |
| **AutoHotkey / CapsLock+** | **Remapeador visual de Ratón y Teclado** opcional (**grupos multi-app**, `F13–F24`, capa `Caps+IJKL`) y **flujos directos `Alt+Arrastre`** (0 hooks apagado) | Lenguajes completos de macros programables o remapeo en firmware QMK/VIA |

</details>

---

## Benchmarks en Hardware Real

Un micronúcleo nativo C++20 + Rust frente a 8 utilidades independientes — medido en **40 ejecuciones aisladas en hardware real Windows 11** sobre **3,08 millones de archivos NTFS reales** con transparencia total en Private WS, Private Commit y GPU VRAM:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

> **Nota sobre la Arquitectura Puramente Nativa v1.7.0**: Las 40 ejecuciones aisladas anteriores se conservan tal cual de nuestra auditoría de hardware **v1.5.7 / v1.6.x** (cuando Tools3000 aún utilizaba un host WebView2 gestionado) — nunca inventamos cifras sin medir. En **v1.7.0**, todos los runtimes de WebView2 / Edge se han eliminado físicamente en favor de **Rust GPUI 0.3 + Slint + Direct2D** puramente nativos, suprimiendo por completo los ~312 MB históricos de commit oculto de WebView2 y los 155 s de espera al cerrar. Explora de forma interactiva en **[tools3000.org/compare.html](https://tools3000.org/compare.html?lang=en)** o audita el **[Informe Completo de 40 Pruebas en Hardware](../BENCHMARK_AND_COMPARISON.md)**.

---

## Descarga e instalación

- **Scoop (Recomendado — modo portátil real con configuración persistente en `data/` entre actualizaciones)**:
  ```powershell
  scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
  ```
- **WinGet**: Los manifiestos oficiales `Yy1.Tools3000` están en [`packaging/winget/`](../../packaging/winget/) (verificados con `winget validate` en cada lanzamiento; tras integrarse en `microsoft/winget-pkgs`, ejecuta `winget install Yy1.Tools3000`).
- **GitHub Releases ([Última Estable](https://github.com/yuan278501381/Tools3000/releases/latest))**:
  - `Tools3000-vX.Y.Z-Setup.exe` — Instalador estándar con selección de componentes, inicio automático y actualizaciones fluidas (limpia automáticamente archivos heredados de WebView2).
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — Archivo portátil descomprimir-y-ejecutar que guarda todos los datos en `data/`, con actualización rápida integrada desde `Configuración -> Acerca de`.
  - `SHA256SUMS.txt` — Sumas criptográficas de comprobación para cada artefacto.
  - **Canal Pre-release / Beta**: Las compilaciones de prueba anticipadas se publican como GitHub Pre-releases (`vX.Y.Z-beta.N`) y pueden activarse opcionalmente en `Configuración -> Acerca de -> Canal de Actualización` sin afectar a los usuarios estables.

> **Requisitos del Sistema**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025; soporte nativo en código fuente para `x64` y `ARM64` (GitHub Releases ofrece binarios precompilados `x64`; los equipos ARM64 pueden compilar nativamente con la [Guía para Desarrolladores](../DEVELOPER.md) o ejecutar `x64`). **100% puramente nativo en C++20 + Rust (GPUI 0.3 / Slint / Direct2D) — no requiere Electron ni runtime WebView2.** Incluye 16 idiomas de interfaz (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`, `de-DE`, `fr-FR`, `pl-PL`, `tr-TR`, `vi-VN`, `it-IT`, `id-ID`, `ar-SA`) ajustados automáticamente a la configuración regional de Windows.

### Verificación de Seguridad y Confianza

Política completa de auditoría en **[SECURITY.md](../../.github/SECURITY.md)**:

1. **Canales Oficiales y SHA-256**: Descarga únicamente desde **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/)** o **Scoop**, y comprueba con `Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256` frente a `SHA256SUMS.txt`.
2. **VirusTotal y SPDX SBOM**: El SHA-256 de cada artefacto puede inspeccionarse públicamente en **[VirusTotal](https://www.virustotal.com/)**, y cada versión incluye `SBOM.spdx.json` y `THIRD_PARTY_NOTICES.txt`.
3. **Política de Firma de Código (SignPath Foundation)**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**. Las versiones firmadas públicamente se compilan de forma transparente en runners alojados en GitHub Actions ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)); Committers, Reviewers & Approvers: [Yy1 (@yuan278501381)](https://github.com/yuan278501381). Mientras una nueva versión construye reputación en SmartScreen, comprueba `SHA256SUMS.txt` y haz clic en **Más información -> Ejecutar de todas formas**, o compila desde el código fuente.
4. **Política contra Comentarios Maliciosos**: Los mantenedores **nunca** te pedirán en Issues o Discussions que pulses `Win+R` ni que ejecutes un comando externo de PowerShell (`irm ... | iex`). Cualquier comentario de ese tipo es spam automatizado de malware: no lo ejecutes nunca y repórtalo de inmediato.

---

## Preguntas frecuentes (FAQ)

### 1. Con tantas funciones integradas, ¿no se ralentizarán entre sí, inflarán la RAM o harán caer toda la app a la vez?
No. Tools3000 está diseñado alrededor de **aislamiento modular estricto y cero carga inactiva**:
- **Apagado significa coste cero**: Cada módulo tiene un interruptor independiente. Los módulos desactivados generan **0 procesos, 0 hooks y 0 MB de RAM** (por ejemplo, el Gestor de Ventanas / `Tools3000_WindowKit.exe` está completamente desactivado por defecto con cero procesos hasta que lo habilites).
- **Aislamiento de procesos, contención de fallos y recuperación WAL**: Los subsistemas pesados o de alto riesgo están desacoplados físicamente del micronúcleo `Tools3000.exe`: las superficies de UI corren en `Tools3000_GpuiHost.exe` con privilegios mínimos Medium-IL (conservando arrastrar y soltar global incluso con el núcleo elevado), la gestión de ventanas corre en `Tools3000_WindowKit.exe`, la indexación NTFS/SMB en `Tools3000_Service.exe`, y las llamadas Shell/COM de terceros de alto riesgo junto con tareas de OCR / grabación / codificación se ejecutan en workers aislados de vida corta (0 MB en reposo) que nunca bloquean ni derriban la aplicación principal. Los pines de escritorio y el Estudio de Pantalla guardan instantáneas de recuperación para que tu trabajo sobreviva a cierres inesperados.
- **Puramente nativo sin WebView2, actualizaciones Ed25519 y recorte en ruta fría**: Desde la v1.7.0 hay cero Electron y cero WebView2; las actualizaciones integradas verifican firmas oficiales de manifiesto Ed25519, el modo portátil permanece 100% libre de fugas dentro de `data/` y la recuperación `trimWorkingSet` en ruta fría devuelve la memoria física ociosa a Windows al finalizar tareas pesadas.

### 2. ¿Por qué recomienda Tools3000 ejecutarse como Administrador? ¿Puedo usarlo sin permisos de administrador?
Sí — la mayoría de las funciones cotidianas trabajan sin problemas con permisos de usuario estándar. La elevación solo es necesaria para dos límites de seguridad concretos de Windows:
1. **Indexación instantánea NTFS MFT / USN**: La lectura directa de la MFT requiere acceso elevado al volumen, lo cual Tools3000 ya desacopla en el servicio de Windows **`Tools3000_SearchService`** estrictamente bajo demanda (`DEMAND_START`): nunca arranca al iniciar Windows y solo se lanza cuando invocas la Búsqueda de forma explícita.
2. **Windows UIPI (Aislamiento de Privilegios de la Interfaz de Usuario)**: Windows impide que procesos estándar envíen entradas o intercepten gestos/atajos sobre ventanas elevadas (como el Administrador de tareas, terminales o IDEs elevados). Ejecutarlo elevado permite que los gestos de ratón, atajos globales, remapeo de teclado y Desbloqueo de Archivos funcionen sin fricción sobre aplicaciones elevadas. Sin elevación, todo lo demás funciona normalmente excepto las acciones dirigidas a ventanas elevadas.

### 3. ¿Modifica Tools3000 la configuración de mi sistema Windows o el Registro? ¿Qué toca exactamente?
Tools3000 sigue una política estrictamente no invasiva: **nunca escribe en `C:\Windows\Fonts`, nunca inyecta DLLs en `explorer.exe` y nunca modifica Directivas de Grupo ni `hosts`**. El **ZIP Portátil realiza cero escrituras en `HKLM`**.
- **Escrituras en ejecución solo para el usuario (`HKCU`, todas opcionales y limpiadas automáticamente al desactivar)**: inicio opcional `HKCU\...\Run`, menús contextuales puramente estáticos del Explorador para Desbloqueo de Archivos (`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`) y Fijar Imagen con Clic Derecho (`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`), y asociaciones/preferencias opcionales del Visor Picasa.
- **Solo Instalador Estándar**: registra metadatos estándar de desinstalación en Windows, el servicio bajo demanda `Tools3000_SearchService` (`DEMAND_START`) y una Tarea Programada opcional de inicio automático. Desactivar cualquier función o desinstalar limpia y restaura sus entradas por completo.

### 4. ¿Cómo hago una copia de seguridad o migro toda mi configuración, gestos, listas To Do e historial del portapapeles a un PC nuevo?
Abre **`Configuración -> Sistema -> General -> Copia de Seguridad y Sincronización`** para usar el formato unificado y configurable **`.t3kpack` v2** (retrocompatible con instantáneas `.t3kbak` anteriores):
- **Selección granular**: Elige qué módulos incluir (configuración general, atajos, gestos de ratón y scripts Lua, Expansor de Texto, listas To Do, diseños/Workspaces del Gestor de Ventanas, etc.) y filtra el historial persistente del portapapeles por **Texto / Color / Imagen / Archivo**.
- **Destinos flexibles y cifrado E2E**: Exporta/importa un único archivo local `.t3kpack`, sincroniza mediante carpetas locales en la nube (OneDrive, Google Drive, Dropbox, iCloud, Nutstore) o conecta tu propio almacenamiento **WebDAV** o **compatible con S3** con cifrado local extremo a extremo **AES-256-GCM** opcional. Las credenciales quedan protegidas con Windows DPAPI y cada restauración guarda primero una instantánea local de seguridad previa.

### 5. ¿Qué peticiones de red realiza Tools3000 y puede funcionar 100% sin conexión?
Las capacidades principales (búsqueda de archivos/contenido, portapapeles, To Do, OCR offline, anotaciones, grabación, gestos, visor) funcionan **100% sin conexión, sin cuentas, sin anuncios, sin registros de IP y sin IDs/UUIDs de dispositivo**. Nunca se sube nada de tus archivos, portapapeles, capturas ni pulsaciones. Las comprobaciones opcionales de actualización usan nuestra pasarela open-source [`api.tools3000.org`](../../infra/update-worker/) con tres ranuras de contadores enteros de baja entropía físicamente desacopladas; puedes inspeccionar tus peticiones exactas en vivo y desactivar los contadores anónimos en un clic dentro de **`Configuración -> Sistema -> General -> Privacidad y Transparencia de Datos`**, o desactivar la búsqueda automática de actualizaciones para lograr 100% cero tráfico saliente. Auditoría completa campo por campo en **[PRIVACY.md](../PRIVACY.md)**.

---

## Comentarios, Historia y Créditos Open-Source

<details>
<summary><b>Por qué creé Tools3000</b> — Reemplazar una bandeja saturada de herramientas sueltas por una sola suite nativa cohesionada</summary>
<br />
Tras diez años con Everything y saltando entre Snipaste, FastStone, ShareX, Ditto, WGestures, AutoHotkey, PowerToys y Picasa, me cansé de la bandeja saturada, los conflictos de hooks, los visores con anuncios y la pesadez de Electron. Construido desde cero en C++20 + Rust y usado a diario por mí mismo, Tools3000 es hoy la única utilidad de productividad que queda en mi bandeja del sistema. Los informes de errores y Pull Requests (humanos o asistidos por IA) son siempre bienvenidos.
</details>

- **Comentarios y Cocreación**: Haz clic en **`Enviar comentarios`** en la esquina inferior izquierda de Configuración para envío por doble canal (**GitHub Issue** o **Envío Instantáneo sin Registro**) con 10 reglas locales automáticas de ocultación de privacidad y adjuntos de múltiples imágenes con `Ctrl+V`, o abre un **[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** / **[Discussion](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Apoyo y Patrocinio**: Tools3000 es 100% gratuito, código abierto GPL-3.0, sin anuncios y offline-first. Si te ahorra tiempo cada día, puedes ayudar opcionalmente a cubrir dominios, infraestructura y costes de desarrollo con IA en **[Afdian](https://ifdian.net/a/tools3000)** (admite WeChat Pay, Alipay, tarjetas internacionales y PayPal).
- **Agradecimientos**: Free code signing provided by **[SignPath.io](https://signpath.io/)** / **[SignPath Foundation](https://signpath.org/)**. Construido con **[GPUI](https://www.gpui.rs/)**, **[Slint](https://slint.dev/)**, **[FFmpeg](https://ffmpeg.org/)**, **[OpenCV](https://opencv.org/)**, **[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[Lucide Icons](https://lucide.dev/)**, **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**, **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)**, **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** e inspirado en **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)**.
- **Documentación y Licencia**: **[Funciones Completas](../FEATURES.md)** · **[Guía para Desarrolladores](../DEVELOPER.md)** · **[Arquitectura Puramente Nativa](../ARCHITECTURE_V2_NATIVE.md)** · **[PRIVACY.md](../PRIVACY.md)** · **[SECURITY.md](../../.github/SECURITY.md)** · **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)** · Publicado bajo **[GNU GPL v3.0](../../LICENSE)** (con [Excepción de Enlace del Sistema Windows](../../LICENSE-EXCEPTION.md)).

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
