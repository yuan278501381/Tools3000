<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Suite de productividad nativa todo-en-uno y ultraligera para Windows**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · **Español**<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#descarga-e-instalación)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#descarga-e-instalación)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[Sitio Web Oficial](https://tools3000.org/)** · **[Comparativa y Benchmarks](https://tools3000.org/compare.html?lang=en)** · **[Descargar última versión](#descarga-e-instalación)** · [Vista general](#vista-general) · [Demostraciones](#demostraciones) · [Seguridad y verificación](#verificación-de-seguridad-y-confianza) · [Por qué lo creé](#por-qué-creé-tools3000) · [Qué reemplaza](#qué-reemplaza-tools3000) · [Contribuir](#comentarios-y-cocreación) · [Guía para desarrolladores](../DEVELOPER.md)

</div>

<br />

Tools3000 integra en una sola aplicación nativa para Windows las herramientas esenciales de uso diario: **búsqueda instantánea de archivos, apps, comandos del sistema y marcadores con iconos reales de cada sitio (con Live Watch, 3 modos de RAM y CLI / MCP), búsqueda de contenido en documentos, portapapeles que sobrevive a reinicios, búsqueda inline en diálogos Abrir/Guardar, desbloqueo de archivos ocupados, captura con desplazamiento, anotación precisa de capturas, fijación en pantalla con grupos de pines, OCR sin conexión en 8 idiomas y traducción limpia in situ, grabación de pantalla con Estudio de zoom automático (MP4, GIF para mensajería y WebP animado), gestos globales de ratón y visor ligero Picasa en Rust**. Funciona localmente en lo esencial, sin rastreo personal ni anuncios, admite rutas y nombres de usuario con tildes, ñ u otros alfabetos, consume apenas una docena de MB de RAM en reposo (con modo reposo de 0 MB para el servicio de búsqueda) y funciona tanto en PCs personales (`x64` y `ARM64`) como en entornos Windows Server multiusuario.

---

## Vista general

<p align="center">
  <img src="https://assets.tools3000.org/images/es-ES/feature_bento_overview.png" alt="Resumen de las 15 Herramientas Principales de Tools3000" width="100%" />
</p>

---

## Comparativa real de rendimiento y memoria

1 micronúcleo nativo en C++20 + Rust frente a 8 utilidades independientes — **40 pruebas aisladas en hardware real con Windows 11** y **3,08 millones de archivos NTFS** (divulgación transparente de Private WS, Private Commit y VRAM):

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

> **Explorar de forma interactiva**: Abre la **[Comparativa de 11 herramientas y calculadora de RAM (tools3000.org/compare.html)](https://tools3000.org/compare.html?lang=en)**, consulta los **[picos de carga real y la tabla de sustitución](#qué-reemplaza-tools3000)** o lee el **[informe completo de 40 pruebas](../BENCHMARK_AND_COMPARISON.md)**.

---

## Demostraciones

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/search_demo.webp" alt="Búsqueda instantánea de archivos, apps, comandos y marcadores con Favicon y vista previa con Espacio" width="100%" /><br />
      <sub><b>Búsqueda Instantánea y Vista Previa</b> · Apps, marcadores con Favicons reales, Live Watch y vista previa de ZIP y fuentes con Espacio</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/ocr_live_text_demo.webp" alt="OCR sin conexión en 8 idiomas, selección y edición directa" width="100%" /><br />
      <sub><b>OCR Sin Conexión en 8 Idiomas</b> · Detecta idiomas automáticamente offline; copia, subraya con línea ondulada o edita en el sitio</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/scroll_capture_demo.webp" alt="Captura con desplazamiento automático y recorte no destructivo" width="100%" /><br />
      <sub><b>Captura con Desplazamiento</b> · Unión automática con vista previa en vivo y recorte no destructivo</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/screen_recording_demo.webp" alt="Grabación de pantalla y Estudio con zoom automático" width="100%" /><br />
      <sub><b>Grabación y Estudio Auto-Zoom</b> · Zoom inteligente en clics y exportación a MP4, GIF y WebP animado</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/content_search_demo.webp" alt="Búsqueda en contenido de documentos con copia en un clic" width="100%" /><br />
      <sub><b>Búsqueda de Contenido</b> · Busca dentro de PDF, Word, Excel y código fuente con copia de línea en un clic</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/capture_markup_demo.webp" alt="Anotación precisa con lupa óptica discontinua y mosaico" width="100%" /><br />
      <sub><b>Anotación Precisa</b> · Ajuste automático a controles, lupa óptica discontinua, mosaico de privacidad y pasos numerados</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/pin_groups_demo.webp" alt="Pines en pantalla con filtrado por grupos y mosaico automático" width="100%" /><br />
      <sub><b>Pines en Pantalla y Grupos</b> · Fija referencias arriba (F3), filtra por color de grupo y ordena en cuadrícula en un clic</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/mouse_gesture_demo.webp" alt="Gestos globales de ratón y volumen con rueda en el borde" width="100%" /><br />
      <sub><b>Gestos Globales de Ratón</b> · Cancelar al pausar activo por defecto, cambio inteligente a ventanas abiertas y volumen en el borde</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/translate_demo.webp" alt="Traducción de capturas in situ 1:1 con protección de código" width="100%" /><br />
      <sub><b>Traducción de Capturas In Situ</b> · Motores gratuitos sin clave + BYOK, superposición limpia 1:1, protección de código y cambio en 0 ms</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/clipboard_demo.webp" alt="Portapapeles persistente con pegado combinado Shift/Ctrl" width="100%" /><br />
      <sub><b>Portapapeles Persistente (Alt + V)</b> · Persiste tras reinicios, pegado combinado Shift/Ctrl, Rich Text y control en bandeja</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/dialog_enhancer_demo.webp" alt="Asistente de Diálogos con búsqueda inline estilo Listary" width="100%" /><br />
      <sub><b>Asistente de Diálogos</b> · Búsqueda y salto de carpetas estilo Listary en Abrir/Guardar sin sobrescribir el nombre del archivo</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/file_locksmith_demo.webp" alt="Desbloqueo de Archivos y control rápido en bandeja" width="100%" /><br />
      <sub><b>Desbloqueo de Archivos</b> · Detecta qué app bloquea un archivo desde el menú contextual, búsqueda o página dedicada y libéralo en 1 clic</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/text_expander_demo.webp" alt="Expansor de Texto Global: expansión instantánea de snippets, macros dinámicas y cero contaminación del historial" width="68%" /><br />
      <sub><b>Expansor de Texto</b> · Escribe <code>;date</code> o <code>;sig</code> en cualquier app con macros dinámicas, protección de contraseñas y cero contaminación del portapapeles</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/window_manager_demo.webp" alt="Gestor de Ventanas Nativo: SnapZones magnético, captura de Espacios de Trabajo y Alt+Tab Fluent" width="100%" /><br />
      <sub><b>Gestor de Ventanas (Opcional)</b> · SnapZones magnético 1:1, captura de Espacios con borde rojo y Alt+Tab / Alt+` Fluent (0 VRAM, 0 RAM apagado)</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/caps_layer_demo.webp" alt="CapsLayer: navegación ergonómica con CapsLock + IJKL y perfiles por aplicación" width="100%" /><br />
      <sub><b>CapsLayer (Opcional)</b> · CapsLock + IJKL para flechas y edición sin mover las muñecas, con perfiles por app (0 hooks apagado)</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/picasa_viewer_demo.webp" alt="Visor Rust &lt;2 MB Independiente (FastStone / Picasa)" width="100%" /><br />
      <sub><b>Visor de Fotos &lt;2 MB</b> · EXE único sin dependencias ni anuncios · fluidez Picasa, 4K nítido y 41 formatos (RAW/PSD/AVIF/SVG)</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/es-ES/presenter_zoom_demo.webp" alt="Ctrl×2 zoom interactivo en vivo, foco y Keycast nativo Direct2D" width="100%" /><br />
      <sub><b>Zoom en Vivo y Keycast (Ctrl×2)</b> · Zoom 2.2x interactivo donde clics y escritura siguen activos + anillo de foco seguro en PowerPoint</sub>
    </td>
  </tr>
</table>

| Módulo | Qué ofrece |
| :--- | :--- |
| **Búsqueda Instantánea de Archivos** | Pulsa `Alt + Space` para buscar entre millones de archivos en ms junto a apps instaladas (`app:`), 37 herramientas de Windows (`cmd:env`, etc.) y marcadores de Edge/Chrome/Brave/Vivaldi (`bm:`/`b:`, mostrando los iconos reales de cada web completamente offline). Incluye **Live Watch**, **3 modos de RAM** (hasta 0 MB en reposo), contador de aperturas, pestañas arrastrables, vista previa con `Space` (Office, PDF, código, CAD, PSD, 3D, archivos ZIP/7Z/RAR, fuentes TTF/OTF y media) y la herramienta CLI/MCP `tools3000-cli.exe` (350 KB). |
| **Búsqueda de Contenido** | Usa `content:` para buscar directamente dentro de Word, Excel, PDF, PowerPoint, CAD y código fuente con fragmentos resaltados y copia de línea en un clic. |
| **Portapapeles Persistente** | Abre con `Alt + V` (o desde el menú y panel rápido de la bandeja) manteniendo todo el historial tras reiniciar; muestra iconos reales en color y nombres legibles de las apps de origen, admite arrastrar y pegar en buscadores web, terminales e IDEs de IA, pegado combinado `Shift / Ctrl`, HTML/RTF, grupos, edición directa, `Alt + 1..9`, ocultación de fijados en otras pestañas y exclusión de apps sensibles. |
| **Expansor de Texto** | Escribe atajos cortos (`;date`, `;now`, `;sig`) en cualquier app de Windows para expandir frases y 15 macros dinámicos (`{{date+Nd}}`, `{{weekday}}`, `{{uuid}}`, `{{timestamp}}`, `{{user}}`, portapapeles y `{{cursor}}`) con vista previa en vivo, conservación opcional del delimitador, pausa automática en gestores de contraseñas y cero ganchos/RAM al desactivar. |
| **Gestor de Ventanas (Opcional · Apagado por Defecto)** | Motor independiente Rust + Slint Fluent (sin WebView2 ni GPU VRAM; 0 procesos y 0 RAM desactivado): **SnapZones** en doble capa con lienzo magnético 1:1, captura de **Espacios de Trabajo** con borde rojo de 4px + acceso directo `.lnk`, **Alt+Tab Fluent** redimensionable (`1–9` y búsqueda) + **`Alt+``** por app y bordes de foco sin retardo. |
| **CapsLayer (Opcional · Apagado por Defecto)** | Convierte `CapsLock` en una capa ergonómica de flechas (`I/J/K/L`), edición y atajos con perfiles automáticos por aplicación; desactivado por defecto con 0 hooks. |
| **Asistente de Diálogos** | Añade automáticamente una barra de acceso rápido con búsqueda inline de carpetas estilo Listary en los cuadros Abrir / Guardar Como / Elegir Carpeta de Windows y en los propios diálogos de Tools3000, protegiendo siempre el nombre escrito al guardar. |
| **Desbloqueo de Archivos** | Cuando un archivo no te deja borrarlo, descubre qué programa lo bloquea y libéralo con seguridad: desde el menú contextual del Explorador (opcionalmente solo con `Shift + Clic Derecho`), en resultados de búsqueda o desde la página dedicada en Configuración. Consume 0 MB inactivo, no altera el sistema y limpia el menú automáticamente al desactivarlo. |
| **Captura con Desplazamiento** | Une automáticamente páginas web largas, chats y documentos con vista previa lateral en tiempo real, recorte superior/inferior no destructivo y anotación directa sobre la imagen larga. |
| **Anotación Precisa** | `F1` se ajusta automáticamente a ventanas y controles de interfaz; incluye selector de color por píxel, lupa óptica discontinua, 6 tipos de flecha, numeración autoajustable, mosaico, marcos, acciones independientes de copiar/guardar al finalizar y `Shift + F1` / `R` para regiones fijadas y recientes. |
| **Pines en Pantalla y Grupos** | Fija capturas o contenido del portapapeles siempre encima (`F3`) con zoom GPU fluido 120Hz, opacidad, paso de clics, grupos de color y alineación en cuadrícula; incorpora compresión fría sin pérdidas para decenas de pines 4K/largos e interruptor de OCR automático al fijar. |
| **OCR Local (8 Idiomas) y Traducción In Situ** | Reconocimiento 100% local con detección automática de 8 idiomas sin cambio manual (paquetes ligeros adicionales bajo demanda y cambio de idioma por clic derecho en cada pin); selecciona/copia, subraya, edita en el sitio y extrae tablas/QR, más **traducción limpia 1:1 directamente sobre la captura** (canales gratuitos + BYOK LLM), protección de código y cambio en 0 ms al original. |
| **Grabación de pantalla y Estudio** | Graba la pantalla con superposición de teclas y clics y pasa al instante al Estudio: zoom automático inteligente en clics, fondos seleccionados, edición por forma de onda y exportación a **MP4**, **GIF compacto para Discord / Slack / Telegram** y **WebP animado**. |
| **Gestos Globales de Ratón** | Mantén el botón derecho y desliza para cambiar pestañas, retroceder o cerrar ventanas; cancelar al pausar activo por defecto, cambio inteligente a ventanas ya abiertas (incluso distintos perfiles de Chrome), disparo inmediato, volumen/brillo en bordes, easter egg de 8s, pausa en juegos y scripts Lua. |
| **Presentación, Escritorio Remoto y Comentarios** | Visualización limpia de teclas y foco con doble toque en `Ctrl`; paso directo de atajos en mstsc, RustDesk, ToDesk y AnyDesk con liberación de teclas bloqueadas; botón **Comentarios** en la esquina inferior izquierda con ocultación automática local de usuario, IP, correo y tokens antes de exportar diagnósticos. |
| **Visor de Fotos Picasa (Rust · Opcional)** | Visor ligero estilo Picasa recreado en Rust + Direct2D (**solo visor, no la suite completa de Google Picasa**). **Ejecutable único de menos de 2 MB y cero dependencias externas: funciona con Tools3000 o completamente independiente en cualquier PC con Windows.** Desmarcado por defecto en el instalador; al activarlo asocia automáticamente los 41 formatos compatibles (con iconos Polaroid y panel nativo Direct2D en modo claro/oscuro). Además del zoom amortiguado en el cursor, tira de miniaturas y presentación con fundido cruzado, **añade funciones que el original nunca tuvo**: nitidez 4K High-DPI (100%–250%+), VSync 60–240 Hz, WebP / AVIF / HEIC / SVG / QOI / DDS / RAW de cámara, control de animaciones, volteo sin pérdidas e interfaz en 8 idiomas. |

---

## Descarga e instalación

### Opción 1: Gestores de paquetes (Recomendado)

- **Scoop (Disponible ahora — modo portátil real con configuración persistente en `data/`)**:

```powershell
scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000
scoop install tools3000/tools3000
```

- **Winget (Manifiestos oficiales incluidos)**: los manifiestos de `Yy1.Tools3000` en [`packaging/winget/`](../../packaging/winget/) se actualizan y validan con `winget validate` en cada lanzamiento. Una vez integrado en `microsoft/winget-pkgs`, instala con `winget install Yy1.Tools3000` (validación local: `winget install -m packaging/winget`).

### Opción 2: Descarga directa desde GitHub Releases

Obtén la última versión en **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases/latest)**:

- **Instalador estándar (`Tools3000-vX.Y.Z-Setup.exe`)** — Recomendado para el día a día, con componentes opcionales, inicio automático y actualizaciones fluidas sobre la instalación existente.
- **Archivo portátil (`Tools3000-vX.Y.Z-win-x64-portable.zip`)** — Extrae y ejecuta directamente guardando toda la configuración en la misma carpeta.
- **Sumas de verificación (`SHA256SUMS.txt`)** — Hashes SHA-256 para comprobar la integridad de cada artefacto publicado.

> **Requisitos del sistema**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025, con soporte nativo en código y compilación para `x64` y `ARM64` (GitHub Releases ofrece actualmente instalador y versión portátil precompilados para `x64`; en equipos ARM64 se puede compilar nativamente siguiendo la [Guía para desarrolladores](../DEVELOPER.md) o ejecutar la versión `x64`), requiere Microsoft Edge WebView2 Runtime integrado. La interfaz de la aplicación admite de forma nativa 8 idiomas (incluido español) y sigue el idioma del sistema de forma predeterminada.

### Verificación de seguridad y confianza

Transparencia total sin cajas negras (detalles completos en **[SECURITY.md](../../.github/SECURITY.md)**):

1. **Verificación SHA-256**: comprueba el archivo descargado frente a `SHA256SUMS.txt` en PowerShell:
   ```powershell
   Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256
   ```
2. **Inspección pública en VirusTotal**: introduce el SHA-256 en **[VirusTotal](https://www.virustotal.com/)** (o usa los enlaces directos incluidos en las notas de los próximos lanzamientos) para consultar 70+ motores de seguridad.
3. **Política de firma de código (Code Signing Policy · SignPath Foundation)**:
   - Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**.
   - **Procedencia y roles**: las compilaciones firmadas se construyen de forma transparente desde el código público en GitHub-hosted Actions runners ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)). Committers / Reviewers / Approvers: [Yy1 (@yuan278501381)](https://github.com/yuan278501381). Política de privacidad en **[PRIVACY.md](../PRIVACY.md)**.
   - *Canales oficiales y SmartScreen*: descarga solo desde GitHub Releases, `tools3000.org` o Scoop. Mientras concluye la transición del certificado de producción o en versiones recién publicadas, Windows puede mostrar «Editor desconocido»; tras verificar SHA-256 y VirusTotal, haz clic en **Más información -> Ejecutar de todas formas**, o compila desde el código fuente con la **[Guía para desarrolladores](../DEVELOPER.md)**.
4. **SPDX SBOM integrado**: tanto el instalador como el archivo portátil incluyen `SBOM.spdx.json` y `THIRD_PARTY_NOTICES.txt`.

---

## Por qué creé Tools3000

Llevo más de diez años usando **Everything** a diario. En capturas de pantalla empecé con las **Lightshot** y **Greenshot**, pasé a **FastStone Capture** por lo cómodas que eran sus anotaciones, luego cambié a **Snipaste** para poder fijar capturas en pantalla, y más tarde migré a **PixPin** por la captura con desplazamiento, el efecto lupa y el OCR; en gestos de ratón utilicé **WGestures** y **WGestures 2**, además de probar muchos grabadores de pantalla — a mitad de camino incluso probé Microsoft **PowerToys**, pero seguían faltando varias piezas clave de mi día a día y acabé de nuevo con varias utilidades residentes.

Con los visores de imágenes me ocurrió lo mismo: las alternativas gratuitas más extendidas estaban llenas de anuncios y software añadido, y desde que Google dejó de actualizar **Picasa** probé varias opciones — como **FastStone Image Viewer** e incluso el visor oficial del autor de Everything (**Void Image Viewer**) — pero ninguno se sentía tan fluido y natural como Picasa. Al final me rendí y me conformé con la app Fotos integrada de Windows. Así que aproveché para recrear con Rust + Direct2D el clásico visor ligero de Picasa (menos de 2 MB, cero dependencias y totalmente independiente), completando además lo que faltaba en el original: nitidez High-DPI y formatos modernos como WebP/AVIF/HEIC/SVG/RAW.

Un día, mirando la fila de iconos acumulados en la bandeja del sistema de Windows, pensé: **qué bien sería unir todo esto en una sola aplicación.** A eso se sumaban dos molestias cotidianas — el OCR integrado de Windows se quedaba corto en precisión y velocidad, y WGestures empezó a dejar un pequeño cuadro de texto atascado en pantalla que solo desaparecía al reiniciar el programa. Aprovechando la llegada de la IA, decidí crear esta suite todo-en-uno por mi cuenta: **Tools3000**.

Para ser totalmente sincero con quienes lo prueben: llevo **4 meses usándolo a diario**, añadiendo funciones de forma gradual y corrigiendo fallos sobre la marcha. Al principio mantenía las apps anteriores abiertas por si algo fallaba y volvía a ellas mientras lo arreglaba; **hoy mi bandeja del sistema por fin está limpia, con Tools3000 como única herramienta residente.**

Por supuesto, los entornos reales de Windows son muy complejos y seguro aparecerán nuevos casos límite. En la era de la IA podemos mejorar el proyecto juntos con mucha más agilidad — tanto si quieres **[reportar un problema en GitHub Issues](https://github.com/yuan278501381/Tools3000/issues)** como **cocrear mediante Pull Requests**, toda ayuda es bienvenida.

---

## Qué reemplaza Tools3000

Cada utilidad especializada destaca en flujos muy concretos. Tools3000 cubre más del 90% de las tareas diarias en **una sola app nativa, gratuita y GPL-3.0**, reconociendo con honestidad dónde las herramientas dedicadas siguen brillando:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-workload-3state-en.svg" alt="Tools3000 vs Competitors: 3-State Active Workload Memory Lifecycle (T0 -> Peak -> +30s & +60s)" width="100%" />
</p>

> **Explorar de forma interactiva**: Abre el **[Calculador interactivo de memoria y matriz de 11 apps](https://tools3000.org/compare.html?lang=en)** (métricas duales Private WS / Commit, duelos 1v1 y filtro de ventajas exclusivas de cada rival) o consulta el **[Informe completo de benchmarks y comparativa](../BENCHMARK_AND_COMPARISON.md)**.
>
> <details>
> <summary><b>Ver mapa visual de cobertura en 8 categorías y límites honestos</b></summary>
> <br />
> <img src="https://assets.tools3000.org/images/compare/feature-landscape-en.svg" alt="Tools3000 8-Category Feature Landscape and Honest Boundaries" width="100%" />
> </details>

| Utilidad Clásica | Flujos cotidianos cubiertos por Tools3000 | Cuándo conviene mantener la herramienta dedicada |
| :--- | :--- | :--- |
| **Everything** | `Alt + Space` para búsqueda NTFS instantánea por nombre, marcadores `bm:` y `content:` dentro de documentos, más CLI / MCP en Rust (350 KB), arrancando bajo demanda | Si necesitas servidores HTTP/ETP, indexación de propiedades EXIF/multimedia o scripts antiguos ligados a la sintaxis de `es.exe` |
| **Ditto / Windows `Win + V`** | `Alt + V` historial persistente en Rust (sobrevive reinicios) con pegado combinado `Shift / Ctrl` y borrado en lote, HTML/RTF, grupos, edición directa y `Alt + 1..9` | Si necesitas sincronización en tiempo real por red local entre varios PCs o itinerancia en la nube |
| **Snipaste / Lightshot / Greenshot** | `F1` captura y anotación, lupa discontinua, captura con desplazamiento, `F3` grupos de pines 120Hz, traducción 1:1 in situ y OCR local con edición directa | Si dependes del ajuste extremo a controles GUI heredados o flujos CLI personalizados |
| **WGestures / StrokesPlus** | Gestos con botón derecho, disparo inmediato, volumen en bordes, esquinas activas, pausa en juegos y scripts Lua | Si empleas gestos con múltiples botones simultáneos, condiciones complejas de ventana o macros históricos |
| **Grabadores (ej. ShareX)** | Grabación de pantalla, teclas en pantalla, Estudio (edición por forma de onda y zoom de cursor), exportación a MP4, GIF y WebP | Si necesitas subida automática a 80+ nubes/S3/FTP/Webhook o pipelines FFmpeg muy personalizados |
| **Picasa Photo Viewer / FastStone / Fotos de Windows** | Visor ligero Picasa opcional en Rust (< 2 MB, cero dependencias, ejecutable independiente): animaciones clásicas con 4K High-DPI, WebP/AVIF/HEIC/SVG/RAW y volteo sin pérdidas | Si necesitas la biblioteca de álbumes y reconocimiento facial de Google Picasa completo o revelado RAW profesional por lotes |
| **Listary Dialog Jump / PowerToys File Locksmith** | Búsqueda inline estilo Listary en diálogos Abrir/Guardar de Windows protegiendo el nombre al guardar; Desbloqueo de Archivos con 0 MB inactivo desde el menú contextual o página dedicada | Flujos de acciones personalizadas de Listary o inspección profunda de identificadores del kernel |
| **Espanso / Beeftext / Snippets AutoHotkey** | Expansor nativo integrado (listo para usar, cero ganchos al desactivar) con disparo inmediato o por delimitador, macros de fecha/portapapeles/cursor, exclusión automática de gestores de contraseñas, caja de pruebas y JSON | Formularios YAML complejos, salida dinámica de comandos shell o sincronización con Linux/macOS |
| **PowerToys FancyZones & Workspaces / AltTab** | Motor opcional Rust + Slint Fluent (0 VRAM, 0 RAM apagado): SnapZones 1:1 magnético, captura de Espacios con acceso directo, `Alt+Tab` con búsqueda y `1–9`, además de `Alt+`` por aplicación | Gestores de mosaico dinámico completos como GlazeWM o Komorebi |
| **AutoHotkey / SharpKeys / CapsLock+** | Capa visual CapsLayer (`Caps+IJKL`) con perfiles por aplicación sin escribir scripts (0 hooks apagado) | Macros avanzadas por código o firmware QMK/VIA |


<details>
<summary><b>Desplegar Matriz Detallada de 28 Herramientas y Límites Honestos (Clic para ver)</b></summary>
<br />

> Cada una de las 28 funciones se activa o desactiva de forma independiente (desactivado = 0 procesos, 0 hooks, 0 RAM — ideal para equipos de 8 GB / 16 GB). Explora también el **[Centro Interactivo de 28 Funciones](https://tools3000.org/compare.html?lang=en#atomic)**.

| Área | Función Específica | Herramientas Sueltas Comunes | Implementación en Tools3000 y Veredicto Honesto (Gratis, GPL-3.0) |
| :--- | :--- | :--- | :--- |
| Búsqueda | **1. Búsqueda Instantánea NTFS** | Everything / Listary | `Alt+Space` 3,08M archivos (190 MB Commit, 0 MB en reposo); usa Everything para HTTP/ETP o discos no-NTFS |
| Búsqueda | **2. Búsqueda en Contenido de Docs** | Agent Ransack / Everything 1.5 | `content:` escaneo Rust SIMD en PDF/Office/código sin descargar de la nube (Reemplazo Directo) |
| Búsqueda | **3. Lanzador de Apps, Marcadores y Comandos** | Flow Launcher / PowerToys Run / Listary | `app:` / `bm:` / `cmd:` apps, 37 comandos y marcadores offline con iconos reales (Reemplazo Directo) |
| Búsqueda | **4. Salto `Ctrl+G` en Diálogos** | Listary Pro / QuickSwitch | Salta a carpetas activas (`Ctrl+G`) o busca directorios en Abrir/Guardar sin borrar el nombre (Gratis vs Pro) |
| Búsqueda | **5. Vista Previa con `Espacio` (QuickLook)** | QuickLook / PowerToys Peek | Sin plugins: RAW/PSD/CAD/3D/ZIP/PDF, sale en 14,5 MB (42,8x menor que Peek); usa QuickLook para `.qlplugin` |
| Búsqueda | **6. Servidor Local AI MCP y CLI (350 KB)** | `es.exe` / Node MCP | Binario Rust puro para Claude / Cursor / Windsurf bloqueando `.ssh`/`.env` (Opcional) |
| Captura | **7. Captura Precisa y Áreas Fijas** | Lightshot / ShareX / Greenshot / Snipaste | `F1` ajuste inteligente, cuentagotas, lupa y áreas fijas reutilizables (Reemplazo Directo) |
| Captura | **8. 15 Anotaciones y Marcos Gratis** | ShareX / Snipaste PRO / CleanShot | Flechas, pasos, borrador OpenCV, edición de texto y marcos Canvas/macOS gratis (Gratis vs Pro) |
| Captura | **9. Captura Larga con Scroll** | ShareX / FastStone Capture | Desplazamiento auto/manual, quita cabeceras fijas y recorte sin pérdida (Reemplazo Directo) |
| Captura | **10. Pines 120 Hz y Redimensionado 8 Lados** | Snipaste | `F3` zoom 120 Hz + redimensionado 8 lados, modo fantasma y compresión 4K (-94% RAM) (Reemplazo Directo) |
| Captura | **11. 32 Grupos de Pines por Color** | Snipaste | Organiza pines en 32 grupos con alternancia rápida y mosaico en 1 clic (Reemplazo Directo) |
| Captura | **12. OCR Offline en 8 Idiomas** | PowerToys OCR / Capture2Text | PP-OCRv6 local (99,1% en idiomas latinos) + tablas gratis; para exportar Word/LaTeX usa app dedicada |
| Captura | **13. Traducción 1:1 en Captura y `Alt+X`** | DeepL / Crow Translate | Canales sin clave + BYOK/Ollama, traducción 1:1 limpia protegiendo código y `Alt+X` ligero (Gratis) |
| Grabación | **14. Grabador y GIF / WebP Compacto** | ShareX / ScreenToGif | MP4, GIF ligero para WhatsApp/Telegram/Discord y WebP sin marcas de agua (5,1 MB tras uso) |
| Grabación | **15. Estudio de Grabación Auto-Zoom** | FocuSee ($199) / Screen Studio | Auto-zoom elástico, 3D, 49 fondos, corte por audio, 0 MB VRAM al cerrar; usa FocuSee para webcam con IA |
| Grabación | **16. Zoom en Vivo (`Ctrl×2`) y Foco** | ZoomIt / Find My Mouse | Zoom 2.2x interactivo donde clics y escritura siguen activos + modo PowerPoint (Reemplazo Directo) |
| Grabación | **17. Keycast Nativo Direct2D** | Keyviz / Carnac | OSD Direct2D ultraligero (vs 206 MB WebView2 de Keyviz) acoplado en grabación (Reemplazo Directo) |
| Entrada | **18. Gestos de Ratón y Rueda en Borde** | WGestures 2 / StrokesPlus | Multibotón, pausa para cancelar, volumen en bordes y bypass 0 ms en 33 apps CAD/3D (Gratis vs Pro) |
| Entrada | **19. Scripts Lua de Gestos Gratis** | StrokesPlus.net / AutoHotkey | Motor Lua local completo vinculado a gestos — 100% gratis (Gratis vs Pro) |
| Entrada | **20. Historial Portapapeles (`Alt+V`)** | Ditto / CopyQ / `Win+V` | Persistencia en Rust, reemplaza `Win+V` limpio, pega al renombrar sin perder foco; sync LAN en Ditto |
| Entrada | **21. Expansor de Texto Visual (15 Macros)** | Espanso / Beeftext | Interfaz visual sin YAML, 15 macros dinámicas y pausa en gestores de contraseñas; Forms/Shell en Espanso |
| Entrada | **22. CapsLayer (Opcional)** | AutoHotkey / PowerToys Keyboard | Flechas `Caps+IJKL` y perfiles por aplicación con 0 hooks desactivado (Reemplazo Directo) |
| Ventanas | **23. División Magnética (`SnapZones`)** | PowerToys FancyZones | Rust+Slint (0 VRAM, 0 RAM off), sale en 30,2 MB (8,2x menor que PowerToys) (Reemplazo Directo) |
| Ventanas | **24. Capturas de `Workspaces`** | PowerToys Workspaces | Captura por carpeta/IDE + panel fijable, sale en 17,0 MB (14,5x menor) (Reemplazo Directo) |
| Ventanas | **25. `Alt+Tab` y `Alt+`` Mejorados** | AltTab / Window Hopper | Vista previa DWM en vivo, búsqueda, salto `1–9` y cambio en la misma app (Reemplazo Directo) |
| Sistema | **26. Visor de Fotos `<2 MB`** | FastStone / IrfanView / ImageGlass / Picasa | EXE Rust+D2D independiente sin anuncios, fluidez Picasa, 4K y 41 formatos (RAW/PSD/AVIF/SVG) (Reemplazo Directo) |
| Sistema | **27. Desbloqueo de Archivos (0 RAM)** | LockHunter / File Locksmith | 0 procesos en reposo; clic derecho detecta y libera archivos bloqueados (Reemplazo Directo) |
| Sistema | **28. Copia E2E en la Nube y Protección RDP** | Sincronía de pago | Respaldo AES-256 (OneDrive/WebDAV/S3) sin cuenta + libera teclas atascadas en escritorio remoto |

</details>
---

## Atajos predeterminados y ubicación de datos

Todos los atajos se pueden personalizar desde Configuración con detección de conflictos en tiempo real:

| Atajo | Acción |
| :--- | :--- |
| `Alt + Space` | Mostrar / ocultar búsqueda instantánea (admite `app:`, `cmd:`, `bm:`, `content:`; `Space` abre la vista previa) |
| `Alt + V` | Mostrar / ocultar portapapeles persistente (`Shift / Ctrl` pegado combinado y `Alt + 1..9`; también desde la bandeja) |
| `F1` | Captura de región, anotación y traducción in situ en 1 clic |
| `F3` | Fijar imagen o texto del portapapeles siempre encima |
| Doble toque en `Ctrl` | Activar / desactivar foco del cursor |
| `Ctrl + Alt + Backspace` | Liberar teclas modificadoras bloqueadas en escritorio remoto (o doble toque en `Ctrl` derecho) |

### Dónde encontrar funciones y archivos locales

Compatibilidad total con carpetas de instalación y nombres de usuario de Windows con tildes, ñ o caracteres no latinos:

| Función / Archivo | Dónde acceder / Instalación estándar | Versión portátil |
| :--- | :--- | :--- |
| **Copia de Seguridad en la Nube** | `Sistema -> General -> Copia de Seguridad en Nube y Carpeta` (detección automática de OneDrive/Google Drive/Dropbox/iCloud, WebDAV, S3 y cifrado de extremo a extremo opcional) | Igual (la versión portátil también se actualiza en el mismo sitio desde `Configuración -> Acerca de`) |
| **Política de Memoria** | `Estadísticas y Acerca de -> Política de Memoria` (calendario de solo lectura con 10 reglas de suspensión, descarga por inactividad y liberación automática) | Igual |
| **Auto-OCR en Pines y Regiones** | `Productividad -> Captura y Grabación -> Pines y Regiones Fijas` (opción «Reconocer texto automáticamente al fijar» y gestor de regiones) | Igual |
| **Desbloqueo de Archivos** | Configuración: `Sistema -> Módulos`, `Productividad -> Desbloqueo de Archivos`; centro de bandeja, clic derecho en Explorador y en Búsqueda | Igual (menú solo de usuario, 0 MB inactivo, limpieza automática al desactivar) |
| **Iconos de Búsqueda / Live / RAM** | `Productividad -> Búsqueda de Archivos` (estilo de iconos / Live Watch / memoria); interruptor Live también en la barra inferior | Igual (los iconos de marcadores se leen localmente sin conexión) |
| **Paquetes OCR Sin Conexión (8 idiomas)** | `Productividad -> OCR y Traducción` / clic derecho en pin `Idioma OCR`; `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<carpeta de la app>\data\models\ocr\` |
| **Datos del Portapapeles** | Interruptor en el centro de bandeja; `%LOCALAPPDATA%\Tools3000\clipboard\` | `<carpeta de la app>\data\clipboard\` |
| **Configuración y Registros** | `%LOCALAPPDATA%\Tools3000\config\config.json` y `%LOCALAPPDATA%\Tools3000\logs\tools3000.log` (el botón **Comentarios** anonimiza datos personales localmente) | `<carpeta de la app>\data\config\` y `<carpeta de la app>\data\logs\` |
| **CLI y Visor Independientes** | `C:\Program Files\Tools3000\tools3000-cli.exe` (CLI/MCP) y `Tools3000_Picasa_Viewer.exe` | `<carpeta de la app>\tools3000-cli.exe` y `Tools3000_Picasa_Viewer.exe` |

---

## Privacidad y Transparencia de Red

- **Local-First y Offline en lo Esencial**: la indexación de archivos, búsqueda en contenido, historial del portapapeles, OCR offline y estadísticas funcionan 100% en tu equipo. Las conexiones externas solo ocurren en comprobaciones de actualización configurables o acciones explícitas (traducción, paquetes OCR, respaldo WebDAV/S3 opcional).
- **Cero Datos Personales, Sin Rastreo y Sin Cuentas**: sin anuncios, sin inicio de sesión, **sin registros de IP, sin ID de dispositivo, sin cookies y sin telemetría de comportamiento**. Nunca se suben tus archivos, portapapeles, texto OCR ni pulsaciones.
- **Puerta de Enlace Abierta (3 Ranuras Desacopladas con Vista Previa en Vivo)**: para evitar el límite `403` de la API anónima de GitHub sin crear huellas de dispositivo, usamos nuestro gateway abierto [`api.tools3000.org`](../../infra/update-worker/) con 3 peticiones GET opcionales y físicamente desacopladas (almacenando solo contadores enteros independientes en D1, sin IP ni ID):
  ```http
  GET https://api.tools3000.org/v1/latest?v=1.6.4&a=x64&o=w11&l=es&p=setup&d=1&w=1&m=1
  GET https://api.tools3000.org/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1          # 1x/mes, sin versión/SO/módulos
  GET https://api.tools3000.org/v1/mod?f=cap,clp,sch,te&ocr=winml_gpu&idx=500k_2m&c=1     # tras 72 h, 1x/mes, sin hardware/versión
  ```
  En **`Ajustes -> Sistema -> General -> Privacidad y transparencia de datos`** puedes inspeccionar las URLs exactas de tu equipo o desactivar todo en 1 clic (`GET /v1/latest` sin parámetros y 0 tráfico en `/v1/env` y `/v1/mod`), o desactivar las actualizaciones automáticas para cero tráfico saliente. Detalle completo en **[PRIVACY.md](../PRIVACY.md)**.
- **Ligero Bajo Demanda**: cada módulo se activa/desactiva por separado y el servicio de búsqueda solo arranca cuando lo invocas.
---

## Comentarios y cocreación

- **Reportar un error**: la vía más rápida es desde la propia aplicación — haz clic en **`Enviar comentarios`** en la esquina inferior izquierda de Configuración (o en **`Configuración -> Acerca de -> Enviar comentarios`**). Admite pegar capturas con `Ctrl + V` y oculta localmente rutas de usuario, correos, IPs y tokens antes de exportar el paquete de diagnóstico (con las últimas 1000 líneas de registro) o prellenar un Issue de GitHub. También puedes reportarlo manualmente mediante la **[plantilla de Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)**.
- **Proponer mejoras**: abre un **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** o conversa en **[GitHub Discussions](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Cocrear código**: los Pull Requests son bienvenidos — consulta la **[Guía para desarrolladores](../DEVELOPER.md)** y la **[Guía de empaquetado](../../packaging/README.md)**.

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

## Agradecimientos (Acknowledgments)

Tools3000 se apoya en excelentes proyectos, comunidades y modelos de código abierto:

- **Firma de código**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**.
- **Bibliotecas open-source principales**: **[FFmpeg](https://ffmpeg.org/)** (`x264`, `libvpx`, `Opus`, `OpenH264`), **[OpenCV](https://opencv.org/)**, **[Slint](https://slint.dev/)**, **[Lua](https://www.lua.org/)** y **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)** / **[fmt](https://github.com/fmtlib/fmt)** / **[nlohmann/json](https://github.com/nlohmann/json)**, **[React](https://react.dev/)** y **[Lucide Icons](https://lucide.dev/)**, **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)** (las licencias completas y el SBOM se incluyen en `THIRD_PARTY_NOTICES.txt` y `SBOM.spdx.json`).
- **Modelos de IA abiertos (descarga opcional bajo demanda)**: **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** (`PP-OCRv6` / `PP-OCRv4`, Apache-2.0) y **[RapidOCR](https://github.com/RapidAI/RapidOCR)** (Apache-2.0) para OCR local sin conexión en 8 idiomas, y **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** (`andraniksargsyan/migan`, MIT) para relleno inteligente opcional.
- **Inspiración open-source**: **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)** (MIT) por las ideas de interacción para Quick Switch (`Alt+Tab`).

---

## Documentación y licencia

- **Desarrollo y Seguridad**: instrucciones de compilación en la **[Guía para desarrolladores](../DEVELOPER.md)**, política de seguridad en **[SECURITY.md](../../.github/SECURITY.md)** e historial en **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**.
- **Uso aceptable**: las funciones de edición de texto y limpieza de imágenes están destinadas únicamente a documentación legítima, traducción y ocultación de privacidad en demostraciones; nunca para falsificar comprobantes, chats, documentos oficiales ni eliminar marcas de agua de terceros (ver **[SECURITY.md](../../.github/SECURITY.md)**).
- **Licencia**: Publicado bajo la **[GNU GPL v3.0](../../LICENSE)** (con [excepción de enlace Windows / WebView2](../../LICENSE-EXCEPTION.md)).
- **Apoyo y Patrocinio**: Tools3000 es 100% gratuito, de código abierto GPL-3.0, sin anuncios y offline-first. Si te ahorra tiempo cada día, puedes apoyar opcionalmente el dominio, la infraestructura y el desarrollo continuo en **[Afdian](https://ifdian.net/a/tools3000)** (tarjetas internacionales, PayPal, Alipay y WeChat Pay).
- **Derechos de autor**: `Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors` · [@yuan278501381](https://github.com/yuan278501381)
