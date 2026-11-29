# Privacy & Network Transparency Policy

**Effective Date:** November 29, 2026

**Tools3000** is an open-source, local-first Windows productivity suite licensed under GPL-3.0. We follow a **radical transparency** standard: every local storage path and every outbound network request is documented verbatim below so you can verify our behavior with Wireshark, Fiddler, or directly from source code.

---

## 1. Zero Personal Data, Zero Tracking, Zero Behavioral Telemetry

- Tools3000 collects **zero personal data (Zero-PII), zero device IDs/UUIDs, zero hardware fingerprints, zero IP logs, zero cookies, zero crash dumps, and zero feature-usage/behavioral analytics**.
- None of your files, filenames, document contents, clipboard items, screenshots, recordings, keystrokes, text-expansion rules, browser bookmarks, or mouse gestures are ever transmitted to any server operated by the authors or third parties.
- No account registration, sign-in wall, or advertising SDK exists anywhere in the software.

---

## 2. Transparent Update Cache Gateway & Opt-Out Aggregate Counters

To prevent anonymous GitHub API rate limiting (`403` at 60 requests/hour on shared/NAT networks), automatic update checks query our open-source Cloudflare Worker cache gateway ([`infra/update-worker/`](../infra/update-worker/)) by default, falling back to official GitHub Releases if unreachable.

When **Anonymous Update Ping** (`/general/anonymousUpdatePing`, enabled by default) is on, Tools3000 sends a single ~60-byte plain `GET` request on update check — shown below **verbatim**:

```http
GET https://api.tools3000.org/v1/latest?v=1.6.0&a=x64&o=w11&l=zh&p=setup&d=1&w=1&m=1
```

### Exact Query Parameter Specification (No Hidden Fields)

| Parameter | Meaning | Allowed Values (Strict Allowlist) |
| :--- | :--- | :--- |
| `v` | Installed Tools3000 version | SemVer string (e.g. `1.6.0`) |
| `a` | CPU architecture | `x64` or `arm64` |
| `o` | Coarse Windows major family | `w10`, `w11`, `ws` (Windows Server) |
| `l` | UI display language code | 2-letter code (`zh`, `en`, `ja`, `ko`, `ru`, `pt`, `es`, `tw`) |
| `p` | Package flavor | `setup` or `portable` |
| `d` / `w` / `m` | Local first-check-of-UTC-day / week / month boolean flag | `1` or `0` (computed strictly locally via `config.json`, zero server-side client tracking) |

### What the Server Stores & How to Disable Completely

- **Server-side storage (100% auditable in [`infra/update-worker/`](../infra/update-worker/))**: The Cloudflare D1 table `stat_counters` stores **only `(bucket_key, count)` integer totals** (e.g. `dau:2026-11-29 -> 42`). Request IP addresses, `User-Agent` strings, headers, timestamps per user, and device identifiers are **never written to disk or logs**.
- **1-Click Opt-Out of Aggregate Counters**: Turn off **`Settings -> System -> General -> Anonymous Update Statistics`** (`/general/anonymousUpdatePing = false`). Update checks immediately become a completely parameter-free request:
  ```http
  GET https://api.tools3000.org/v1/latest
  ```
- **100% Zero Outbound Traffic**: Turn off automatic update checks in **`Settings -> System -> General`**, and Tools3000 makes **zero background network connections** unless you explicitly invoke an online feature below.
- **Download Integrity Guard**: Even when update metadata comes from the cache gateway, the client strictly rejects any installer/portable download URL that does not begin with `https://github.com/yuan278501381/Tools3000/releases/download/`.

---

## 3. Local Data Storage

All configuration files, NTFS search indexes, persistent clipboard history, capture region presets, offline OCR models, and diagnostic logs are stored strictly on your local machine:

- **Standard Installer**: `%LOCALAPPDATA%\Tools3000\`
- **Portable Edition**: `<AppFolder>\data\` (or `.tools3000\`)

Clipboard capture automatically excludes known password managers (such as KeePass, 1Password, Bitwarden, Enpass, LastPass, RoboForm, and Dashlane) and honors Windows clipboard privacy format flags (`ExcludeClipboardContentFromMonitorProcessing`).

---

## 4. Other Optional Network Features (Explicit User Action Only)

Outside of the configurable update check above, Tools3000 initiates outbound network connections **only** when explicitly triggered or configured by you:

1. **On-Demand Offline OCR Language Packs**: Downloads open-source ONNX models from ModelScope (`modelscope.cn` / `modelscope.ai`) only when you click Download in Settings. Once downloaded, all OCR inference runs 100% offline.
2. **Screenshot & Selection Translation**: Sends only the currently selected/recognized text snippet to the translation endpoint you explicitly select or configure (including optional local `Ollama` for air-gapped translation).
3. **Optional Cloud Config Backup**: Connects to your own configured WebDAV server or S3-compatible bucket (or writes locally to a OneDrive/Google Drive/Dropbox sync folder) only when you configure and enable backup; supports local AES-256-GCM passphrase encryption and stores credentials in Windows DPAPI.
4. **In-App Issue Feedback**: Generates a local `.zip` diagnostic bundle on your machine after running a 10-rule local privacy scrubber (redacting Windows usernames in paths, emails, IPv4 addresses, tokens, and API keys; clipboard contents are never included). Nothing is uploaded unless you explicitly submit it on GitHub.

---

## 5. Local CLI & MCP Server Security Boundary

The bundled `tools3000-cli` / MCP server is **disabled by default** (`externalApiEnabled = false`). Even when explicitly enabled by the user in Settings, it is strictly read-only and enforces a hardcoded blocklist preventing access to credential directories and files (`.ssh`, `.gnupg`, `.aws`, `.env`, private keys, and browser credential stores).

---

## 6. Code Signing & Build Provenance

Official release binaries are built from the public source code in [`yuan278501381/Tools3000`](https://github.com/yuan278501381/Tools3000) and published alongside `SHA256SUMS.txt` and an SPDX Software Bill of Materials (`SBOM.spdx.json`).
