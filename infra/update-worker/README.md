# Tools3000 Zero-PII Update Gateway & Active Counter (`api.tools3000.org`)

本目录包含 Tools3000 官方边缘更新缓存网关与零隐私聚合活跃计数的完整服务端源码，运行于 Cloudflare Workers + D1（免费层 \$0/月），100% 开源可审计。

## 核心价值

1. **彻底消除 GitHub API 403 限流**：边缘缓存 `api.github.com/repos/yuan278501381/Tools3000/releases/latest`（5 分钟双层缓存 + ETag `If-None-Match` + 陈旧缓存容灾），国内与共享代理用户检查更新毫秒级稳定响应。
2. **真·零隐私全渠道活跃统计**：覆盖 GitHub Releases、Winget、Scoop、镜像站与绿色便携包等全部渠道，帮助独立开发者了解大致日活 / 周活 / 月活与架构/语种分布。

## 零隐私契约（可抓包逐字节审计）

- **不读取、不记录、不存储用户 IP**（源码中零 `CF-Connecting-IP` / `X-Forwarded-For` 访问，`wrangler.toml` 显式关闭 `observability` 默认日志）。
- **不生成、不发送任何设备 ID / UUID / 机器指纹 / Cookie / 用户名**。
- **不采集任何功能使用行为**（不统计搜了什么、截了什么、运行多久）。
- 去重完全在客户端本地完成：客户端在 `config.json` 中只记录 `lastPingDay`、`lastPingWeek`、`lastPingMonth` 三个日期字符串，仅当今天/本周/本月首次检查更新时附带布尔标记 `d=1` / `w=1` / `m=1`。

客户端完整请求示例（总长不足 60 字节）：

```http
GET https://api.tools3000.org/v1/latest?v=1.5.9&a=x64&o=w11&l=zh&p=setup&d=1&w=0&m=0
```

| 参数 | 含义 | 允许白名单 |
| :--- | :--- | :--- |
| `v` | 当前软件版本号 | 严格 `X.Y.Z` |
| `a` | CPU 架构 | `x64`, `arm64` |
| `o` | Windows 系统大类 | `w10`, `w11`, `ws` |
| `l` | 界面语言 | `zh`, `zh-tw`, `en`, `ja`, `ko`, `ru`, `pt-br`, `es` |
| `p` | 分发形态 | `setup`, `portable`, `scoop`, `winget` |
| `d` / `w` / `m` | 本地日 / 周 / 月首次去重标记 | `0` 或 `1`（关闭匿名统计时全省略，零写库） |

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
- `GET /v1/latest`：更新检查缓存接口（与 GitHub Release JSON 兼容，仅透传官方信任下载链接）。
- `GET /v1/stats`：需携带 `Authorization: Bearer <STATS_TOKEN>` 或 `?token=<STATS_TOKEN>`，返回 JSON 聚合统计。
- `GET /stats`：需携带 `?token=<STATS_TOKEN>`，渲染零外部 CDN 深浅自适应私人统计看板。
