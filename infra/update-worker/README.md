# Tools3000 Zero-PII Update Gateway & Active Counter (`api.tools3000.org`)

本目录包含 Tools3000 官方边缘更新缓存网关与零隐私聚合活跃计数的完整服务端源码，运行于 Cloudflare Workers + D1（免费层 \$0/月），100% 开源可审计。

## 核心价值

1. **彻底消除 GitHub API 403 限流**：边缘缓存 `api.github.com/repos/yuan278501381/Tools3000/releases/latest`（5 分钟双层缓存 + ETag `If-None-Match` + 陈旧缓存容灾），国内与共享代理用户检查更新毫秒级稳定响应。
2. **真·零隐私全渠道活跃统计**：覆盖 GitHub Releases、Winget、Scoop、镜像站与绿色便携包等全部渠道，帮助独立开发者了解大致日活 / 周活 / 月活与架构/语种分布。

## 零隐私契约（四槽物理脱钩 · 可抓包逐字节审计）

- **不读取、不记录、不存储用户 IP**（源码中零 `CF-Connecting-IP` / `X-Forwarded-For` 访问，`wrangler.toml` 显式关闭 `observability` 默认日志）。
- **不生成、不发送任何设备 ID / UUID / 机器指纹 / Cookie / 用户名**。
- **不采集任何交互内容或行为轨迹**（绝不采集文件名、剪贴板、OCR 文本、按键、使用时长、单模块点击次数、外部插件/脚本或具体硬件型号）。
- **四槽物理脱钩（Anti-Fingerprinting）**：更新计数、环境粗桶、稳态模块开启态与核心默认偏好/粗粒度区域拆分为 4 个独立轻量 GET 请求且剥离跨槽关联键，服务端收到后当场拆散为独立单维整数计数器并丢弃原报文，无法在服务端拼回任何单机画像。

### 槽 1：更新检查与活跃计数（`GET /v1/latest`）

去重在客户端本地完成（`lastPingDay` / `lastPingWeek` / `lastPingMonth`），总长不足 70 字节：

```http
GET https://api.tools3000.org/v1/latest?v=1.8.0&a=x64&o=w11&l=zh&p=setup&d=1&w=0&m=0&ch=stable&cap=rollout1
```

| 参数 | 含义 | 允许白名单 |
| :--- | :--- | :--- |
| `v` | 当前软件版本号 | 严格 `X.Y.Z` 或预发布 `X.Y.Z-(alpha\|beta\|rc).N` |
| `a` | CPU 架构 | `x64`, `arm64` |
| `o` | Windows 系统大类 | `w10`..`w29`（原生向前兼容未来 Windows 新代际）, `ws` |
| `l` | 界面语言（16 语种） | `zh`, `zh-tw`, `en`, `ja`, `ko`, `ru`, `pt-br`, `es`, `de`, `fr`, `pl`, `tr`, `vi`, `it`, `id`, `ar` |
| `ol` | Windows 系统主语系（可选，零交叉关联） | `zh`, `zh-tw`, `en`, `ja`, `ko`, `ru`, `pt`, `es`, `de`, `fr`, `pl`, `tr`, `vi`, `it`, `id`, `ar`, `uk`, `nl`, `cs`, `th`, `hi`, `sv`, `hu`, `he`, `fa`, `other` |
| `p` | 分发形态 | `setup`, `portable`, `scoop`, `winget` |
| `d` / `w` / `m` | 本地日 / 周 / 月首次去重标记 | `0` 或 `1`（关闭匿名统计时全省略，零写库） |
| `ch` | 可选更新通道偏好（不写入任何跨维计数，仅控制公开版本元数据下发） | `stable`, `beta` |
| `cap` | 可选协议能力声明（向后兼容开关：老客户端不传此参数仍仅收到稳定版 JSON，绝不暴露灰度或 Beta） | `rollout1` |

> **零隐私灰度承诺**：客户端本地生成的 `0`–`99` 分阶段灰度随机种子永久仅存于本机 `config.json`，**永不通过任何查询参数、Header 或 Cookie 上传至服务端**。边缘网关只广播公开的灰度比例阈值（`t3k_policy.rollout.percent`），是否命中灰度 100% 在本机离线判定。

### 槽 2：每月 1 次静态环境粗桶（`GET /v1/env`）

剥离版本号、系统、语言、架构与模块列表，仅用于评估 SSD/HDD 调度策略、多屏高分屏排版与内存阈值：

```http
GET https://api.tools3000.org/v1/env?s=mix&m=2&dpi=125_150&ram=32&th=dark&adm=1
```

| 参数 | 含义 | 允许白名单 |
| :--- | :--- | :--- |
| `s` | 本机固定盘介质（仅 `DRIVE_FIXED`，排除 U 盘/移动硬盘） | `ssd`, `hdd`, `mix` |
| `m` | 显示器数量粗桶 | `1`, `2`, `3p` |
| `dpi` | 最高 DPI 缩放档位 | `100`, `125_150`, `175p` |
| `ram` | 总物理内存粗桶 | `le8`, `16`, `32`, `gt32` |
| `th` | Tools3000 主题偏好 | `light`, `dark`, `system` |
| `adm` | 当前进程是否提权运行 | `0`, `1` |

### 槽 3：每月 1 次稳态模块与引擎桶（`GET /v1/mod` · 安装满 72 小时才触发）

剥离版本、所有硬件信息与偏好设置；仅在客户端首次使用满 **72 小时**后每月最多发送 1 次，避免首日默认配置污染：

```http
# 常规月度稳态上报
GET https://api.tools3000.org/v1/mod?f=cap,clp,dlg,gst,kc,sch,sp,td,te,use_cap,use_clp,use_ocr,use_pin,use_sch,use_sch_ft&ocr=winml_gpu&idx=500k_2m&c=6

# 可选同月目录修订增量补报（当月已报旧目录后升级到新目录修订时触发，仅计新目录分母与新增项）
GET https://api.tools3000.org/v1/mod?f=use_clp,use_inpaint,use_sch&ocr=winml_gpu&idx=500k_2m&c=6&cu=1
```

| 参数 | 含义 | 允许白名单 |
| :--- | :--- | :--- |
| `f` | 当前已开启的内置主模块、窗口子模块与当月真实触发过的子功能短码（逗号分隔去重；子功能仅布尔态，无频次、无路径、无内容、无时间戳） | 核心 15 项（含 `td`）+ 窗口 8 子模块（`wm_*`，`c>=2`）+ 子功能真实月活一期 8 项（`c>=4`：`use_cap`, `use_rec`, `use_ocr`, `use_tr`, `use_pq`, `use_fm_3p`, `use_draw`, `use_wf`）+ 子功能真实月活二期 9 项（`c>=5`：`use_pin`, `use_scroll`, `use_collage`, `use_sch_ft`, `use_sch_pin`, `use_hc`, `use_tr_win`, `use_cli_mcp`, `use_clp_trash`）+ 子功能真实月活三期 19 项（`c>=6`：`use_sch`, `use_clp`, `use_gst`, `use_dlg`, `use_te`, `use_ql`, `use_pv`, `use_td`, `use_cl`, `use_fl`, `use_sp`, `use_kc`, `use_rb`, `use_inpaint`, `use_cap_beauty`, `use_pin_live`, `use_ev_ipc`, `use_superpanel`, `use_backup`） |
| `ocr` | 离线 OCR 最近实际运行的推理后端（绝不主动加载模型） | `none`, `winml_gpu`, `winml_cpu`, `opencv` |
| `idx` | 搜索快照索引条数粗桶（只读头部，绝不唤醒搜索服务） | `off`, `lt500k`, `500k_2m`, `gt2m` |
| `c` | 内置模块目录修订代号（用于新增功能分母隔离，非版本号） | 整数 `1`..`99`（当前 `c=6`） |
| `cu` | 可选同月目录修订增量补报标记（仅递增 `mod_cat` 与 `since == c` 新增项，绝不重计主样本与旧项） | `0` 或 `1`（为 `1` 时要求 `c >= 2`，常规月报省略） |

### 槽 4：每月 1 次核心默认偏好与粗粒度区域桶（`GET /v1/pref` · 安装满 72 小时才触发）

与槽 1、槽 2、槽 3 彻底物理隔离（剥离版本、系统、语言、所有硬件信息与模块列表）；同样严格受 **72 小时**安装稳态门控，每月最多发送 1 次，由同一匿名开关（`/general/anonymousUpdatePing`）一键彻底停发（100% 向下兼容旧客户端 6 参数请求）：

```http
GET https://api.tools3000.org/v1/pref?sh=files&cp=toolbar&cg=std&sw=0&tm=free&sm=trim&mat=mica&rg=cn
```

| 参数 | 含义 | 允许白名单 |
| :--- | :--- | :--- |
| `sh` | 搜索空态默认启动页 | `files`, `launcher`, `recent` |
| `cp` | 截图框选后默认动作 | `toolbar`, `pin`, `copy`, `ocr`, `translate` |
| `cg` | 截图智能识别粒度 | `std`, `fine`, `off` |
| `sw` | 是否接管系统 `Win+S` 快捷键 | `0`, `1` |
| `tm` | 翻译引擎路由模式 | `free`, `byok`, `local` |
| `sm` | 搜索后台服务内存策略 | `full`, `trim`, `stop` |
| `mat` | 窗口背景材质偏好 | `mica`, `acrylic`, `solid` |
| `rg` | Windows 系统地区粗桶（仅读取系统区域设置并映射 Top-20 白名单 + `other`，绝不读 IP 定位） | `cn`, `us`, `tw`, `hk`, `jp`, `kr`, `de`, `fr`, `gb`, `ru`, `br`, `es`, `it`, `pl`, `tr`, `vn`, `id`, `in`, `ca`, `au`, `other` |

## Beta 预发布通道与分阶段灰度发布（`t3k_policy` & `/v1/admin/rollout`）

网关零新增 D1 迁移，直接复用现有 `release_cache(cache_key, payload, etag, updated_at)` 表维护三键单一事实源：

- `latest_release_v1`：100% 全量稳定版 Release JSON（完全兼容存量老客户端）。
- `rollout_policy_v1`：正式版分阶段灰度策略 JSON（`{ targetTag, percent, halted, haltReason, updatedAtUnix, release }`；无活跃灰度时移除记录）。
- `beta_release_v1`：最新非 draft 预发布版策略 JSON（`{ targetTag, halted, haltReason, updatedAtUnix, release }`；缓存缺失时按需从 GitHub `/releases?per_page=15` 拉取并缓存至 D1 与 Edge Cache，刷新同 tag 时自动保留既有熔断状态）。

### 协议向后兼容与 5 秒熔断生效

- **老客户端**（未携带 `cap=rollout1` 且未携带 `ch=beta`）：严格走独立 `legacy` 缓存键，只返回纯稳定版 Release JSON，**绝不暴露灰度或 Beta**。
- **新客户端**（携带 `cap=rollout1` 或 `ch=beta`）：顶层保留完整稳定版字段并额外附加 `t3k_policy`（`schema: 1`, `channel`, `stableTag`, `rollout`, `beta`，所有资产均自动挂载 `dl.tools3000.org` 镜像与 `gateway: "tools3000-api"`）。
- **5 秒内全球熔断生效**：Edge Cache 严格按 `legacy` / `policy-stable` / `policy-beta`（及是否启用 `/r2` 镜像）6 键物理隔离；策略变体设置 5 秒短 TTL，且任意 `POST /v1/admin/rollout` 或 `POST /v1/admin/refresh-release` 变更均立即并发 `edgeCache.delete(...)` 清空全部键。
- **免登录反馈自动打标**：`POST /v1/feedback` 检测到 `environment.isPreRelease === true`、`environment.updateChannel === "beta"` 或 `appVersion` 含 `-(alpha|beta|rc).N` 时，自动在创建的 GitHub Issue `labels` 中去重追加 `beta`。

### 运维管理接口操作示例（`STATS_TOKEN` 鉴权）

```powershell
# 查看当前稳定基线、灰度比例/熔断状态与 Beta 预发布目标
curl -H "Authorization: Bearer <STATS_TOKEN>" https://api.tools3000.org/v1/admin/rollout

# 开启 10% 灰度（自动拉取 GitHub Tag 并强校验非 draft + 资产含 SHA256SUMS.txt 与 SHA256SUMS.txt.sig）
curl -X POST https://api.tools3000.org/v1/admin/rollout `
  -H "Authorization: Bearer <STATS_TOKEN>" -H "Content-Type: application/json" `
  -d '{"action":"set","targetTag":"v1.8.0","percent":10}'

# 放量至 30%
curl -X POST https://api.tools3000.org/v1/admin/rollout `
  -H "Authorization: Bearer <STATS_TOKEN>" -H "Content-Type: application/json" `
  -d '{"action":"percent","percent":30}'

# 紧急熔断灰度或 Beta（5 秒内全球生效）
curl -X POST https://api.tools3000.org/v1/admin/rollout `
  -H "Authorization: Bearer <STATS_TOKEN>" -H "Content-Type: application/json" `
  -d '{"action":"halt","channel":"rollout","reason":"Investigating crash spike"}'

# 恢复已熔断通道（channel 支持 "rollout" | "beta"）
curl -X POST https://api.tools3000.org/v1/admin/rollout `
  -H "Authorization: Bearer <STATS_TOKEN>" -H "Content-Type: application/json" `
  -d '{"action":"resume","channel":"rollout"}'

# 晋升灰度目标为 100% 稳定基线（原子写入 latest_release_v1、删除 rollout_policy_v1 并清空 public-stats 缓存）
curl -X POST https://api.tools3000.org/v1/admin/rollout `
  -H "Authorization: Bearer <STATS_TOKEN>" -H "Content-Type: application/json" `
  -d '{"action":"promote"}'

# 撤销灰度 / 刷新 Beta 预发布缓存
curl -X POST https://api.tools3000.org/v1/admin/rollout -H "Authorization: Bearer <STATS_TOKEN>" -H "Content-Type: application/json" -d '{"action":"clear"}'
curl -X POST https://api.tools3000.org/v1/admin/rollout -H "Authorization: Bearer <STATS_TOKEN>" -H "Content-Type: application/json" -d '{"action":"refresh-beta"}'
```

## 本地测试

```powershell
cd infra/update-worker
npm test
```

## 无状态 `cf.country` 二值下载镜像路由与 Wave 1/3 安全限流机制

1. **无状态 `cf.country` 中国大陆二值下载镜像路由（`dl.tools3000.org`）**：
   - 严格仅读取 Cloudflare 请求上下文 `request.cf.country`（不读取、不存储用户 IP，也不落盘日志），仅输出 `'cn'`（中国大陆直连）或 `'global'`（含港澳台与海外全部出口）两个极低熵值；
   - 仅对 `.exe` / `.zip` 大文件安装包在 `'cn'` 区域且 `CNB_REDIRECT_ENABLED="true"` 时尝试条件 `302` 跳转至腾讯 CNB 镜像（`https://cnb.cool/yuan278501381/Tools3000/-/releases/download/<tag>/<file>`）；小文件 `SHA256SUMS.txt` 与 `SHA256SUMS.txt.sig` 恒走 Cloudflare Edge Cache `200` 直吐，保障老客户端 3.5s 验签稳定性；
   - CNB 探活 (`probeCnbAssetAvailable`) 强校验 `200` 非 HTML 且 `content-length > 0` 或 `301/302/307/308` 的 `Location` 归属可信 CNB / 对象存储域（排除 `/login`/`/auth`/风控 HTML 跳转），配合 24h hit / 60s miss Edge Cache 与 `?origin=github` / `?mirror=cf` 排障逃生口，未同步或异常时无缝回退 CF 流式代理。
2. **Wave 1 / Wave 3 边缘防放大与安全加固**：
   - **CPU 与写入熔断**：`wrangler.toml` 强制 `[limits] cpu_ms = 50`，并引入 `STATS_WRITE_ENABLED` 一键熔断开关；关闭时跳过 D1 计数写入而保持 `/v1/latest` 更新下发零中断；
   - **写前校验与缓存隔离**：`POST /v1/feedback` 先完成体积、JSON 与媒体安全校验，全部通过后再写 D1 PoW nonce 与限流桶；`GET /v1/feedback/status` 改用单 Issue 独立 Edge Cache（含 `?fresh=1` 10s 冷却与单批最多 5 ID 刷新上限）；
   - **Bearer-only 常时鉴权**：`POST /v1/admin/*` 与 `/v1/feedback/admin/purge` 强制使用 `Authorization: Bearer <token>`（禁用 URL `?token=`），全链路使用异步定长 SHA-256 + `crypto.subtle.timingSafeEqual`；
   - **媒体净化强化（`src/media_security.js`）**：WebM 全量遍历 `Info`/`Tracks`/`Cluster`、原地 `Void` 剥离 `Attachments`/`Tags` 并全段扫归档与 PE/ELF 特征；MP4 剥离 `meta`/`udta` 元数据盒子；GIF 与 APNG (`acTL.num_frames`/`fcTL`) 强制最大 `600` 帧上限；零拷贝切片优化压低 Workers 128MB 内存峰值。

## 首次部署到 Cloudflare（约 3 分钟）

```powershell
cd infra/update-worker

# 1. 登录 Cloudflare 账号
npx wrangler login

# 2. 创建 D1 聚合计数数据库（将输出的 database_id 填入 wrangler.toml）
npx wrangler d1 create tools3000-stats

# 3. 执行建表迁移
npx wrangler d1 migrations apply tools3000-stats --remote

# 4. 设置私人看板访问秘钥（用于查看 https://api.tools3000.org/stats?token=...）
npx wrangler secret put STATS_TOKEN

# 5. （可选）设置只读 GitHub Token 将上游限额从 60/h 提升至 5000/h
# npx wrangler secret put GITHUB_TOKEN

# 6. （可选）配置应用内免登录反馈一键直提专用 GitHub Fine-grained PAT（最小权限：仅 yuan278501381/Tools3000 单仓 Issues: Read and write）
# npx wrangler secret put FEEDBACK_GITHUB_TOKEN

# 7. 发布上线（自动绑定自定义域 https://api.tools3000.org 并签发 HTTPS 证书）
npx wrangler deploy
```

## Cloudflare R2 国内高速下载镜像接入（`dl.tools3000.org` · 零出口流量费）

Cloudflare R2 对公开自定义域（`dl.tools3000.org`）出站流量永久 **$0/GB**（免费层含 10 GB 存储与千万级读操作），结合客户端**双源并发竞速 + 官方 `SHA256SUMS.txt` 哈希与 Authenticode 零信任双验真**，可在不信任任何镜像节点的前提下显著加速国内安装包下载：

1. **创建 R2 存储桶**：
   ```powershell
   npx wrangler r2 bucket create tools3000-releases
   ```
2. **绑定官方公开自定义域名 `dl.tools3000.org`**：
   - 进入 Cloudflare Dashboard -> `R2 Object Storage` -> `tools3000-releases` -> `Settings` -> `Custom Domains`；
   - 点击 `Connect Domain`，填写 `dl.tools3000.org`（自动完成 DNS 解析与全链路 HTTPS 证书签发）。
3. **在网关启用镜像下发**：
   - 在 `infra/update-worker/wrangler.toml` 中取消注释：
     ```toml
     [vars]
     R2_PUBLIC_ORIGIN = "https://dl.tools3000.org"
     ```
   - 重新执行 `npx wrangler deploy`。网关仅放行白名单官方域 `https://dl.tools3000.org`，在保留 `browser_download_url` 永久指向官方 GitHub Releases 的同时，为每个受信任资产附加 `mirror_download_url: "https://dl.tools3000.org/releases/<tag>/<filename>"` 与顶层 `mirror_origin`。
4. **配置发版自动同步凭据**：
   - 在 Cloudflare Dashboard -> `R2` -> `Manage R2 API Tokens` 创建仅限 `tools3000-releases` 桶的 `Object Read & Write` Token；
   - 在本地发布环境或 CI Secrets 中配置以下环境变量（未配置时 `scripts/release.ps1` 自动 `[INFO]` 优雅跳过，绝不阻断 GitHub Release 正常发版）：
     - `T3K_R2_ACCOUNT_ID`：Cloudflare Account ID
     - `T3K_R2_ACCESS_KEY_ID`：R2 S3 Access Key ID
     - `T3K_R2_SECRET_ACCESS_KEY`：R2 S3 Secret Access Key
     - `T3K_R2_BUCKET`：目标存储桶名称（可选，默认 `tools3000-releases`）
   - 若本地已登录 `wrangler` 且希望免 S3 密钥上传，也可单独设置 `T3K_R2_USE_WRANGLER=1`（脚本自动走 `wrangler r2 object put --remote` 双策略回退）。
   - 手动补传示例：
     ```powershell
     node scripts/upload-r2-release.mjs --tag v1.8.0 --asset release_assets/Tools3000-v1.8.0-Setup.exe --asset release_assets/Tools3000-v1.8.0-win-x64-portable.zip --asset release_assets/SHA256SUMS.txt
     ```

## 应用内免登录反馈边缘直提网关（`POST /v1/feedback` & `GET /v1/feedback/asset/:id`）

- **零 IP / 零设备指纹契约**：严格继承全站零隐私铁律——源码不读取 `CF-Connecting-IP` / `X-Forwarded-For` / `Cookie` / `User-Agent`，D1 迁移文件 [`migrations/0002_feedback_relay.sql`](./migrations/0002_feedback_relay.sql) 绝无任何 IP 列、设备 ID 列或用户代理列。
- **反垃圾与防刷护栏（零 IP 方案）**：
  - 客户端本地完成轻量 SHA-256 PoW（`X-Tools3000-Pow-Challenge: t3k-<unixSec>` 偏差 <= ±900 秒，`X-Tools3000-Pow-Nonce` 满足 4 位十六进制前导 `0`）；
  - D1 `feedback_pow_nonces` 强制单次防重放并自动清理过期记录；
  - D1 `feedback_rate_buckets` 实施全局小时/天总限流（默认每小时 30 条、每天 150 条），超限返回 `429 {"ok":false,"error":"rate_limited"}`，客户端自动无损降级为本地 `.zip` + 预填 GitHub Issue。
- **$0/月无 R2 高清多图分片承载**：
  - 支持最多 5 张 PNG/JPEG/WebP 截图（单张 <= 2.5 MB，总计 <= 6 MB），严格校验真实图片文件头魔术字节防止伪造载荷；
  - 按 512 KiB Base64 分片存入 D1 `feedback_assets` + `feedback_asset_chunks`（90 天 TTL 惰性清理），避开 D1 单行 1 MB 上限；
  - 通过 `GET /v1/feedback/asset/<32位hex>` 以只读二进制流内嵌渲染于 GitHub Issue，响应头强制 `X-Content-Type-Options: nosniff`、`Content-Security-Policy: default-src 'none'` 与 24 小时不可变缓存。
- **最小权限凭证配置 (`FEEDBACK_GITHUB_TOKEN`)**：
  1. 在 GitHub `Settings -> Developer settings -> Personal access tokens -> Fine-grained tokens` 新建 Token；
  2. `Repository access` 仅选择单个仓库 `yuan278501381/Tools3000`；
  3. `Repository permissions` 仅开启 **`Issues: Read and write`**（其余权限全部保持 `No access`）；
  4. 执行 `npx wrangler secret put FEEDBACK_GITHUB_TOKEN` 写入 Cloudflare 加密 Secret；未配置时接口安全返回 `503 {"ok":false,"error":"relay_not_configured"}`。

## 独立沙箱附件子域 + 恶意附件清理 Webhook 上线清单（$0/月纵深加固）

边缘网关内置多层零成本安全纵深防护（[`src/media_security.js`](./src/media_security.js) + [`migrations/0003_feedback_security_guard.sql`](./migrations/0003_feedback_security_guard.sql)）：
- **严格容器解析与零尾随拒收**：PNG/JPEG/WebP/GIF/MP4/WebM 全链路解析容器结构、拦截像素炸弹（静态图 `<= 8192px & <= 33MP`，动图 `<= 4096px & <= 16MP`）与尾随图种/视频种（`PNG+RAR`、`JPG+RAR`、`MP4+RAR` 等），并对静态图/动图执行纯字节无损元数据剥离（EXIF/GPS/XMP/tEXt/iTXt/COM）。
- **独立沙箱子域双向物理隔离 (`FEEDBACK_ASSET_ORIGIN`)**：切断用户上传附件对主更新/统计 API 域名 (`api.tools3000.org`) 的同域连坐风险。
- **恶意哈希秒拒 + 应急一键清理 + GitHub Webhook 联动**：支持按 Issue / AssetID 物理清空并拉黑内容 SHA-256。

### 上线配置步骤

1. **执行 0003 D1 安全表迁移**：
   ```powershell
   npx wrangler d1 migrations apply tools3000-stats --remote
   ```
2. **绑定独立沙箱自定义域（DNS / Custom Domain）**：
   - 在 `infra/update-worker/wrangler.toml` 取消注释 `[[routes]]` 下的 `pattern = "feedback-media.tools3000.org"`（Cloudflare 自动托管 DNS 与 HTTPS 证书，无需手动建 CNAME）；
   - 在 `[vars]` 中取消注释并设置：
     ```toml
     FEEDBACK_ASSET_ORIGIN = "https://feedback-media.tools3000.org"
     ```
   - 启用后：`feedback-media.tools3000.org` 仅放行 `/v1/feedback/asset/*` 与 `/v1/feedback/watch/*`（其余全部返回 `404`）；主 API 域收到附件或播放页请求时自动返回 `308 Permanent Redirect` 跳往沙箱域。
3. **配置管理清理与 Webhook 加密 Secrets**：
   ```powershell
   # 应急人工一键清理与拉黑口令（POST /v1/feedback/admin/purge）
   npx wrangler secret put FEEDBACK_ADMIN_TOKEN

   # GitHub Issues Webhook HMAC-SHA256 验签密钥（POST /v1/feedback/webhook/github）
   npx wrangler secret put FEEDBACK_GITHUB_WEBHOOK_SECRET
   ```
4. **配置 GitHub 仓库 Webhook（自动清理恶意/垃圾 Issue 附件）**：
   - 进入仓库 `Settings -> Webhooks -> Add webhook`；
   - `Payload URL`：`https://api.tools3000.org/v1/feedback/webhook/github`；
   - `Content type`：`application/json`；
   - `Secret`：填入与 `FEEDBACK_GITHUB_WEBHOOK_SECRET` 相同的高熵随机密钥；
   - `Which events would you like to trigger this webhook?`：选择 `Let me select individual events` -> 仅勾选 **`Issues`**；
   - 触发策略：Issue 被 `deleted` 或打上 `spam` 标签时自动物理清空关联附件；打上 `malicious` 或 `abuse` 标签时同步清空附件并将内容 SHA-256 自动拉黑。
5. **应急手工清理调用示例**：
   ```powershell
   curl -X POST https://api.tools3000.org/v1/feedback/admin/purge `
     -H "Authorization: Bearer <FEEDBACK_ADMIN_TOKEN>" `
     -H "Content-Type: application/json" `
     -d '{"issueNumber": 512, "blockHashes": true, "reason": "malicious_upload"}'
   ```

## 接口清单

- `GET /v1/health`：公开健康检查（返回 `zero_pii: true`）。
- `GET /v1/latest`：更新检查缓存接口与活跃聚合计数（100% 向后兼容旧客户端纯稳定版 JSON；携带 `cap=rollout1` 或 `ch=beta` 时附加 `t3k_policy` 分阶段灰度与 Beta 通道策略，客户端本地灰度种子永不上传）。
- `GET / POST /v1/admin/rollout`：需携带 `STATS_TOKEN` 鉴权，查看与管理分阶段灰度与 Beta 预发布策略（支持 `set` / `percent` / `halt` / `resume` / `promote` / `clear` / `refresh-beta`，写操作立即清空全量扩展 Edge Cache 实现 5 秒内熔断生效）。
- `POST /v1/admin/refresh-release`：需携带 `STATS_TOKEN` 鉴权，强制刷新 `latest_release_v1` 并同步刷新既有 `beta_release_v1` 与清空全量扩展 Edge Cache / `public-stats` 缓存。
- `GET /v1/env`：每月 1 次静态环境粗桶聚合接口（当场拆散为独立单维计数，0 原报文留存）。
- `GET /v1/mod`：满 72h 稳态内置模块启用态、子功能月活（`c=6`，59 项全量目录）与引擎粗桶聚合接口（当场拆散为独立单维计数）。
- `GET /v1/pref`：满 72h 稳态 8 项核心默认偏好与 Windows Top-20 粗粒度区域聚合接口（当场拆散为独立单维计数，0 IP、0 原报文留存，100% 向下兼容旧版 6 参数请求）。
- `POST /v1/feedback`：应用内免登录反馈一键直提接口（SHA-256 PoW + D1 防重放 + 全局零 IP 限流 + 严格容器解析/像素炸弹拦截/纯字节元数据剥离 + 恶意 SHA-256 秒拒 + 512 KiB D1 分片托管 + 兜底脱敏 + 自动建单并回传 `#IssueNumber`）。
- `GET /v1/feedback/asset/:id`：脱敏反馈附件只读二进制分发接口（支持独立沙箱域隔离、严格 32 位十六进制 ID、90 天 TTL、`nosniff` + `CSP: default-src 'none'` + `Referrer-Policy: no-referrer`）。
- `GET /v1/feedback/watch/:id`：零追踪隔离 HTML5 短录屏播放页（严苛 CSP、支持 Range 拖动与沙箱域隔离）。
- `POST /v1/feedback/admin/purge`：鉴权应急一键物理清理附件并拉黑内容 SHA-256 接口（需 `FEEDBACK_ADMIN_TOKEN`，默认未配置时 503 禁用）。
- `POST /v1/feedback/webhook/github`：GitHub Issues Webhook 联动清理接口（WebCrypto HMAC-SHA256 严格验签，自动清理 `deleted` / `spam` / `malicious` / `abuse` 关联附件）。
- `GET /v1/public-stats`：面向官网公开统计页（`https://tools3000.org/stats.html`）的免 Token 只读聚合 JSON 接口，输出近 30 天 DAU、近 12 周 ISO WAU（`weeklySeries`）、近 12 个月 MAU、前日/上上周基准与全套四槽分布，启用 CORS 与 5 分钟边缘缓存保护 D1 免费额度。
- `GET /v1/stats`：需携带 `Authorization: Bearer <STATS_TOKEN>` 或 `?token=<STATS_TOKEN>`，返回实时无缓存 JSON 聚合统计。
- `GET /stats`：需携带 `?token=<STATS_TOKEN>`，渲染零外部 CDN 深浅自适应私人统计看板。
