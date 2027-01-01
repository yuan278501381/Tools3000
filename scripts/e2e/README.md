# Tools3000 共享会话 E2E 自动化测试架构指南

> **架构目标**：面向未来所有既有与新增业务功能，以 **开放封闭原则 (OCP)** 实现“丢入一个 30 行 `.e2e.ps1` 即自动纳管 CAT-TIA、零 Win32 样板代码、共享宿主秒级复用、独立凭证精准缓存、故障隔离永不级联污染”。

---

## 1. 目录拓扑与分层职责

```text
scripts/e2e/
  README.md                               # 本架构指南与 30 行 Spec 模板
  harness/
    T3kE2EHarness.psm1                    # 单一共享 Win32 P/Invoke 与沙箱/重置屏障模块 (每会话仅编译 1 次)
    Run-T3kE2ESession.ps1                 # 领域共享会话运行器 (自动故障隔离熔断 + 单 Spec JSON 报告)
  specs/
    pin-autofit-border-and-guide.e2e.ps1  # [capture-studio] 超大 4K 贴图 85% 自动适配与 F1 引导闭环
    pin-note-focus-avoidance.e2e.ps1      # [capture-studio] 贴图备注零遮挡获焦打字与非模态二次标注
    pin-fine-zoom-alt-wheel.e2e.ps1       # [capture-studio] 非焦点悬停 Alt+滚轮 1% 精细缩放
    cinemazoom-cursor-sync.e2e.ps1        # [input-control]  CinemaZoom 激活与 Esc 光标恢复闭环
    recording-keycast.e2e.ps1             # [input-control]  按键回显过滤与录屏选区停靠闭环
```

---

## 2. Session Profile 选型矩阵

| `@t3k-e2e-session` | 适用业务域 | 预启插件与特性 |
| :--- | :--- | :--- |
| `capture-studio` | 截图、贴图、标注、边框、OCR、拼图、长截图、演播室 | `capture=true`，预分配 `Screenshot` / `Pin Paste` / `Record` 空闲热键 |
| `input-control` | CinemaZoom、聚光灯、按键回显、录屏联动、全局键鼠 | `capture=true` + `keycast=true` + `spotlight=cinema_zoom_ring`，放行注入键鼠 |
| `search-workspace` | 文件搜索、内容检索、工作区热键与面板 | `capture=false`，预分配 `Toggle Search` 空闲热键 |
| `isolated` (默认) | 冷启动生命周期、崩溃恢复、Mica 首帧、破坏性重启测试 | 每次独立拉起完整进程，绝不与其他测试共享宿主 |

---

## 3. 核心机制说明

1. **零重复编译与零重复冷启动**：CAT-TIA 引擎自动将所有 Cache-Miss 且同 `@t3k-e2e-session` 的 Spec 归并为 1 次 `Run-T3kE2ESession.ps1` 批次执行，全会话仅编译 1 次 `T3kE2EWin32`、仅冷启动 1 次 `Tools3000.exe`、仅挂载 1 组内核卫生审计 Sidecar。
2. **<100ms 重置屏障 (`Invoke-T3kResetBarrier`)**：每个 Spec 结束后自动关闭所有瞬态窗口（`CaptureOverlay`、`PinWindow`、`PinNotePopup`、`StudioPreviewWindow` 等），退场可见常驻浮层，释放潜在卡住的修饰键，兜底确保硬件光标 `CURSOR_SHOWING` 可见并清空剪贴板。
3. **故障隔离熔断器**：若某 Spec 抛异常或 `ResetBarrier` 检测到残留脏窗口/宿主卡死，运行器立即销毁并重建全新沙箱宿主，保障后续 Spec 100% 洁净隔离。
4. **单 Spec 级独立 CAT-TIA 缓存凭证**：即使 5 个 Spec 共享 1 次会话，CAT-TIA 仍依据 JSON 报告为每个通过的 Spec 独立签发 `e2e:<id>` 内容寻址凭证；修改任一模块代码，下次仅精准重跑受影响的 Spec。修改 `T3kE2EHarness.psm1` 或 `Run-T3kE2ESession.ps1` 时，Fail-Closed 机制会自动令所有共享会话 Spec 缓存失效复验。

---

## 4. 30 行 Drop-In 新 Spec 模板（复制即用）

在 `scripts/e2e/specs/` 下新建 `<feature-name>.e2e.ps1`，无需修改任何注册表或调度脚本即可自动被 `node scripts/cat-tia/engine.mjs --scope e2e` 发现与执行：

```powershell
# @t3k-e2e-id: my-new-feature
# @t3k-e2e-session: capture-studio
# @t3k-e2e-profile: capture-studio
# @t3k-e2e-tier: release
# @t3k-e2e-order: 46
# @t3k-e2e-depends: t3k-app, t3k-overlay-host, t3k-capture-grab
# @t3k-e2e-paths: crates/t3k-capture-grab, crates/t3k-overlay-host, scripts/e2e/specs/my-new-feature.e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-desc: 一句话说明本 E2E 验证的核心业务闭环

function Invoke-T3kE2ESpec {
    param([Parameter(Mandatory = $true)][psobject]$Session)

    Write-Host "[1/2] 触发 Screenshot 热键并断言截屏覆盖层可见..."
    [void](Invoke-T3kHotkeyByLogName -Session $Session -HotkeyName "Screenshot")
    $overlay = Wait-T3kWindow -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 5000
    Assert-T3kCondition -Condition ($overlay -ne [IntPtr]::Zero) -Message "截屏覆盖层未出现"

    Write-Host "[2/2] 按 Esc 洁净退出覆盖层..."
    Send-T3kKeyChord -Key 0x1B -Session $Session
    $gone = Wait-T3kWindowGone -Session $Session -ClassName "Tools3000_CaptureOverlay" -TimeoutMs 3000
    Assert-T3kCondition -Condition $gone -Message "按 Esc 后截屏覆盖层未关闭"
    Write-Host "[OK] my-new-feature 全闭环通过！"
}
```

---

## 5. 本地快捷调试命令

```powershell
# 1. 查看 CAT-TIA 计划与会话归属（零执行）
node scripts/cat-tia/engine.mjs --mode plan --scope e2e

# 2. 直接单跑某一个共享会话或多个指定 Spec
pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/e2e/harness/Run-T3kE2ESession.ps1 `
  -SessionName capture-studio `
  -ExePath deploy_dist/Tools3000.exe `
  -SpecFiles scripts/e2e/specs/pin-autofit-border-and-guide.e2e.ps1,scripts/e2e/specs/pin-note-focus-avoidance.e2e.ps1

# 3. 通过 CAT-TIA 引擎执行全量或缓存增量 E2E
node scripts/cat-tia/engine.mjs --mode release --scope e2e --exe deploy_dist/Tools3000.exe
```
