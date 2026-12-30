<#
.SYNOPSIS
Tools3000 官方 CLI 静默卸载工具 (Official CLI Uninstaller)

.DESCRIPTION
检索系统注册表与标准安装路径，自动优雅停止运行实例，并以 /VERYSILENT 模式彻底清理安装目录与服务。

.EXAMPLE
.\uninstall.ps1
.\uninstall.cmd
.\uninstall.ps1 -KeepPersonalData
#>

param (
    [switch]$KeepPersonalData = $false,   # 保留配置、日志、转储、索引、历史、截图和录屏
    [switch]$Force = $false               # 强制杀死残留进程
)

$ErrorActionPreference = "Stop"
$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Definition
Set-Location $ScriptDir

$TraceID = [guid]::NewGuid().ToString("N").Substring(0, 8)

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
Write-Host "   Tools3000 Official CLI Uninstaller (2026)           " -ForegroundColor Cyan
Write-Host "   Copyright (c) 2026 Yy1 (@yuan278501381)             " -ForegroundColor DarkGray
Write-Host "=======================================================" -ForegroundColor Cyan

# 1. 毫秒级极速停止运行中的 Tools3000 全套 7 域纯 Rust（及历史兼容）进程树
Write-CliLog "正在检测运行中的 Tools3000 进程..." "INFO"
$ActiveProcs = Get-Process -Name "Tools3000", "Tools3000_Service", "Tools3000_Picasa_Viewer", "Tools3000_GpuiHost", "Tools3000_Overlay", "Tools3000_Worker", "tools3000-cli", "Tools3000_WindowKit", "Tools3000_MediaWorker" -ErrorAction SilentlyContinue
if ($ActiveProcs) {
    Write-CliLog "检测到运行中的实例，正在极速终止进程树..." "INFO"
    taskkill.exe /F /T /IM Tools3000.exe 2>$null | Out-Null
    taskkill.exe /F /T /IM Tools3000_Service.exe 2>$null | Out-Null
    taskkill.exe /F /T /IM Tools3000_Picasa_Viewer.exe 2>$null | Out-Null
    taskkill.exe /F /T /IM Tools3000_GpuiHost.exe 2>$null | Out-Null
    taskkill.exe /F /T /IM Tools3000_Overlay.exe 2>$null | Out-Null
    taskkill.exe /F /T /IM Tools3000_Worker.exe 2>$null | Out-Null
    taskkill.exe /F /T /IM tools3000-cli.exe 2>$null | Out-Null
    taskkill.exe /F /T /IM Tools3000_WindowKit.exe 2>$null | Out-Null
    taskkill.exe /F /T /IM Tools3000_MediaWorker.exe 2>$null | Out-Null
}
$svc = Get-Service -Name "Tools3000_SearchService" -ErrorAction SilentlyContinue
if ($svc -and $svc.Status -ne [System.ServiceProcess.ServiceControllerStatus]::Stopped) {
    Stop-Service -Name "Tools3000_SearchService" -Force -NoWait -ErrorAction SilentlyContinue
}

# 2. 检索卸载程序路径
$UninstallKeys = @(
    "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Tools3000_is1",
    "HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Tools3000_is1",
    "HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Tools3000_is1"
)
$UninstallerPath = ""
foreach ($k in $UninstallKeys) {
    if (Test-Path $k) {
        $val = (Get-ItemProperty -Path $k -ErrorAction SilentlyContinue).UninstallString
        if ($val) {
            $UninstallerPath = $val.Trim('"')
            break
        }
    }
}

if (-not $UninstallerPath -or -not (Test-Path $UninstallerPath)) {
    $DefaultUninstaller = "C:\Program Files\Tools3000\unins000.exe"
    if (Test-Path $DefaultUninstaller) {
        $UninstallerPath = $DefaultUninstaller
    }
}

if ($UninstallerPath -and (Test-Path $UninstallerPath)) {
    Write-CliLog "定位到卸载程序: $UninstallerPath" "INFO"
    Write-CliLog "正在执行一键静默无感卸载..." "INFO"
    
    $pinfo = New-Object System.Diagnostics.ProcessStartInfo
    $pinfo.FileName = $UninstallerPath
    $pinfo.Arguments = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART"
    if ($KeepPersonalData) {
        $pinfo.Arguments += " /KEEPPERSONALDATA"
    }
    $pinfo.Verb = "runas"
    $pinfo.UseShellExecute = $true

    try {
        $p = [System.Diagnostics.Process]::Start($pinfo)
        $p.WaitForExit()
        if ($p.ExitCode -eq 0) {
            Write-CliLog "Tools3000 主程序与系统服务已成功卸载！" "SUCCESS"
            $InstallDir = Split-Path -Parent $UninstallerPath
            if ($InstallDir -and (Test-Path -LiteralPath $InstallDir)) {
                Remove-Item -LiteralPath $InstallDir -Recurse -Force -ErrorAction SilentlyContinue
            }
        } else {
            Write-CliLog "卸载退出代码: $($p.ExitCode)" "WARN"
        }
    } catch {
        Write-CliLog "卸载调用失败: $_" "ERROR"
        exit 1
    }
} else {
    Write-CliLog "未在注册表或默认路径检测到 Tools3000 安装包记录，执行绿色/便携与残留深度清理..." "WARN"
    $svc = Get-Service -Name "Tools3000_SearchService" -ErrorAction SilentlyContinue
    if ($svc) {
        sc.exe delete Tools3000_SearchService 2>$null | Out-Null
    }
    try {
        $ts = New-Object -ComObject "Schedule.Service"
        $ts.Connect()
        $folder = $ts.GetFolder("\Tools3000")
        $tasks = $folder.GetTasks(0)
        for ($i = $tasks.Count; $i -ge 1; $i--) {
            $folder.DeleteTask($tasks.Item($i).Name, 0)
        }
        $root = $ts.GetFolder("\")
        $root.DeleteFolder("Tools3000", 0)
    } catch {
        schtasks.exe /delete /tn "Tools3000\Autorun for $env:USERNAME" /f 2>$null | Out-Null
    }
    Remove-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "Tools3000" -ErrorAction SilentlyContinue

    # 便携模式卸载回退：优先调用同级或已知路径看图器静默注销，并兜底清理 HKCU 下全部 41 个支持格式与注册项
    $ViewerCandidates = @(
        (Join-Path $ScriptDir "Tools3000_Picasa_Viewer.exe"),
        (Join-Path $ScriptDir "deploy_dist\Tools3000_Picasa_Viewer.exe"),
        "C:\Program Files\Tools3000\Tools3000_Picasa_Viewer.exe"
    ) | Select-Object -Unique
    foreach ($Candidate in $ViewerCandidates) {
        if ($Candidate -and (Test-Path -LiteralPath $Candidate -PathType Leaf)) {
            try {
                & $Candidate --unregister-silent 2>$null | Out-Null
                Write-CliLog "已通过看图器执行静默注销文件关联: $Candidate" "INFO"
            } catch { }
            break
        }
    }

    $ProgId = "Tools3000.PicasaViewer"
    $SupportedExts = @(
        "jpg", "jpeg", "jpe", "jfif", "pjpeg",
        "png", "apng", "webp", "gif",
        "bmp", "dib", "rle", "ico", "cur",
        "tif", "tiff", "svg", "svgz",
        "avif", "heic", "heif", "hif",
        "wdp", "hdp", "jxr",
        "tga", "qoi", "ppm", "pgm", "pbm", "dds",
        "dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "pef", "raf", "srw"
    )
    $Hkcu = [Microsoft.Win32.Registry]::CurrentUser
    foreach ($Ext in $SupportedExts) {
        $DotExt = ".$Ext"
        $ExtSubKey = "Software\Classes\$DotExt"
        $OwpSubKey = "$ExtSubKey\OpenWithProgids"
        try {
            $OwpKey = $Hkcu.OpenSubKey($OwpSubKey, $true)
            if ($OwpKey) {
                try { $OwpKey.DeleteValue($ProgId, $false) } finally { $OwpKey.Close() }
            }
        } catch { }
        try {
            $ExtKey = $Hkcu.OpenSubKey($ExtSubKey, $true)
            if ($ExtKey) {
                try {
                    $CurDefault = [string]$ExtKey.GetValue("", "")
                    if ($CurDefault -ieq $ProgId) {
                        $BackupVal = ""
                        $BackupSub = $Hkcu.OpenSubKey("Software\Tools3000\PicasaViewer\BackupAssoc\$DotExt", $false)
                        if ($BackupSub) {
                            try { $BackupVal = [string]$BackupSub.GetValue("", "") } finally { $BackupSub.Close() }
                        }
                        if ([string]::IsNullOrWhiteSpace($BackupVal)) {
                            $BackupRoot = $Hkcu.OpenSubKey("Software\Tools3000\PicasaViewer\BackupAssoc", $false)
                            if ($BackupRoot) {
                                try { $BackupVal = [string]$BackupRoot.GetValue($DotExt, "") } finally { $BackupRoot.Close() }
                            }
                        }
                        if (-not [string]::IsNullOrWhiteSpace($BackupVal) -and ($BackupVal -ine $ProgId)) {
                            $ExtKey.SetValue("", $BackupVal, [Microsoft.Win32.RegistryValueKind]::String)
                        } else {
                            $ExtKey.DeleteValue("", $false)
                        }
                    }
                } finally {
                    $ExtKey.Close()
                }
            }
        } catch { }
    }
    Remove-ItemProperty -Path "HKCU:\Software\RegisteredApplications" -Name "Tools3000 Picasa Viewer" -ErrorAction SilentlyContinue
    foreach ($RegPath in @(
        "HKCU:\Software\Tools3000\PicasaViewer",
        "HKCU:\Software\Classes\Tools3000.PicasaViewer",
        "HKCU:\Software\Classes\Applications\Tools3000_Picasa_Viewer.exe"
    )) {
        if (Test-Path -LiteralPath $RegPath) {
            Remove-Item -LiteralPath $RegPath -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    try {
        if (-not ('Tools3000UninstallShellNotify' -as [type])) {
            Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class Tools3000UninstallShellNotify {
    [DllImport("shell32.dll", CharSet = CharSet.Auto, SetLastError = true)]
    public static extern void SHChangeNotify(uint wEventId, uint uFlags, IntPtr dwItem1, IntPtr dwItem2);
}
"@ -ErrorAction SilentlyContinue
        }
        [Tools3000UninstallShellNotify]::SHChangeNotify(0x08000000, 0, [IntPtr]::Zero, [IntPtr]::Zero)
    } catch { }
}

# 3. 默认清理全部个人数据；可用 -KeepPersonalData 明确保留
if (-not $KeepPersonalData) {
    # 3a. 若用户配置了 HKCU\Software\Tools3000\DataDir 自定义数据目录，仅按白名单安全清理托管条目并回收空目录
    $CustomDataRegPath = "HKCU:\Software\Tools3000"
    if (Test-Path -LiteralPath $CustomDataRegPath) {
        $CustomDataDirRaw = (Get-ItemProperty -LiteralPath $CustomDataRegPath -Name "DataDir" -ErrorAction SilentlyContinue).DataDir
        if (-not [string]::IsNullOrWhiteSpace($CustomDataDirRaw)) {
            $CustomDir = $CustomDataDirRaw.Trim().Trim('"').Replace('/', '\').TrimEnd('\')
            $IsSafeCustomDir = ($CustomDir.Length -gt 3) -and
                               ($CustomDir -match '^[A-Za-z]:\\') -and
                               (-not $CustomDir.StartsWith('\\'))
            if ($IsSafeCustomDir) {
                $ProtectedSubtrees = @(
                    $env:SystemRoot,
                    $env:ProgramFiles,
                    ${env:ProgramFiles(x86)},
                    $env:ProgramData
                ) | Where-Object { -not [string]::IsNullOrWhiteSpace($_) } | ForEach-Object { $_.TrimEnd('\') }
                foreach ($Prot in $ProtectedSubtrees) {
                    if ($CustomDir.Equals($Prot, [System.StringComparison]::OrdinalIgnoreCase) -or
                        $CustomDir.StartsWith("$Prot\", [System.StringComparison]::OrdinalIgnoreCase)) {
                        $IsSafeCustomDir = $false
                        break
                    }
                }
                if ($IsSafeCustomDir -and -not [string]::IsNullOrWhiteSpace($env:USERPROFILE) -and
                    $CustomDir.Equals($env:USERPROFILE.TrimEnd('\'), [System.StringComparison]::OrdinalIgnoreCase)) {
                    $IsSafeCustomDir = $false
                }
            }
            if ($IsSafeCustomDir -and (Test-Path -LiteralPath $CustomDir -PathType Container)) {
                Write-CliLog "正在按白名单安全清理自定义数据目录: $CustomDir" "INFO"
                $WhitelistedDirs = @(
                    "config", "clipboard", "todo", "pins", "gestures", "translate", "ocr",
                    "models", "cache", "backups", "logs", "exports", "crashdumps", "crashes",
                    "temp", "search", "plugins", "history", "screenshots", "recordings",
                    "thumbnails", "studio", "data", "stats", "locales", "updates", "feedback",
                    "folder_indexes", "studio_recovery", "webview2_data"
                )
                $WhitelistedFiles = @(
                    "tools3000.db", "tools3000.db.delta", "feedback_history.json",
                    "search_history.json", "run_history.json", "todo_layout.json",
                    "config.json", "config.json.bak", "launcher_frecency.json",
                    "Run History.csv", "Search History.csv"
                )
                foreach ($Sub in $WhitelistedDirs) {
                    $TargetSub = Join-Path $CustomDir $Sub
                    if (Test-Path -LiteralPath $TargetSub) {
                        Remove-Item -LiteralPath $TargetSub -Recurse -Force -ErrorAction SilentlyContinue
                    }
                }
                foreach ($FileName in $WhitelistedFiles) {
                    $TargetFile = Join-Path $CustomDir $FileName
                    if (Test-Path -LiteralPath $TargetFile -PathType Leaf) {
                        Remove-Item -LiteralPath $TargetFile -Force -ErrorAction SilentlyContinue
                    }
                }
                $Remaining = @(Get-ChildItem -LiteralPath $CustomDir -Force -ErrorAction SilentlyContinue)
                if ($Remaining.Count -eq 0) {
                    Remove-Item -LiteralPath $CustomDir -Force -ErrorAction SilentlyContinue
                }
            } elseif (-not $IsSafeCustomDir) {
                Write-CliLog "自定义数据目录指向受保护路径，已跳过目录清理: $CustomDir" "WARN"
            }
            Remove-ItemProperty -LiteralPath $CustomDataRegPath -Name "DataDir" -ErrorAction SilentlyContinue
            $RegKeyObj = Get-Item -LiteralPath $CustomDataRegPath -ErrorAction SilentlyContinue
            if ($RegKeyObj -and $RegKeyObj.SubKeyCount -eq 0 -and $RegKeyObj.ValueCount -eq 0) {
                Remove-Item -LiteralPath $CustomDataRegPath -Force -ErrorAction SilentlyContinue
            }
        }
    }

    $PersonalDataDirs = @(
        (Join-Path $env:LOCALAPPDATA "Tools3000"),
        (Join-Path $env:APPDATA "Tools3000"),
        (Join-Path $env:ProgramData "Tools3000")
    )
    foreach ($dir in $PersonalDataDirs) {
        if (Test-Path -LiteralPath $dir) {
            Write-CliLog "正在清理个人数据: $dir" "INFO"
            Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    Write-CliLog "个人数据已清理完毕！" "SUCCESS"
}

Write-Host "=======================================================" -ForegroundColor Green
Write-Host "Tools3000 CLI 卸载流程执行完毕。" -ForegroundColor Green
Write-Host "=======================================================" -ForegroundColor Green
