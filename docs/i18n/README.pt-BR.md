<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Suíte de produtividade desktop tudo-em-um, leve e 100% puramente nativa para Windows — construída em C++20 & Rust (GPUI 0.3 / Slint / Direct2D), zero Electron e zero WebView2**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · **Português (Brasil)** · [Español](README.es.md)<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#download-e-instalação)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#download-e-instalação)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[Site Oficial](https://tools3000.org/)** · **[Comparativo & Benchmarks](https://tools3000.org/compare.html?lang=en)** · **[Baixar Mais Recente](#download-e-instalação)** · **[Catálogo Completo (28 Ferramentas & 15 Demos)](../FEATURES.md)** · **[Perguntas Frequentes FAQ](#perguntas-frequentes-faq)** · [Privacidade](../PRIVACY.md) · [Guia do Desenvolvedor](../DEVELOPER.md)

</div>

<br />

O Tools3000 unifica **busca instantânea em NTFS e compartilhamentos SMB/NAS/UNC & pontos de montagem para arquivos, apps, comandos, favoritos, busca na Web e Hub de Início Rápido (além de IPC Everything no Directory Opus 13, digitar para buscar no Explorer, CLI e MCP de IA local), busca no conteúdo de documentos, pré-visualização QuickLook nativa (Explorer / DOpus 13 / 360 Desktop), histórico persistente da área de transferência com Lixeira, To Do nativo com planejamento por IA, Tradutor independente multi-motor, Fluxos de Ação 2.0 e Super Painel por aplicativo (disparo único ao soltar a seleção de região e gatilho transparente `Alt + Arrastar Esquerdo`), Expansor de Texto com curingas/regex e execução de scripts, Gerenciador de Janelas opcional (SnapZones / Workspaces / Alt+Tab Fluent), Remapeador de Mouse e Teclado (com grupos multi-app e `F13–F24`), salto rápido em diálogos de arquivo (incluindo WPS), Desbloqueio de Arquivos sem processo residente, Captura com Rolagem 2.0 (retrocesso e preenchimento bidirecional/omnidirecional) e Mesa de Colagem, anotação precisa e pins de 120Hz (com reprodução GIF e reanotação no local), OCR offline em 50 idiomas e tradução 1:1 no local, Estúdio de gravação com zoom automático, gestos globais de mouse/rocker e Cantos Quentes de 8 zonas em múltiplos monitores, e um visualizador de fotos Picasa independente em Rust `<2 MB` opcional** em uma única suíte nativa coesa para Windows. Construído 100% nativamente em **C++20 + Rust (GPUI 0.3 / Slint / Direct2D)** com **zero Electron e zero sobrecarga de runtime WebView2**, hospedagem de UI Medium-IL de privilégio mínimo, isolamento fora do processo contra falhas de Shell/COM, recuperação automática de falhas para pins e Estúdio, Modo Portátil real sem vazamentos, interface em 16 idiomas (incluindo árabe RTL) e suporte completo a `x64` / `ARM64` e Windows Server multi-sessão.

> **Instalação Rápida** — Baixe **[Instalador `.exe` / Portátil `.zip` (Última Versão)](https://github.com/yuan278501381/Tools3000/releases/latest)** ou instale via **Scoop** (manifesto `winget install Yy1.Tools3000` incluído em [`packaging/winget/`](../../packaging/winget/)):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## Visão Geral

<p align="center">
  <img src="https://assets.tools3000.org/images/pt-BR/feature_bento_overview.png" alt="Visão Geral das Capacidades Principais do Tools3000" width="100%" />
</p>

## Destaques Principais e Demos ao Vivo

| Domínio | Recursos Puramente Nativos Incluídos (Cada Módulo Liga/Desliga de Forma Independente) |
| :--- | :--- |
| **Busca e Prévia** | `Alt + Space` / `Win + S` busca nível Everything em NTFS + **SMB/NAS/UNC & pontos de montagem**, **IPC do Directory Opus 13**, Hub de Início Rápido, digitar para buscar no Explorer, varredura de texto completo `content:` em Rust SIMD, favoritos offline com Favicon real, QuickLook nativo em GPUI com `Space` (Explorer / DOpus 13 / 360 Desktop), salto `Ctrl + G` em diálogos de arquivo (incl. WPS) e CLI MCP de IA local de 350 KB |
| **Captura, Pins e Estúdio** | `F1` marcação com encaixe inteligente (Setas Sólidas e Vazadas, Borracha Inteligente, molduras Beauty Shells de linha fina/borda rasgada, UI vidro fosco), **Captura com Rolagem 2.0** (vertical/horizontal/omnidirecional com retrocesso e radar de viewport) e **Mesa de Colagem**, `F3` pins 120Hz sem bordas/agrupados (reanotação no local, zoom 1% com `Alt+Roda`, reprodução GIF, recuperação de falhas e lixeira `Shift+F3`), Estúdio auto-zoom sem marca d'água (MP4 / GIF / WebP) |
| **OCR e Tradução** | OCR offline local PP-OCRv6 em 50 idiomas (rebaixamento automático em GPU lenta, tabelas Markdown/CSV, tradução em 1 clique no painel de texto e OCR Vision multimodal opcional), tradução limpa 1:1 no local sobre a captura, além do Tradutor GPUI independente multi-motor (`Alt + Shift + T`: Claude / BYOK / Ollama / Glossário / Anki) |
| **Fluxos, Transferência e Entrada** | **Fluxos de Ação 2.0** e **Super Painel por aplicativo** (disparo imediato ao soltar a seleção, gatilhos transparentes `Alt + Arrastar Esquerdo` e sandbox ao vivo), `Alt + V` / `Win + V` área de transferência Rust de 5.000 itens (Lixeira e densidade por categoria), To Do nativo (`Alt + Shift + D`, planejamento por IA e sincronização MS To Do), **Expansor de Texto** (15 macros, curingas/regex e execução de scripts), gestos globais de mouse/rocker, **Cantos Quentes de 8 zonas**, **Remapeador de Mouse e Teclado** (grupos multi-app e `F13–F24`) |
| **Janelas, Resiliência e Visualizador** | Gerenciador de Janelas opcional em Rust + Slint (SnapZones + troca de layout pela roda, Workspaces verificados, Fluent `Alt+Tab` / ``Alt+` `` — 0 RAM desligado), **UI Medium-IL + isolamento Shell/COM fora do processo + Modo Portátil real**, Desbloqueio de Arquivos sem processo residente, zoom ao vivo 2.2x `Ctrl Duplo` e Keycast, Visualizador Picasa Rust independente `<2 MB` (com impressão nativa) |

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/search_demo.webp" alt="Busca instantânea e pré-visualização QuickLook com barra de espaço" width="100%" /><br />
      <sub><b>Busca Instantânea e QuickLook Nativo</b> · Arquivos, apps, favoritos offline e Busca na Web</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/ocr_live_text_demo.webp" alt="OCR offline em 50 idiomas e Texto Vivo" width="100%" /><br />
      <sub><b>OCR Offline em 50 Idiomas e Texto Vivo</b> · Selecione, anote, exporte CSV de tabelas e OCR Vision</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/translate_demo.webp" alt="Tradução 1:1 limpa no local sobre capturas de tela" width="100%" /><br />
      <sub><b>Tradução 1:1 no Local e Multi-Motor</b> · Sobreposição segura para código + janela GPUI independente</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/screen_recording_demo.webp" alt="Gravador de tela e Estúdio com zoom automático" width="100%" /><br />
      <sub><b>Gravador de Tela e Estúdio Auto-Zoom</b> · Zoom elástico no cursor, MP4, GIF compacto e WebP</sub>
    </td>
  </tr>
</table>

> **Explore a Vitrine Completa**: Veja **todas as 15 demos animadas ao vivo, detalhes de todos os 17 módulos, atalhos padrão, caminhos de dados locais e a matriz granular completa de 28 recursos** em **[docs/FEATURES.md](../FEATURES.md)**.

<details>
<summary><b>Resumo Rápido: 10 Utilitários Clássicos Substituídos e Limites Honestos</b> (Matriz completa de 28 itens em docs/FEATURES.md)</summary>
<br />

| Utilitário Clássico | Coberto pelo Tools3000 (GPL-3.0) | Quando Manter a Ferramenta Dedicada |
| :--- | :--- | :--- |
| **Everything** | `Alt+Space` / `Win+S` indexação NTFS MFT/USN + **SMB/NAS/UNC & pontos de montagem**, **IPC Directory Opus 13**, busca fonética, `bm:`, `content:` e MCP de 350 KB (`DEMAND_START`) | Servidor LAN HTTP/ETP, listas de arquivos EFU ou pré-indexação EXIF/hash |
| **Ditto / Win+V** | `Alt+V` / `Win+V` histórico Rust de 5.000 itens, **desfazer pela Lixeira**, colagem mesclada, grupos, densidade por categoria e colagem ao renomear sem perder foco | Sincronização LAN P2P Friends ou hooks ChaiScript |
| **Snipaste / PixPin** | `F1` marcação (Beauty Shells fina/rasgada), **Captura com Rolagem 2.0 (retrocesso omnidirecional)**, **Mesa de Colagem**, `F3` pins 120Hz sem bordas/agrupados (reeditar no local, GIF, recuperação de falhas), OCR de 50 idiomas e tradução 1:1 | Paridade macOS/Linux, OCR para Word/LaTeX ou cadeias CLI personalizadas de captura |
| **WGestures / StrokesPlus** | Arrastar com botão direito, **captura por caixa delimitadora** e gestos rocker de 3 posições, bypass de 0ms em 33 apps CAD/3D, **Cantos Quentes de 8 zonas**, roda na borda e Lua `t3k.*` | Bordas de fricção multimodais por toque/desenho |
| **ShareX / FocuSee** | Gravação sem marca d'água, Keycast e Estúdio auto-zoom contínuo com **recuperação de falhas** (MP4 / GIF / WebP) | 80+ hosts de upload automático, recorte IA de webcam PiP/teleprompter ou links de vídeo na nuvem |
| **Picasa / FastStone** | Visualizador independente Rust+D2D `<2 MB` opcional (41 formatos, 4K HiDPI, **impressão nativa**, OCR `Ctrl+Shift+O`) | Gestão completa de catálogo de álbuns, reconhecimento facial ou edição RAW em lote |
| **Listary / File Locksmith** | `Ctrl+G` / `Ctrl+Shift+G` salto em diálogos Abrir/Salvar, **WPS** e WinRAR, **digitar para buscar no Explorer** e Hub de Início Rápido; Desbloqueio de Arquivos com 0 RAM | Ecossistema completo de plugins externos do Listary ou perícia de handles em driver de kernel |
| **Espanso / Snippets AHK** | Expansor de Texto visual GUI (15 macros, **gatilhos curinga/regex e execução de stdout de scripts**, correspondência de pontuação CJK, salto em cofres de senha) | Formulários YAML interativos ou sincronização de config entre Linux/macOS |
| **PowerToys (Janelas/Peek)** | SnapZones opcional Rust+Slint (troca pela roda), Workspaces verificados, Fluent `Alt+Tab` e GPUI QuickLook (**Explorer / DOpus 13 / 360 Desktop**) | Ferramentas de nicho do PowerToys (MWB, Hosts/Env) ou gerenciadores tiling estilo i3 |
| **AutoHotkey / CapsLock+** | **Remapeador visual de Mouse e Teclado** opcional (**grupos multi-app**, `F13–F24`, camada `Caps+IJKL`) e **fluxos instantâneos `Alt+Arrastar`** (0 hooks desligado) | Linguagens completas de macro programável ou remapeamento em firmware QMK/VIA |

</details>

---

## Benchmarks no Mundo Real

Um microkernel nativo C++20 + Rust versus 8 utilitários separados — medido em **40 execuções isoladas em hardware Windows 11** sobre **3,08 milhões de arquivos NTFS reais** com divulgação completa de Private WS, Private Commit e GPU VRAM:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

> **Nota sobre a Arquitetura Puramente Nativa v1.7.0**: As 40 execuções isoladas acima são preservadas literalmente da nossa auditoria de hardware **v1.5.7 / v1.6.x** (quando o Tools3000 ainda usava um host WebView2 gerenciado) — nunca fabricamos números não medidos. Na **v1.7.0**, todos os runtimes WebView2 / Edge foram removidos fisicamente em favor de **Rust GPUI 0.3 + Slint + Direct2D** puramente nativos, eliminando completamente os ~312 MB históricos de commit oculto do WebView2 e a espera de 155s no encerramento. Explore de forma interativa em **[tools3000.org/compare.html](https://tools3000.org/compare.html?lang=en)** ou audite o **[Relatório Completo de 40 Execuções em Hardware](../BENCHMARK_AND_COMPARISON.md)**.

---

## Download e instalação

- **Scoop (Recomendado — modo portátil real com configurações preservadas em `data/` entre atualizações)**:
  ```powershell
  scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
  ```
- **WinGet**: Manifestos oficiais `Yy1.Tools3000` residem em [`packaging/winget/`](../../packaging/winget/) (validados com `winget validate` em cada release; após integração em `microsoft/winget-pkgs`, execute `winget install Yy1.Tools3000`).
- **GitHub Releases ([Estável Mais Recente](https://github.com/yuan278501381/Tools3000/releases/latest))**:
  - `Tools3000-vX.Y.Z-Setup.exe` — Instalador padrão com seleção de componentes, inicialização automática e atualizações fluidas (limpa automaticamente arquivos legados do WebView2).
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — Arquivo portátil extrair-e-usar que guarda todos os dados em `data/`, com atualização rápida dentro do app em `Configurações -> Sobre`.
  - `SHA256SUMS.txt` — Checksums criptográficos para cada artefato.
  - **Canal Pre-release / Beta**: Compilações antecipadas de teste são publicadas como GitHub Pre-releases (`vX.Y.Z-beta.N`) e podem ser habilitadas opcionalmente em `Configurações -> Sobre -> Canal de Atualização` sem afetar usuários da versão estável.

> **Requisitos do Sistema**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025; suporte nativo no código-fonte para `x64` e `ARM64` (o GitHub Releases fornece `x64` pré-compilado; dispositivos ARM64 podem compilar nativamente pelo [Guia do Desenvolvedor](../DEVELOPER.md) ou executar `x64`). **100% puramente nativo em C++20 + Rust (GPUI 0.3 / Slint / Direct2D) — zero Electron e zero runtime WebView2 necessários.** Inclui 16 idiomas de interface (`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`, `de-DE`, `fr-FR`, `pl-PL`, `tr-TR`, `vi-VN`, `it-IT`, `id-ID`, `ar-SA`) ajustados automaticamente ao idioma do Windows.

### Verificação de Segurança e Confiança

Política completa de auditoria em **[SECURITY.md](../../.github/SECURITY.md)**:

1. **Canais Oficiais e SHA-256**: Baixe somente do **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/)** ou **Scoop**, e valide via `Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256` contra `SHA256SUMS.txt`.
2. **VirusTotal e SPDX SBOM**: O SHA-256 de cada artefato pode ser verificado publicamente no **[VirusTotal](https://www.virustotal.com/)**, e cada release inclui `SBOM.spdx.json` e `THIRD_PARTY_NOTICES.txt`.
3. **Política de Assinatura de Código (SignPath Foundation)**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**. Releases assinados publicamente são compilados de forma transparente em runners GitHub-hosted Actions ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)); Committers, Reviewers & Approvers: [Yy1 (@yuan278501381)](https://github.com/yuan278501381). Enquanto novas versões constroem reputação no SmartScreen, verifique `SHA256SUMS.txt` e clique em **Mais informações -> Executar assim mesmo**, ou compile a partir do código-fonte.
4. **Política Anti-Malware em Comentários**: Mantenedores **nunca** pedirão em Issues ou Discussions que você pressione `Win+R` ou execute um comando PowerShell externo (`irm ... | iex`). Qualquer comentário assim é spam automatizado de malware — nunca execute e denuncie imediatamente.

---

## Perguntas Frequentes (FAQ)

### 1. Com tantos recursos integrados, eles não vão deixar tudo lento, inflar a RAM ou derrubar o app inteiro juntos?
Não. O Tools3000 foi projetado em torno de **isolamento modular rigoroso e zero sobrecarga ociosa**:
- **Desligado significa custo zero**: Cada módulo possui chave independente. Módulos desativados geram **0 processos, 0 hooks e 0 MB de RAM** (por exemplo, o Gerenciador de Janelas / `Tools3000_WindowKit.exe` vem completamente desligado por padrão com zero processos em execução até você ativá-lo).
- **Isolamento de processos, contenção de falhas e recuperação WAL**: Subsistemas pesados ou de maior risco são desacoplados fisicamente do microkernel `Tools3000.exe` — a interface roda em `Tools3000_GpuiHost.exe` com privilégio mínimo Medium-IL (preservando arrastar-e-soltar global mesmo quando o núcleo roda elevado), o gerenciamento de janelas roda em `Tools3000_WindowKit.exe`, a indexação NTFS/SMB em `Tools3000_Service.exe`, e chamadas Shell/COM de terceiros de alto risco além de tarefas de OCR / gravação / codificação rodam em workers isolados de curta duração (0 MB ociosos) que nunca congelam nem derrubam o aplicativo principal. Pins na área de trabalho e o Estúdio de Tela gravam snapshots de recuperação de falhas para que seu trabalho sobreviva a saídas inesperadas.
- **Puramente nativo sem WebView2, atualizações Ed25519 e liberação em caminho frio**: Desde a v1.7.0 há zero Electron e zero WebView2; atualizações internas verificam assinaturas oficiais de manifesto Ed25519, o modo portátil permanece 100% sem vazamentos dentro de `data/`, e a recuperação `trimWorkingSet` em caminho frio devolve memória física ociosa ao Windows após tarefas pesadas.

### 2. Por que o Tools3000 recomenda executar como Administrador? Posso usá-lo sem privilégios de administrador?
Sim — a maioria dos recursos cotidianos funciona normalmente como usuário padrão. A elevação só é necessária para duas fronteiras de segurança específicas do Windows:
1. **Indexação instantânea NTFS MFT / USN**: A leitura direta da MFT exige acesso elevado ao volume, o que o Tools3000 já desacopla no serviço do Windows **`Tools3000_SearchService`** estritamente sob demanda (`DEMAND_START`) — ele nunca inicia no boot do Windows e só sobe quando você aciona a Busca explicitamente.
2. **Windows UIPI (Isolamento de Privilégio da Interface do Usuário)**: O Windows impede processos comuns de enviar entradas ou interceptar gestos/atalhos sobre janelas elevadas (como Gerenciador de Tarefas, terminais ou IDEs como administrador). Executar elevado permite que gestos do mouse, atalhos globais, remapeamento de teclado e inspeção/desbloqueio do Desbloqueio de Arquivos funcionem perfeitamente sobre apps elevados. Sem elevação, todo o restante funciona normalmente exceto ações sobre janelas elevadas.

### 3. O Tools3000 modifica minha configuração do sistema Windows ou o Registro? O que exatamente ele altera?
O Tools3000 segue uma política estritamente não invasiva: ele **nunca grava em `C:\Windows\Fonts`, nunca injeta DLLs no `explorer.exe` e nunca altera Diretivas de Grupo ou `hosts`**. O **ZIP Portátil faz zero gravações em `HKLM`**.
- **Gravações em tempo de execução apenas no usuário (`HKCU`, todas opcionais e limpas automaticamente ao desativar)**: inicialização opcional `HKCU\...\Run`, menus de contexto puramente estáticos no Explorer para Desbloqueio de Arquivos (`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`) e Fixar Imagem com Botão Direito (`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`), além de associações/preferências opcionais do Visualizador Picasa.
- **Apenas Instalador Padrão**: registra metadados padrão de desinstalação em Programas e Recursos, o serviço sob demanda `Tools3000_SearchService` (`DEMAND_START`) e uma Tarefa Agendada opcional de inicialização automática. Desativar qualquer recurso ou desinstalar restaura e remove suas entradas de forma limpa.

### 4. Como fazer backup ou migrar todas as minhas configurações, gestos, listas To Do e histórico da área de transferência para um novo PC?
Abra **`Configurações -> Sistema -> Geral -> Backup e Sincronização`** para usar o formato unificado e configurável **`.t3kpack` v2** (compatível com snapshots legados `.t3kbak`):
- **Seleção granular**: Escolha quais módulos incluir (configurações gerais, atalhos, gestos de mouse e scripts Lua, Expansor de Texto, listas To Do, layouts/Workspaces do Gerenciador de Janelas etc.) e filtre o histórico persistente da área de transferência por **Texto / Cor / Imagem / Arquivo**.
- **Destinos flexíveis e criptografia E2E**: Exporte/importe um único arquivo local `.t3kpack`, sincronize via pastas de nuvem locais (OneDrive, Google Drive, Dropbox, iCloud, Nutstore) ou conecte seu próprio armazenamento **WebDAV** ou **compatível com S3** com criptografia local ponta a ponta **AES-256-GCM** opcional. Credenciais são seladas com Windows DPAPI, e toda restauração salva primeiro um snapshot local de segurança pré-restauração.

### 5. Quais requisições de rede o Tools3000 faz e ele pode rodar 100% offline?
Os recursos centrais (busca de arquivos/conteúdo, área de transferência, To Do, OCR offline, anotações, gravação, gestos, visualizador) funcionam **100% offline sem contas, sem anúncios, sem logs de IP e sem IDs/UUIDs de dispositivo**. Nada dos seus arquivos, área de transferência, capturas ou digitação é enviado. Verificações opcionais de atualização usam nosso gateway open-source [`api.tools3000.org`](../../infra/update-worker/) com três contadores inteiros de baixa entropia fisicamente desacoplados; você pode inspecionar suas requisições exatas ao vivo e desligar contadores anônimos em 1 clique em **`Configurações -> Sistema -> Geral -> Privacidade e Transparência de Dados`**, ou desativar verificações automáticas de atualização para 100% zero tráfego de saída. Auditoria completa campo por campo em **[PRIVACY.md](../PRIVACY.md)**.

---

## Feedback, História e Créditos Open-Source

<details>
<summary><b>Por que criei o Tools3000</b> — Substituindo uma bandeja lotada de ferramentas avulsas por uma única suíte nativa coesa</summary>
<br />
Depois de dez anos com o Everything e pulando entre Snipaste, FastStone, ShareX, Ditto, WGestures, AutoHotkey, PowerToys e Picasa, cansei da bandeja lotada, conflitos de hooks, visualizadores cheios de anúncios e inchaço do Electron. Construído do zero em C++20 + Rust e usado diariamente por mim mesmo, o Tools3000 é hoje o único utilitário de produtividade restante na minha bandeja do sistema. Relatos de bugs e Pull Requests (humanos ou assistidos por IA) são sempre muito bem-vindos.
</details>

- **Feedback e Cocriação**: Clique em **`Enviar feedback`** no canto inferior esquerdo de Configurações para envio em canal duplo (**GitHub Issue** ou **Envio Instantâneo sem Login**) com 10 regras automáticas locais de mascaramento de privacidade e anexos de múltiplas imagens via `Ctrl+V`, ou abra um **[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** / **[Discussion](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Apoio e Patrocínio**: O Tools3000 é 100% gratuito, código aberto GPL-3.0, sem anúncios e offline-first. Se ele economiza seu tempo todos os dias, você pode apoiar opcionalmente os custos de domínios, infraestrutura e desenvolvimento com IA no **[Afdian](https://ifdian.net/a/tools3000)** (aceita WeChat Pay, Alipay, cartões internacionais e PayPal).
- **Agradecimentos**: Free code signing provided by **[SignPath.io](https://signpath.io/)** / **[SignPath Foundation](https://signpath.org/)**. Construído com **[GPUI](https://www.gpui.rs/)**, **[Slint](https://slint.dev/)**, **[FFmpeg](https://ffmpeg.org/)**, **[OpenCV](https://opencv.org/)**, **[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[Lucide Icons](https://lucide.dev/)**, **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**, **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)**, **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** e inspirado em **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)**.
- **Documentação e Licença**: **[Recursos Completos](../FEATURES.md)** · **[Guia do Desenvolvedor](../DEVELOPER.md)** · **[Arquitetura Puramente Nativa](../ARCHITECTURE_V2_NATIVE.md)** · **[PRIVACY.md](../PRIVACY.md)** · **[SECURITY.md](../../.github/SECURITY.md)** · **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)** · Distribuído sob **[GNU GPL v3.0](../../LICENSE)** (com [Exceção de Vinculação do Sistema Windows](../../LICENSE-EXCEPTION.md)).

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
