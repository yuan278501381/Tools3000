# Tools3000 Zero-PII Update Gateway & Active Counter (`api.tools3000.org`)

本目录包含 Tools3000 官方边缘更新缓存网关与零隐私聚合活跃计数的完整服务端源码，运行于 Cloudflare Workers + D1（免费层 \$0/月），100% 开源可审计。

## 核心价值

1. **彻底消除 GitHub API 403 限流**：边缘缓存 `api.github.com/repos/yuan278501381/Tools3000/releases/latest`（5 分钟双层缓存 + ETag `If-None-Match` + 陈旧缓存容灾），国内与共享代理用户检查更新毫秒级稳定响应。
2. **真·零隐私全渠道活跃统计**：覆盖 GitHub Releases、Winget、Scoop、镜像站与绿色便携包等全部渠道，帮助独立开发者了解大致日活 / 周活 / 月活与架构/语种分布。

## 零隐私契约（三槽物理脱钩 · 可抓包逐字节审计）

- **不读取、不记录、不存储用户 IP**（源码中零 `CF-Connecting-IP` / `X-Forwarded-For` 访问，`wrangler.toml` 显式关闭 `observability` 默认日志）。
- **不生成、不发送任何设备 ID / UUID / 机器指纹 / Cookie / 用户名**。
- **不采集任何交互内容或行为轨迹**（绝不采集文件名、剪贴板、OCR 文本、按键、使用时长、单模块点击次数、外部插件/脚本或具体硬件型号）。
- **三槽物理脱钩（Anti-Fingerprinting）**：更新计数、环境粗桶、稳态模块开启态拆分为 3 个独立轻量 GET 请求且剥离跨槽关联键，服务端收到后当场拆散为独立单维整数计数器并丢弃原报文，无法在服务端拼回任何单机画像。

### 槽 1：更新检查与活跃计数（`GET /v1/latest`）

去重在客户端本地完成（`lastPingDay` / `lastPingWeek` / `lastPingMonth`），总长不足 70 字节：

```http
GET https://api.tools3000.org/v1/latest?v=1.6.4&a=x64&o=w11&l=zh&p=setup&d=1&w=0&m=0
```

| 参数 | 含义 | 允许白名单 |
| :--- | :--- | :--- |
| `v` | 当前软件版本号 | 严格 `X.Y.Z` |
| `a` | CPU 架构 | `x64`, `arm64` |
| `o` | Windows 系统大类 | `w10`..`w29`（原生向前兼容未来 Windows 新代际）, `ws` |
| `l` | 界面语言（16 语种） | `zh`, `zh-tw`, `en`, `ja`, `ko`, `ru`, `pt-br`, `es`, `de`, `fr`, `pl`, `tr`, `vi`, `it`, `id`, `ar` |
| `ol` | Windows 系统主语系（可选，零交叉关联） | `zh`, `zh-tw`, `en`, `ja`, `ko`, `ru`, `pt`, `es`, `de`, `fr`, `pl`, `tr`, `vi`, `it`, `id`, `ar`, `uk`, `nl`, `cs`, `th`, `hi`, `sv`, `hu`, `he`, `fa`, `other` |
| `p` | 分发形态 | `setup`, `portable`, `scoop`, `winget` |
| `d` / `w` / `m` | 本地日 / 周 / 月首次去重标记 | `0` 或 `1`（关闭匿名统计时全省略，零写库） |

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

剥离版本与所有硬件信息；仅在客户端首次使用满 **72 小时**后每月最多发送 1 次，避免首日默认配置污染：

```http
GET https://api.tools3000.org/v1/mod?f=cap,clp,dlg,gst,kc,sch,sp,te&ocr=winml_gpu&idx=500k_2m&c=1
```

| 参数 | 含义 | 允许白名单 |
| :--- | :--- | :--- |
| `f` | 当前已开启的内置主模块短码（逗号分隔去重） | `cap`, `sch`, `clp`, `gst`, `dlg`, `kc`, `sp`, `rb`, `te`, `pv`, `wm`, `cl`, `fl`, `ql` |
| `ocr` | 离线 OCR 最近实际运行的推理后端（绝不主动加载模型） | `none`, `winml_gpu`, `winml_cpu`, `opencv` |
| `idx` | 搜索快照索引条数粗桶（只读头部，绝不唤醒搜索服务） | `off`, `lt500k`, `500k_2m`, `gt2m` |
| `c` | 内置模块目录修订代号（用于新增功能分母隔离，非版本号） | 整数 `1`..`99` |

## 本地测试

```powershell
node --test infra/update-worker/test/worker.test.mjs
```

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

# 6. 发布上线（自动绑定自定义域 https://api.tools3000.org 并签发 HTTPS 证书）
npx wrangler deploy
```

## 接口清单

- `GET /v1/health`：公开健康检查（返回 `zero_pii: true`）。
- `GET /v1/latest`：更新检查缓存接口与活跃聚合计数（与 GitHub Release JSON 兼容，仅透传官方信任下载链接）。
- `GET /v1/env`：每月 1 次静态环境粗桶聚合接口（当场拆散为独立单维计数，0 原报文留存）。
- `GET /v1/mod`：满 72h 稳态内置模块启用态与引擎粗桶聚合接口（当场拆散为独立单维计数）。
- `GET /v1/public-stats`：面向官网公开统计页（`https://tools3000.org/stats.html`）的免 Token 只读聚合 JSON 接口，启用 CORS 与 5 分钟边缘缓存保护 D1 免费额度。
- `GET /v1/stats`：需携带 `Authorization: Bearer <STATS_TOKEN>` 或 `?token=<STATS_TOKEN>`，返回实时无缓存 JSON 聚合统计。
- `GET /stats`：需携带 `?token=<STATS_TOKEN>`，渲染零外部 CDN 深浅自适应私人统计看板。
