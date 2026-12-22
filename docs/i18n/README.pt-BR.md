<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**Suíte nativa, completa e ultraleve de produtividade para Windows**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · **Português (Brasil)** · [Español](README.es.md)<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#download-e-instalação)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#download-e-instalação)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[Site Oficial](https://tools3000.org/)** · **[Benchmarks e Comparativo](https://tools3000.org/compare.html?lang=en)** · **[Baixar versão mais recente](#download-e-instalação)** · [Visão geral](#visão-geral) · [Demonstrações](#demonstrações) · [Segurança e verificação](#verificação-de-segurança-e-confiança) · [Por que criei](#por-que-criei-o-tools3000) · [O que substitui](#o-que-o-tools3000-substitui) · [Contribuir](#feedback-e-cocriação) · [Guia do desenvolvedor](../DEVELOPER.md)

</div>

<br />

O Tools3000 reúne em um único aplicativo nativo para Windows as ferramentas essenciais do dia a dia: **busca instantânea de arquivos, apps, comandos do sistema e favoritos com ícones reais dos sites (com Live Watch, 3 modos de RAM e CLI / MCP), busca no conteúdo de documentos, histórico da área de transferência que sobrevive a reinícios, busca inline nas janelas Abrir/Salvar, desbloqueio de arquivos travados, captura com rolagem, anotação precisa de capturas, fixação na tela com grupos de pins, OCR offline em 8 idiomas e tradução limpa no local, gravação de tela com Estúdio de zoom automático (MP4, GIF para mensageiros e WebP animado), gestos globais do mouse e visualizador leve Picasa em Rust**. Roda localmente no essencial, sem rastreamento pessoal ou anúncios, suporta integralmente pastas e nomes de usuário com acentos ou outros alfabetos, consome apenas cerca de uma dúzia de MB de RAM em repouso (com modo sono de 0 MB para o serviço de busca) e atende PCs pessoais (`x64` e `ARM64`) e ambientes Windows Server multiusuário.

---

## Visão geral

<p align="center">
  <img src="https://assets.tools3000.org/images/pt-BR/feature_bento_overview.png" alt="Visão Geral das 15 Ferramentas Principais do Tools3000" width="100%" />
</p>

---

## Comparativo real de desempenho e memória

1 microkernel nativo em C++20 + Rust contra 8 utilitários separados — **40 execuções isoladas em hardware real Windows 11** com **3,08 milhões de arquivos NTFS** (divulgação transparente de Private WS, Private Commit e VRAM):

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

> **Exploração interativa**: Acesse **[Comparativo de 11 ferramentas e calculadora de RAM (tools3000.org/compare.html)](https://tools3000.org/compare.html?lang=en)**, veja os **[picos em uso real e a tabela de substituição](#o-que-o-tools3000-substitui)** ou leia o **[relatório completo de 40 testes](../BENCHMARK_AND_COMPARISON.md)**.

---

## Demonstrações

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/search_demo.webp" alt="Busca instantânea de arquivos, apps, comandos e favoritos com Favicon e pré-visualização com Espaço" width="100%" /><br />
      <sub><b>Busca Instantânea e Pré-visualização</b> · Apps, favoritos com Favicons reais, Live Watch e preview de ZIP e fontes com Espaço</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/ocr_live_text_demo.webp" alt="OCR offline em 8 idiomas, seleção de texto e edição no local" width="100%" /><br />
      <sub><b>OCR Offline em 8 Idiomas</b> · Detecta idiomas automaticamente offline; copie, sublinhe com linha ondulada ou edite no local</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/scroll_capture_demo.webp" alt="Captura com rolagem automática e recorte não destrutivo" width="100%" /><br />
      <sub><b>Captura com Rolagem</b> · Junção automática com prévia ao vivo e recorte não destrutivo de topo e rodapé</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/screen_recording_demo.webp" alt="Gravação de tela e Estúdio com zoom automático" width="100%" /><br />
      <sub><b>Gravador de Tela e Estúdio Auto-Zoom</b> · Zoom inteligente nos cliques e exportação em MP4, GIF e WebP animado</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/content_search_demo.webp" alt="Busca no conteúdo de documentos com cópia em um clique" width="100%" /><br />
      <sub><b>Busca no Conteúdo</b> · Pesquise dentro de PDF, Word, Excel e código-fonte com cópia da linha em um clique</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/capture_markup_demo.webp" alt="Anotação precisa com lupa óptica tracejada e mosaico" width="100%" /><br />
      <sub><b>Anotação Precisa</b> · Encaixe automático em controles, lupa óptica tracejada, mosaico de privacidade e marcadores numerados</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/pin_groups_demo.webp" alt="Fixação na tela com filtro por grupos e organização automática" width="100%" /><br />
      <sub><b>Pins na Tela e Grupos</b> · Fixe referências no topo (F3), filtre por cor de grupo e organize em grade com um clique</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/mouse_gesture_demo.webp" alt="Gestos globais do mouse e controle de volume na borda da tela" width="100%" /><br />
      <sub><b>Gestos Globais do Mouse</b> · Cancelar ao pausar ativo por padrão, alternância inteligente de janelas abertas e volume na borda</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/translate_demo.webp" alt="Tradução de captura no local 1:1 com proteção de código" width="100%" /><br />
      <sub><b>Tradução de Captura no Local</b> · Motores gratuitos sem chave + BYOK, sobreposição limpa 1:1, proteção de código e alternância em 0 ms</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/clipboard_demo.webp" alt="Histórico persistente da área de transferência com mesclagem Shift/Ctrl" width="100%" /><br />
      <sub><b>Histórico de Transferência (Alt + V)</b> · Sobrevive a reinícios, colagem mesclada Shift/Ctrl, Rich Text e controle na bandeja</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/dialog_enhancer_demo.webp" alt="Assistente de Diálogos com busca inline estilo Listary" width="100%" /><br />
      <sub><b>Assistente de Diálogos</b> · Busca e salto de pastas estilo Listary nas janelas Abrir/Salvar sem sobrescrever o nome do arquivo</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/file_locksmith_demo.webp" alt="Desbloqueio de Arquivos e botão rápido na bandeja" width="100%" /><br />
      <sub><b>Desbloqueio de Arquivos</b> · Veja quem trava um arquivo pelo menu direito, busca ou página própria e libere em 1 clique</sub>
    </td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/text_expander_demo.webp" alt="Expansor de Texto Global: expansão instantânea de snippets, macros dinâmicas e zero poluição do histórico" width="68%" /><br />
      <sub><b>Expansor de Texto</b> · Digite <code>;date</code> ou <code>;sig</code> em qualquer app com macros dinâmicas, proteção para senhas e zero poluição da área de transferência</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/window_manager_demo.webp" alt="Gerenciador de Janelas Nativo: SnapZones magnético, captura de Workspaces e Alt+Tab Fluent" width="100%" /><br />
      <sub><b>Gerenciador de Janelas (Opcional)</b> · SnapZones magnético 1:1, captura de Workspaces com borda vermelha e Alt+Tab / Alt+` Fluent (0 VRAM, 0 RAM off)</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/caps_layer_demo.webp" alt="CapsLayer: navegação com CapsLock + IJKL e perfis por aplicativo" width="100%" /><br />
      <sub><b>CapsLayer (Opcional)</b> · CapsLock + IJKL para setas e edição sem mover os pulsos, com perfis por app (0 hooks desligado)</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/picasa_viewer_demo.webp" alt="Visualizador Rust &lt;2 MB Independente (FastStone / Picasa)" width="100%" /><br />
      <sub><b>Visualizador de Fotos &lt;2 MB</b> · EXE único sem dependências nem anúncios · fluidez Picasa, 4K nítido e 41 formatos (RAW/PSD/AVIF/SVG)</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/pt-BR/presenter_zoom_demo.webp" alt="Ctrl×2 zoom interativo ao vivo, holofote e Keycast nativo Direct2D" width="100%" /><br />
      <sub><b>Zoom ao Vivo e Keycast (Ctrl×2)</b> · Zoom 2.2x interativo onde cliques e digitação continuam funcionando + holofote seguro no PowerPoint</sub>
    </td>
  </tr>
</table>

| Módulo | O que faz |
| :--- | :--- |
| **Busca Instantânea de Arquivos** | Pressione `Alt + Space` para localizar arquivos entre milhões de itens em ms junto com apps instalados (`app:`), 37 ferramentas do Windows (`cmd:env` etc.) e favoritos do Edge/Chrome/Brave/Vivaldi (`bm:`/`b:`, exibindo ícones reais dos sites totalmente offline). Traz **Live Watch**, **3 modos de RAM** (até 0 MB em repouso), contador de aberturas, abas arrastáveis, prévia com `Space` (Office, PDF, código, CAD, PSD, 3D, arquivos ZIP/7Z/RAR, fontes TTF/OTF e mídia) e a ferramenta CLI/MCP `tools3000-cli.exe` (350 KB). |
| **Busca no Conteúdo** | Use `content:` para pesquisar dentro de Word, Excel, PDF, PowerPoint, CAD e código-fonte com trechos destacados e cópia da linha em um clique. |
| **Histórico Persistente de Transferência** | Acione com `Alt + V` (ou pelo menu e central rápida da bandeja) mantendo todo o histórico após reiniciar; exibe ícones coloridos reais e nomes amigáveis dos apps de origem, suporta arrastar-e-soltar universal em navegadores, terminais e IDEs de IA, colagem mesclada `Shift / Ctrl`, HTML/RTF, grupos, edição no local, `Alt + 1..9`, ocultação de fixados em outras abas e exclusão de apps sensíveis. |
| **Expansor de Texto** | Digite gatilhos curtos (`;date`, `;now`, `;sig`) em qualquer app Windows para expandir frases e 15 macros dinâmicos (`{{date+Nd}}`, `{{weekday}}`, `{{uuid}}`, `{{timestamp}}`, `{{user}}`, área de transferência e `{{cursor}}`) com pré-visualização ao vivo, retenção opcional do delimitador, pausa automática em gerenciadores de senha e zero ganchos/RAM quando desligado. |
| **Gerenciador de Janelas (Opcional · Desligado por Padrão)** | Motor independente Rust + Slint Fluent (sem WebView2 e sem GPU VRAM; 0 processos e 0 RAM quando desligado): **SnapZones** em camada dupla com grade magnética 1:1, captura de **Workspaces** com borda vermelha de 4px + atalho `.lnk`, **Alt+Tab Fluent** redimensionável (`1–9` e busca) + **`Alt+``** no mesmo app e bordas de foco sem atraso. |
| **CapsLayer (Opcional · Desligado por Padrão)** | Transforma `CapsLock` em camada ergonômica de setas (`I/J/K/L`), edição e atalhos com perfis automáticos por aplicativo; desligado por padrão com 0 hooks. |
| **Assistente de Diálogos** | Acopla automaticamente uma barra de acesso rápido com busca inline de pastas estilo Listary nas janelas Abrir / Salvar Como / Escolher Pasta do Windows e nos diálogos do próprio Tools3000, protegendo o nome preenchido ao salvar. |
| **Desbloqueio de Arquivos** | Quando um arquivo não pode ser excluído, descubra qual programa o está travando e libere com segurança — pelo menu direito do Explorer (opcionalmente apenas com `Shift + Clique Direito`), nos resultados da busca ou na página própria em Configurações. Consome 0 MB ocioso, não altera o sistema e remove o menu automaticamente ao desativar. |
| **Captura com Rolagem** | Costure automaticamente páginas longas, chats e documentos com prévia lateral ao vivo, recorte não destrutivo de topo/rodapé e anotação direta na imagem longa. |
| **Anotação Precisa** | `F1` encaixa automaticamente em janelas e controles de interface; inclui seletor de cor por pixel, lupa óptica tracejada, 6 estilos de seta, numeração autoajustável, mosaico, molduras, ações independentes de copiar/salvar ao concluir, além de `Shift + F1` / `R` para regiões fixadas e recentes. |
| **Pins na Tela e Grupos** | Fixe capturas ou trechos da área de transferência sempre no topo (`F3`) com zoom GPU fluido 120Hz, opacidade, clique transparente, grupos de cor e alinhamento em grade; traz compressão fria sem perdas para dezenas de pins 4K/longos e opção de reconhecimento automático de texto ao fixar. |
| **OCR Offline (8 Idiomas) e Tradução no Local** | OCR 100% local com detecção automática de 8 idiomas sem troca manual (pacotes leves extras sob demanda e troca de idioma com clique direito no pin); copie, sublinhe, edite no local e extraia tabelas/QR Codes, mais **tradução limpa 1:1 diretamente sobre a captura** (canais gratuitos + BYOK LLM), proteção de código e alternância em 0 ms. |
| **Gravador de Tela e Estúdio** | Grave a tela com sobreposição de teclas/cliques e entre direto no Estúdio: zoom automático nos cliques, papéis de parede selecionados, edição por forma de onda e exportação em **MP4**, **GIF compacto para Discord / WhatsApp / Slack** e **WebP animado**. |
| **Gestos Globais do Mouse** | Segure o botão direito e deslize para alternar abas, voltar ou fechar janelas; cancelar ao pausar ativo por padrão, alternância inteligente para janelas já abertas (inclusive perfis distintos do Chrome), disparo instantâneo, volume/brilho na borda, easter egg de 8s, pausa em jogos e scripts Lua. |
| **Apresentação, Acesso Remoto e Feedback** | Exibição limpa de teclas e holofote com duplo toque em `Ctrl`; passagem de atalhos para mstsc, RustDesk, ToDesk e AnyDesk com desbloqueio de teclas presas; botão **Feedback** no canto inferior esquerdo com mascaramento automático local de usuário, IP, e-mail e tokens antes de exportar diagnósticos. |
| **Visualizador de Fotos Picasa (Rust · Opcional)** | Visualizador leve no estilo Picasa recriado em Rust + Direct2D (**apenas visualizador, não o pacote completo Google Picasa**). **Executável único com menos de 2 MB e zero dependências externas — funciona junto ao Tools3000 ou totalmente independente em qualquer Windows.** Desmarcado por padrão no instalador; ao ativar, associa automaticamente todos os 41 formatos suportados (com ícones Polaroid e painel Direct2D nativo com tema claro/escuro). Além do zoom amortecido no cursor, tira de miniaturas e apresentação com fundido cruzado, **adiciona recursos ausentes no original**: nitidez 4K High-DPI (100%–250%+), VSync 60–240 Hz, WebP / AVIF / HEIC / SVG / QOI / DDS / RAW de câmeras, controle de quadros animados, espelhamento sem perdas e 8 idiomas. |

---

## Download e instalação

### Opção 1: Gerenciadores de Pacotes (Recomendado)

- **Scoop (Disponível agora — modo portátil verdadeiro com configurações persistidas em `data/`)**:

```powershell
scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000
scoop install tools3000/tools3000
```

- **Winget (Manifestos oficiais incluídos)**: os manifestos de `Yy1.Tools3000` em [`packaging/winget/`](../../packaging/winget/) são atualizados e validados com `winget validate` a cada release. Após publicação em `microsoft/winget-pkgs`, instale com `winget install Yy1.Tools3000` (validação local: `winget install -m packaging/winget`).

### Opção 2: Download Direto no GitHub Releases

Baixe a versão mais recente em **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases/latest)**:

- **Instalador Padrão (`Tools3000-vX.Y.Z-Setup.exe`)** — Recomendado para uso diário, com seleção de componentes, inicialização automática e atualização fluida sem reiniciar.
- **Versão Portátil (`Tools3000-vX.Y.Z-win-x64-portable.zip`)** — Extraia e execute imediatamente, mantendo todas as configurações na própria pasta.
- **Checksums (`SHA256SUMS.txt`)** — Hashes SHA-256 para validação de integridade de cada arquivo publicado.

> **Requisitos do sistema**: Windows 10 (1809+) / Windows 11 / Windows Server 2019–2025, com suporte nativo no código e pipeline de build para `x64` e `ARM64` (o GitHub Releases fornece atualmente pacotes pré-compilados `x64`; dispositivos ARM64 podem compilar nativamente pelo [Guia do desenvolvedor](../DEVELOPER.md) ou executar a versão `x64`), requer Microsoft Edge WebView2 Runtime integrado. A interface do aplicativo oferece suporte nativo a 8 idiomas (incluindo Português do Brasil), seguindo o idioma do sistema por padrão.

### Verificação de segurança e confiança

Transparência total em quatro camadas (detalhes em **[SECURITY.md](../../.github/SECURITY.md)**):

1. **Verificação SHA-256**: valide o arquivo baixado contra `SHA256SUMS.txt` no PowerShell:
   ```powershell
   Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256
   ```
2. **Consulta pública no VirusTotal**: pesquise o SHA-256 no **[VirusTotal](https://www.virustotal.com/)** (ou clique nos links diretos incluídos nas notas dos próximos releases) para inspecionar os resultados de 70+ mecanismos de segurança.
3. **Política de assinatura de código (Code Signing Policy · SignPath Foundation)**:
   - Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**.
   - **Proveniência e funções**: builds assinados são compilados de forma transparente a partir do código público em runners GitHub Actions ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)). Committers / Reviewers / Approvers: [Yy1 (@yuan278501381)](https://github.com/yuan278501381). Política de privacidade completa em **[PRIVACY.md](../PRIVACY.md)**.
   - *Canais oficiais e SmartScreen*: baixe apenas pelo GitHub Releases, `tools3000.org` ou Scoop. Enquanto a emissão do certificado de produção é concluída ou logo após um novo release, o Windows pode exibir "Editor desconhecido"; após conferir SHA-256 e VirusTotal, clique em **Mais informações -> Executar assim mesmo** ou compile pelo **[Guia do desenvolvedor](../DEVELOPER.md)**.
4. **SPDX SBOM embutido**: o instalador e o arquivo portátil incluem `SBOM.spdx.json` e `THIRD_PARTY_NOTICES.txt`.

---

## Por que criei o Tools3000

Sou usuário assíduo do **Everything** há mais de dez anos. Para capturas de tela, comecei com as **Lightshot** e **Greenshot**, passei para o **FastStone Capture** pela praticidade das anotações, depois mudei para o **Snipaste** para poder fixar capturas na tela e, mais tarde, migrei para o **PixPin** por causa da captura com rolagem, lupa e OCR; nos gestos de mouse, usei **WGestures** e **WGestures 2**, além de testar inúmeros gravadores de tela — no meio do caminho cheguei até a experimentar o Microsoft **PowerToys**, mas ainda faltavam peças essenciais do dia a dia e acabei voltando a manter vários aplicativos abertos ao mesmo tempo.

Com visualizadores de imagem foi a mesma frustração: os gratuitos populares vinham cheios de anúncios e instaladores embutidos, e depois que o Google descontinuou o **Picasa**, testei várias alternativas — como **FastStone Image Viewer** e até o visualizador oficial do autor do Everything (**Void Image Viewer**) —, mas nenhum tinha a fluidez e a naturalidade do Picasa. Acabei desistindo e me contentando com o app Fotos nativo do Windows. Aproveitando o projeto, recriei em Rust + Direct2D o clássico visualizador leve do Picasa (menos de 2 MB, zero dependências, utilizável de forma independente) completando tudo o que faltava no original, como High-DPI e formatos modernos (WebP/AVIF/HEIC/SVG/RAW).

Um dia, olhando para a fileira de ícones acumulados na bandeja do sistema do Windows, pensei: **seria ótimo juntar tudo isso em um único aplicativo.** Além disso, alguns incômodos diários persistiam — o OCR nativo do Windows deixava a desejar em precisão e velocidade, e o WGestures passou a deixar uma pequena caixa de texto presa na tela que só sumia ao reiniciar o programa. Aproveitando a era da IA, decidi construir do zero essa suíte tudo-em-um: o **Tools3000**.

Para ser totalmente transparente com quem está conhecendo o projeto: venho **usando o Tools3000 no meu dia a dia há 4 meses**, adicionando recursos de forma gradual e corrigindo problemas conforme aparecem. No começo eu ainda mantinha os programas antigos abertos como plano B quando algo falhava; **hoje minha bandeja do sistema está finalmente limpa — só o Tools3000 continua rodando.**

Claro que os ambientes Windows reais são muito diversos e novos detalhes ainda podem surgir. Na era da IA, evoluir um software juntos ficou muito mais acessível — seja **[abrindo uma issue no GitHub](https://github.com/yuan278501381/Tools3000/issues)** para relatar problemas, seja **cocriando via Pull Requests**, você é muito bem-vindo.

---

## O que o Tools3000 substitui

Cada utilitário clássico tem seus pontos fortes avançados. O Tools3000 reúne 90%+ da rotina diária em **um único aplicativo nativo gratuito sob licença GPL-3.0**, deixando claro quando ainda vale manter a ferramenta dedicada:

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-workload-3state-en.svg" alt="Tools3000 vs Competitors: 3-State Active Workload Memory Lifecycle (T0 -> Peak -> +30s & +60s)" width="100%" />
</p>

> **Exploração interativa**: Acesse a **[Calculadora de RAM e Matriz Comparativa de 11 Apps](https://tools3000.org/compare.html?lang=en)** (métricas duplas Private WS / Commit, duelos 1v1 e filtro de diferenciais exclusivos dos concorrentes) ou leia o **[Relatório Completo de Benchmarks](../BENCHMARK_AND_COMPARISON.md)**.
>
> <details>
> <summary><b>Ver mapa visual de substituição em 8 categorias e limites honestos</b></summary>
> <br />
> <img src="https://assets.tools3000.org/images/compare/feature-landscape-en.svg" alt="Tools3000 8-Category Feature Landscape and Honest Boundaries" width="100%" />
> </details>

| Utilitário Clássico | Fluxos cobertos pelo Tools3000 | Quando manter a ferramenta dedicada |
| :--- | :--- | :--- |
| **Everything** | `Alt + Space` para busca NTFS instantânea por nome, favoritos `bm:` e `content:` no conteúdo de documentos, mais CLI / MCP em Rust (350 KB), iniciando sob demanda | Quando precisa de servidor HTTP/ETP, indexação completa de metadados EXIF/mídia ou scripts antigos presos à sintaxe do `es.exe` |
| **Ditto / Windows `Win + V`** | `Alt + V` histórico persistente em Rust (sobrevive a reinícios) com mesclagem ordenada `Shift / Ctrl` e exclusão em lote, HTML/RTF, grupos, edição no local e `Alt + 1..9` | Quando precisa de sincronização de área de transferência em rede local entre vários PCs ou roaming em nuvem |
| **Snipaste / Lightshot / Greenshot** | `F1` captura e anotação, lupa tracejada, captura com rolagem, `F3` grupos de pins 120Hz, tradução 1:1 no local e OCR offline rápido com edição no local | Quando depende da detecção extrema de controles GUI legados ou automações CLI específicas |
| **WGestures / StrokesPlus** | Gestos com botão direito, disparo imediato, volume na borda, cantos ativos, pausa automática em jogos e scripts Lua | Quando utiliza gestos com múltiplos botões simultâneos, condições complexas de janela ou macros legados |
| **Gravadores (ex.: ShareX)** | Gravação de tela, exibição de teclas, Estúdio (edição por forma de onda e zoom do cursor), exportação em MP4, GIF e WebP | Quando depende de upload automático para 80+ serviços de nuvem/S3/FTP/Webhook ou pipelines FFmpeg personalizados |
| **Picasa Photo Viewer / FastStone / Fotos do Windows** | Visualizador leve Picasa opcional em Rust (< 2 MB, zero dependências, executável independente): animações clássicas com 4K High-DPI, WebP/AVIF/HEIC/SVG/RAW e espelhamento sem perdas | Quando precisa da biblioteca de álbuns e reconhecimento facial do Google Picasa completo ou edição RAW avançada em lote |
| **Listary Dialog Jump / PowerToys File Locksmith** | Busca inline estilo Listary nas janelas Abrir/Salvar do Windows protegendo o nome do arquivo; Desbloqueio de Arquivos com 0 MB ocioso via menu direito ou página dedicada | Fluxos personalizados completos do Listary ou inspeção profunda de handles do kernel |
| **Espanso / Beeftext / Snippets AutoHotkey** | Expansor nativo integrado (pronto para uso, zero ganchos quando desligado) com disparo imediato ou por delimitador, macros de data/clipboard/cursor, exclusão automática de gerenciadores de senha, área de teste ao vivo e JSON | Formulários YAML complexos, saída dinâmica de scripts shell ou sincronização entre Linux/macOS |
| **PowerToys FancyZones & Workspaces / AltTab** | Motor opcional Rust + Slint Fluent (0 VRAM, 0 RAM desligado): SnapZones 1:1 magnético, captura de Workspaces com atalho, `Alt+Tab` com busca e `1–9`, além de `Alt+`` no mesmo app | Gerenciadores de mosaico dinâmico completos como GlazeWM ou Komorebi |
| **AutoHotkey / SharpKeys / CapsLock+** | Camada visual CapsLayer (`Caps+IJKL`) com perfis por aplicativo sem escrever scripts (0 hooks desligado) | Macros complexas em script ou remapeamento em firmware QMK/VIA |


<details>
<summary><b>Expandir Matriz Detalhada de 28 Ferramentas e Limites Honestos (Clique para ver)</b></summary>
<br />

> Todas as 28 funções podem ser ativadas ou desativadas de forma independente (desativado = 0 processos, 0 hooks, 0 RAM — ideal para PCs de 8 GB / 16 GB). Veja também a **[Central Interativa de 28 Recursos](https://tools3000.org/compare.html?lang=en#atomic)**.

| Área | Recurso Específico | Ferramentas Avulsas Comuns | Implementação no Tools3000 e Veredito Honesto (Grátis, GPL-3.0) |
| :--- | :--- | :--- | :--- |
| Busca | **1. Busca Instantânea de Arquivos NTFS** | Everything / Listary | `Alt+Space` 3,08M arquivos (190 MB Commit, 0 MB em espera); mantenha Everything para HTTP/ETP ou discos não-NTFS |
| Busca | **2. Busca em Conteúdo de Documentos** | Agent Ransack / Everything 1.5 | `content:` varredura Rust SIMD em PDF/Office/código sem baixar arquivos na nuvem (Substituição Direta) |
| Busca | **3. Lançador de Apps, Favoritos e Comandos** | Flow Launcher / PowerToys Run / Listary | `app:` / `bm:` / `cmd:` apps, 37 comandos e favoritos offline com ícones reais (Substituição Direta) |
| Busca | **4. Salto `Ctrl+G` em Diálogos** | Listary Pro / QuickSwitch | Salte para pastas ativas (`Ctrl+G`) ou busque diretórios em Abrir/Salvar sem apagar o nome (Grátis vs Pro) |
| Busca | **5. Prévia Rápida com `Espaço` (QuickLook)** | QuickLook / PowerToys Peek | Sem plugins: RAW/PSD/CAD/3D/ZIP/PDF, sai com 14,5 MB (42,8x menor que Peek); use QuickLook para `.qlplugin` |
| Busca | **6. Servidor Local AI MCP &amp; CLI (350 KB)** | `es.exe` / Node MCP | Binário Rust puro para Claude / Cursor / Windsurf bloqueando `.ssh`/`.env` (Opcional) |
| Captura | **7. Captura Precisa e Áreas Fixas** | Lightshot / ShareX / Greenshot / Snipaste | `F1` ajuste de elementos, conta-gotas, lupa e áreas fixas reutilizáveis (Substituição Direta) |
| Captura | **8. 15 Anotações e Molduras Grátis** | ShareX / Snipaste PRO / CleanShot | Setas, etapas, borracha OpenCV, edição de texto e molduras Canvas/macOS grátis (Grátis vs Pro) |
| Captura | **9. Print Longo com Rolagem** | ShareX / FastStone Capture | Rolagem auto/manual, remoção de topo fixo e corte sem perda (Substituição Direta) |
| Captura | **10. Pins 120 Hz e Redimensionamento 8 Lados** | Snipaste | `F3` zoom 120 Hz + redimensionamento em 8 lados, modo fantasma e compressão 4K (-94% RAM) (Substituição Direta) |
| Captura | **11. 32 Grupos de Pins por Cor** | Snipaste | Organize pins em 32 grupos com alternância rápida e mosaico em 1 clique (Substituição Direta) |
| Captura | **12. OCR Offline em 8 Idiomas** | PowerToys OCR / Capture2Text | PP-OCRv6 local (99,1% em idiomas latinos) + tabelas grátis; para exportar Word/LaTeX use ferramenta dedicada |
| Captura | **13. Tradução 1:1 na Imagem e `Alt+X`** | DeepL / Crow Translate | Canais sem chave + BYOK/Ollama, tradução 1:1 limpa preservando código e `Alt+X` leve (Grátis) |
| Gravação | **14. Gravador e GIF / WebP Compacto** | ShareX / ScreenToGif | MP4, GIF leve para WhatsApp/Telegram/Discord e WebP sem marca d'água (5,1 MB após uso) |
| Gravação | **15. Estúdio de Gravação Auto-Zoom** | FocuSee ($199) / Screen Studio | Auto-zoom elástico, 3D, 49 fundos, corte de áudio, 0 MB VRAM após; mantenha FocuSee para webcam com recorte IA |
| Gravação | **16. Zoom ao Vivo (`Ctrl×2`) e Holofote** | ZoomIt / Find My Mouse | Zoom 2.2x interativo onde cliques e digitação continuam ativos + modo PowerPoint (Substituição Direta) |
| Gravação | **17. Keycast Nativo Direct2D** | Keyviz / Carnac | OSD Direct2D ultraleve (vs 206 MB WebView2 do Keyviz) acoplado na gravação (Substituição Direta) |
| Entrada | **18. Gestos de Mouse e Roda na Borda** | WGestures 2 / StrokesPlus | Multibotão, pausa para cancelar, volume na borda e bypass 0 ms em 33 apps CAD/3D (Grátis vs Pro) |
| Entrada | **19. Scripts Lua de Gestos Grátis** | StrokesPlus.net / AutoHotkey | Motor Lua local completo vinculado aos gestos — 100% gratuito (Grátis vs Pro) |
| Entrada | **20. Histórico de Clipboard (`Alt+V`)** | Ditto / CopyQ / `Win+V` | Persistência em Rust, substitui `Win+V` limpo, cola ao renomear sem perder foco; sincronia LAN fica no Ditto |
| Entrada | **21. Expansor de Texto Visual (15 Macros)** | Espanso / Beeftext | Interface visual sem YAML, 15 macros dinâmicas e pausa em cofres de senha; use Espanso para Forms/Shell |
| Entrada | **22. CapsLayer (Opcional)** | AutoHotkey / PowerToys Keyboard | Setas `Caps+IJKL` e perfis por aplicativo com 0 hooks quando desativado (Substituição Direta) |
| Janelas | **23. Divisão Magnética (`SnapZones`)** | PowerToys FancyZones | Rust+Slint (0 VRAM, 0 RAM off), sai com 30,2 MB (8,2x menor que PowerToys) (Substituição Direta) |
| Janelas | **24. Snapshots de `Workspaces`** | PowerToys Workspaces | Captura por pasta/IDE + painel fixável, sai com 17,0 MB (14,5x menor) (Substituição Direta) |
| Janelas | **25. `Alt+Tab` e `Alt+`` Aprimorados** | AltTab / Window Hopper | Prévia DWM ao vivo, busca instantânea, salto `1–9` e troca no mesmo app (Substituição Direta) |
| Sistema | **26. Visualizador de Fotos `<2 MB`** | FastStone / IrfanView / ImageGlass / Picasa | EXE Rust+D2D independente sem anúncios, fluidez Picasa, 4K e 41 formatos (RAW/PSD/AVIF/SVG) (Substituição Direta) |
| Sistema | **27. Desbloqueio de Arquivos (0 RAM)** | LockHunter / File Locksmith | 0 processos em espera; clique direito encontra e libera arquivos travados (Substituição Direta) |
| Sistema | **28. Backup E2E na Nuvem e Proteção RDP** | Sincronia paga | Backup AES-256 (OneDrive/WebDAV/S3) sem conta + libera teclas presas em acesso remoto |

</details>
---

## Atalhos padrão e onde encontrar dados

Todos os atalhos podem ser personalizados nas Configurações com detecção de conflitos em tempo real:

| Atalho | Ação |
| :--- | :--- |
| `Alt + Space` | Abrir / ocultar busca instantânea (suporta `app:`, `cmd:`, `bm:`, `content:`; `Space` abre pré-visualização) |
| `Alt + V` | Abrir / ocultar histórico persistente de transferência (`Shift / Ctrl` colagem mesclada e `Alt + 1..9`; também no menu da bandeja) |
| `F1` | Captura de área, anotação e tradução no local em 1 clique |
| `F3` | Fixar imagem ou texto da área de transferência no topo |
| Duplo toque em `Ctrl` | Ativar / desativar holofote do cursor |
| `Ctrl + Alt + Backspace` | Liberar teclas modificadoras presas em acesso remoto (ou duplo toque no `Ctrl` direito) |

### Onde encontrar cada recurso e arquivos locais

Compatibilidade total com pastas de instalação e nomes de usuário do Windows com acentos, ç ou caracteres não latinos:

| Recurso / Arquivo | Onde acessar / Instalação padrão | Versão portátil |
| :--- | :--- | :--- |
| **Backup em Nuvem e Pastas** | `Sistema -> Geral -> Backup em Nuvem e Pasta Sincronizada` (detecção automática de OneDrive/Google Drive/Dropbox/iCloud, WebDAV, S3 e criptografia ponta a ponta opcional) | Igual (versão portátil também atualiza no local em `Configurações -> Sobre`) |
| **Política de Memória** | `Análises e Sobre -> Política de Memória` (cronograma somente leitura de 10 regras de suspensão, descarregamento ocioso e recuperação automática) | Igual |
| **Auto-OCR em Pins e Regiões** | `Produtividade -> Captura e Gravação -> Fixação e Regiões` (opção «Reconhecer texto automaticamente ao fixar» e gerenciador de regiões) | Igual |
| **Desbloqueio de Arquivos** | Configurações: `Sistema -> Módulos`, `Produtividade -> Desbloqueio de Arquivos`; central da bandeja, clique direito no Explorer e na Busca | Igual (menu apenas do usuário, 0 MB ocioso, limpeza automática ao desligar) |
| **Ícones da Busca / Live / RAM** | `Produtividade -> Busca de Arquivos` (estilo de ícones / Live Watch / memória); alternador Live também na barra inferior da Busca | Igual (ícones de favoritos lidos localmente offline, zero rede) |
| **Pacotes de OCR Offline (8 idiomas)** | `Produtividade -> OCR e Tradução` / clique direito no pin `Idioma OCR`; `%LOCALAPPDATA%\Tools3000\models\ocr\` | `<pasta do app>\data\models\ocr\` |
| **Dados da Área de Transferência** | Alternador na central da bandeja; `%LOCALAPPDATA%\Tools3000\clipboard\` | `<pasta do app>\data\clipboard\` |
| **Configurações e Logs de Diagnóstico** | `%LOCALAPPDATA%\Tools3000\config\config.json` e `%LOCALAPPDATA%\Tools3000\logs\tools3000.log` (o botão **Feedback** mascara dados pessoais localmente) | `<pasta do app>\data\config\` e `<pasta do app>\data\logs\` |
| **CLI e Visualizador Independentes** | `C:\Program Files\Tools3000\tools3000-cli.exe` (CLI/MCP) e `Tools3000_Picasa_Viewer.exe` | `<pasta do app>\tools3000-cli.exe` e `Tools3000_Picasa_Viewer.exe` |

---

## Privacidade e Transparência de Rede

- **Local-First e Offline no Essencial**: indexação de arquivos, busca em conteúdo, histórico da área de transferência, OCR offline e estatísticas rodam 100% no seu PC. Conexões externas ocorrem apenas na verificação de atualizações configurável ou em ações explícitas (tradução, pacotes OCR, backup WebDAV/S3 opcional).
- **Zero Dados Pessoais, Sem Rastreamento e Sem Contas**: sem anúncios, sem login, **sem logs de IP, sem ID de dispositivo, sem cookies e sem telemetria comportamental**. Nenhum arquivo, texto copiado, resultado OCR ou tecla digitada é enviado a servidores externos.
- **Gateway de Atualização Aberto (3 Slots Desacoplados com Prévia ao Vivo no App)**: para evitar o erro `403` da API anônima do GitHub sem gerar impressão digital do dispositivo, usamos o gateway aberto [`api.tools3000.org`](../../infra/update-worker/) com 3 requisições GET opcionais e fisicamente desacopladas (armazenando apenas contadores inteiros independentes no D1, sem IP ou ID):
  ```http
  GET https://api.tools3000.org/v1/latest?v=1.6.4&a=x64&o=w11&l=pt-br&p=setup&d=1&w=1&m=1
  GET https://api.tools3000.org/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1          # 1x/mês, sem versão/SO/módulos
  GET https://api.tools3000.org/v1/mod?f=cap,clp,sch,te&ocr=winml_gpu&idx=500k_2m&c=1     # após 72h, 1x/mês, sem hardware/versão
  ```
  Em **`Configurações -> Sistema -> Geral -> Privacidade e transparência de dados`**, inspecione os URLs exatos do seu PC ou desative tudo em 1 clique (`GET /v1/latest` sem parâmetros e 0 tráfego em `/v1/env` e `/v1/mod`), ou desative atualizações automáticas para zero tráfego externo. Detalhes em **[PRIVACY.md](../PRIVACY.md)**.
- **Leve sob Demanda**: cada módulo liga/desliga de forma independente e o serviço de busca inicia apenas quando chamado.
---

## Feedback e cocriação

- **Relatar um bug**: o caminho mais rápido é dentro do próprio app — clique em **`Enviar feedback`** no canto inferior esquerdo da barra lateral de Configurações (ou **`Configurações -> Sobre -> Enviar feedback`**). Você pode colar capturas de tela com `Ctrl + V`, e o Tools3000 oculta localmente caminhos de usuário, e-mails, IPs e tokens antes de exportar o pacote de diagnóstico (com as últimas 1000 linhas de log) ou pré-preencher uma GitHub Issue. Também é possível enviar manualmente pelo **[modelo de Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)**.
- **Sugerir recursos**: envie um **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** ou participe das **[GitHub Discussions](https://github.com/yuan278501381/Tools3000/discussions)**.
- **Contribuir com código**: Pull Requests são muito bem-vindos — consulte o **[Guia do desenvolvedor](../DEVELOPER.md)** e o **[Guia de empacotamento](../../packaging/README.md)**.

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

## Agradecimentos (Acknowledgments)

O Tools3000 conta com excelentes projetos, bibliotecas e modelos open-source:

- **Assinatura de código**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**.
- **Bibliotecas open-source principais**: **[FFmpeg](https://ffmpeg.org/)** (`x264`, `libvpx`, `Opus`, `OpenH264`), **[OpenCV](https://opencv.org/)**, **[Slint](https://slint.dev/)**, **[Lua](https://www.lua.org/)** e **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)** / **[fmt](https://github.com/fmtlib/fmt)** / **[nlohmann/json](https://github.com/nlohmann/json)**, **[React](https://react.dev/)** e **[Lucide Icons](https://lucide.dev/)**, **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)** (os textos completos de licença e o SBOM acompanham cada release em `THIRD_PARTY_NOTICES.txt` e `SBOM.spdx.json`).
- **Modelos de IA abertos (download opcional sob demanda)**: **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** (`PP-OCRv6` / `PP-OCRv4`, Apache-2.0) e **[RapidOCR](https://github.com/RapidAI/RapidOCR)** (Apache-2.0) para OCR local offline em 8 idiomas, e **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** (`andraniksargsyan/migan`, MIT) para preenchimento inteligente opcional.
- **Inspiração open-source**: **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)** (MIT) pelas ideias de interação do Quick Switch (`Alt+Tab`).

---

## Documentação e licença

- **Desenvolvimento e Segurança**: instruções de compilação no **[Guia do desenvolvedor](../DEVELOPER.md)**, política de segurança em **[SECURITY.md](../../.github/SECURITY.md)** e histórico em **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**.
- **Uso aceitável**: os recursos de edição de texto e limpeza de imagem destinam-se apenas a documentação legítima, tradução e ocultação de privacidade em demonstrações — nunca para falsificar comprovantes, conversas, documentos oficiais ou remover marcas d'água de terceiros (consulte **[SECURITY.md](../../.github/SECURITY.md)**).
- **Licença**: Distribuído sob a **[GNU GPL v3.0](../../LICENSE)** (com [exceção de vinculação Windows / WebView2](../../LICENSE-EXCEPTION.md)).
- **Apoio e Patrocínio**: O Tools3000 é 100% gratuito, código aberto GPL-3.0, sem anúncios e offline-first. Se ele economiza seu tempo todos os dias, você pode apoiar opcionalmente o domínio, a infraestrutura e o desenvolvimento contínuo no **[Afdian](https://ifdian.net/a/tools3000)** (cartões internacionais, PayPal, Alipay e WeChat Pay).
- **Direitos autorais**: `Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors` · [@yuan278501381](https://github.com/yuan278501381)
