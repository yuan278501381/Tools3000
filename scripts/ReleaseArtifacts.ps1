# 本地预发试跑与云端发版流水线共享的产物目录安全清理策略（纯 Rust 终局产物边界）。
function Remove-ProjectArtifactDirectorySafely {
    param(
        [Parameter(Mandatory = $true)][string]$ProjectRoot,
        [Parameter(Mandatory = $true)][string]$RelativePath
    )

    $RootPath = [System.IO.Path]::GetFullPath($ProjectRoot).TrimEnd('\')
    $TargetPath = [System.IO.Path]::GetFullPath((Join-Path $RootPath $RelativePath))
    $AllowedPaths = @("Output", "deploy_dist", "release_assets", "deploy_symbols") |
        ForEach-Object { [System.IO.Path]::GetFullPath((Join-Path $RootPath $_)) }
    if (-not ($AllowedPaths | Where-Object {
            $_.Equals($TargetPath, [System.StringComparison]::OrdinalIgnoreCase)
        })) {
        throw "拒绝清理发布产物白名单之外的目录: $TargetPath"
    }
    # 递归删除前逐层校验路径分段，防止通过符号链接/联接点误删外部目录。
    $CurrentPath = $TargetPath
    while (-not $CurrentPath.Equals($RootPath, [System.StringComparison]::OrdinalIgnoreCase)) {
        if (Test-Path -LiteralPath $CurrentPath) {
            $Item = Get-Item -LiteralPath $CurrentPath -Force
            if (($Item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "拒绝跨越重解析点清理目录: $CurrentPath"
            }
        }
        $CurrentPath = [System.IO.Path]::GetDirectoryName($CurrentPath)
    }
    if (Test-Path -LiteralPath $TargetPath) {
        Remove-Item -LiteralPath $TargetPath -Recurse -Force
    }
}
