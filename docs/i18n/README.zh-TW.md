<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**輕量、100% 純原生的 Windows 多合一桌面效率工具集 —— 基於 C++20 & Rust（GPUI 0.3 / Slint / Direct2D），零 Electron、零 WebView2**

[English](../../README.md) · [简体中文](README.zh-CN.md) · **繁體中文** · [日本語](README.ja.md) · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · [Español](README.es.md)<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#安裝與下載)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#安裝與下載)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[專案官網](https://tools3000.org/)** · **[同類軟體實機對比](https://tools3000.org/compare.html?lang=zh)** · **[立即下載](#安裝與下載)** · **[全功能目錄（28 項與 15 組演示）](../FEATURES.md)** · **[常見問題 FAQ](#常見問題解答-faq)** · [隱私聲明](../PRIVACY.md) · [開發者指南](../DEVELOPER.md)

</div>

<br />

Tools3000 將**全磁碟毫秒搜尋（NTFS + SMB/NAS/UNC 共享與掛載點、Directory Opus 13 Everything IPC、快捷啟動台、檔案總管直接打字搜尋、應用/指令/原站圖示書籤/網頁搜尋與 CLI & 本機 AI MCP）、文件內文檢索、純原生空白鍵預覽（支援檔案總管 / DOpus 13 / 360 桌面助手）、附資源回收筒還原的歷史剪貼簿、結合 AI 規劃的原生待辦清單（To Do）、獨立多引擎翻譯窗、動作流 2.0 與應用專屬超級面板（框選放手一步直達 + `Alt + 左鍵拖曳` 透明觸發）、支援萬用字元/正規表示式與腳本執行的文字擴展器、按需啟用的視窗管理套件（磁吸分割/工作區/增強 Alt+Tab）、滑鼠與鍵盤多應用分組映射（含 `F13–F24`）、檔案對話框快跳（含 WPS）、零常駐檔案佔用解鎖、捲動長擷圖 2.0（雙向/全向回頭補幀）與原生拼圖工作台、精準標註與 120Hz 貼圖（支援原地二次標註、GIF 播放與當機復原）、50 語種離線識字與 1:1 原位譯圖、無縫重塑的自動運鏡錄影演播室、全域滑鼠/搖桿手勢與 8 熱區多螢幕觸發角，以及選配 `<2 MB` 獨立 Rust Picasa 看圖器**整合為單一高內聚原生套件。全套介面 100% 基於 **C++20 + Rust（GPUI 0.3 / Slint / Direct2D）純原生架構**，零 Electron、零 WebView2 執行期負擔，具備最小權限 Medium-IL UI 宿主、處理程序外高危 Shell/COM 隔離防連坐、貼圖/演播室當機自動復原、零洩漏真可攜模式、16 國語言介面（含阿拉伯語 RTL 鏡像）、`x64` / `ARM64` 雙架構與 Windows Server 多使用者併發支援。

> **快速下載與一鍵安裝** — 直接取得 **[標準安裝程式 `.exe` / 免安裝可攜包 `.zip`（最新版）](https://github.com/yuan278501381/Tools3000/releases/latest)**，或透過 **Scoop** 一鍵安裝（WinGet 官方清單位於 [`packaging/winget/`](../../packaging/winget/)）：
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## 核心功能一覽

<p align="center">
  <img src="https://assets.tools3000.org/images/zh-TW/feature_bento_overview.png" alt="Tools3000 核心效率能力全景速覽" width="100%" />
</p>

## 核心能力與精選演示

| 效率域 | 純原生內建核心能力（全模組獨立開關，關閉即零佔用） |
| :--- | :--- |
| **搜尋與預覽** | `Alt + Space` / `Win + S` Everything 級 NTFS + **SMB/NAS/UNC 與無磁碟機代號掛載點**秒搜、**Directory Opus 13 IPC**、快捷啟動台、檔案總管直接打字搜尋、`content:` Rust SIMD 文件內文掃描、離線原站圖示書籤、`Space` 純原生 GPUI QuickLook（檔案總管 / DOpus 13 / 360 桌面助手）、`Ctrl + G` 檔案對話框快跳（含 WPS）與 350 KB 本機 AI MCP CLI |
| **擷圖、貼圖與演播室** | `F1` 控制項吸附標註（實心/空心錐形箭頭、智慧橡皮擦、細線/撕裂邊緣美化外殼、毛玻璃 UI）、**捲動長擷圖 2.0**（縱向/橫向/全向回頭補幀 + 迷你視口雷達）與**原生拼圖工作台**、`F3` 120Hz 無邊框/分組貼圖（原地二次標註、`Alt+滾輪` 1% 精調、GIF 播放、當機復原與 `Shift+F3` 資源回收筒）、無浮水印自動運鏡錄影演播室（MP4 / GIF / WebP） |
| **離線識字與翻譯** | 50 語種本機 PP-OCRv6 離線識字（慢速 GPU 自動降級、表格 Markdown/CSV、文字區一鍵譯文切換 + 選配多模態視覺 OCR）、乾淨 1:1 原位擷圖翻譯，以及獨立多引擎 GPUI 翻譯窗（`Alt + Shift + T`：Claude / BYOK / Ollama / 術語表 / Anki） |
| **動作流、剪貼簿與輸入** | **動作流 2.0** 與**應用專屬超級面板**（框選放手一步直達、`Alt + 左鍵拖曳` 透明觸發與即時沙盒）、`Alt + V` / `Win + V` 5,000 筆 Rust 剪貼簿（資源回收筒還原與分分類密度）、原生待辦（`Alt + Shift + D`，AI 規劃與同步 MS To Do）、**文字擴展器**（15 動態巨集、萬用字元/正規表示式與腳本執行）、全域滑鼠/搖桿手勢、**8 熱區多螢幕觸發角**、**滑鼠與鍵盤映射**（多應用分組與 `F13–F24`） |
| **視窗、隔離與看圖器** | 按需啟用 Rust + Slint 視窗管理套件（SnapZones 滾輪切換版面、校驗工作區、Fluent `Alt+Tab` / ``Alt+` `` —— 關閉零記憶體）、**Medium-IL UI + 處理程序外 Shell/COM 隔離 + 真可攜模式**、零常駐檔案佔用解鎖、雙擊 `Ctrl` 2.2x 簡報互動放大與 Keycast、`<2 MB` 獨立 Rust Picasa 看圖器（支援原生列印） |

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-TW/search_demo.webp" alt="極速融合搜尋與空白鍵快速預覽" width="100%" /><br />
      <sub><b>極速融合搜尋與原生 QuickLook</b> · 檔案、應用、離線原站圖示書籤與網頁搜尋</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-TW/ocr_live_text_demo.webp" alt="50 語種離線文字辨識與實景選字" width="100%" /><br />
      <sub><b>50 語種離線 OCR 與實景選字</b> · 拖選、批註、表格 CSV 與多模態識圖</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-TW/translate_demo.webp" alt="乾淨 1:1 擷圖原位翻譯" width="100%" /><br />
      <sub><b>1:1 原位譯圖與多引擎翻譯</b> · 程式碼保護覆寫 + 獨立 GPUI 翻譯窗</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/zh-TW/screen_recording_demo.webp" alt="螢幕錄影與自動運鏡演播室" width="100%" /><br />
      <sub><b>螢幕錄影與自動運鏡演播室</b> · 彈簧跟焦運鏡，一鍵匯出 MP4 / 精簡 GIF / WebP</sub>
    </td>
  </tr>
</table>

> **查閱完整能力圖譜**：瀏覽**全部 15 組實錄動圖演示、17 大模組明細、預設快速鍵、本機資料路徑，以及完整的 28 項原子功能平替矩陣**，請見 **[docs/FEATURES.md](../FEATURES.md)**。

<details>
<summary><b>速覽：10 類經典工具一軟替代對照與誠實邊界</b>（28 項完整矩陣見 docs/FEATURES.md）</summary>
<br />

| 經典獨立工具 | Tools3000 涵蓋的高頻日常場景（GPL-3.0 免費開源） | 仍建議保留原工具的專精邊界 |
| :--- | :--- | :--- |
| **Everything** | `Alt+Space` / `Win+S` NTFS MFT/USN + **SMB/NAS/UNC 與掛載點**索引、**Directory Opus 13 IPC**、拼音、`bm:`、`content:` 與 350 KB MCP（`DEMAND_START`） | HTTP/ETP 區網共享伺服器、EFU 檔案清單或 EXIF/雜湊預先索引 |
| **Ditto / Win+V** | `Alt+V` / `Win+V` 5,000 筆 Rust 歷史、**資源回收筒復原**、合併貼上、分組、分分類密度與重新命名零失焦貼上 | 區網 P2P Friends 同步或 ChaiScript 腳本掛鉤 |
| **Snipaste / PixPin** | `F1` 標註（細線/撕裂美化外殼）、**捲動長擷圖 2.0（全向回頭補幀）**、**原生拼圖工作台**、`F3` 120Hz 無邊框/分組貼圖（原地二次標註、GIF、當機復原）、50 語種 OCR 與 1:1 原位譯 | macOS/Linux 跨平台、OCR 轉 Word/LaTeX 或自訂命令列擷圖鏈路 |
| **WGestures / StrokesPlus** | 右鍵拖曳、**手勢包圍盒擷圖**與三鍵搖桿、33 款 CAD/3D 0ms 直通、**8 熱區多螢幕觸發角**、邊緣滾輪與 `t3k.*` Lua 腳本 | 觸發角碰撞/畫線與純摩擦邊 |
| **ShareX / FocuSee** | 免費無浮水印錄影、按鍵回顯與無縫重塑自動運鏡演播室（支援**當機自動復原**，匯出 MP4 / GIF / WebP） | 80+ 圖床自動上傳、鏡頭子母畫面 AI 去背/提詞機或雲端影片託管連結 |
| **Picasa / FastStone** | 選配 `<2 MB` 獨立 Rust+D2D 看圖器（41 格式、4K HiDPI、**原生列印**、`Ctrl+Shift+O` 一鍵識字） | 完整相簿目錄管理、人臉辨識或批次 RAW 後製編修 |
| **Listary / File Locksmith** | `Ctrl+G` / `Ctrl+Shift+G` 開啟/另存、**WPS** 及 WinRAR 對話框快跳、**檔案總管直接打字搜尋**與快捷啟動台；零常駐檔案佔用解鎖 | Listary 完整外部外掛生態或核心驅動層級控制代碼鑑識 |
| **Espanso / AHK 片語** | 視覺化 GUI 文字擴展器（15 動態巨集、**萬用字元/正規表示式觸發與腳本 stdout 執行**、中日韓標點等價、密碼管理器自動跳過） | YAML 互動表單彈窗或 Linux/macOS 跨系統設定同步 |
| **PowerToys（視窗/預覽）** | 按需啟用 Rust+Slint SnapZones（滾輪切換版面）、校驗工作區、Fluent `Alt+Tab` 與 GPUI QuickLook（**檔案總管 / DOpus 13 / 360 桌面助手**） | PowerToys 長尾維運小工具（MWB、Hosts/環境變數）或 i3 類動態平鋪視窗管理器 |
| **AutoHotkey / CapsLock+** | 按需視覺化**滑鼠與鍵盤映射**（**多應用分組**、`F13–F24`、`Caps+IJKL` 引導層）與**放手一步直達 `Alt+左鍵拖曳` 動作流**（關閉零掛鉤） | 完整程式化巨集語言或 QMK/VIA 鍵盤韌體改鍵 |

</details>

---

## 同類軟體實機對比

1 款原生 C++20 + Rust 微核心 vs 8 款獨立效率軟體 —— 基於 Windows 11 實機、**308.5 萬真實 NTFS 檔案**與 **40 組單軟體實體隔離實測**，Private WS、Private Commit 與 GPU 顯存零隱藏完整揭露：

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-zh.svg" alt="Tools3000 vs 8 款分立效率軟體：實機隔離記憶體基準對比" width="100%" />
</p>

> **v1.7.0 純原生架構說明**：上方 40 組隔離實測數據嚴格保留自 **v1.5.7 / v1.6.x** 硬體稽核時期（當時仍含治理版 WebView2），絕不捏造未實測的數字。而在 **v1.7.0** 中，所有 WebView2 / Edge 執行期皆已徹底實體移除並全面轉向純原生 **Rust GPUI 0.3 + Slint + Direct2D**，歷史約 ~312 MB 的隱藏 WebView2 Commit 佔用與 155 秒冷毀等待已完全歸零。歡迎前往 **[tools3000.org/compare.html](https://tools3000.org/compare.html?lang=zh)** 互動探索，或稽核 **[完整 40 組硬體實測報告](../BENCHMARK_AND_COMPARISON.md)**。

---

## 安裝與下載

- **Scoop（推薦 —— 真可攜模式，升級跨版本保留設定於 `data/`）**：
  ```powershell
  scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
  ```
- **WinGet**：官方 `Yy1.Tools3000` 清單置於 [`packaging/winget/`](../../packaging/winget/)（每次發佈皆通過 `winget validate` 驗證；併入 `microsoft/winget-pkgs` 後可直接執行 `winget install Yy1.Tools3000`）。
- **GitHub Releases（[最新穩定版](https://github.com/yuan278501381/Tools3000/releases/latest)）**：
  - `Tools3000-vX.Y.Z-Setup.exe` — 標準安裝程式，支援元件選配、開機自啟與無感升級（自動清除舊版 WebView2 殘留）。
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — 解壓即用可攜包，所有資料保存於 `data/`，支援於 `設定 -> 關於` 進行應用內熱更新。
  - `SHA256SUMS.txt` — 每項發佈產物的加密雜湊校驗清單。
  - **Pre-release / Beta 測試通道**：嘗鮮測試版以 GitHub Pre-release（`vX.Y.Z-beta.N`）形式發佈，可於 `設定 -> 關於 -> 更新通道` 自由選擇切換，不干擾穩定版使用者。

> **系統需求**：Windows 10（1809+）/ Windows 11 / Windows Server 2019–2025；原始碼原生支援 `x64` 與 `ARM64`（GitHub Releases 目前提供預編譯 `x64`；ARM64 裝置可依 [開發者指南](../DEVELOPER.md) 原生編譯或直接執行 `x64`）。**100% 純原生 C++20 + Rust（GPUI 0.3 / Slint / Direct2D）—— 零 Electron、零 WebView2 執行期依賴。** 內建 16 國語言介面（`zh-CN`、`zh-TW`、`en-US`、`ja-JP`、`ko-KR`、`ru-RU`、`pt-BR`、`es-ES`、`de-DE`、`fr-FR`、`pl-PL`、`tr-TR`、`vi-VN`、`it-IT`、`id-ID`、`ar-SA`），預設自動對應 Windows 系統語系。

### 安全校驗與信任說明

完整安全稽核政策見 **[SECURITY.md](../../.github/SECURITY.md)**：

1. **官方渠道與 SHA-256**：請僅從 **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**、**[tools3000.org](https://tools3000.org/)** 或 **Scoop** 下載，並透過 `Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256` 對照 `SHA256SUMS.txt` 校驗。
2. **VirusTotal 與 SPDX SBOM**：每個產物的 SHA-256 皆可在 **[VirusTotal](https://www.virustotal.com/)** 公開查驗，且每次發佈均隨附 `SBOM.spdx.json` 與 `THIRD_PARTY_NOTICES.txt`。
3. **程式碼簽章政策（SignPath Foundation）**：Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**. 公開簽章發佈檔由 GitHub-hosted Actions 執行器透明建置（[`.github/workflows/release.yml`](../../.github/workflows/release.yml)）；Committers / Reviewers / Approvers：[Yy1 (@yuan278501381)](https://github.com/yuan278501381)。新版本累積 SmartScreen 信譽期間若出現提示，請核對 `SHA256SUMS.txt` 後點選 **「其他資訊 -> 仍要執行」**，或自行從原始碼建置。
4. **防惡意評論腳本聲明**：維護者**絕不會**在 Issue 或 Discussion 中要求您按下 `Win+R` 或執行外部 PowerShell 單行指令（`irm ... | iex`）。任何此類留言均為自動化惡意程式垃圾訊息 —— 切勿執行並請立即檢舉。

---

## 常見問題解答 (FAQ)

### 1. 內建這麼多功能，會不會互相拖慢、記憶體暴漲，或一個模組當機就拖垮整個軟體？
不會。Tools3000 從底層圍繞**嚴格模組隔離與零閒置負擔**打造：
- **關閉即零成本**：每個模組皆設獨立開關，停用的模組產生 **0 個處理程序、0 個掛鉤與 0 MB 記憶體**（例如視窗管理套件 / `Tools3000_WindowKit.exe` 預設完全關閉，開啟前零背景處理程序）。
- **處理程序隔離、當機防連坐與 WAL 復原**：重型或高風險子系統與核心 `Tools3000.exe` 微核心實體解耦 —— UI 介面執行於最小權限 Medium-IL 的 `Tools3000_GpuiHost.exe`（即使核心提權執行，仍完整保留全域原生拖放）、視窗管理位於 `Tools3000_WindowKit.exe`、NTFS/SMB 索引位於 `Tools3000_Service.exe`，而高風險第三方 Shell/COM 呼叫以及離線 OCR / 錄影 / 編碼任務均於隔離的短命 Worker 中執行（閒置 0 MB），絕不會凍結或拖垮主程式。桌面貼圖與螢幕演播室均會持久化 WAL 當機復原快照，意外結束亦能自動還原工作成果。
- **純原生零 WebView2、Ed25519 驗簽與冷路徑記憶體回收**：自 v1.7.0 起零 Electron 且零 WebView2 執行期；應用內更新採用官方 Ed25519 清單簽章驗證，真可攜模式 100% 零洩漏封裝於 `data/` 內，並透過冷路徑 `trimWorkingSet` 機制在重型任務結束後將閒置實體記憶體歸還 Windows。

### 2. 為什麼建議以系統管理員身分執行？沒有系統管理員權限也能用嗎？
可以 —— 大多數日常功能在一般使用者權限下皆可順利運作。提權僅與兩項 Windows 安全邊界相關：
1. **NTFS MFT / USN 即時索引**：直接讀取 MFT 需要提權磁碟區存取，Tools3000 已將其解耦至嚴格按需啟動（`DEMAND_START`）的 **`Tools3000_SearchService`** 系統服務 —— 開機絕不自啟，僅於您主動呼出搜尋時啟動。
2. **Windows UIPI（使用者介面權限隔離）**：Windows 預設阻擋一般權限處理程序向提權視窗（如工作管理員、管理員終端機、提權 IDE）送出輸入或攔截手勢/快速鍵。提權執行可讓滑鼠手勢、全域快速鍵、鍵盤映射與檔案佔用解鎖在提權視窗上方無縫生效；未提權時，除操作提權視窗外其餘功能皆正常運作。

### 3. Tools3000 會修改我的 Windows 系統設定或登錄檔嗎？具體寫入了什麼？
Tools3000 遵守嚴格非侵入原則：**絕不寫入 `C:\Windows\Fonts`、絕不向 `explorer.exe` 注入 DLL，亦不修改群組原則或 `hosts`**。**免安裝可攜 ZIP 對 `HKLM` 零寫入**。
- **執行期僅寫入目前使用者 `HKCU`（全數選配，關閉即自動清除）**：選配開機自啟 `HKCU\...\Run`、檔案佔用解鎖（`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`）與圖片右鍵貼圖（`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`）之純靜態命令右鍵選單，以及選配的 Picasa 看圖器檔案關聯與偏好設定。
- **僅標準安裝程式額外登錄**：標準 Windows 新增/移除程式解除安裝中繼資料、按需啟動的 `Tools3000_SearchService`（`DEMAND_START`）及選配開機自啟排程工作。停用任一功能或解除安裝時皆會乾淨還原並移除對應項目。

### 4. 如何備份或將所有設定、手勢、待辦清單與剪貼簿歷史遷移至新電腦？
開啟 **`設定 -> 系統總控 -> 一般設定 -> 備份與同步`**，使用統一的 **`.t3kpack` v2** 可配置備份格式（向下相容舊版 `.t3kbak` 快照）：
- **精細模組勾選**：自由挑選欲納入的模組（全域設定、快速鍵、滑鼠手勢與 Lua 腳本、文字擴展器、待辦清單、視窗管理版面/工作區等），並支援將持久化剪貼簿依 **文字 / 顏色 / 圖片 / 檔案** 細粒度篩選。
- **彈性儲存目標與端對端加密**：匯出/匯入單一本機 `.t3kpack` 檔案、透過本機雲端同步資料夾（OneDrive、Google Drive、Dropbox、iCloud、堅果雲），或連線自備 **WebDAV** / **S3 相容** 儲存空間並開啟選配本機 **AES-256-GCM** 端對端加密。本機憑證受 Windows DPAPI 保護，每次還原前皆會先自動儲存一份本機保險快照。

### 5. Tools3000 會發出哪些網路請求？能否 100% 離線使用？
核心能力（檔案/內文搜尋、剪貼簿、待辦、離線 OCR、標註、錄影、手勢、看圖）皆可 **100% 離線使用，無帳號、無廣告、無 IP 日誌、無裝置 ID/UUID**。您的檔案、剪貼簿、擷圖或按鍵紀錄絕不會上傳。選配更新檢查採用開源 [`api.tools3000.org`](../../infra/update-worker/) 邊緣閘道與三個實體解耦的低熵整數計數槽；您可在 **`設定 -> 系統總控 -> 一般設定 -> 隱私與資料透明`** 即時檢視本機完整明文請求並一鍵關閉匿名計數，或關閉自動檢查更新達成 100% 零對外連線。逐欄位完整稽核請見 **[PRIVACY.md](../PRIVACY.md)**。

---

## 回饋、開發初衷與開源致謝

<details>
<summary><b>為什麼我打造了 Tools3000</b> —— 以單一高內聚原生套件取代雜亂的系統匣工具群</summary>
<br />
身為 Everything 十多年重度使用者，過去在 Snipaste、FastStone、ShareX、Ditto、WGestures、AutoHotkey、PowerToys 與 Picasa 之間反覆切換，飽受系統匣雜亂、掛鉤衝突、看圖廣告與 Electron 膨脹所苦。從零以 C++20 + Rust 親手打造並每日深度自用至今，現在我的系統匣裡只剩下 Tools3000 這一款效率工具。隨時歡迎提交錯誤回報與 Pull Request（無論人工或 AI 協作）。
</details>

- **回饋與共創**：點擊設定視窗左下角 **`問題回饋`** 即可體驗雙通道回報（**GitHub Issue** 或 **免登入即時送出**），具備 10 項本機隱私自動脫敏規則與 `Ctrl+V` 多圖附件；或直接提交 **[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** / **[Discussion](https://github.com/yuan278501381/Tools3000/discussions)**。
- **支持與贊助**：Tools3000 堅持 100% 免費、GPL-3.0 開源、無廣告且離線優先。若它每天為您省下時間，歡迎自願於 **[愛發電 (Afdian)](https://ifdian.net/a/tools3000)** 協助負擔網域、基礎設施與 AI 開發成本（支援微信支付、支付寶、國際信用卡與 PayPal）。
- **開源致謝**：Free code signing provided by **[SignPath.io](https://signpath.io/)** / **[SignPath Foundation](https://signpath.org/)**. 感謝 **[GPUI](https://www.gpui.rs/)**、**[Slint](https://slint.dev/)**、**[FFmpeg](https://ffmpeg.org/)**、**[OpenCV](https://opencv.org/)**、**[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)**、**[spdlog](https://github.com/gabime/spdlog)**、**[fmt](https://github.com/fmtlib/fmt)**、**[nlohmann/json](https://github.com/nlohmann/json)**、**[Lucide Icons](https://lucide.dev/)**、**[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**、**[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)**、**[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)**，以及 **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)** 帶來的互動靈感。
- **文件與授權**：**[全功能目錄](../FEATURES.md)** · **[開發者指南](../DEVELOPER.md)** · **[純原生架構](../ARCHITECTURE_V2_NATIVE.md)** · **[PRIVACY.md](../PRIVACY.md)** · **[SECURITY.md](../../.github/SECURITY.md)** · **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)** · 採 **[GNU GPL v3.0](../../LICENSE)** 授權釋出（附 [Windows 系統連結豁免](../../LICENSE-EXCEPTION.md)）。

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
