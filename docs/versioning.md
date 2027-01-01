# Tools3000 版本管理

Tools3000 的产品版本采用稳定 SemVer（`MAJOR.MINOR.PATCH`），唯一事实源是仓库
根目录的 `VERSION` 文件。发布新版本时只修改这一行，禁止在构建过程中批量替换
源码里的版本字符串。

版本由以下消费者自动读取或通过发版脚本同步：

- Rust Workspace（根目录 `Cargo.toml` `[workspace.package]`、50 个子 Crate 继承 `version.workspace = true` 及打包 `.manifest`）；
- `deploy.ps1` 将版本传给 Inno Setup，并用于安装包、便携包与符号包产物命名；
- `scripts/verify-version.ps1` 校验 `VERSION`、标签、全仓子 Crate 与 `.manifest` 版本单一事实源 100% 一致。

发布步骤（本地试跑 + 云端正式发版双阶段）：

1. 在短期语义分支补齐双语用户向 `docs/RELEASE_NOTES_vX.Y.Z.md` 并完成提交。
2. 运行 `pwsh scripts/release.ps1 -StageOnly -Install` 完成版本预升、本地编译、签名、全量门禁与装机实测（全程不触碰 `main` / Tag / GitHub）。
3. 本机实测确认无误后，运行 `pwsh scripts/release.ps1 -CloudRelease` 合入 `main` 并触发 `.github/workflows/release.yml` 官方云端流水线，自动产出带 `SHA256SUMS.txt.sig`（Ed25519）与 SLSA Build Provenance 的不可变正式版。

正式版（Stable）已代码级禁止从本机直接发布至 GitHub Release；如果版本格式、发布标签或构建输入不一致，本地与云端门禁会立即失败。
