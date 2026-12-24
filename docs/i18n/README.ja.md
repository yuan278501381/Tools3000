<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**軽量・100% ピュアネイティブな Windows オールインワン生産性ツールスイート — C++20 & Rust（GPUI 0.3 / Slint / Direct2D）製、Electron 不使用・WebView2 不使用**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · **日本語** · [한국어](README.ko.md) · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · [Español](README.es.md)<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#ダウンロードとインストール)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#ダウンロードとインストール)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[公式サイト](https://tools3000.org/)** · **[ベンチマーク・比較](https://tools3000.org/compare.html?lang=en)** · **[最新版をダウンロード](#ダウンロードとインストール)** · **[全機能カタログ（28 機能 & 15 デモ）](../FEATURES.md)** · **[よくある質問 FAQ](#よくある質問-faq)** · [プライバシー](../PRIVACY.md) · [開発者ガイド](../DEVELOPER.md)

</div>

<br />

Tools3000 は、**NTFS および SMB/NAS/UNC 共有・マウントポイント対応の高速ファイル・アプリ・コマンド・ブックマーク・Web 検索とクイック起動ハブ（Directory Opus 13 Everything IPC・エクスプローラー直接タイプ検索・CLI & ローカル AI MCP 対応）、ドキュメント全文検索、ネイティブ QuickLook プレビュー（エクスプローラー / DOpus 13 / 360 デスクトップ対応）、ゴミ箱復元付き永続クリップボード履歴、AI プランニング対応ネイティブ To Do、独立マルチエンジン翻訳ウィンドウ、アクションワークフロー 2.0 & アプリ別スーパーパネル（範囲選択リリース即実行 & `Alt + 左ドラッグ` 透過トリガー）、ワイルドカード/正規表現・スクリプト実行対応テキスト展開、任意有効のウィンドウ管理（SnapZones / ワークスペース / Fluent Alt+Tab）、マウス＆キーボードリマッパー（複数アプリグループ & `F13–F24` 対応）、ファイルダイアログ即ジャンプ（WPS 対応）、常駐ゼロのファイルロック解除、スクロールキャプチャ 2.0（双方向/全方向バックトラック補完）＆コラージュワークベンチ、精密注釈＆120Hz ピン留め（GIF 再生・その場再編集・クラッシュ復旧対応）、50 言語オフライン OCR＆1:1 その場翻訳、自動ズーム録画スタジオ、グローバルマウス/ロッカージェスチャー＆8 ゾーンマルチモニターホットコーナー、そして任意の `<2 MB` 単体 Rust 製 Picasa 画像ビューアー**を 1 つの高凝集な Windows ネイティブスイートへ統合しました。全画面を **C++20 + Rust（GPUI 0.3 / Slint / Direct2D）** で 100% ネイティブ実装し、**Electron も WebView2 ランタイムも一切不要**。最小権限 Medium-IL UI ホスト、プロセス外 Shell/COM クラッシュ隔離、ピン留め／スタジオの自動クラッシュ復旧、ゼロリークの完全ポータブルモード、16 言語 UI（アラビア語 RTL 含む）、および `x64` / `ARM64` と Windows Server マルチセッションに完全対応しています。

> **クイックインストール** — **[インストーラー `.exe` / ポータブル版 `.zip`（最新版）](https://github.com/yuan278501381/Tools3000/releases/latest)** をダウンロードするか、**Scoop** で導入できます（`winget install Yy1.Tools3000` マニフェストは [`packaging/winget/`](../../packaging/winget/) に同梱）：
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## 機能一覧

<p align="center">
  <img src="https://assets.tools3000.org/images/ja-JP/feature_bento_overview.png" alt="Tools3000 コア機能一覧" width="100%" />
</p>

## 主な特徴とライブデモ

| 領域 | 搭載されたピュアネイティブ機能（全モジュール独立オン/オフ対応） |
| :--- | :--- |
| **検索とプレビュー** | `Alt + Space` / `Win + S` Everything 級の NTFS + **SMB/NAS/UNC・マウントポイント**検索、**Directory Opus 13 IPC**、クイック起動ハブ、エクスプローラー直接タイプ検索、`content:` Rust SIMD 本文スキャン、オフライン実 Favicon ブックマーク、`Space` ネイティブ GPUI QuickLook（エクスプローラー / DOpus 13 / 360 デスクトップ）、`Ctrl + G` ファイルダイアログジャンプ（WPS 含む）、350 KB ローカル AI MCP CLI |
| **キャプチャ・ピン・スタジオ** | `F1` スマート吸着注釈（塗りつぶし/中抜きテーパー矢印、スマート消しゴム、細線/ちぎりエッジのビューティーシェル、すりガラス UI）、**スクロールキャプチャ 2.0**（縦/横/全方向バックトラック補完 + ビューポートレーダー）＆**コラージュワークベンチ**、`F3` 120Hz 枠なし/グループ化ピン留め（その場再注釈、`Alt+ホイール` 1% ズーム、GIF 再生、クラッシュ復旧＆`Shift+F3` ゴミ箱）、透かしなしのシームレス自動ズームスタジオ（MP4 / GIF / WebP） |
| **OCR と翻訳** | 50 言語ローカル PP-OCRv6 オフライン OCR（低速 GPU 自動フォールバック、表 Markdown/CSV、テキスト欄ワンクリック翻訳＋任意有効のマルチモーダル Vision OCR）、自然な 1:1 その場スクリーンショット翻訳、独立マルチエンジン GPUI 翻訳ウィンドウ（`Alt + Shift + T`：Claude / BYOK / Ollama / 用語集 / Anki） |
| **ワークフロー・クリップボード・入力** | **アクションワークフロー 2.0**＆**アプリ別スーパーパネル**（範囲選択リリース即実行、`Alt + 左ドラッグ` 透過トリガー＆ライブサンドボックス）、`Alt + V` / `Win + V` 5,000 件 Rust クリップボード（ゴミ箱＆カテゴリ別密度）、ネイティブ To Do（`Alt + Shift + D`、AI プランニング＆MS To Do 同期）、**テキスト展開**（15 マクロ、ワイルドカード/正規表現＆スクリプト実行）、グローバルマウス/ロッカージェスチャー、**8 ゾーンホットコーナー**、**マウス＆キーボードリマッパー**（複数アプリグループ＆`F13–F24`） |
| **ウィンドウ・堅牢性・ビューアー** | 任意有効の Rust + Slint ウィンドウ管理（SnapZones + ホイールレイアウト切替、検証済みワークスペース、Fluent `Alt+Tab` / ``Alt+` `` — オフ時 0 RAM）、**Medium-IL UI + プロセス外 Shell/COM 隔離 + 完全ポータブルモード**、常駐ゼロのファイルロック解除、`Ctrl` 2 回押し 2.2x 発表ズーム＆Keycast、`<2 MB` 単体 Rust Picasa ビューアー（ネイティブ印刷対応） |

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/ja-JP/search_demo.webp" alt="高速検索と Space キー QuickLook プレビュー" width="100%" /><br />
      <sub><b>高速検索 ＆ ネイティブ QuickLook</b> · ファイル・アプリ・オフラインブックマーク・Web 検索</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/ja-JP/ocr_live_text_demo.webp" alt="50 言語オフライン OCR とライブテキスト" width="100%" /><br />
      <sub><b>50 言語オフライン OCR ＆ ライブテキスト</b> · 選択・注釈・表 CSV・Vision OCR</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/ja-JP/translate_demo.webp" alt="自然な 1:1 その場スクリーンショット翻訳" width="100%" /><br />
      <sub><b>1:1 その場翻訳 ＆ マルチエンジン翻訳</b> · コード保護オーバーレイ + 独立 GPUI ウィンドウ</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/ja-JP/screen_recording_demo.webp" alt="画面録画と自動ズームスタジオ" width="100%" /><br />
      <sub><b>画面録画 ＆ 自動ズームスタジオ</b> · スプリング追従ズーム、MP4 / 軽量 GIF / WebP 出力</sub>
    </td>
  </tr>
</table>

> **全機能ショーケースを見る**：**全 15 件のアニメーションデモ、17 モジュール詳細、既定ショートカット、ローカルデータ保存先、および 28 機能の詳細置き換えマトリクス**は **[docs/FEATURES.md](../FEATURES.md)** をご覧ください。

<details>
<summary><b>クイック要約：置き換え可能な定番ツール 10 種と正直な境界</b>（全 28 項目の詳細は docs/FEATURES.md に掲載）</summary>
<br />

| 定番ツール | Tools3000 がカバーする範囲（GPL-3.0） | 専用ツールの併用をおすすめする場面 |
| :--- | :--- | :--- |
| **Everything** | `Alt+Space` / `Win+S` NTFS MFT/USN + **SMB/NAS/UNC・マウントポイント**インデックス、**Directory Opus 13 IPC**、読み検索、`bm:`、`content:`、350 KB MCP（`DEMAND_START`） | HTTP/ETP LAN サーバー、EFU ファイルリスト、EXIF/ハッシュ事前インデックス |
| **Ditto / Win+V** | `Alt+V` / `Win+V` 5,000 件 Rust 履歴、**ゴミ箱復元**、連結貼付、グループ、カテゴリ別密度、リネーム時非失焦貼付 | LAN P2P Friends 同期または ChaiScript フック |
| **Snipaste / PixPin** | `F1` 注釈（細線/ちぎりビューティーシェル）、**スクロールキャプチャ 2.0（全方向バックトラック）**、**コラージュワークベンチ**、`F3` 120Hz 枠なし/グループ化ピン（その場再編集・GIF・クラッシュ復旧）、50 言語 OCR＆1:1 翻訳 | macOS/Linux 対応、Word/LaTeX への OCR 出力、独自 CLI キャプチャチェーン |
| **WGestures / StrokesPlus** | 右ドラッグ、**バウンディングボックス撮影**＆3 ポジションロッカージェスチャー、33 種の CAD/3D 0ms 自動回避、**8 ゾーンホットコーナー**、端ホイール＆`t3k.*` Lua | マルチモーダル衝突/描画フリクションエッジ |
| **ShareX / FocuSee** | 透かしなし録画、Keycast、**クラッシュ復旧**対応のシームレス自動ズームスタジオ（MP4 / GIF / WebP） | 80 以上の自動アップロード先、Web カメラ PiP AI 切り抜き/テレプロンプター、クラウド動画リンク |
| **Picasa / FastStone** | 任意の `<2 MB` 単体 Rust+D2D ビューアー（41 形式、4K HiDPI、**ネイティブ印刷**、`Ctrl+Shift+O` OCR） | アルバムカタログ管理、顔認識、本格的な一括 RAW 現像 |
| **Listary / File Locksmith** | `Ctrl+G` / `Ctrl+Shift+G` 開く/保存・**WPS**・WinRAR ダイアログジャンプ、**エクスプローラー直接タイプ検索**＆クイック起動ハブ；常駐ゼロのファイルロック解除 | Listary 外部プラグインエコシステム全体、またはカーネルドライバー級ハンドル解析 |
| **Espanso / AHK 定型文** | ビジュアル GUI テキスト展開（15 マクロ、**ワイルドカード/正規表現トリガー＆スクリプト stdout 実行**、CJK 句読点一致、パスワード管理自動スキップ） | 対話型 YAML フォームや Linux/macOS 間のクロス OS 設定同期 |
| **PowerToys（ウィンドウ/Peek）** | 任意有効の Rust+Slint SnapZones（ホイール切替）、検証済みワークスペース、Fluent `Alt+Tab`＆GPUI QuickLook（**エクスプローラー / DOpus 13 / 360 デスクトップ**） | ニッチな PowerToys 運用ツール（MWB、Hosts/環境変数）や i3 系タイリング WM |
| **AutoHotkey / CapsLock+** | 任意有効のビジュアル**マウス＆キーボードリマッパー**（**複数アプリグループ**、`F13–F24`、`Caps+IJKL` リーダー）＆**ワンショット `Alt+左ドラッグ` ワークフロー**（オフ時フック 0） | 高度なプログラマブルマクロ言語や QMK/VIA ファームウェアリマップ |

</details>

---

## 実機ベンチマーク

ネイティブ C++20 + Rust マイクロカーネル 1 本 vs 個別ツール 8 本 —— **308 万ファイルの実 NTFS 環境**における **Windows 11 実機 40 回分離計測**（Private WS・Private Commit・GPU VRAM を全面公開）：

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

> **v1.7.0 ピュアネイティブ設計に関する注記**：上記 40 回の分離計測データは **v1.5.7 / v1.6.x** のハードウェア監査時（管理版 WebView2 をまだ使用していた時期）の実測値をそのまま保持しており、未計測の数値を捏造することは一切ありません。**v1.7.0** ではすべての WebView2 / Edge ランタイムを物理的に撤廃しピュアネイティブな **Rust GPUI 0.3 + Slint + Direct2D** へ刷新したことで、従来の約 312 MB の隠し WebView2 コミットと 155 秒の終了待機を完全に解消しています。インタラクティブな比較は **[tools3000.org/compare.html](https://tools3000.org/compare.html?lang=en)**、詳細は **[全 40 回ハードウェア計測レポート](../BENCHMARK_AND_COMPARISON.md)** をご覧ください。

---

## ダウンロードとインストール

- **Scoop（推奨 — アップデート後も `data/` に設定を維持する完全ポータブル運用）**：
  ```powershell
  scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
  ```
- **WinGet**：公式 `Yy1.Tools3000` マニフェストは [`packaging/winget/`](../../packaging/winget/) に収録（毎リリース `winget validate` 検証済み；`microsoft/winget-pkgs` 統合後は `winget install Yy1.Tools3000` で導入可能）。
- **GitHub Releases（[最新安定版](https://github.com/yuan278501381/Tools3000/releases/latest)）**：
  - `Tools3000-vX.Y.Z-Setup.exe` — コンポーネント選択・自動起動・上書きアップデート対応の標準インストーラー（旧 WebView2 ファイルを自動掃除）。
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — 解凍するだけですぐ使え、全データを `data/` に保存するポータブル版。`設定 -> バージョン情報` からアプリ内ホットアップデート可能。
  - `SHA256SUMS.txt` — 全配布物の暗号ハッシュチェックサム。
  - **Pre-release / Beta チャンネル**：先行テストビルドは GitHub Pre-release（`vX.Y.Z-beta.N`）として公開され、安定版ユーザーに影響を与えず `設定 -> バージョン情報 -> 更新チャンネル` から任意切替できます。

> **動作環境**：Windows 10（1809 以降）/ Windows 11 / Windows Server 2019–2025；ソースレベルで `x64`・`ARM64` ネイティブ対応（GitHub Releases はビルド済み `x64` を配布、ARM64 端末は [開発者ガイド](../DEVELOPER.md) に従いネイティブビルドまたは `x64` を実行可能）。**100% ピュアネイティブ C++20 + Rust（GPUI 0.3 / Slint / Direct2D）— Electron および WebView2 ランタイムは一切不要です。** 16 言語 UI（`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`, `de-DE`, `fr-FR`, `pl-PL`, `tr-TR`, `vi-VN`, `it-IT`, `id-ID`, `ar-SA`）を内蔵し、Windows ロケールに自動追従します。

### セキュリティ検証と信頼性

完全な監査ポリシーは **[SECURITY.md](../../.github/SECURITY.md)** を参照してください：

1. **公式配布元と SHA-256**：必ず **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**、**[tools3000.org](https://tools3000.org/)**、または **Scoop** から入手し、`Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256` で `SHA256SUMS.txt` と照合してください。
2. **VirusTotal と SPDX SBOM**：全配布物の SHA-256 は **[VirusTotal](https://www.virustotal.com/)** で公開確認でき、各リリースに `SBOM.spdx.json` と `THIRD_PARTY_NOTICES.txt` を同梱しています。
3. **コード署名ポリシー（SignPath Foundation）**：Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**. 公開署名ビルドは GitHub-hosted Actions ランナー上で透明に構築されます（[`.github/workflows/release.yml`](../../.github/workflows/release.yml)）。Committers / Reviewers / Approvers：[Yy1 (@yuan278501381)](https://github.com/yuan278501381)。公開直後に SmartScreen の評価蓄積待ちで警告が出る場合は、`SHA256SUMS.txt` を確認したうえで **詳細情報 -> 実行** を選ぶか、ソースからビルドしてください。
4. **悪意あるコメント対策ポリシー**：メンテナーが Issue や Discussion で `Win+R` を押すよう求めたり、外部 PowerShell ワンライナー（`irm ... | iex`）の実行を指示することは**絶対にありません**。該当コメントは自動化されたマルウェアスパムですので、絶対に実行せず直ちに通報してください。

---

## よくある質問 (FAQ)

### 1. これほど多機能だと、互いに動作を重くしたりメモリを圧迫したり、一部がクラッシュして全体が落ちたりしませんか？
いいえ。Tools3000 は**厳格なモジュール隔離とゼロ待機負荷**を軸に設計されています：
- **オフ時はコストゼロ**：すべてのモジュールが独立スイッチを持ち、無効化したモジュールは **プロセス 0・フック 0・メモリ 0 MB** です（たとえばウィンドウ管理 / `Tools3000_WindowKit.exe` は既定で完全オフになっており、有効化するまでプロセスは一切起動しません）。
- **プロセス隔離・クラッシュ封じ込め・WAL 復旧**：負荷の高い機能や高リスクなサブシステムは中核の `Tools3000.exe` マイクロカーネルから物理分離されています — UI 面は最小権限 Medium-IL の `Tools3000_GpuiHost.exe` で動作し（コアが管理者権限で動いていてもグローバルなドラッグ＆ドロップを維持）、ウィンドウ管理は `Tools3000_WindowKit.exe`、NTFS/SMB インデックスは `Tools3000_Service.exe` に分離。さらに高リスクなサードパーティ Shell/COM 呼び出しやオフライン OCR・録画・エンコード処理は隔離された短命ワーカーで実行（待機時 0 MB）されるため、本体をフリーズさせたり巻き添えクラッシュさせたりすることはありません。デスクトップピンと録画スタジオはクラッシュ復旧用スナップショットを永続化し、予期せぬ終了後も作業を自動復元します。
- **ピュアネイティブ WebView2 ゼロ・Ed25519 署名検証・コールドパスメモリ回収**：v1.7.0 以降 Electron も WebView2 も完全に排除されており、アプリ内更新は公式 Ed25519 マニフェスト署名で検証、ポータブルモードは `data/` 内で 100% ゼロリーク動作し、重い処理の終了後にはコールドパス `trimWorkingSet` により待機物理メモリを Windows へ返還します。

### 2. なぜ管理者としての実行が推奨されるのですか？標準ユーザー権限でも使えますか？
はい、日常機能の大部分は標準ユーザー権限で問題なく動作します。管理者権限が必要になるのは Windows の 2 つのセキュリティ境界のみです：
1. **NTFS MFT / USN 高速インデックス**：MFT の直接読み取りには昇格ボリュームアクセスが必要ですが、Tools3000 はこれを厳格なオンデマンド起動（`DEMAND_START`）の Windows サービス **`Tools3000_SearchService`** へ分離しています — Windows 起動時に自動起動することはなく、ユーザーが明示的に検索を呼び出した時のみ起動します。
2. **Windows UIPI（ユーザーインターフェイス特権の分離）**：Windows は標準権限プロセスから昇格済みウィンドウ（タスクマネージャー、管理者端末、管理者実行の IDE 等）への入力送信やジェスチャー・ホットキー捕捉を遮断します。管理者権限で実行することで、マウスジェスチャー・グローバルホットキー・キーボードリマップ・ファイルロック解除が昇格アプリ上でもシームレスに機能します。標準権限でも昇格ウィンドウ上での操作以外はすべて通常どおり利用可能です。

### 3. Windows のシステム設定やレジストリを変更しますか？具体的にどこを触りますか？
Tools3000 は厳格な非侵襲方針を採用しています。**`C:\Windows\Fonts` への書き込み、`explorer.exe` への DLL インジェクション、グループポリシーや `hosts` の変更は一切行いません**。**ポータブル ZIP は `HKLM` へ一切書き込みません**。
- **実行時のユーザーレベル書き込み（`HKCU` のみ・すべて任意設定かつオフ時に自動削除）**：任意の自動起動 `HKCU\...\Run`、ファイルロック解除（`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`）と右クリック画像ピン留め（`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`）の純静的コマンド右クリックメニュー、および任意の Picasa ビューアーファイル関連付け・設定。
- **標準インストーラーのみ**：Windows 標準のアンインストール情報、オンデマンドの `Tools3000_SearchService`（`DEMAND_START`）、および任意の自動起動タスクスケジューラを登録します。機能の無効化やアンインストール時にすべてきれいに復元・削除されます。

### 4. 設定・ジェスチャー・To Do・クリップボード履歴を新しい PC へバックアップ／移行するには？
**`設定 -> システム -> 一般 -> バックアップと同期`** を開き、統合 **`.t3kpack` v2** 設定可能バックアップ形式（旧 `.t3kbak` スナップショットにも後方互換）を利用してください：
- **きめ細かな選択**：対象モジュール（一般設定、ショートカット、マウスジェスチャー＆Lua スクリプト、テキスト展開、To Do リスト、ウィンドウ管理レイアウト/ワークスペース等）を自由に選択でき、永続クリップボード履歴も **テキスト / カラー / 画像 / ファイル** 単位で絞り込めます。
- **柔軟な保存先と E2E 暗号化**：ローカル単一 `.t3kpack` ファイルの書き出し/読み込み、クラウド同期フォルダー（OneDrive、Google Drive、Dropbox、iCloud、Nutstore）、さらに自前の **WebDAV** や **S3 互換** ストレージへの同期に対応し、任意のローカル **AES-256-GCM** エンドツーエンド暗号化が利用可能です。認証情報は Windows DPAPI で保護され、復元前には必ずローカル安全スナップショットを自動保存します。

### 5. どのようなネットワーク通信を行いますか？100% オフライン運用は可能ですか？
主要機能（ファイル/本文検索、クリップボード、To Do、オフライン OCR、注釈、録画、ジェスチャー、画像ビューアー）は **アカウント不要・広告ゼロ・IP ログゼロ・端末 ID/UUID ゼロで 100% オフライン動作** します。ファイル、クリップボード、スクリーンショット、キー入力が外部へ送信されることは一切ありません。任意の更新確認にはオープンソースの [`api.tools3000.org`](../../infra/update-worker/) エッジゲートウェイ（物理的に分離された 3 つの低エントロピー整数カウンタスロット）を使用し、**`設定 -> システム -> 一般 -> プライバシーとデータの透明性`** で実送信内容をそのまま確認したりワンクリックで匿名カウントを停止したりできます。自動更新確認をオフにすれば 100% 完全無通信になります。全項目監査は **[PRIVACY.md](../PRIVACY.md)** をご覧ください。

---

## フィードバック・開発ストーリー・謝辞

<details>
<summary><b>Tools3000 を作った理由</b> — 混雑したタスクトレイの単機能ツール群を 1 つのネイティブスイートへ</summary>
<br />
Everything を 10 年以上愛用しつつ、Snipaste・FastStone・ShareX・Ditto・WGestures・AutoHotkey・PowerToys・Picasa を渡り歩く中で、タスクトレイの煩雑さ、フック競合、広告付きビューアー、Electron の重さに嫌気が差しました。C++20 + Rust でゼロから自作し毎日実戦投入（ドッグフーディング）を重ねた結果、今では自分のタスクトレイに残っている効率ツールは Tools3000 だけです。バグ報告や Pull Request（人力・AI 支援問わず）をいつでも歓迎します。
</details>

- **フィードバックと共創**：設定左下の **`フィードバックを送信`** からデュアルチャネル報告（**GitHub Issue** または **ログイン不要の即時送信**）が可能で、10 ルールのローカル自動プライバシーマスキングと `Ctrl+V` 複数画像添付に対応します。**[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** / **[Discussion](https://github.com/yuan278501381/Tools3000/discussions)** も利用できます。
- **サポートとスポンサーシップ**：Tools3000 は 100% 無料、GPL-3.0 オープンソース、広告ゼロ、オフラインファーストです。日々の時間節約に役立っている場合、ドメイン・インフラ・AI 開発費の支援として **[Afdian](https://ifdian.net/a/tools3000)**（WeChat Pay、Alipay、国際カード、PayPal 対応）から任意でご支援いただけます。
- **謝辞**：Free code signing provided by **[SignPath.io](https://signpath.io/)** / **[SignPath Foundation](https://signpath.org/)**. **[GPUI](https://www.gpui.rs/)**、**[Slint](https://slint.dev/)**、**[FFmpeg](https://ffmpeg.org/)**、**[OpenCV](https://opencv.org/)**、**[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)**、**[spdlog](https://github.com/gabime/spdlog)**、**[fmt](https://github.com/fmtlib/fmt)**、**[nlohmann/json](https://github.com/nlohmann/json)**、**[Lucide Icons](https://lucide.dev/)**、**[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**、**[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)**、**[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)**、および **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)** の着想に感謝します。
- **ドキュメントとライセンス**：**[全機能カタログ](../FEATURES.md)** · **[開発者ガイド](../DEVELOPER.md)** · **[ピュアネイティブ設計](../ARCHITECTURE_V2_NATIVE.md)** · **[PRIVACY.md](../PRIVACY.md)** · **[SECURITY.md](../../.github/SECURITY.md)** · **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)** · **[GNU GPL v3.0](../../LICENSE)** ライセンス（[Windows システムリンク例外](../../LICENSE-EXCEPTION.md)付き）。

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
