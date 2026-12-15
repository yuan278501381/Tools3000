# Translating Tools3000 (16-Language Localization Guide)

Tools3000 natively supports **16 languages** across its native GPUI 0.3.0 UI, C++20 native dialogs/overlays, Rust Window Manager (`WindowKit`), Rust standalone Photo Viewer (`Picasa Viewer`), Inno Setup installer, Winget manifests, website, and documentation — including full **Right-to-Left (RTL)** layout support for Arabic (`ar-SA`).

## Single Source of Truth (SSOT)

- **Language Registry**: `i18n/languages.manifest.json` defines every supported locale's BCP-47 tag, UI bundle code, Win32 `PRIMARYLANGID`, text direction (`ltr` / `rtl`), font fallback, Inno Setup `.isl` path, and CI validation flags.
- **Terminology Glossary**: `i18n/glossary.json` lists do-not-translate brand tokens (`Tools3000`, `SnapZones`, `QuickLook`, `Picasa`, `PP-OCRv6`, `MCP`, keyboard key names) and Microsoft Windows official localized terms per language.

## Supported Languages (16)

| Code | Bundle | Native Name | Direction | Scope |
| :--- | :--- | :--- | :---: | :--- |
| `zh-CN` | `zh` | 简体中文 | LTR | Full stack |
| `zh-TW` | `zh-TW` | 繁體中文 | LTR | Full stack |
| `en-US` | `en` | English | LTR | Full stack (default fallback) |
| `ja-JP` | `ja` | 日本語 | LTR | Full stack |
| `ko-KR` | `ko` | 한국어 | LTR | Full stack |
| `ru-RU` | `ru` | Русский | LTR | Full stack |
| `pt-BR` | `pt-BR` | Português (Brasil) | LTR | Full stack |
| `es-ES` | `es` | Español | LTR | Full stack |
| `de-DE` | `de` | Deutsch | LTR | Full stack |
| `fr-FR` | `fr` | Français | LTR | Full stack |
| `pl-PL` | `pl` | Polski | LTR | Full stack |
| `tr-TR` | `tr` | Türkçe | LTR | Full stack |
| `vi-VN` | `vi` | Tiếng Việt | LTR | Full stack |
| `it-IT` | `it` | Italiano | LTR | Full stack |
| `id-ID` | `id` | Bahasa Indonesia | LTR | Full stack |
| `ar-SA` | `ar` | العربية | RTL | Full stack (RTL mirrored UI + BiDi isolation) |

## Where Translations Live

1. **Native GPUI Settings / Search / Tray / QuickLook & Shared Clipboard UI**: `i18n/locales/<bundle>.json`
2. **C++20 Native Win32 / Direct2D UI**: `resources/locales/native/<code>.json` (except `zh-CN` & `en-US` embedded inline)
3. **Rust WindowKit (SnapZones, Workspaces, Quick Switch)**: `src/window_kit/src/core/i18n.rs`
4. **Rust Standalone Photo Viewer**: `src/viewer/src/i18n.rs`
5. **Windows Installer (Inno Setup)**: `packaging/installer/installer.iss` and `resources/installer/*.isl`
6. **Winget Store Metadata**: `i18n/winget-locales.json` -> `packaging/winget/Yy1.Tools3000.locale.*.yaml`
7. **Documentation & Website**: `docs/i18n/README.<lang>.md` and `docs/site/`

## Quality Rules & Local Verification

Before opening a Pull Request to improve or add translations, please verify:

1. **Preserve every placeholder verbatim**: `{{variable}}`, `{0}`, `{1}`, `%1`, `%.1f`, `%d`.
2. **Zero Unicode Emoji**: Tools3000 strictly prohibits native Unicode emoji characters in UI strings (status badges and vector icons are rendered via SVG).
3. **Follow `i18n/glossary.json`**: Never translate brand names or keyboard shortcut tokens (`Ctrl`, `Alt`, `Shift`, `Win`, `CapsLock`, `SnapZones`, `QuickLook`).
4. **Keep concise labels for tight native buttons**: European/Russian/Arabic strings can expand +30–40%; keep toolbar labels crisp.
5. **Run the automated i18n gates**:
   ```powershell
   node scripts/gates/check-i18n.mjs
   node scripts/gates/check-native-i18n.mjs
   node scripts/gates/run-static-gates.mjs
   ```

Thank you for helping make Tools3000 feel truly native in your language!
