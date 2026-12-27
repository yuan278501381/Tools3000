---
name: asset-boundaries
description: >-
  Tools3000 dual-repo asset physical boundaries (tools3000-assets vs main repo)
  and static gate check-asset-boundaries.mjs size/extension ratchets. Use whenever
  adding images, GIFs, audio, media, model weights, test fixtures, or large files
  to the repository, or updating README/website media links.
---

# 双仓资产物理边界与仓库洁癖铁律

本规范由第 10 重静态门禁 `scripts/gates/check-asset-boundaries.mjs`（已纳入 `run-static-gates.mjs` 与 CAT-TIA 自发现）全链路自动阻断：

## 1. 核心判别准则
- 仅「删除会导致编译产物 `Tools3000.exe` 运行功能残缺」的最小构建/运行必需嵌入物允许进入 `Tools3000` 主仓；
- 一切面向展示、文档、营销、音视频、重型测试样本与外置模型的非构建必需二进制介质，必须 **100% 写入独立公开资产仓 `https://github.com/yuan278501381/tools3000-assets`** 并通过 **`https://assets.tools3000.org/`** 引用。

## 2. 硬禁红线与单向棘轮
1. **文档媒体清零**：主仓 `docs/images/**` 永久保持 **0 个追踪文件**；`README*.md`、`docs/**`、`docs/site/*.html` 与 `.github/workflows/pages.yml` 严禁任何本地相对媒体路径或回指主仓 `docs/images` 的外链。
2. **严禁非源码重型扩展名**：全仓严禁追踪音视频/动图（`.mp4/.webm/.gif/.webp/.mp3` 等）、模型权重与编译产物（`.onnx/.gguf/.exe/.dll/.pdb/.zip/.7z` 等）及重型原始图像/文档样本（`.pdf/.psd/.raw/.heic/.avif` 等）。
3. **位图目录白名单与单文件上限**：
   - 位图资产仅限 `resources/`、`src/<mod>/assets/` 与存量 `tests/fixtures/ocr/`；
   - 默认二进制单文件硬上限 **`512 KB`**（仅显式豁免单字重字体 `noto-sans-sc-500.woff2` 与 `t3k_opencc.bin`）；
   - 音效 `.wav` 上限 **`300 KB`**；
   - 全仓任意追踪单文件硬上限 **`2.00 MB`**（含文本/日志/归档文件，防止超大历史文件撑爆主仓）。
4. **存量目录单向防膨胀棘轮**：
   - `tests/fixtures/ocr/` 封顶 **`<= 36 文件 / 8.70 MB`**（未来新增重型测试样本统一放 `tools3000-assets/test-fixtures/` + Manifest 按需缓存至 `C:\DevCache`；其他新增 `tests/fixtures/` 单文件 `<= 200 KB`）；
   - `resources/` 二进制总预算封顶 **`<= 10.00 MB`**。

## 3. 验证命令
修改后必须执行：
```powershell
node scripts/gates/check-asset-boundaries.mjs
```
