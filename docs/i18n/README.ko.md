<div align="center">

<img src="https://assets.tools3000.org/images/brand-mark-squircle-512.png" alt="Tools3000" width="96" height="96" />

# Tools3000

**가볍고 100% 순수 네이티브 Windows 올인원 데스크톱 생산성 스위트 — C++20 & Rust(GPUI 0.3 / Slint / Direct2D) 기반, Electron 및 WebView2 제로**

[English](../../README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · **한국어** · [Русский](README.ru.md) · [Português (Brasil)](README.pt-BR.md) · [Español](README.es.md)<br />
[Deutsch](README.de.md) · [Français](README.fr.md) · [Polski](README.pl.md) · [Türkçe](README.tr.md) · [Tiếng Việt](README.vi.md) · [Italiano](README.it.md) · [Bahasa Indonesia](README.id.md) · [العربية](README.ar.md)

[![Release](https://img.shields.io/github/v/release/yuan278501381/Tools3000?style=flat-square&label=Release&color=2563EB)](https://github.com/yuan278501381/Tools3000/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yuan278501381/Tools3000/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/yuan278501381/Tools3000/actions/workflows/ci.yml)
[![Stars](https://img.shields.io/github/stars/yuan278501381/Tools3000?style=flat-square&color=F59E0B)](https://github.com/yuan278501381/Tools3000/stargazers)
[![Downloads](https://img.shields.io/github/downloads/yuan278501381/Tools3000/total?style=flat-square&color=0EA5E9)](https://github.com/yuan278501381/Tools3000/releases)
[![Awesome GPUI](https://img.shields.io/badge/Awesome-GPUI-6366F1?style=flat-square)](https://zed-industries.github.io/awesome-gpui/?q=Tools3000)
[![Glama MCP](https://glama.ai/mcp/servers/yuan278501381/Tools3000/badges/score.svg)](https://glama.ai/mcp/servers/yuan278501381/Tools3000)
[![Platform](https://img.shields.io/badge/Windows-10%20%2F%2011%20%2F%20Server-0F172A?style=flat-square)](#다운로드-및-설치)
[![Arch](https://img.shields.io/badge/Arch-x64%20%7C%20ARM64-334155?style=flat-square)](#다운로드-및-설치)
[![License](https://img.shields.io/badge/License-GPL--3.0-10B981?style=flat-square)](../../LICENSE)

**[공식 웹사이트](https://tools3000.org/)** · **[벤치마크 및 비교](https://tools3000.org/compare.html?lang=en)** · **[최신 버전 다운로드](#다운로드-및-설치)** · **[전체 기능 카탈로그 (28개 도구 & 15개 데모)](../FEATURES.md)** · **[자주 묻는 질문 FAQ](#자주-묻는-질문-faq)** · [개인정보 보호](../PRIVACY.md) · [개발자 가이드](../DEVELOPER.md)

</div>

<br />

Tools3000은 **NTFS 및 SMB/NAS/UNC 공유·마운트 지점 초고속 파일·앱·명령·북마크·웹 검색 및 퀵 런치 허브(Directory Opus 13 Everything IPC, 탐색기 바로 입력 검색, CLI & 로컬 AI MCP 포함), 문서 본문 검색, 네이티브 QuickLook 미리보기(탐색기 / DOpus 13 / 360 데스크톱 지원), 휴지통 복구가 포함된 영구 클립보드 기록, AI 플래닝 지원 네이티브 To Do, 독립 멀티 엔진 번역기, 액션 워크플로 2.0 및 앱별 슈퍼 패널(영역 선택 후 놓는 즉시 실행 및 `Alt + 좌클릭 드래그` 투명 트리거), 와일드카드/정규식 및 스크립트 실행 지원 텍스트 확장기, 선택형 창 관리자(SnapZones / 워크스페이스 / Fluent Alt+Tab), 마우스 및 키보드 리매퍼(다중 앱 그룹 및 `F13–F24` 지원), 파일 대화상자 빠른 이동(WPS 포함), 비상주 파일 잠금 해제기, 스크롤 캡처 2.0(양방향/전방향 되돌아가기 보완) 및 콜라주 워크벤치, 정밀 주석 및 120Hz 화면 고정 핀(GIF 재생 및 제자리 재주석 지원), 50개 언어 오프라인 OCR 및 1:1 원위치 번역, 자동 줌 화면 녹화 스튜디오, 전역 마우스/로커 제스처 및 8구역 다중 모니터 핫 코너, 선택형 `<2 MB` 단독 실행 Rust Picasa 사진 뷰어**를 하나의 일관된 Windows 네이티브 스위트로 통합했습니다. 모든 화면을 **C++20 + Rust(GPUI 0.3 / Slint / Direct2D)**로 100% 네이티브 구현해 **Electron과 WebView2 런타임 오버헤드가 전혀 없으며**, 최소 권한 Medium-IL UI 호스팅, 프로세스 외부 Shell/COM 충돌 격리, 핀/스튜디오 자동 충돌 복구, 완전 무누수 포터블 모드, 16개 언어 UI(아랍어 RTL 포함), `x64` / `ARM64` 및 Windows Server 다중 세션 환경을 완벽히 지원합니다.

> **빠른 설치** — **[설치 프로그램 `.exe` / 포터블 `.zip` (최신 릴리스)](https://github.com/yuan278501381/Tools3000/releases/latest)**를 내려받거나 **Scoop**으로 설치하세요 (`winget install Yy1.Tools3000` 매니페스트는 [`packaging/winget/`](../../packaging/winget/)에 포함):
> ```powershell
> scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
> ```

---

## 한눈에 보기

<p align="center">
  <img src="https://assets.tools3000.org/images/ko-KR/feature_bento_overview.png" alt="Tools3000 핵심 기능 한눈에 보기" width="100%" />
</p>

## 핵심 기능 및 라이브 데모

| 영역 | 포함된 순수 네이티브 기능 (모든 모듈 개별 켜기/끄기 지원) |
| :--- | :--- |
| **검색 및 미리보기** | `Alt + Space` / `Win + S` Everything급 NTFS + **SMB/NAS/UNC 및 마운트 지점** 검색, **Directory Opus 13 IPC**, 퀵 런치 허브, 탐색기 바로 입력 검색, `content:` Rust SIMD 본문 스캔, 오프라인 원본 Favicon 북마크, `Space` 네이티브 GPUI QuickLook(탐색기 / DOpus 13 / 360 데스크톱), `Ctrl + G` 파일 대화상자 이동(WPS 포함) 및 350 KB 로컬 AI MCP CLI |
| **캡처, 핀 및 스튜디오** | `F1` 스마트 스냅 주석(채움/속빈 테이퍼 화살표, 스마트 지우개, 가는 선/찢어진 가장자리 뷰티 셸, 반투명 유리 UI), **스크롤 캡처 2.0**(세로/가로/전방향 되돌아가기 보완 + 뷰포트 레이더) 및 **콜라주 워크벤치**, `F3` 120Hz 테두리 없음/그룹화 핀(제자리 재주석, `Alt+휠` 1% 줌, GIF 재생, 충돌 복구 및 `Shift+F3` 휴지통), 워터마크 없는 자동 줌 스튜디오(MP4 / GIF / WebP) |
| **OCR 및 번역** | 50개 언어 로컬 PP-OCRv6 오프라인 OCR(저속 GPU 자동 강등, 표 Markdown/CSV, 텍스트 창 원클릭 번역 + 선택형 멀티모달 Vision OCR), 깔끔한 1:1 스크린샷 원위치 번역, 독립 멀티 엔진 GPUI 번역기(`Alt + Shift + T`: Claude / BYOK / Ollama / 용어집 / Anki) |
| **워크플로, 클립보드 및 입력** | **액션 워크플로 2.0** 및 **앱별 슈퍼 패널**(영역 선택 후 놓는 즉시 실행, `Alt + 좌클릭 드래그` 투명 트리거 및 실시간 샌드박스), `Alt + V` / `Win + V` 5,000개 Rust 클립보드(휴지통 및 카테고리별 밀도), 네이티브 To Do(`Alt + Shift + D`, AI 플래닝 및 MS To Do 동기화), **텍스트 확장기**(15종 매크로, 와일드카드/정규식 및 스크립트 실행), 전역 마우스/로커 제스처, **8구역 핫 코너**, **마우스 및 키보드 리매퍼**(다중 앱 그룹 및 `F13–F24`) |
| **창 관리, 복원력 및 뷰어** | 선택형 Rust + Slint 창 관리자(SnapZones + 휠 레이아웃 전환, 검증된 워크스페이스, Fluent `Alt+Tab` / ``Alt+` `` — 끄면 RAM 0), **Medium-IL UI + 프로세스 외부 Shell/COM 격리 + 진정한 포터블 모드**, 비상주 파일 잠금 해제기, `Ctrl` 두 번 누르기 2.2x 실시간 발표 확대 및 Keycast, `<2 MB` 단독 Rust Picasa 뷰어(네이티브 인쇄 지원) |

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/ko-KR/search_demo.webp" alt="초고속 검색 및 스페이스바 QuickLook 미리보기" width="100%" /><br />
      <sub><b>초고속 검색 및 네이티브 QuickLook</b> · 파일, 앱, 오프라인 북마크 및 웹 검색</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/ko-KR/ocr_live_text_demo.webp" alt="50개 언어 오프라인 OCR 및 라이브 텍스트" width="100%" /><br />
      <sub><b>50개 언어 오프라인 OCR 및 라이브 텍스트</b> · 선택, 주석, 표 CSV 및 Vision OCR</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/ko-KR/translate_demo.webp" alt="깔끔한 1:1 원위치 스크린샷 번역" width="100%" /><br />
      <sub><b>1:1 원위치 및 멀티 엔진 번역</b> · 코드 보호 오버레이 + 독립 GPUI 창</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="https://assets.tools3000.org/images/ko-KR/screen_recording_demo.webp" alt="화면 녹화기 및 자동 줌 스튜디오" width="100%" /><br />
      <sub><b>화면 녹화기 및 자동 줌 스튜디오</b> · 스프링 추적 줌, MP4, 경량 GIF 및 WebP</sub>
    </td>
  </tr>
</table>

> **전체 쇼케이스 살펴보기**: **15개 애니메이션 라이브 데모 전체, 17개 모듈 상세 정보, 기본 단축키, 로컬 데이터 경로, 그리고 28개 세부 기능 대체 매트릭스**는 **[docs/FEATURES.md](../FEATURES.md)**에서 확인하세요.

<details>
<summary><b>빠른 요약: 대체 가능한 10종 클래식 유틸리티와 솔직한 경계</b> (28개 항목 전체 매트릭스는 docs/FEATURES.md 참조)</summary>
<br />

| 클래식 유틸리티 | Tools3000 지원 범위 (GPL-3.0) | 전용 도구를 계속 유지할 때 |
| :--- | :--- | :--- |
| **Everything** | `Alt+Space` / `Win+S` NTFS MFT/USN + **SMB/NAS/UNC 및 마운트 지점** 인덱싱, **Directory Opus 13 IPC**, 발음 검색, `bm:`, `content:` 및 350 KB MCP (`DEMAND_START`) | HTTP/ETP LAN 서버, EFU 파일 목록 또는 EXIF/해시 사전 인덱싱 |
| **Ditto / Win+V** | `Alt+V` / `Win+V` 5,000개 Rust 기록, **휴지통 실행 취소**, 병합 붙여넣기, 그룹, 카테고리별 밀도 및 포커스 유지 이름 바꾸기 붙여넣기 | LAN P2P Friends 동기화 또는 ChaiScript 훅 |
| **Snipaste / PixPin** | `F1` 주석(가는 선/찢어진 뷰티 셸), **스크롤 캡처 2.0(전방향 되돌아가기)**, **콜라주 워크벤치**, `F3` 120Hz 테두리 없음/그룹 핀(제자리 재편집, GIF, 충돌 복구), 50개 언어 OCR 및 1:1 번역 | macOS/Linux 동일 환경, OCR-to-Word/LaTeX 또는 커스텀 CLI 캡처 체인 |
| **WGestures / StrokesPlus** | 우클릭 드래그, **바운딩 박스 캡처** 및 3포지션 로커 제스처, 33개 CAD/3D 0ms 우회, **8구역 핫 코너**, 가장자리 휠 및 `t3k.*` Lua | 멀티모달 충돌/그리기 마찰 가장자리 |
| **ShareX / FocuSee** | 워터마크 없는 녹화, Keycast 및 **충돌 복구**가 포함된 심리스 자동 줌 스튜디오(MP4 / GIF / WebP) | 80+ 자동 업로드 호스트, 웹캠 PiP AI 누끼/프롬프터 또는 클라우드 동영상 링크 |
| **Picasa / FastStone** | 선택형 `<2 MB` 단독 Rust+D2D 뷰어(41종 포맷, 4K HiDPI, **네이티브 인쇄**, `Ctrl+Shift+O` OCR) | 전체 앨범 카탈로그 관리, 얼굴 인식 또는 일괄 RAW 편집 |
| **Listary / File Locksmith** | `Ctrl+G` / `Ctrl+Shift+G` 열기/저장, **WPS** 및 WinRAR 대화상자 이동, **탐색기 바로 입력 검색** 및 퀵 런치 허브; RAM 0 파일 잠금 해제기 | Listary 외부 플러그인 생태계 전체 또는 커널 드라이버 수준 핸들 포렌식 |
| **Espanso / AHK 상용구** | 시각적 GUI 텍스트 확장기(15종 매크로, **와일드카드/정규식 트리거 및 스크립트 stdout 실행**, CJK 문장부호 일치, 비밀번호 관리자 건너뛰기) | 대화형 YAML 폼 또는 Linux/macOS 크로스 OS 설정 동기화 |
| **PowerToys (창 관리/Peek)** | 선택형 Rust+Slint SnapZones(휠 전환), 검증된 워크스페이스, Fluent `Alt+Tab` 및 GPUI QuickLook(**탐색기 / DOpus 13 / 360 데스크톱**) | 틈새 PowerToys 운영 도구(MWB, Hosts/환경변수) 또는 i3 스타일 타일링 WM |
| **AutoHotkey / CapsLock+** | 선택형 시각적 **마우스 및 키보드 리매퍼**(**다중 앱 그룹**, `F13–F24`, `Caps+IJKL` 리더) 및 **원샷 `Alt+드래그` 워크플로**(끄면 훅 0) | 본격적인 프로그래밍 매크로 언어 또는 QMK/VIA 펌웨어 리매핑 |

</details>

---

## 실기 벤치마크

네이티브 C++20 + Rust 마이크로커널 1개 vs 개별 유틸리티 8종 — **308만 개 실제 NTFS 파일** 환경에서 **Windows 11 하드웨어 40회 격리 실측** (Private WS, Private Commit, GPU VRAM 전면 공개):

<p align="center">
  <img src="https://assets.tools3000.org/images/compare/memory-showdown-en.svg" alt="Tools3000 vs 8 Separate Utilities: Real-Machine Isolated Memory Benchmark" width="100%" />
</p>

> **v1.7.0 순수 네이티브 아키텍처 안내**: 위 40회 격리 측정 결과는 Tools3000이 관리형 WebView2 호스트를 사용하던 **v1.5.7 / v1.6.x** 하드웨어 감사 수치를 그대로 보존한 것입니다 — 측정하지 않은 수치를 결코 지어내지 않습니다. **v1.7.0**에서는 모든 WebView2 / Edge 런타임을 물리적으로 제거하고 순수 네이티브 **Rust GPUI 0.3 + Slint + Direct2D**로 전환하여 과거 약 312 MB의 숨겨진 WebView2 커밋 점유와 155초 종료 대기를 완전히 없앴습니다. **[tools3000.org/compare.html](https://tools3000.org/compare.html?lang=en)**에서 인터랙티브하게 비교하거나 **[전체 40회 하드웨어 보고서](../BENCHMARK_AND_COMPARISON.md)**를 확인하세요.

---

## 다운로드 및 설치

- **Scoop (권장 — 업그레이드 시 `data/`에 설정이 유지되는 진정한 포터블 모드)**:
  ```powershell
  scoop bucket add tools3000 https://github.com/yuan278501381/Tools3000 && scoop install tools3000/tools3000
  ```
- **WinGet**: 공식 `Yy1.Tools3000` 매니페스트는 [`packaging/winget/`](../../packaging/winget/)에 포함되어 있습니다 (매 릴리스 `winget validate` 검증 완료; `microsoft/winget-pkgs` 병합 후 `winget install Yy1.Tools3000` 실행).
- **GitHub Releases ([최신 안정 버전](https://github.com/yuan278501381/Tools3000/releases/latest))**:
  - `Tools3000-vX.Y.Z-Setup.exe` — 구성 요소 선택, 자동 시작 및 매끄러운 업그레이드를 지원하는 표준 설치 프로그램 (구형 WebView2 파일 자동 정리).
  - `Tools3000-vX.Y.Z-win-x64-portable.zip` — 압축 해제 후 즉시 실행하며 모든 데이터를 `data/`에 보관하는 포터블 패키지 (`설정 -> 정보`에서 앱 내 핫 업데이트 지원).
  - `SHA256SUMS.txt` — 모든 릴리스 파일의 암호화 체크섬.
  - **Pre-release / Beta 채널**: 조기 테스트 빌드는 GitHub Pre-release(`vX.Y.Z-beta.N`)로 배포되며 안정 버전 사용자에게 영향을 주지 않고 `설정 -> 정보 -> 업데이트 채널`에서 선택 전환할 수 있습니다.

> **시스템 요구 사항**: Windows 10(1809+) / Windows 11 / Windows Server 2019–2025; `x64` 및 `ARM64` 소스 네이티브 지원 (GitHub Releases는 사전 빌드된 `x64` 제공; ARM64 기기는 [개발자 가이드](../DEVELOPER.md)에 따라 네이티브 빌드하거나 `x64` 실행 가능). **100% 순수 네이티브 C++20 + Rust(GPUI 0.3 / Slint / Direct2D) — Electron 및 WebView2 런타임이 전혀 필요하지 않습니다.** 16개 UI 언어(`zh-CN`, `zh-TW`, `en-US`, `ja-JP`, `ko-KR`, `ru-RU`, `pt-BR`, `es-ES`, `de-DE`, `fr-FR`, `pl-PL`, `tr-TR`, `vi-VN`, `it-IT`, `id-ID`, `ar-SA`)를 내장해 Windows 로캘에 자동 맞춤됩니다.

### 보안 검증 및 신뢰 안내

전체 감사 정책은 **[SECURITY.md](../../.github/SECURITY.md)**를 참고하세요:

1. **공식 채널 및 SHA-256**: 반드시 **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**, **[tools3000.org](https://tools3000.org/)**, 또는 **Scoop**에서만 다운로드하고 `Get-FileHash .\Tools3000-vX.Y.Z-Setup.exe -Algorithm SHA256`으로 `SHA256SUMS.txt`와 대조하세요.
2. **VirusTotal 및 SPDX SBOM**: 모든 아티팩트의 SHA-256을 **[VirusTotal](https://www.virustotal.com/)**에서 공개 조회할 수 있으며, 각 릴리스에 `SBOM.spdx.json`과 `THIRD_PARTY_NOTICES.txt`가 포함됩니다.
3. **코드 서명 정책 (SignPath Foundation)**: Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**. 공개 서명 릴리스는 GitHub-hosted Actions 러너에서 투명하게 빌드됩니다 ([`.github/workflows/release.yml`](../../.github/workflows/release.yml)); Committers, Reviewers & Approvers: [Yy1 (@yuan278501381)](https://github.com/yuan278501381). 새 릴리스 직후 SmartScreen 평판이 쌓이는 동안에는 `SHA256SUMS.txt`를 확인한 뒤 **추가 정보 -> 실행**을 클릭하거나 소스에서 직접 빌드하세요.
4. **악성 댓글 방지 정책**: 유지관리자는 Issue나 Discussion에서 `Win+R`을 누르거나 외부 PowerShell 한 줄 명령(`irm ... | iex`)을 실행하라고 **절대 요청하지 않습니다**. 이러한 댓글은 자동화된 악성코드 스팸이므로 절대 실행하지 말고 즉시 신고해 주세요.

---

## 자주 묻는 질문 (FAQ)

### 1. 내장 기능이 이렇게 많은데 서로 느려지거나 RAM이 부풀어 오르거나 함께 충돌하지 않나요?
아니요. Tools3000은 **엄격한 모듈 격리와 유휴 부하 제로**를 중심으로 설계되었습니다:
- **끄면 비용 제로**: 모든 모듈은 독립 토글을 가지며, 비활성화된 모듈은 **프로세스 0개, 훅 0개, RAM 0 MB**입니다 (예: 창 관리자 / `Tools3000_WindowKit.exe`는 기본으로 완전히 꺼져 있으며 사용자가 켜기 전까지 프로세스를 전혀 띄우지 않습니다).
- **프로세스 격리, 충돌 봉쇄 및 WAL 복구**: 무겁거나 위험도가 높은 하위 시스템은 핵심 `Tools3000.exe` 마이크로커널과 물리적으로 분리됩니다 — UI 화면은 최소 권한 Medium-IL `Tools3000_GpuiHost.exe`에서 실행되며(코어가 관리자 권한으로 실행되어도 전역 드래그 앤 드롭 유지), 창 관리는 `Tools3000_WindowKit.exe`, NTFS/SMB 인덱싱은 `Tools3000_Service.exe`에서 실행되고, 고위험 서드파티 Shell/COM 호출과 오프라인 OCR / 녹화 / 인코딩 작업은 격리된 단명 워커(유휴 시 0 MB)에서 수행되어 핵심 앱을 멈추거나 함께 종료시키지 않습니다. 데스크톱 핀과 화면 녹화 스튜디오는 충돌 복구용 스냅샷을 저장해 예기치 않은 종료 후에도 작업을 복원합니다.
- **순수 네이티브 WebView2 제로, Ed25519 서명 검증 및 콜드 경로 메모리 회수**: v1.7.0부터 Electron과 WebView2 런타임이 완전히 제거되었으며, 공식 Ed25519 매니페스트 서명으로 앱 내 업데이트를 검증하고, 포터블 모드는 `data/` 내부에서 100% 무누수로 유지되며, 무거운 작업 완료 후 콜드 경로 `trimWorkingSet` 회수로 유휴 물리 메모리를 Windows에 반환합니다.

### 2. 왜 관리자 권한 실행을 권장하나요? 관리자 권한 없이도 사용할 수 있나요?
네, 일상적인 기능 대부분은 일반 사용자 권한으로 문제없이 동작합니다. 관리자 권한은 두 가지 특정 Windows 보안 경계에만 필요합니다:
1. **NTFS MFT / USN 즉시 인덱싱**: 직접 MFT를 읽으려면 상승된 볼륨 접근 권한이 필요하지만, Tools3000은 이를 엄격한 온디맨드(`DEMAND_START`) Windows 서비스 **`Tools3000_SearchService`**로 이미 분리했습니다 — Windows 부팅 시 절대 자동 시작되지 않으며 사용자가 명시적으로 검색을 호출할 때만 시작됩니다.
2. **Windows UIPI (사용자 인터페이스 권한 격리)**: Windows는 일반 권한 프로세스가 관리자 권한 창(작업 관리자, 관리자 터미널, 관리자 IDE 등) 위로 입력을 보내거나 제스처/단축키를 가로채는 것을 차단합니다. 관리자 권한으로 실행하면 마우스 제스처, 전역 단축키, 키보드 리매핑 및 파일 잠금 해제기가 관리자 앱 위에서도 매끄럽게 작동합니다. 일반 권한에서는 관리자 창을 대상으로 한 동작을 제외한 모든 기능이 정상 작동합니다.

### 3. Windows 시스템 설정이나 레지스트리를 건드리나요? 정확히 무엇을 수정하나요?
Tools3000은 엄격한 비침습 정책을 따릅니다: **`C:\Windows\Fonts`에 글꼴을 쓰지 않고, `explorer.exe`에 DLL을 주입하지 않으며, 그룹 정책이나 `hosts`를 수정하지 않습니다**. **포터블 ZIP은 `HKLM`에 전혀 쓰지 않습니다**.
- **실행 시 사용자 수준 기록 (`HKCU` 전용, 모두 선택형이며 끄면 자동 삭제)**: 선택적 시작 등록 `HKCU\...\Run`, 파일 잠금 해제기(`HKCU\Software\Classes\*\shell\Tools3000FileLocksmith`) 및 우클릭 이미지 핀(`HKCU\Software\Classes\SystemFileAssociations\image\shell\Tools3000PinImage`)용 순수 정적 명령 탐색기 컨텍스트 메뉴, 선택형 Picasa 뷰어 파일 연결/환경설정.
- **표준 설치 프로그램 전용**: 표준 Windows 프로그램 추가/제거 제거 메타데이터, 온디맨드 `Tools3000_SearchService`(`DEMAND_START`) 및 선택적 자동 시작 예약 작업을 등록합니다. 기능을 끄거나 프로그램을 제거하면 해당 항목을 깔끔하게 복원 및 삭제합니다.

### 4. 설정, 제스처, To Do 목록 및 클립보드 기록을 새 PC로 백업하거나 이전하려면 어떻게 하나요?
**`설정 -> 시스템 -> 일반 -> 백업 및 동기화`**를 열어 통합 **`.t3kpack` v2** 구성 가능 백업 형식(구 `.t3kbak` 스냅샷 하위 호환)을 사용하세요:
- **세밀한 선택**: 포함할 모듈(일반 설정, 단축키, 마우스 제스처 및 Lua 스크립트, 텍스트 확장기, To Do 목록, 창 관리 레이아웃/워크스페이스 등)을 고르고, 영구 클립보드 기록도 **텍스트 / 색상 / 이미지 / 파일**별로 정밀 필터링할 수 있습니다.
- **유연한 대상 및 E2E 암호화**: 로컬 단일 `.t3kpack` 파일 내보내기/가져오기, 로컬 클라우드 폴더(OneDrive, Google Drive, Dropbox, iCloud, Nutstore) 동기화, 또는 자체 **WebDAV** / **S3 호환** 스토리지 연결과 선택적 로컬 **AES-256-GCM** 종단간 암호화를 지원합니다. 자격 증명은 Windows DPAPI로 봉인되며, 복원할 때마다 복원 전 로컬 안전 스냅샷을 먼저 자동 저장합니다.

### 5. 어떤 네트워크 요청을 보내나요? 100% 오프라인으로 실행할 수 있나요?
핵심 기능(파일/본문 검색, 클립보드, To Do, 오프라인 OCR, 주석, 녹화, 제스처, 뷰어)은 **계정 제로, 광고 제로, IP 로그 제로, 기기 ID/UUID 제로로 100% 오프라인 작동**합니다. 파일, 클립보드, 스크린샷 또는 키 입력 내용은 절대 업로드되지 않습니다. 선택적 업데이트 확인은 물리적으로 분리된 3개의 저엔트로피 정수 카운터 슬롯을 쓰는 오픈소스 [`api.tools3000.org`](../../infra/update-worker/) 엣지 게이트웨이를 사용하며, **`설정 -> 시스템 -> 일반 -> 개인정보 보호 및 데이터 투명성`**에서 실제 요청 원문을 실시간 확인하고 원클릭으로 익명 카운터를 끄거나, 자동 업데이트 확인을 꺼서 100% 외부 트래픽 제로로 운용할 수 있습니다. 필드별 전체 감사는 **[PRIVACY.md](../PRIVACY.md)**를 참조하세요.

---

## 피드백, 개발 배경 및 오픈소스 감사의 글

<details>
<summary><b>Tools3000을 만든 이유</b> — 복잡한 트레이 유틸리티들을 하나의 일관된 네이티브 스위트로</summary>
<br />
10년 넘게 Everything을 쓰면서 Snipaste, FastStone, ShareX, Ditto, WGestures, AutoHotkey, PowerToys, Picasa를 오가다 보니 트레이 혼잡, 훅 충돌, 광고 뷰어, Electron 비대화에 지쳤습니다. C++20 + Rust로 처음부터 직접 만들고 매일 실사용하며 다듬은 결과 이제 제 시스템 트레이에 남은 생산성 유틸리티는 Tools3000 하나뿐입니다. 버그 제보와 Pull Request(직접 작성 및 AI 지원 모두)를 언제나 환영합니다.
</details>

- **피드백 및 공동 제작**: 설정 왼쪽 하단의 **`피드백 보내기`**를 클릭하면 이중 채널 보고(**GitHub Issue** 또는 **비로그인 즉시 제출**)와 10개 규칙 자동 로컬 개인정보 마스킹 및 `Ctrl+V` 다중 이미지 첨부를 이용할 수 있으며, **[Bug Report](https://github.com/yuan278501381/Tools3000/issues/new?template=bug_report.yml)** / **[Feature Request](https://github.com/yuan278501381/Tools3000/issues/new?template=feature_request.yml)** / **[Discussion](https://github.com/yuan278501381/Tools3000/discussions)**도 열 수 있습니다.
- **후원 및 지원**: Tools3000은 100% 무료, GPL-3.0 오픈소스, 광고 없음, 오프라인 우선 원칙을 지킵니다. 매일 시간을 아껴 주고 있다면 **[Afdian](https://ifdian.net/a/tools3000)**에서 도메인, 인프라 및 AI 개발 비용을 자발적으로 후원할 수 있습니다 (WeChat Pay, Alipay, 해외 카드 및 PayPal 지원).
- **감사 인사**: Free code signing provided by **[SignPath.io](https://signpath.io/)** / **[SignPath Foundation](https://signpath.org/)**. **[GPUI](https://www.gpui.rs/)**, **[Slint](https://slint.dev/)**, **[FFmpeg](https://ffmpeg.org/)**, **[OpenCV](https://opencv.org/)**, **[Lua](https://www.lua.org/)** / **[sol2](https://github.com/ThePhD/sol2)**, **[spdlog](https://github.com/gabime/spdlog)**, **[fmt](https://github.com/fmtlib/fmt)**, **[nlohmann/json](https://github.com/nlohmann/json)**, **[Lucide Icons](https://lucide.dev/)**, **[Noto Sans SC](https://fonts.google.com/noto/specimen/Noto+Sans+SC)**, **[PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR)** / **[RapidOCR](https://github.com/RapidAI/RapidOCR)**, **[MI-GAN](https://github.com/Picsart-AI-Research/MI-GAN)** 및 **[vibeslop/AltTabio](https://github.com/vibeslop/AltTabio)**의 영감에 감사드립니다.
- **문서 및 라이선스**: **[전체 기능](../FEATURES.md)** · **[개발자 가이드](../DEVELOPER.md)** · **[순수 네이티브 아키텍처](../ARCHITECTURE_V2_NATIVE.md)** · **[PRIVACY.md](../PRIVACY.md)** · **[SECURITY.md](../../.github/SECURITY.md)** · **[CONTRIBUTING.md](../../.github/CONTRIBUTING.md)** · **[GNU GPL v3.0](../../LICENSE)** 배포 ([Windows 시스템 링크 예외](../../LICENSE-EXCEPTION.md) 포함).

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
