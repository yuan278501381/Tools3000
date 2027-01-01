<#
.SYNOPSIS
Tools3000 官方 CLI 安装管理工具 (Official CLI Installer & Lifecycle Manager)

.DESCRIPTION
支持一键静默安装、自定义路径安装、开机自启配置、便携版运行与静默卸载。

.EXAMPLE
.\install.ps1                          # 默认极速静默安装并自动启动
.\install.ps1 -Silent                  # 静默安装
.\install.ps1 -Dir "D:\Apps\Tools3000" # 安装到指定目录
.\install.ps1 -Uninstall               # 静默卸载
.\install.ps1 -Uninstall -KeepPersonalData # 静默卸载并保留个人数据
.\install.ps1 -Portable                # 直接以绿色便携版运行
.\install.ps1 -Rebuild                 # 重新编译后立即静默安装并启动
#>

param (
    [switch]$Silent = $true,              # 静默安装模式 (默认开启)
    [switch]$VerySilent = $true,          # 完全无感静默安装 (无弹窗打扰)
    [switch]$Launch = $true,              # 安装完成后自动启动应用 (默认开启)
    [string]$Dir = "",                    # 自定义安装路径 (留空默认: C:\Program Files\Tools3000)
    [switch]$DesktopIcon = $false,        # 创建桌面图标
    [switch]$AutoStart = $false,          # 显式配置开机自启动
    [switch]$Uninstall = $false,          # 执行静默卸载流程
    [switch]$KeepPersonalData = $false,   # 卸载时保留全部个人数据
    [switch]$Portable = $false,           # 运行绿色便携版
    [switch]$Rebuild = $false,            # 先执行增量编译打包再安装
    [switch]$FlushIconCache = $false      # 深度刷新 Windows Explorer 图标缓存并重启资源管理器
)

$ErrorActionPreference = "Stop"
$ScriptFileDir = Split-Path -Parent $MyInvocation.MyCommand.Definition
$RepoCandidate = Split-Path -Parent (Split-Path -Parent $ScriptFileDir)
$ScriptDir = if ((-not (Test-Path -LiteralPath (Join-Path $ScriptFileDir "VERSION"))) -and (Test-Path -LiteralPath (Join-Path $RepoCandidate "VERSION"))) {
    $RepoCandidate
} else {
    $ScriptFileDir
}
Set-Location $ScriptDir

$TraceID = [guid]::NewGuid().ToString("N").Substring(0, 8)
$OutputDir = Join-Path $ScriptDir "Output"
$DeployDistExe = Join-Path $ScriptDir "deploy_dist\Tools3000.exe"

function Get-NativeHostArch {
    $rawArch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    if ($rawArch -and $rawArch.ToUpperInvariant().Contains("ARM64")) {
        return "arm64"
    }
    return "x64"
}

function Resolve-LatestSetupExe {
    $arch = Get-NativeHostArch
    $versionFile = Join-Path $ScriptDir "VERSION"
    $projectVer = if (Test-Path -LiteralPath $versionFile) { (Get-Content -LiteralPath $versionFile -Raw).Trim() } else { "" }
    $defaultName = if ($projectVer -match '^\d+\.\d+\.\d+(?:-(?:alpha|beta|rc)\.\d+)?$') {
        if ($arch -eq "arm64") { "Tools3000-v$projectVer-Setup-arm64.exe" } else { "Tools3000-v$projectVer-Setup.exe" }
    } else {
        if ($arch -eq "arm64") { "Tools3000-v0.0.0-Setup-arm64.exe" } else { "Tools3000-v0.0.0-Setup.exe" }
    }
    $fallbackPath = Join-Path $OutputDir $defaultName
    if (-not (Test-Path -LiteralPath $OutputDir)) {
        return $fallbackPath
    }

    $candidates = @(Get-ChildItem -LiteralPath $OutputDir -Filter "Tools3000*Setup*.exe" -File -ErrorAction SilentlyContinue | Where-Object {
        if ($arch -eq "arm64") {
            $_.Name -match "(?i)arm64"
        } else {
            $_.Name -notmatch "(?i)arm64"
        }
    } | Sort-Object LastWriteTimeUtc -Descending)

    if ($candidates.Count -gt 0) {
        return $candidates[0].FullName
    }
    return $fallbackPath
}

function Resolve-InstalledAppDirectory {
    $UninstallKeys = @(
        "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Tools3000_is1",
        "HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Tools3000_is1",
        "HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Tools3000_is1"
    )
    foreach ($k in $UninstallKeys) {
        if (Test-Path $k) {
            $props = Get-ItemProperty -Path $k -ErrorAction SilentlyContinue
            if ($props) {
                foreach ($propName in @("InstallLocation", "Inno Setup: App Path")) {
                    $rawLoc = $props.$propName
                    if ($rawLoc) {
                        $trimmed = $rawLoc.Trim().Trim('"').TrimEnd('\', '/')
                        if ($trimmed -and (Test-Path -LiteralPath $trimmed)) {
                            return $trimmed
                        }
                    }
                }
                if ($props.UninstallString) {
                    $uninstExe = $props.UninstallString.Trim('"')
                    $parentDir = Split-Path -Parent $uninstExe
                    if ($parentDir -and (Test-Path -LiteralPath $parentDir)) {
                        return $parentDir
                    }
                }
            }
        }
    }
    return (Join-Path $env:ProgramFiles "Tools3000")
}

$SetupExe = Resolve-LatestSetupExe

function Format-InnoSetupArgument {
    param (
        [Parameter(Mandatory = $true)]
        [string]$FlagName,
        [Parameter(Mandatory = $true)]
        [string]$Value
    )
    if ($Value -match '[\r\n\0"]') {
        throw "安装参数 $FlagName 包含非法控制字符或双引号: $Value"
    }
    # 按 Win32 CommandLineToArgvW 规则转义闭合引号前的末尾反斜杠，彻底阻断引号吞噬与参数注入
    $Escaped = [regex]::Replace($Value, '(\\+)$', '$1$1')
    return "$FlagName=""$Escaped"""
}

function Write-CliLog ($Message, $Level = "INFO") {
    $TimeStamp = (Get-Date).ToString("yyyy-MM-dd HH:mm:ss")
    $Color = switch ($Level) {
        "INFO" { "Cyan" }
        "WARN" { "Yellow" }
        "ERROR" { "Red" }
        "SUCCESS" { "Green" }
        default { "White" }
    }
    Write-Host "[$TimeStamp] [$TraceID] [$Level] $Message" -ForegroundColor $Color
}

Write-Host "=======================================================" -ForegroundColor Cyan
Write-Host "   Tools3000 Official CLI Installer & Manager (2026)   " -ForegroundColor Cyan
Write-Host "   Copyright (c) 2026 Yy1 (@yuan278501381)             " -ForegroundColor DarkGray
Write-Host "=======================================================" -ForegroundColor Cyan

# 1. 便携版模式
if ($Portable) {
    if (-not (Test-Path $DeployDistExe)) {
        Write-CliLog "便携版未就绪，正在快速构建..." "WARN"
        & pwsh.exe -File (Join-Path $ScriptDir "deploy.ps1") -Quick -SkipInstaller
        if ($LASTEXITCODE -ne 0) {
            Write-CliLog "便携版构建失败 (退出码: $LASTEXITCODE)！" "ERROR"
            exit $LASTEXITCODE
        }
    }
    Write-CliLog "正在以绿色便携版启动 Tools3000..." "INFO"
    Start-Process -FilePath $DeployDistExe
    Write-CliLog "Tools3000 便携版已启动！" "SUCCESS"
    exit 0
}

# 2. 卸载模式（统一委托至同级 uninstall.ps1 单一事实源；CLI 卸载默认清个人数据，除非传入 -KeepPersonalData）
if ($Uninstall) {
    $UninstallScript = Join-Path $ScriptFileDir "uninstall.ps1"
    if (-not (Test-Path -LiteralPath $UninstallScript -PathType Leaf)) {
        Write-CliLog "未找到统一卸载脚本: $UninstallScript" "ERROR"
        exit 1
    }
    Write-CliLog "正在委托统一卸载入口: $UninstallScript" "INFO"
    $UninstallParams = @{ Silent = $true }
    if ($KeepPersonalData) {
        $UninstallParams["KeepPersonalData"] = $true
    }
    & $UninstallScript @UninstallParams
    exit $LASTEXITCODE
}

# 3. 重新构建请求
$SetupExe = Resolve-LatestSetupExe
$IsSetupStale = (Test-Path $DeployDistExe) -and (Test-Path $SetupExe) -and ((Get-Item $DeployDistExe).LastWriteTimeUtc -gt (Get-Item $SetupExe).LastWriteTimeUtc.AddSeconds(2))
if ($Rebuild -or -not (Test-Path $SetupExe) -or $IsSetupStale) {
    Write-CliLog "安装包不存在或指定了 -Rebuild，开始执行增量编译与打包..." "INFO"
    & pwsh.exe -File (Join-Path $ScriptDir "deploy.ps1") -Quick
    if ($LASTEXITCODE -ne 0) {
        Write-CliLog "构建或自动化门禁未通过 (退出码: $LASTEXITCODE)，已阻断安装以防旧版本覆盖！" "ERROR"
        exit $LASTEXITCODE
    }
    $SetupExe = Resolve-LatestSetupExe
}

if (-not (Test-Path $SetupExe)) {
    Write-CliLog "未找到安装包文件: $SetupExe" "ERROR"
    exit 1
}

# 4. 执行 CLI 静默安装
Write-CliLog "正在执行 Tools3000 CLI 自动化安装..." "INFO"
$InstallArgs = @()
if ($VerySilent) {
    $InstallArgs += "/VERYSILENT"
    $InstallArgs += "/SUPPRESSMSGBOXES"
} elseif ($Silent) {
    $InstallArgs += "/SILENT"
    $InstallArgs += "/SUPPRESSMSGBOXES"
}

$InstallArgs += "/NORESTART"
$InstallArgs += "/NOCLOSEAPPLICATIONS"
$InstallArgs += "/NORESTARTAPPLICATIONS"

if ($Dir) {
    $InvalidChars = [System.IO.Path]::GetInvalidPathChars()
    if ($Dir.IndexOfAny($InvalidChars) -ge 0 -or $Dir.Contains('"')) {
        Write-CliLog "自定义安装目录包含非法路径字符: $Dir" "ERROR"
        exit 1
    }
    $NormalizedDir = [System.IO.Path]::GetFullPath($Dir)
    if ($NormalizedDir.Length -gt 3) {
        $NormalizedDir = $NormalizedDir.TrimEnd('\', '/')
    }
    $InstallArgs += Format-InnoSetupArgument -FlagName "/DIR" -Value $NormalizedDir
    Write-CliLog "自定义安装目录: $NormalizedDir" "INFO"
}

$tasks = @()
if ($DesktopIcon) {
    $tasks += "desktopicon"
}

$existingTask = Get-ScheduledTask -TaskPath "\Tools3000\" -TaskName "Autorun for $env:USERNAME" -ErrorAction SilentlyContinue
$hasActiveTask = ($null -ne $existingTask) -and ($existingTask.State -ne 'Disabled')
$hasRunEntry = $null -ne (Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "Tools3000" -ErrorAction SilentlyContinue)
$runDisabledByOs = $false
if ($hasRunEntry) {
    $approved = (Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" -Name "Tools3000" -ErrorAction SilentlyContinue).Tools3000
    if ($approved -and $approved.Length -ge 4 -and (($approved[0] -band 1) -ne 0)) {
        $runDisabledByOs = $true
    }
}
$hasExistingAutoStart = $hasActiveTask -or ($hasRunEntry -and (-not $runDisabledByOs))

if ($AutoStart -or $hasExistingAutoStart) {
    $tasks += "autostart"
}

if ($tasks.Count -gt 0) {
    $InstallArgs += Format-InnoSetupArgument -FlagName "/TASKS" -Value ($tasks -join ',')
}

$LogDir = Join-Path $ScriptDir "deploy_logs"
if (-not (Test-Path -LiteralPath $LogDir)) {
    New-Item -ItemType Directory -Path $LogDir -Force | Out-Null
}
$LogFilePath = Join-Path $LogDir "install_cli_$TraceID.log"
$InstallArgs += Format-InnoSetupArgument -FlagName "/LOG" -Value $LogFilePath

Write-CliLog "启动安装进程: $SetupExe" "INFO"
Write-CliLog "参数: $($InstallArgs -join ' ')" "INFO"

# 执行安装前预先安全终止正在运行的旧实例，杜绝安装包文件锁定
sc.exe stop Tools3000_SearchService 2>$null | Out-Null
taskkill /F /T /IM Tools3000.exe 2>$null | Out-Null
taskkill /F /T /IM Tools3000_GpuiHost.exe 2>$null | Out-Null
taskkill /F /T /IM Tools3000_Overlay.exe 2>$null | Out-Null
taskkill /F /T /IM Tools3000_Worker.exe 2>$null | Out-Null
taskkill /F /T /IM Tools3000_Service.exe 2>$null | Out-Null
taskkill /F /T /IM Tools3000_Picasa_Viewer.exe 2>$null | Out-Null
taskkill /F /T /IM tools3000-cli.exe 2>$null | Out-Null
taskkill /F /T /IM Tools3000_WindowKit.exe 2>$null | Out-Null
taskkill /F /T /IM Tools3000_MediaWorker.exe 2>$null | Out-Null
Start-Sleep -Milliseconds 400


# 执行安装
$pinfo = New-Object System.Diagnostics.ProcessStartInfo
$pinfo.FileName = $SetupExe
$pinfo.Arguments = $InstallArgs -join " "
$pinfo.Verb = "runas"
$pinfo.UseShellExecute = $true

try {
    $p = [System.Diagnostics.Process]::Start($pinfo)
    $p.WaitForExit()
    if ($p.ExitCode -eq 0) {
        Write-CliLog "=======================================================" "SUCCESS"
        Write-CliLog "Tools3000 CLI 安装成功！" "SUCCESS"
        Write-CliLog "安装日志: $LogFilePath" "INFO"

        # 强制通知 Windows Shell 刷新图标与关联缓存，确保桌面与任务栏即刻呈现纯透明立体 T 徽标
        try {
            Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class ShellIconCache {
    [DllImport("shell32.dll", CharSet = CharSet.Auto, SetLastError = true)]
    public static extern void SHChangeNotify(uint wEventId, uint uFlags, IntPtr dwItem1, IntPtr dwItem2);
}
"@ -ErrorAction SilentlyContinue
            [ShellIconCache]::SHChangeNotify(0x08000000, 0, [IntPtr]::Zero, [IntPtr]::Zero)
        } catch { }

        if ($FlushIconCache) {
            $FlushScript = Join-Path $ScriptDir "scripts\flush_icon_cache.ps1"
            if (Test-Path $FlushScript) {
                Write-CliLog "正在执行图标缓存深度冲刷并重置资源管理器..." "INFO"
                & $FlushScript -RestartExplorer
            }
        }

        if ($Launch) {
            $ResolvedInstallDir = if ($Dir) { [System.IO.Path]::GetFullPath($Dir) } else { Resolve-InstalledAppDirectory }
            $TargetExe = Join-Path $ResolvedInstallDir "Tools3000.exe"
            if (Test-Path $TargetExe) {
                Write-CliLog "正在启动应用: $TargetExe" "INFO"
                $launched = $false
                $currentUserName = $env:USERNAME
                $taskCandidates = @(
                    "\Tools3000\Autorun for $currentUserName"
                )

                # 优先通道：通过用户交互式计划任务穿透拉起，确保 100% 注入当前用户的 winsta0\default 物理桌面
                foreach ($taskName in $taskCandidates) {
                    try {
                        $null = schtasks /query /tn "$taskName" 2>&1
                        if ($LASTEXITCODE -eq 0) {
                            # 防僵尸阻断：若历史旧实例卡在退出析构导致计划任务仍处于 Running 状态，
                            # MultipleInstances=IgnoreNew 会静默丢弃 /run 请求；先显式 /end 收割残留任务再拉起新二进制。
                            $null = schtasks /end /tn "$taskName" 2>&1
                            for ($w = 0; $w -lt 15; $w++) {
                                $st = (Get-ScheduledTask -TaskPath "\Tools3000\" -TaskName "Autorun for $currentUserName" -ErrorAction SilentlyContinue).State
                                if ($st -ne 'Running') { break }
                                Start-Sleep -Milliseconds 100
                            }
                            $null = schtasks /run /tn "$taskName" 2>&1
                            if ($LASTEXITCODE -eq 0) {
                                for ($v = 0; $v -lt 25; $v++) {
                                    $live = @(Get-Process -Name "Tools3000" -ErrorAction SilentlyContinue | Where-Object { $_.Threads.Count -gt 1 })
                                    if ($live.Count -gt 0) {
                                        $launched = $true
                                        break
                                    }
                                    Start-Sleep -Milliseconds 100
                                }
                                if ($launched) {
                                    Write-CliLog "已通过交互式计划任务 ($taskName) 穿透拉起应用至物理桌面！" "SUCCESS"
                                    break
                                }
                            }
                        }
                    } catch {
                        # 计划任务不可用时安全回退
                    }
                }

                if (-not $launched) {
                    $appInfo = New-Object System.Diagnostics.ProcessStartInfo
                    $appInfo.FileName = $TargetExe
                    $appInfo.Verb = "runas"
                    $appInfo.UseShellExecute = $true
                    try {
                        [System.Diagnostics.Process]::Start($appInfo) | Out-Null
                    } catch {
                        Start-Process -FilePath $TargetExe
                    }
                    Write-CliLog "Tools3000 已启动并就绪！" "SUCCESS"
                }
            }
        }
        Write-Host "=======================================================" -ForegroundColor Green
    } else {
        Write-CliLog "安装程序退出，错误码: $($p.ExitCode)" "ERROR"
        exit $p.ExitCode
    }
} catch {
    Write-CliLog "安装执行失败: $_" "ERROR"
    exit 1
}
