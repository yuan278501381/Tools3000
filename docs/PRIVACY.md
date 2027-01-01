# Privacy & Network Transparency Policy

**Effective Date:** December 25, 2026

**Tools3000** is an open-source, local-first Windows productivity suite licensed under GPL-3.0. We follow a **radical transparency** standard: every local storage path and every outbound network request is documented verbatim below — and can also be inspected live inside **`Settings -> System -> General -> Privacy & Data Transparency`** — so you can verify our behavior with Wireshark, Fiddler, or directly from source code.

---

## 1. Zero Personal Data, Zero Device Identifiers, Zero Behavioral Tracking

- Tools3000 collects **zero personal data (Zero-PII), zero device IDs/UUIDs, zero hardware serials/fingerprints, zero IP logs, zero cookies, zero crash dumps, and zero behavioral/clickstream telemetry**.
- **6 strict lines we never cross**:
  1. **No Device Identifiers**: Never generates or sends UUIDs, MAC addresses, volume serials, SIDs, or machine hashes.
  2. **No IP Storage or Access Logs**: The open-source edge gateway never reads or stores `CF-Connecting-IP` / `X-Forwarded-For` and disables Worker observability logging.
  3. **No User Content**: None of your files, filenames, document contents, clipboard items, screenshots, recordings, OCR text, keystrokes, text-expansion rules, browser bookmarks, or mouse gestures ever leave your PC.
  4. **No Behavioral / Frequency Telemetry**: Never counts how often you click a feature, how long you use the app, or which applications you switch between.
  5. **No Third-Party / Custom Inventory**: Never reports external extensions, Lua scripts, custom hotkeys, or custom presets.
  6. **No High-Entropy Hardware Details**: Never collects exact CPU/GPU/disk model names, exact screen pixel resolutions, drive letters, or disk capacities.
- No account registration, sign-in wall, or advertising SDK exists anywhere in the software.

---

## 2. Transparent Update Cache Gateway & Four Physically Decoupled Low-Entropy Slots

To prevent anonymous GitHub API rate limiting (`403` at 60 requests/hour on shared/NAT networks), automatic update checks query our open-source Cloudflare Worker cache gateway ([`infra/update-worker/`](../infra/update-worker/)) by default, falling back to official GitHub Releases if unreachable.

To help the maintainer understand real active users, SSD vs. HDD storage prevalence (for NTFS indexing scheduling), multi-monitor/HiDPI adoption, which built-in modules and sub-features are actually kept enabled or triggered, and which default preferences & coarse Windows regions users prefer — **without ever creating a cross-dimensional device fingerprint** — Tools3000 uses **four physically decoupled, low-entropy GET slots** governed by a single opt-out switch (`/general/anonymousUpdatePing`, enabled by default). You can inspect the exact verbatim URLs for your machine at any time in **`Settings -> System -> General -> Inspect exact outgoing requests this month`**.

### Slot 1: Update Check & Version Count (`GET /v1/latest`)

Sent when checking for updates (~70 bytes):

```http
# Regular update check (first check of UTC day / week / month)
GET https://api.tools3000.org/v1/latest?v=1.8.0&a=x64&o=w11&l=en&ol=en&p=setup&d=1&w=1&m=1&ch=stable&cap=rollout1

# Optional same-UTC-day upgrade refresh (sent once if upgraded after today's d=1; DAU stays unchanged; ol omitted when m=0)
GET https://api.tools3000.org/v1/latest?v=1.8.0-beta.2&a=x64&o=w11&l=en&p=setup&d=0&w=0&m=0&vu=1&pv=1.8.0-beta.1&ch=beta&cap=rollout1
```

| Parameter | Meaning | Strict Allowlist |
| :--- | :--- | :--- |
| `v` | Installed Tools3000 version | SemVer (`X.Y.Z` or prerelease `X.Y.Z-(alpha\|beta\|rc).N`) |
| `a` | CPU architecture | `x64`, `arm64` |
| `o` | Coarse Windows major family | `w10`..`w29` (Windows 10/11 and future releases), `ws` (Windows Server) |
| `l` | UI display language code (16 supported languages) | `zh`, `zh-tw`, `en`, `ja`, `ko`, `ru`, `pt-br`, `es`, `de`, `fr`, `pl`, `tr`, `vi`, `it`, `id`, `ar` |
| `ol` | Optional coarse Windows OS primary language bucket (sent only when `m=1`, at most once per UTC month, to measure unmet localization demand; stored as an isolated single-dimension `os_lang:${month}:${ol}` counter and never combined with `l` or any other field) | `zh`, `zh-tw`, `en`, `ja`, `ko`, `ru`, `pt`, `es`, `de`, `fr`, `pl`, `tr`, `vi`, `it`, `id`, `ar`, `uk`, `nl`, `cs`, `th`, `hi`, `sv`, `hu`, `he`, `fa`, `other` |
| `p` | Distribution flavor | `setup`, `portable`, `scoop`, `winget` |
| `d` / `w` / `m` | Local first-check-of-UTC-day / week / month boolean flag | `1` or `0` (computed strictly locally via `config.json`) |
| `vu` | Optional same-UTC-day version upgrade refresh flag (sent only when `d=0&w=0&m=0` after upgrading on the same UTC day; **never increments DAU, WAU, or MAU**) | `1` or `0` (omitted when `0`) |
| `pv` | Optional previous SemVer on a same-UTC-day upgrade (atomically decrements the old `ver_day` integer bucket with floor `0` and increments the new `ver_day` bucket; **never stores any `pv -> v` transition pair**) | SemVer (`X.Y.Z` or `X.Y.Z-(alpha\|beta\|rc).N`, must differ from `v`; accepted only with `vu=1` and `d=w=m=0`) |
| `ch` | Optional update channel preference (`stable` or opt-in `beta` preview channel; controls only which public release metadata the edge cache returns and is **never** written into any cross-dimensional counter) | `stable`, `beta` |
| `cap` | Optional protocol capability token indicating the client can parse the `t3k_policy` staged rollout object (omitted by older clients so they always receive the legacy stable payload) | `rollout1` |

- **Client-Side Staged Rollout Seed Never Leaves Your Device**: To support safe staged rollouts (e.g., 10% -> 30% -> 100%) with zero server-side tracking, Tools3000 generates a local random bucket seed (`0`–`99`) once in your local `config.json`. **This local rollout seed is never transmitted to any server** — not in query strings, not in headers, and not in cookies. The edge gateway only broadcasts the public rollout percentage (`percent`) inside `t3k_policy`, and your PC evaluates eligibility 100% locally.

### Slot 2: Monthly Coarse Static Environment (`GET /v1/env`, at most once per UTC month)

Physically decoupled from Slots 1, 3, and 4 — strips app version, OS, language, architecture, module toggles, and preference flags — and uses a generic versionless `Tools3000-Insights/1` user agent:

```http
GET https://api.tools3000.org/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1
```

| Parameter | Meaning | Strict Allowlist |
| :--- | :--- | :--- |
| `s` | Local fixed-disk media topology (`DRIVE_FIXED` only; USB/external drives excluded) | `ssd`, `hdd`, `mix` (omitted if undetectable) |
| `m` | Connected monitor count tier | `1`, `2`, `3p` (3 or more) |
| `dpi` | Maximum display DPI scale tier | `100`, `125_150`, `175p` |
| `ram` | Total physical RAM coarse tier | `le8` (<=8 GB), `16`, `32`, `gt32` (>32 GB) |
| `th` | Tools3000 appearance theme preference | `light`, `dark`, `system` |
| `adm` | Whether the process is running elevated | `0`, `1` |

### Slot 3: Monthly Steady-State Built-in Modules & Engine Tiers (`GET /v1/mod`, once per UTC month after 72h)

Physically decoupled from Slots 1, 2, and 4 — strips app version, all hardware/OS/language fields, and preference flags — and is **strictly gated by a 72-hour steady-state delay** on fresh installations so first-day defaults do not skew real adoption:

```http
# Regular monthly steady-state report (72h+ install)
GET https://api.tools3000.org/v1/mod?f=cap,clp,dlg,gst,kc,sch,sp,td,te,use_cap,use_clp,use_ocr,use_pin,use_sch,use_sch_ft,wm,wm_qs,wm_sz&ocr=winml_gpu&idx=500k_2m&c=6

# Optional same-month catalog-revision delta (only when upgrading to a newer catalog rev after reporting an older catalog earlier this month)
GET https://api.tools3000.org/v1/mod?f=use_clp,use_inpaint,use_sch&ocr=winml_gpu&idx=500k_2m&c=6&cu=1
```

| Parameter | Meaning | Strict Allowlist |
| :--- | :--- | :--- |
| `f` | Sorted, deduplicated shortcodes of currently enabled built-in modules, master-gated Window Manager sub-modules, and boolean monthly-used built-in sub-features (zero counts, zero frequencies, zero paths, zero timestamps, zero content) | Core 15: `cap`, `sch`, `clp`, `gst`, `dlg`, `kc`, `sp`, `rb`, `te`, `pv`, `wm`, `cl`, `fl`, `ql`, `td` (`c>=3`)<br>Window Manager 8 (`c>=2`, master-gated): `wm_sz` (SnapZones), `wm_ws` (Workspaces), `wm_qs` (Alt+Tab Quick Switch), `wm_top` (Always on Top), `wm_op` (Opacity), `wm_drag` (Alt-Drag), `wm_fb` (Focus Border), `wm_mm` (Multi-Monitor)<br>Sub-Feature Monthly Activity — Wave 1 (`c>=4`, 8 codes, boolean monthly trigger only): `use_cap` (Screenshot & Pin), `use_rec` (Screen Recording), `use_ocr` (OCR), `use_tr` (In-Place & Capture Translate), `use_pq` (Paste Queue), `use_fm_3p` (3rd-Party File Manager Integration), `use_draw` (Screen Drawing & Annotation), `use_wf` (Workflows & Super Panel)<br>Sub-Feature Monthly Activity — Wave 2 (`c>=5`, 9 codes, boolean monthly trigger only): `use_pin` (Desktop Pin (F3)), `use_scroll` (Scrolling & 2D Pan Capture), `use_collage` (Collage Workbench), `use_sch_ft` (Full-Text Content Search), `use_sch_pin` (Search Quick-Launch Pins), `use_hc` (Hot Corners & Edges), `use_tr_win` (Standalone Multi-Engine Translator), `use_cli_mcp` (External CLI & AI MCP Pipe), `use_clp_trash` (Clipboard Trash Restore)<br>Sub-Feature Monthly Activity — Wave 3 (`c>=6`, 19 codes, boolean monthly trigger only): `use_sch` (Omni Search Usage), `use_clp` (Clipboard History Usage), `use_gst` (Mouse Gestures Trigger), `use_dlg` (Dialog Enhancer Jump), `use_te` (Text Expander Trigger), `use_ql` (QuickLook File Preview), `use_pv` (Picasa Viewer Open), `use_td` (To Do List Usage), `use_cl` (Keyboard Remapper Trigger), `use_fl` (File Locksmith Inspect), `use_sp` (Spotlight & Mouse FX Trigger), `use_kc` (Keycast OSD Trigger), `use_rb` (Remote Boost Activation), `use_inpaint` (AI Inpaint Eraser (MI-GAN)), `use_cap_beauty` (Screenshot Beauty Frame), `use_pin_live` (Pin Live Text Selection), `use_ev_ipc` (Everything 1.4 External IPC Bridge), `use_superpanel` (Context Super Panel), `use_backup` (Auto Config Backup) |
| `ocr` | Last active offline OCR backend (read from local config; never loads ONNX models) | `none`, `winml_gpu`, `winml_cpu`, `opencv` |
| `idx` | Coarse search index record bucket (read-only header peek on `Tools3000.db`; never starts `Tools3000_Service.exe`) | `off`, `lt500k`, `500k_2m`, `gt2m` |
| `c` | Built-in module catalog schema revision (so newly added modules/sub-modules/sub-features compute adoption rates strictly over installs whose catalog includes them, with zero cross-version dilution) | Integer `1`..`99` (currently `6`; not an app version) |
| `cu` | Optional same-month catalog-revision upgrade delta flag (when set to `1` with `c >= 2`, increments **only** `mod_cat` and newly added `since == c` entries without re-incrementing `mod_sample`, `ocr`, `idx`, or existing core modules) | `1` or `0` (requires `c >= 2` when `1`; omitted on regular monthly reports) |

### Slot 4: Monthly Steady-State Core Default Preferences & Coarse Region (`GET /v1/pref`, once per UTC month after 72h)

Physically decoupled from Slots 1, 2, and 3 — strips app version, OS/CPU/language, all hardware metrics, and module lists — and uses the generic versionless `Tools3000-Insights/1` user agent. Like Slot 3, Slot 4 is **strictly gated by the 72-hour steady-state threshold**, fires **at most once per UTC month**, and is immediately disabled (0 traffic) by the exact same opt-out toggle (`/general/anonymousUpdatePing`):

```http
GET https://api.tools3000.org/v1/pref?sh=files&cp=toolbar&cg=std&sw=0&tm=free&sm=trim&mat=mica&rg=cn
```

| Parameter | Meaning | Strict Allowlist |
| :--- | :--- | :--- |
| `sh` | Search empty-state home view preference | `files`, `launcher`, `recent` |
| `cp` | Default post-selection capture action | `toolbar`, `pin`, `copy`, `ocr`, `translate` |
| `cg` | Capture smart element detection granularity | `std`, `fine`, `off` |
| `sw` | Whether system `Win+S` shortcut takeover is enabled | `0`, `1` |
| `tm` | Translation engine routing mode (never sends API keys, URLs, or text) | `free`, `byok`, `local` |
| `sm` | Search background service memory policy | `full`, `trim`, `stop` |
| `mat` | Native window backdrop surface material preference | `mica`, `acrylic`, `solid` |
| `rg` | Coarse Windows OS region bucket mapped from local Windows regional settings into a Top-20 allowlist plus `other` (**never** inferred from IP geolocation) | `cn`, `us`, `tw`, `hk`, `jp`, `kr`, `de`, `fr`, `gb`, `ru`, `br`, `es`, `it`, `pl`, `tr`, `vn`, `id`, `in`, `ca`, `au`, `other` |

### Server-Side Decomposition & How to Disable Completely

- **Immediate Single-Dimension Decomposition (100% auditable in [`infra/update-worker/`](../infra/update-worker/))**: The Cloudflare D1 table `stat_counters` stores **only single-dimension `(bucket_key, count)` integer totals** (e.g. `dau:2026-12-01 -> 42`, `ver_day:2026-12-01:1.6.14 -> 30`, `disk:2026-12:mix -> 18`, `mod:2026-12:wm -> 25`, `pref_sh:2026-12:files -> 20`, `pref_rg:2026-12:cn -> 15`). Same-UTC-day upgrades (`vu=1&pv=...`) only perform a saturating `-1` (floor `0`) on the old `ver_day` integer bucket and `+1` on the new `ver_day` bucket without ever storing a `pv -> v` pair; same-month catalog deltas (`cu=1`) only add to the new `mod_cat` denominator and newly introduced sub-module/sub-feature counters without touching `mod_sample`. Raw requests, combined dimensions, IP addresses, headers, per-user timestamps, and device identifiers are **never written to disk or logs**.
- **Publicly Published Results**: Every aggregate counter collected by the gateway is published openly on **[tools3000.org/stats.html](https://tools3000.org/stats.html)** (backed by the public read-only JSON endpoint `GET https://api.tools3000.org/v1/public-stats`), so every user sees the exact same totals the maintainer sees.
- **1-Click Opt-Out of All Aggregate Counters**: Turn off **`Settings -> System -> General -> Anonymous update count & coarse environment/module tiers`** (`/general/anonymousUpdatePing = false`). Slots 2 (`/v1/env`), 3 (`/v1/mod`), and 4 (`/v1/pref`) immediately stop sending any requests (0 traffic), and Slot 1 drops all version/OS/language/package/dedup counters (`v`/`a`/`o`/`l`/`ol`/`p`/`d`/`w`/`m`/`vu`/`pv`), sending only the anonymous release check (at most the public channel/capability flags `ch` / `cap=rollout1`, zero database writes, zero rollout seed upload):
  ```http
  GET https://api.tools3000.org/v1/latest?ch=stable&cap=rollout1
  ```
- **100% Zero Outbound Traffic**: Turn off automatic update checks in **`Settings -> System -> General`**, and Tools3000 makes **zero background network connections** unless you explicitly invoke an online feature below.
- **Download Integrity Guard (Zero-Trust Dual Verification & Global-First Regional Routing)**: Even when update metadata comes from the cache gateway, the client strictly allows downloads only from official GitHub Releases (`https://github.com/yuan278501381/Tools3000/...` / GitHub Release asset CDNs), the official global edge mirror (`https://dl.tools3000.org/releases/<tag>/<asset>`), or the official Mainland China CNB mirror (`https://cnb.cool/yuan278501381/Tools3000/-/releases/download/<tag>/<asset>`, configurable via `/general/updateMirrorEnabled`). The gateway emits only a stateless two-value response header (`X-Tools3000-Region-Hint: cn | global`, derived solely in memory at Cloudflare's edge with zero IP logging or storage): global users outside Mainland China connect directly to GitHub Releases and global Cloudflare edge nodes without contacting CNB unless both fail, while direct Mainland China connections prefer CNB (and `dl.tools3000.org` returns a non-cached `private, no-store` 302 to CNB for binary packages only, while keeping `SHA256SUMS.txt`/`.sig` served directly at `200`). Regardless of which mirror delivers the bytes, every `SHA256SUMS.txt` manifest is cryptographically verified locally against the hardcoded official Ed25519 public key (`SHA256SUMS.txt.sig`), every downloaded package is verified by SHA-256 hash, and every `.exe` installer enforces the Windows Authenticode monotonic anti-downgrade trust ratchet; any mirror error or verification mismatch immediately rejects tampering and falls back seamlessly across mirrors to official GitHub Releases.

---

## 3. Local Data Storage

All configuration files, NTFS search indexes, persistent clipboard history, capture region presets, offline OCR models, and diagnostic logs are stored strictly on your local machine:

- **Standard Installer**: `%LOCALAPPDATA%\Tools3000\`
- **Portable Edition**: `<AppFolder>\data\` (or `.tools3000\`)

Clipboard capture automatically excludes known password managers (such as KeePass, 1Password, Bitwarden, Enpass, LastPass, RoboForm, and Dashlane) and honors Windows clipboard privacy format flags (`ExcludeClipboardContentFromMonitorProcessing`).

---

## 4. Other Optional Network Features (Explicit User Action Only)

Outside of the configurable update check above, Tools3000 initiates outbound network connections **only** when explicitly triggered or configured by you:

1. **On-Demand Open AI Models (Offline After Download)**: Downloads open-source ONNX models only when you explicitly click Download in Settings — `PP-OCRv6` / `PP-OCRv4` OCR language packs from ModelScope (`modelscope.cn` / `modelscope.ai`, mirrored from `RapidAI/RapidOCR`) and the optional `MI-GAN 512` inpainting model (`migan_pipeline_v2.onnx`) from Hugging Face (`huggingface.co` / `hf-mirror.com`). Once downloaded, all OCR and inpainting inference runs 100% offline.
2. **Screenshot & Selection Translation (Explicit User Action Only)**: Sends only the currently selected/recognized text snippet to the translation endpoint you explicitly invoke or configure. Optional built-in public endpoints include **Bilibili Index-Translate** (`index-translate.bilibili.com`), **Microsoft Bing Translator**, and **Google Translate** web endpoints (no official affiliation or endorsement is implied), alongside user-configured **DeepL**, **OpenAI-compatible** APIs, or local **Ollama** (`127.0.0.1`) for 100% air-gapped offline translation.
3. **Optional Cloud Config Backup**: Connects to your own configured WebDAV server or S3-compatible bucket (or writes locally to a OneDrive/Google Drive/Dropbox sync folder) only when you configure and enable backup; supports local AES-256-GCM passphrase encryption and stores credentials in Windows DPAPI.
4. **In-App Issue Feedback**: Generates a local `.zip` diagnostic bundle on your machine after running a 10-rule local privacy scrubber (redacting Windows usernames in paths, emails, IPv4 addresses, tokens, and API keys; clipboard contents are never included). Nothing is uploaded unless you explicitly submit it on GitHub.

---

## 5. Local CLI & MCP Server Security Boundary

The bundled `tools3000-cli` / MCP server is **disabled by default** (`externalApiEnabled = false`). Even when explicitly enabled by the user in Settings, it is strictly read-only and enforces a hardcoded blocklist preventing access to credential directories and files (`.ssh`, `.gnupg`, `.aws`, `.env`, private keys, and browser credential stores).

---

## 6. Code Signing & Build Provenance

Official release binaries are built from the public source code in [`yuan278501381/Tools3000`](https://github.com/yuan278501381/Tools3000) and published alongside `SHA256SUMS.txt` and an SPDX Software Bill of Materials (`SBOM.spdx.json`).
