# 安全策略与可信验证说明 (Security Policy)

感谢您关注 **Tools3000** 的安全性与透明度。Tools3000 是一款本地优先、无账号体系、源码全公开的 Windows 原生开源软件（GNU GPL-3.0 协议）。

---

## 1. 四重零黑盒验证方式

为消除用户对 Windows 桌面工具的安全顾虑，每次正式发布均提供完整的公开审计链：

1. **SHA-256 完整性校验**：每个 [GitHub Release](https://github.com/yuan278501381/Tools3000/releases) 均附带 `SHA256SUMS.txt`。下载后可在 PowerShell 中核对：
   ```powershell
   Get-FileHash .\Tools3000-Setup.exe -Algorithm SHA256
   ```
2. **VirusTotal 公开多引擎查验**：在 [VirusTotal](https://www.virustotal.com/) 搜索栏直接输入发布包的 SHA-256（或点击每次 Release 说明中的直达链接），即可核验 70+ 款主流安全引擎的公开检测结果。
3. **内置 SPDX 软件物料清单（SBOM）**：安装包与便携包根目录均随附 `SBOM.spdx.json` 与 `THIRD_PARTY_NOTICES.txt`，完整列出全部开源第三方依赖与许可证信息。
4. **完全开源自编译（零黑盒）**：所有 C++ / Rust / React 源码全部公开，任何用户均可通过 [开发者指南](../docs/DEVELOPER.md) 在本机从源码独立编译验证。

---

## 2. 代码签名策略与开源致谢 (Code Signing Policy — SignPath Foundation)

Free code signing provided by **[SignPath.io](https://signpath.io/)**, certificate by **[SignPath Foundation](https://signpath.org/)**.

- **构建溯源 (Build Provenance)**：所有通过 SignPath 签发的公网发布包均严格由 GitHub-hosted Actions Runner 基于本仓库公开源码透明编译生成（[`.github/workflows/release.yml`](../.github/workflows/release.yml)），不混入未经公开构建链路验证的本地二进制文件。
- **团队角色 (Team Roles)**：
  - **Committers and reviewers（代码提交与审查者）**：[Yy1 (@yuan278501381)](https://github.com/yuan278501381)
  - **Approvers（签名审批者）**：[Yy1 (@yuan278501381)](https://github.com/yuan278501381)
- **隐私政策 (Privacy Policy)**：完整条款见 **[docs/PRIVACY.md](../docs/PRIVACY.md)**。核心功能 100% 本地离线运行，严守零 PII、零设备 ID/UUID 与零行为追踪；所有可选外联请求（可关闭的更新检查网关、用户主动触发的在线翻译/OCR 语言包下载与可选 WebDAV/S3 配置同步）均逐字段公开并支持在设置中一键关闭实现 100% 零外联。
- **官方分发渠道提醒**：请仅通过 **[GitHub Releases](https://github.com/yuan278501381/Tools3000/releases)**、**[tools3000.org](https://tools3000.org/)** 或 **Scoop** 下载官方构建，并核对 `SHA256SUMS.txt`，切勿下载第三方网盘二次打包文件。
- **关于 Windows Defender SmartScreen 提示**：在 SignPath 正式公网证书完成切换前，或新版本刚发布尚未累积足够云端声誉期间，Windows Defender SmartScreen 可能会显示「Windows 已保护你的电脑 / 未知发布者」提示。在核对 SHA-256 哈希与 VirusTotal 检测结果无误后，可点击「更多信息 -> 仍要运行」继续安装，或依据 [开发者指南](../docs/DEVELOPER.md) 从源码自编译。

---

## 3. 报告安全漏洞

如果您发现潜在的安全隐患（如权限边界越权、进程间通信注入、剪贴板/OCR 敏感数据泄露风险或依赖库高危 CVE），**请勿直接在公开 Issue 中披露利用细节**，建议通过以下私密渠道联系维护者：

- **首选方式**：使用本仓库的 **[GitHub Private Vulnerability Reporting (Security Advisories)](https://github.com/yuan278501381/Tools3000/security/advisories/new)** 私密提交；
- **安全联系邮箱**：`security@tools3000.org`（官方域名安全披露通道）；
- 请尽量附带复现步骤、受影响版本、Windows 版本与系统架构（`x64` / `ARM64`）。

维护者将在收到报告后的 **72 小时内** 响应确认，并与您协同推进修复与披露节奏。

---

## 4. 零隐私更新缓存网关与匿名活跃计数透明披露

为解决国内及共享代理环境下直连 GitHub API 频繁触发 403 限流的问题，并帮助独立维护者了解跨分发渠道（GitHub Releases / Winget / Scoop / 镜像站 / 便携包）的大致活跃人数，Tools3000 在检查更新时优先访问官方边缘缓存网关 `https://api.tools3000.org/v1/latest`（服务端源码 100% 开源于 [`infra/update-worker/src/index.js`](../infra/update-worker/src/index.js)）：

- **严格零 PII（抓包可逐字节审计）**：不生成/不发送任何设备 ID、UUID、机器指纹、用户名或 Cookie；服务端源码零 IP 读取、零 IP 存储、显式关闭请求日志；不采集任何功能使用记录。
- **客户端本地去重**：仅在本地 `config.json` 记录 `lastPingDay` / `lastPingWeek` / `lastPingMonth` 三个 UTC 日期字符串；仅在用户开启「设置 -> 通用设置 -> 检查更新时附带匿名版本计数」时，才随更新检查附带 `v`（版本号）、`a`（架构）、`o`（系统大类）、`l`（语种）、`p`（分发形态）及 `d/w/m`（当日/周/月首次去重标志）。关闭此开关或关闭「自动检查更新」即 100% 零统计。
- **防域名过期/被抢注强校验与 4 级容灾**：网关响应强制校验 `gateway == "tools3000-api"`、官方 GitHub Release 链接归属、官方下载域白名单与 `SHA256SUMS.txt` 校验；若未来域名到期或不可达，客户端自动静默回退至 `api.github.com` -> `github.com` 重定向 -> Scoop 清单，绝不阻断版本更新或引入非官方安装包。

---

## 5. 合法用途与免责声明 (Acceptable Use & Disclaimer)

Tools3000 是一款通用、纯本地运行的开源桌面效率工具。内置的**截图原位文本编辑**、**1:1 截图翻译**与**智能消除（含可选按需下载的本地 MI-GAN 图像修复模型）**仅面向合法的个人文档排版、多语种截图阅读、技术教程制作与演示隐私脱敏（如将界面中的真实邮箱、路径或账号替换为示例占位文本）场景：

- **禁止滥用**：严禁将本软件的任何图像编辑、文字替换或消除功能用于伪造金融凭证、转账账单、聊天记录、公文证件、合同发票、司法证据，或用于去除他人作品版权标识、实施欺诈、造谣诽谤及其他违反适用法律法规或侵害第三方合法权益的行为。
- **责任自负**：本软件按 [GNU GPL v3.0](../LICENSE) 条款以“按原样（AS IS）”提供；使用者的所有操作均在本地离线执行，由使用者本人独立承担全部法律责任。

---

## 6. 支持的安全更新版本

| 版本 | 安全维护状态 |
| :--- | :--- |
| 最新正式版 (`Latest Release`) | 持续提供安全修复与快速响应 |
| 历史旧版本 | 请升级至最新版本 |
