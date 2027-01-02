<#
.SYNOPSIS
    Tools3000 工作区级单飞互斥锁 (Workspace Single-Flight Pipeline Lock)

.DESCRIPTION
    防止多个 deploy.ps1 / release.ps1 并发运行造成 Output/、deploy_dist/ 互相删除、
    Tools3000 进程互杀与 E2E 门禁雪崩重跑。

    设计特性:
      1. 使用 Windows 内核具名互斥体 (Local\Tools3000_PipelineLock_<repoHash>)：
         即使持有锁的进程被强制终止 (taskkill / 断电 / 崩溃)，内核也会自动释放锁，
         下次获取时触发 AbandonedMutexException 自动自愈，绝不遗留僵尸死锁；
      2. 合法父子重入：release.ps1 持锁后通过环境变量 TOOLS3000_PIPELINE_LOCK_TOKEN
         向下游子进程 deploy.ps1 传递所有权令牌，校验锁文件与父进程存活后免自锁；
      3. Fail-Fast 可观测诊断：外部并发调用在 0.1s 内立即失败，并打印持有者 PID、
         启动时间、脚本名称与完整命令行。
#>

function Get-WorkspaceLockHash {
    param([Parameter(Mandatory = $true)][string]$ProjectRoot)
    $normalized = [System.IO.Path]::GetFullPath($ProjectRoot).TrimEnd('\', '/').ToLowerInvariant()
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($normalized)
        $hashBytes = $sha.ComputeHash($bytes)
        return ([System.BitConverter]::ToString($hashBytes) -replace '-', '').ToLowerInvariant().Substring(0, 16)
    } finally {
        $sha.Dispose()
    }
}

function Test-LockOwnerProcessAlive {
    param([int]$OwnerPid)
    if ($OwnerPid -le 0) { return $false }
    try {
        $p = Get-Process -Id $OwnerPid -ErrorAction Stop
        return ($null -ne $p -and -not $p.HasExited)
    } catch {
        return $false
    }
}

function Enter-WorkspacePipelineLock {
    param(
        [Parameter(Mandatory = $true)][string]$ProjectRoot,
        [Parameter(Mandatory = $true)][string]$OwnerName,
        [int]$WaitTimeoutMs = 150
    )

    $repoHash = Get-WorkspaceLockHash -ProjectRoot $ProjectRoot
    $mutexName = "Local\Tools3000_PipelineLock_$repoHash"
    $metaPath = Join-Path $ProjectRoot ".tools3000-pipeline.lock.json"
    $isWinHost = ($PSVersionTable.PSVersion.Major -lt 6) -or $IsWindows

    # 1. 检查合法父子重入令牌 (如 release.ps1 -> deploy.ps1)
    $inheritedToken = $env:TOOLS3000_PIPELINE_LOCK_TOKEN
    if (-not [string]::IsNullOrWhiteSpace($inheritedToken) -and (Test-Path -LiteralPath $metaPath -PathType Leaf)) {
        try {
            $meta = Get-Content -LiteralPath $metaPath -Raw -Encoding UTF8 | ConvertFrom-Json
            if ($meta -and $meta.token -eq $inheritedToken -and (Test-LockOwnerProcessAlive -OwnerPid ([int]$meta.pid))) {
                return [pscustomobject]@{
                    Acquired       = $true
                    IsReentrant    = $true
                    Mutex          = $null
                    LockStream     = $null
                    MutexName      = $mutexName
                    MetaPath       = $metaPath
                    Token          = $inheritedToken
                    PreviousToken  = $inheritedToken
                    OwnerName      = $OwnerName
                    RecoveredStale = $false
                }
            }
        } catch {
            # 元文件损坏则退回正常内核抢锁路径
        }
    }

    # 2. 抢占内核级跨进程互斥锁：Windows 走具名 Mutex，Linux/macOS 走 OS flock 排他文件流锁（进程强杀内核均自动回收）
    $mutex = $null
    $lockStream = $null
    $acquired = $false
    $recoveredStale = $false
    if ($isWinHost) {
        $mutex = New-Object System.Threading.Mutex($false, $mutexName)
        try {
            try {
                $acquired = $mutex.WaitOne($WaitTimeoutMs)
            } catch [System.Threading.AbandonedMutexException] {
                # 上次持锁进程异常强退，内核已安全释放并移交所有权
                $acquired = $true
                $recoveredStale = $true
            }
        } catch {
            $mutex.Dispose()
            throw
        }
    } else {
        $lockFilePath = Join-Path ([System.IO.Path]::GetTempPath()) "tools3000-pipeline-lock-$repoHash.lock"
        $deadline = [DateTime]::UtcNow.AddMilliseconds([Math]::Max(0, $WaitTimeoutMs))
        do {
            try {
                $lockStream = [System.IO.FileStream]::new(
                    $lockFilePath,
                    [System.IO.FileMode]::OpenOrCreate,
                    [System.IO.FileAccess]::ReadWrite,
                    [System.IO.FileShare]::None
                )
                $acquired = $true
                break
            } catch [System.IO.IOException] {
                if ([DateTime]::UtcNow -ge $deadline) { break }
                Start-Sleep -Milliseconds 15
            }
        } while ($true)
    }

    if (-not $acquired) {
        if ($null -ne $mutex) { $mutex.Dispose() }
        if ($null -ne $lockStream) { $lockStream.Dispose() }
        $ownerDetail = "未知进程 (锁文件不存在或正在写入)"
        if (Test-Path -LiteralPath $metaPath -PathType Leaf) {
            try {
                $existing = Get-Content -LiteralPath $metaPath -Raw -Encoding UTF8 | ConvertFrom-Json
                $aliveTag = if (Test-LockOwnerProcessAlive -OwnerPid ([int]$existing.pid)) { "运行中" } else { "已退出但句柄未释放" }
                $ownerDetail = "Owner=$($existing.owner), PID=$($existing.pid) [$aliveTag], StartedAt=$($existing.startedAt), Cmd=$($existing.commandLine)"
            } catch {
                $ownerDetail = "锁文件存在但无法解析 ($metaPath)"
            }
        }
        throw "[LOCK] 工作区正被另一条构建/发版流水线占用，已 Fail-Fast 拒绝并发踩踏！当前持有者: $ownerDetail"
    }

    $token = [guid]::NewGuid().ToString("N")
    $prevToken = $env:TOOLS3000_PIPELINE_LOCK_TOKEN
    $env:TOOLS3000_PIPELINE_LOCK_TOKEN = $token

    $cmdLine = ""
    try {
        $cmdLine = [Environment]::CommandLine
    } catch {
        $cmdLine = $OwnerName
    }

    $metaObj = [ordered]@{
        owner       = $OwnerName
        pid         = $PID
        token       = $token
        startedAt   = (Get-Date).ToString("yyyy-MM-dd HH:mm:ss zzz")
        mutexName   = $mutexName
        projectRoot = [System.IO.Path]::GetFullPath($ProjectRoot)
        commandLine = $cmdLine
    }
    $tmpPath = "$metaPath.tmp.$PID"
    try {
        $json = $metaObj | ConvertTo-Json -Depth 4
        [System.IO.File]::WriteAllText($tmpPath, $json, [System.Text.UTF8Encoding]::new($false))
        Move-Item -LiteralPath $tmpPath -Destination $metaPath -Force
    } catch {
        Remove-Item -LiteralPath $tmpPath -Force -ErrorAction SilentlyContinue
    }

    if ($recoveredStale) {
        Write-Host "[WARN] [LOCK] 检测到上次构建/发版进程异常中止遗留的内核互斥锁，已自动回收并安全接管 ($OwnerName, PID=$PID)" -ForegroundColor Yellow
    }

    return [pscustomobject]@{
        Acquired       = $true
        IsReentrant    = $false
        Mutex          = $mutex
        LockStream     = $lockStream
        MutexName      = $mutexName
        MetaPath       = $metaPath
        Token          = $token
        PreviousToken  = $prevToken
        OwnerName      = $OwnerName
        RecoveredStale = $recoveredStale
    }
}

function Exit-WorkspacePipelineLock {
    param($LockHandle)
    if ($null -eq $LockHandle) { return }
    if ($LockHandle.IsReentrant) { return }

    try {
        if ($LockHandle.MetaPath -and (Test-Path -LiteralPath $LockHandle.MetaPath -PathType Leaf)) {
            try {
                $meta = Get-Content -LiteralPath $LockHandle.MetaPath -Raw -Encoding UTF8 | ConvertFrom-Json
                if ($meta -and $meta.token -eq $LockHandle.Token) {
                    Remove-Item -LiteralPath $LockHandle.MetaPath -Force -ErrorAction SilentlyContinue
                }
            } catch {
                Remove-Item -LiteralPath $LockHandle.MetaPath -Force -ErrorAction SilentlyContinue
            }
        }
    } finally {
        if ([string]::IsNullOrEmpty($LockHandle.PreviousToken)) {
            Remove-Item Env:TOOLS3000_PIPELINE_LOCK_TOKEN -ErrorAction SilentlyContinue
        } else {
            $env:TOOLS3000_PIPELINE_LOCK_TOKEN = $LockHandle.PreviousToken
        }
        if ($null -ne $LockHandle.Mutex) {
            try { $LockHandle.Mutex.ReleaseMutex() } catch {}
            try { $LockHandle.Mutex.Dispose() } catch {}
        }
        if ($null -ne $LockHandle.LockStream) {
            try { $LockHandle.LockStream.Dispose() } catch {}
        }
    }
}
