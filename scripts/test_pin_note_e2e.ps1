# -----------------------------------------------------------------------------
# test_pin_note_e2e.ps1 — 向后兼容薄包装器（不携带 @t3k-e2e-id，避免 CAT-TIA 重复发现）
# 实际用例已迁移至共享会话 Spec: scripts/e2e/specs/pin-note-focus-avoidance.e2e.ps1
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = ""
)

$ErrorActionPreference = "Stop"
$runner = Join-Path $PSScriptRoot "e2e\harness\Run-T3kE2ESession.ps1"
$spec = Join-Path $PSScriptRoot "e2e\specs\pin-note-focus-avoidance.e2e.ps1"

$argsList = @("-SessionName", "capture-studio", "-ConfigProfile", "capture-studio", "-SpecFiles", $spec)
if (-not [string]::IsNullOrWhiteSpace($ExePath)) {
    $argsList += @("-ExePath", $ExePath)
}

& pwsh.exe -NoProfile -ExecutionPolicy Bypass -File $runner @argsList
exit $LASTEXITCODE
