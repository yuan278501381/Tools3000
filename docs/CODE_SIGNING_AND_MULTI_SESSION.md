# Tools3000 Windows Server 多会话并发架构与公网可信代码签名指南

> Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. | GPL-3.0 License

---

## 一、Windows Server 多管理员并发会话隔离架构

在 Windows Server 上，常存在本地物理控制台（Session 1）与多个远程桌面（RDP Session 2/3）甚至同一 `Administrator` 账号同时登录的场景。自 **v1.7.0 彻底物理移除 WebView2** 后，Tools3000 全套界面均运行在纯原生进程（`Tools3000.exe`、`Tools3000_GpuiHost.exe`、`Tools3000_WindowKit.exe`）中，天然彻底消除历史 Chromium/WebView2 用户数据目录互斥锁冲突，依托 **三层轻量会话隔离与原子持久化架构** 实现零冲突、零僵尸锁、零磁盘膨胀的多会话并发。

```mermaid
flowchart TD
    S1["会话 1 (Console / 管理员 A)"] --> M1["Local\\Tools3000_SingleInstance_Mutex (Session 1)"]
    S2["会话 2 (RDP / 管理员 B)"] --> M2["Local\\Tools3000_SingleInstance_Mutex (Session 2)"]
    M1 --> UI1["Session 1 独立原生进程组 (Tools3000.exe + Tools3000_GpuiHost.exe)"]
    M2 --> UI2["Session 2 独立原生进程组 (Tools3000.exe + Tools3000_GpuiHost.exe)"]
    UI1 --> Shared["跨会话安全共享: config.json / stats.json (PID+TID 原子落盘重试) & tools3000.log (FILE_APPEND_DATA)"]
    UI2 --> Shared
```

### 核心设计要点 (`src/core/utils/SessionIsolation.{h,cpp}`)

1. **会话级单实例互斥体 (`Local\Tools3000_SingleInstance_Mutex`)**：
   - 同一个登录会话内严格保持 100% 单实例，并支持 UAC 提权/降权场景下的 `--restart-pid` 互斥体交接（杜绝双托盘图标）；
   - 不同登录会话之间在 Windows 内核命名空间 `\Sessions\<SessionId>\BaseNamedObjects` 中天然物理隔离，各自拥有独立托盘、全局热键、截图录屏与 GPUI/Slint 原生界面，互不阻塞。
2. **零浏览器 Profile 锁冲突（纯原生优势）**：
   - `Tools3000_GpuiHost.exe`（Rust GPUI 0.3）、`Tools3000_ClipboardUi.dll` 与 `Tools3000_WindowKit.exe`（Rust Slint）均为纯原生进程，不依赖 `msedgewebview2.exe` 单例数据目录锁，同一账号跨 Console + 多路 RDP 并发启动可直接瞬开、零副槽位磁盘复制开销；
   - *v1.6.x 历史归档*：旧版本曾通过 `acquireWebViewProfileSlot` 维护最多 15 个 `webview2_data_slot_*` 内核租约以绕过 WebView2 数据目录独占锁；该历史机制已随 v1.7.0 彻底移除 WebView2 而自然退役。
3. **跨进程共享配置与统计防踩踏 (`AtomicFile.h`, `ConfigManager.cpp`, `StatsManager.cpp`)**：
   - 统一收敛至 `WinUtils::atomicWriteFileWithFlush`（PID + TID 唯一临时文件名 + `FlushFileBuffers` + `MoveFileExW` 针对 `ERROR_SHARING_VIOLATION` 的短退避重试）；
   - 诊断日志 `tools3000.log` 采用 `FILE_APPEND_DATA` + 全共享模式安全追加，并在启动日志中显式记录 `sessionId` 方便排障。

---

## 二、公网零 SmartScreen 拦截代码签名接入指南

[scripts/sign-artifacts.ps1](../scripts/sign-artifacts.ps1) 与 [.github/workflows/release.yml](../.github/workflows/release.yml) 构建了统一的多 Provider 策略分发签名引擎，按公网信任度优先支持以下主流零 SmartScreen 警告方案：

### 方案对比

| 方案 | 适用主体 | 费用 | SmartScreen 表现 | 接入方式 |
| :--- | :--- | :--- | :--- | :--- |
| **SignPath Foundation (开源计划)** | 公开开源项目（GPL-3.0 / MIT 等 OSI 协议） | **免费**（需申请审批） | **极佳**：由开源基金会权威代码签名证书双轮签发 | GitHub Actions 自动提交内外两轮签名请求 |
| **Azure Trusted Signing (微软官方 Artifact Signing)** | 企业组织 / 个人开发者（支持独立开发者实名认证） | 基础档约 \$9.99/月 | **极佳**：微软官方根 CA 短效证书，首次分发即可快速建立信任，零实体 USB Key | 本地 CLI 或 GitHub Actions OIDC 无密钥联邦登录 |
| **商业 OV / EV 证书 (PFX / USB Token)** | 企业独立采购 | \$200 ~ \$500+/年 | EV 立即零拦截，OV 需积累下载声誉 | 设置 `TOOLS3000_SIGNING_PFX` 或 `TOOLS3000_SIGNING_CERT_SHA1` |

---

### 快速接入 1：SignPath 开源免费代码签名

在 GitHub 仓库 Secrets 中配置：
- `SIGNPATH_API_TOKEN`
- `SIGNPATH_ORGANIZATION_ID`

触发 `release.yml` 后，若未配置 Azure Trusted Signing，流水线将自动通过 SignPath 完成内层全部 `.exe/.dll` + 外层 `Tools3000-Setup.exe` 双轮签名及 `-RequirePublicTrust` 公网根链强断言。

---

### 快速接入 2：微软 Azure Trusted Signing

#### A. GitHub Actions 无静态密钥 OIDC 自动双层签名
1. 在 Azure 门户创建 **Artifact Signing (Trusted Signing)** 账号并完成身份认证，创建 **Public Trust** 证书配置文件（Certificate Profile）；
2. 为 GitHub 仓库配置 Azure AD Federated Credential（OIDC），并向该应用主体授予 `Artifact Signing Certificate Profile Signer` 角色；
3. 在 GitHub 仓库 `Settings -> Secrets and variables -> Actions` 中配置：
   - **Secrets**：`AZURE_CLIENT_ID`、`AZURE_TENANT_ID`、`AZURE_SUBSCRIPTION_ID`
   - **Variables**：`AZURE_SIGNING_ENDPOINT`（如 `https://eus.codesigning.azure.net`）、`AZURE_SIGNING_ACCOUNT`、`AZURE_SIGNING_PROFILE`
4. 手动触发 `Tools3000 CI & Manual Release Pipeline` 时，流水线自动完成双轮公网签名并通过 `-VerifyOnly -Required -RequirePublicTrust` 强断言。

#### B. 本机一键签名发版（`deploy.ps1` / `scripts/sign-artifacts.ps1`）
在已通过 `az login` 登录的本机设置 3 个环境变量后，直接运行 `deploy.ps1`：
```powershell
$env:TOOLS3000_AZURE_SIGNING_ENDPOINT = "https://eus.codesigning.azure.net"
$env:TOOLS3000_AZURE_SIGNING_ACCOUNT  = "<your-account-name>"
$env:TOOLS3000_AZURE_SIGNING_PROFILE  = "<your-public-trust-profile>"
pwsh -File .\deploy.ps1 -RequireSigning -RequirePublicTrust
```

---

### 一键只读信任审计（随时检验产物是否达标）

```powershell
# 仅审计签名有效性与时间戳（允许本地开发证书）
pwsh -File .\scripts\sign-artifacts.ps1 -VerifyOnly -Required -Paths Output\Tools3000-Setup.exe

# 严格审计公网受信任 CA 链（若为自签名证书直接阻断报错，防止误发公网）
pwsh -File .\scripts\sign-artifacts.ps1 -VerifyOnly -Required -RequirePublicTrust -Paths Output\Tools3000-Setup.exe
```
