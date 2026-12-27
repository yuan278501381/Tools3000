[CmdletBinding()]
param(
    [ValidateSet('Start', 'Stop', 'Sample', 'Summarize', 'MeasureColdStart', 'MeasureSearchFirstOpen', 'SnapshotProcessTree', 'CheckColdModules')]
    [string]$Action = 'Start',
    [string]$OutputDirectory = (Join-Path $PSScriptRoot '..\artifacts\performance-baseline'),
    [ValidateRange(250, 60000)]
    [int]$SampleIntervalMilliseconds = 1000,
    [string]$ExecutablePath = $(
        $d1 = (Join-Path $PSScriptRoot '..\deploy_dist\Tools3000.exe')
        $r1 = (Join-Path $PSScriptRoot '..\target\release\Tools3000.exe')
        if (Test-Path $d1) { $d1 } elseif (Test-Path $r1) { $r1 } else { $d1 }
    ),
    [string]$Namespace = "Tools3000RustE2E",
    [ValidateRange(1, 30)]
    [int]$Iterations = 5,
    [int]$TargetPid = 0
)

$ErrorActionPreference = 'Stop'
$providerGuid = '{92C5838F-961B-4D7D-8C31-38A1E92A137B}'
$sessionPrefix = 'Tools3000PerformanceBaseline'

function Get-BaselinePaths {
    param([string]$Directory)
    $fullDirectory = [IO.Path]::GetFullPath($Directory)
    return [pscustomobject]@{
        Directory = $fullDirectory
        Metadata = Join-Path $fullDirectory 'session.json'
        StopFile = Join-Path $fullDirectory 'stop-sampling'
        Csv = Join-Path $fullDirectory 'process-resources.csv'
        Etl = Join-Path $fullDirectory 'tools3000-performance.etl'
        Machine = Join-Path $fullDirectory 'machine.json'
        Summary = Join-Path $fullDirectory 'summary.json'
        ColdStart = Join-Path $fullDirectory 'cold-start-summary.json'
        SearchFirstOpen = Join-Path $fullDirectory 'search-first-open-summary.json'
        SamplerStdout = Join-Path $fullDirectory 'sampler.stdout.log'
        SamplerStderr = Join-Path $fullDirectory 'sampler.stderr.log'
    }
}

function Assert-BenchmarkHostIsNotRunning {
    $repoNorm = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path.Replace('/', '\').TrimEnd('\') + '\'
    $alreadyRunning = @(Get-CimInstance Win32_Process -Filter "Name='Tools3000.exe'" -ErrorAction SilentlyContinue | Where-Object {
        $ep = [string]$_.ExecutablePath
        (-not [string]::IsNullOrWhiteSpace($ep)) -and $ep.Replace('/', '\').StartsWith($repoNorm, [System.StringComparison]::OrdinalIgnoreCase)
    })
    if ($alreadyRunning.Count -gt 0) {
        throw "检测到本仓库沙箱内现有 Tools3000 进程；基准拒绝接管或终止活跃测试会话 (PID=$(($alreadyRunning | ForEach-Object { $_.ProcessId }) -join ','))."
    }
}

function Measure-ColdStart {
    param($Paths, [string]$Program, [int]$RunCount)
    $programPath = [IO.Path]::GetFullPath($Program)
    if (-not (Test-Path -LiteralPath $programPath -PathType Leaf)) {
        throw "找不到 Tools3000 可执行文件：$programPath"
    }
    Assert-BenchmarkHostIsNotRunning
    New-Item -ItemType Directory -Force -Path $Paths.Directory | Out-Null
    Get-MachineMetadata | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $Paths.Machine -Encoding utf8
    $runs = @()
    $sandboxBase = Join-Path $Paths.Directory "cold-start-sandbox"
    New-Item -ItemType Directory -Force -Path $sandboxBase | Out-Null
    for ($index = 1; $index -le $RunCount; ++$index) {
        $snapshot = Join-Path $Paths.Directory ('cold-start-{0:D3}.json' -f $index)
        $runDataDir = Join-Path $sandboxBase ("run-{0:D3}" -f $index)
        New-Item -ItemType Directory -Force -Path $runDataDir | Out-Null
        $psi = [System.Diagnostics.ProcessStartInfo]::new()
        $psi.FileName = $programPath
        $psi.WorkingDirectory = Split-Path -Parent $programPath
        $psi.UseShellExecute = $false
        $psi.Arguments = "--probe-startup --namespace $Namespace --data-dir `"$runDataDir`" --no-elevate"
        $psi.RedirectStandardOutput = $true
        $psi.EnvironmentVariables["TOOLS3000_RUNTIME_NS"] = $Namespace
        $psi.EnvironmentVariables["TOOLS3000_DATA_DIR"] = $runDataDir
        $psi.EnvironmentVariables["TOOLS3000_DATA_ROOT"] = $runDataDir
        $psi.EnvironmentVariables["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
        $swRun = [System.Diagnostics.Stopwatch]::StartNew()
        $process = [System.Diagnostics.Process]::Start($psi)
        $stdoutTask = $process.StandardOutput.ReadToEndAsync()
        if (-not $process.WaitForExit(120000)) {
            Stop-Process -Id $process.Id -Force
            throw "第 $index 次冷启动基准超过 120 秒"
        }
        $stdoutText = $stdoutTask.GetAwaiter().GetResult()
        $swRun.Stop()
        if ($process.ExitCode -ne 0) { throw "第 $index 次冷启动进程退出码为 $($process.ExitCode)" }
        [System.IO.File]::WriteAllText($snapshot, $stdoutText, [System.Text.UTF8Encoding]::new($false))
        $runs += [pscustomobject]@{ iteration = $index; snapshot = $snapshot; startupCoreMs = [math]::Round($swRun.Elapsed.TotalMilliseconds, 2) }
    }
    [double[]]$values = @($runs | ForEach-Object { $_.startupCoreMs })
    [pscustomobject]@{
        generatedUtc = [DateTime]::UtcNow.ToString('o')
        scenario = 'cold-start'
        executable = $programPath
        iterations = $runs
        startupCoreMs = [pscustomobject]@{
            p50 = Get-Percentile $values 0.50
            p95 = Get-Percentile $values 0.95
            max = ($values | Measure-Object -Maximum).Maximum
        }
        # This scenario records only the in-process startup.core probe. It does
        # not pretend to measure screenshot/search/recording UI readiness.
    } | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $Paths.ColdStart -Encoding utf8
}

function Measure-SearchFirstOpen {
    param($Paths, [string]$Program, [int]$RunCount)
    $programPath = [IO.Path]::GetFullPath($Program)
    if (-not (Test-Path -LiteralPath $programPath -PathType Leaf)) {
        throw "找不到 Tools3000 可执行文件：$programPath"
    }
    Assert-BenchmarkHostIsNotRunning
    New-Item -ItemType Directory -Force -Path $Paths.Directory | Out-Null
    Get-MachineMetadata | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $Paths.Machine -Encoding utf8
    $runs = @()
    $sandboxBase = Join-Path $Paths.Directory "search-first-open-sandbox"
    New-Item -ItemType Directory -Force -Path $sandboxBase | Out-Null
    for ($index = 1; $index -le $RunCount; ++$index) {
        $snapshot = Join-Path $Paths.Directory ('search-first-open-{0:D3}.json' -f $index)
        $runDataDir = Join-Path $sandboxBase ("run-{0:D3}" -f $index)
        New-Item -ItemType Directory -Force -Path $runDataDir | Out-Null
        $outputArgument = '--performance-baseline-output="' + $snapshot.Replace('"', '""') + '"'
        $searchEnv = @{
            TOOLS3000_RUNTIME_NS = $Namespace
            TOOLS3000_DATA_DIR = $runDataDir
            TOOLS3000_DATA_ROOT = $runDataDir
            TOOLS3000_ALLOW_SCM_SERVICE = "0"
        }
        $process = Start-Process -FilePath $programPath -ArgumentList @(
            '--silent', '--no-elevate', '--namespace', $Namespace, $outputArgument, '--performance-baseline-scenario=search-first-open') -Environment $searchEnv -PassThru
        if (-not $process.WaitForExit(120000)) {
            Stop-Process -Id $process.Id -Force
            throw "第 $index 次搜索首开基准超过 120 秒"
        }
        if ($process.ExitCode -ne 0) { throw "第 $index 次搜索首开进程退出码为 $($process.ExitCode)" }
        if (-not (Test-Path -LiteralPath $snapshot -PathType Leaf)) {
            throw "第 $index 次未生成搜索首开快照：$snapshot"
        }
        $document = Get-Content -LiteralPath $snapshot -Raw | ConvertFrom-Json
        $metric = $document.metrics.latencies.PSObject.Properties['search.hostShow'].Value
        $latency = $metric.lastMs
        if ($null -eq $latency) { throw "第 $index 次快照缺少 search.hostShow 延迟" }
        $runs += [pscustomobject]@{ iteration = $index; snapshot = $snapshot; searchHostShowMs = [double]$latency }
    }
    [double[]]$values = @($runs | ForEach-Object { $_.searchHostShowMs })
    [pscustomobject]@{
        generatedUtc = [DateTime]::UtcNow.ToString('o')
        scenario = 'search-first-open'
        executable = $programPath
        iterations = $runs
        searchHostShowMs = [pscustomobject]@{
            p50 = Get-Percentile $values 0.50
            p95 = Get-Percentile $values 0.95
            max = ($values | Measure-Object -Maximum).Maximum
        }
        # This is host-window readiness, not a claim that remote search data or
        # full GPUI frame rendering has completed. Those need their own scene metrics.
    } | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $Paths.SearchFirstOpen -Encoding utf8
}

function Get-MachineMetadata {
    $os = Get-CimInstance Win32_OperatingSystem -ErrorAction SilentlyContinue
    $cpu = Get-CimInstance Win32_Processor -ErrorAction SilentlyContinue | Select-Object -First 1
    $gpu = @(Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | ForEach-Object {
        [pscustomobject]@{ name = $_.Name; driverVersion = $_.DriverVersion; pnpDeviceId = $_.PNPDeviceID }
    })
    $memory = Get-CimInstance Win32_ComputerSystem -ErrorAction SilentlyContinue
    return [pscustomobject]@{
        collectedUtc = [DateTime]::UtcNow.ToString('o')
        os = [pscustomobject]@{ caption = $os.Caption; version = $os.Version; build = $os.BuildNumber }
        cpu = [pscustomobject]@{ name = $cpu.Name; logicalProcessors = $cpu.NumberOfLogicalProcessors }
        memoryBytes = $memory.TotalPhysicalMemory
        gpu = $gpu
        uiEngine = 'GPUI-0.3'
        processDpiAwareness = 'recorded by Tools3000 benchmark host when available'
    }
}

function Get-Percentile {
    param([double[]]$Values, [double]$Percentile)
    if (-not $Values -or $Values.Count -eq 0) { return $null }
    $sorted = @($Values | Sort-Object)
    $position = [Math]::Ceiling(($sorted.Count - 1) * $Percentile)
    return $sorted[[Math]::Max(0, [Math]::Min($sorted.Count - 1, $position))]
}

function Write-ResourceSummary {
    param($Paths)
    $samples = @(Import-Csv -LiteralPath $Paths.Csv -ErrorAction SilentlyContinue)
    $byProcess = @($samples | Group-Object processId | ForEach-Object {
        $rows = @($_.Group)
        $private = @($rows | ForEach-Object { [double]$_.privateBytes })
        $working = @($rows | ForEach-Object { [double]$_.workingSetBytes })
        $handles = @($rows | ForEach-Object { [double]$_.handleCount })
        $gdi = @($rows | ForEach-Object { [double]$_.gdiObjectCount })
        $user = @($rows | ForEach-Object { [double]$_.userObjectCount })
        [pscustomobject]@{
            processId = [int]$_.Name
            sampleCount = $rows.Count
            privateBytes = [pscustomobject]@{ p50 = Get-Percentile $private 0.50; p95 = Get-Percentile $private 0.95; max = ($private | Measure-Object -Maximum).Maximum; delta = $private[-1] - $private[0] }
            workingSetBytes = [pscustomobject]@{ p50 = Get-Percentile $working 0.50; p95 = Get-Percentile $working 0.95; max = ($working | Measure-Object -Maximum).Maximum; delta = $working[-1] - $working[0] }
            handleCount = [pscustomobject]@{ p50 = Get-Percentile $handles 0.50; p95 = Get-Percentile $handles 0.95; max = ($handles | Measure-Object -Maximum).Maximum; delta = $handles[-1] - $handles[0] }
            gdiObjectCount = [pscustomobject]@{ delta = $gdi[-1] - $gdi[0] }
            userObjectCount = [pscustomobject]@{ delta = $user[-1] - $user[0] }
        }
    })
    [pscustomobject]@{
        generatedUtc = [DateTime]::UtcNow.ToString('o')
        sourceCsv = $Paths.Csv
        # Latency/frame metrics remain sourced from Tools3000 PerformanceMonitor
        # artifacts. This summary never fabricates absent scene measurements.
        processResources = $byProcess
    } | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $Paths.Summary -Encoding utf8
}

function Start-Sampler {
    param($Paths, [int]$IntervalMilliseconds)

    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class Tools3000BaselineNative {
    [DllImport("user32.dll", SetLastError = true)]
    public static extern uint GetGuiResources(IntPtr process, uint flags);
}
'@

    $repoNorm = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path.Replace('/', '\').TrimEnd('\') + '\'
    while (-not (Test-Path -LiteralPath $Paths.StopFile)) {
        $processes = @(Get-Process -Name 'Tools3000' -ErrorAction SilentlyContinue | Where-Object {
            try { ([string]$_.Path).Replace('/', '\').StartsWith($repoNorm, [System.StringComparison]::OrdinalIgnoreCase) } catch { $false }
        })
        foreach ($process in $processes) {
            [pscustomobject]@{
                timestampUtc = [DateTime]::UtcNow.ToString('o')
                processId = $process.Id
                privateBytes = $process.PrivateMemorySize64
                workingSetBytes = $process.WorkingSet64
                handleCount = $process.HandleCount
                gdiObjectCount = [Tools3000BaselineNative]::GetGuiResources($process.Handle, 0)
                userObjectCount = [Tools3000BaselineNative]::GetGuiResources($process.Handle, 1)
            } | Export-Csv -LiteralPath $Paths.Csv -NoTypeInformation -Append
        }
        Start-Sleep -Milliseconds $IntervalMilliseconds
    }
}

function Get-Tools3000ProcessTreeSnapshot {
    param([int]$RootPid = 0)

    $repoNorm = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path.Replace('/', '\').TrimEnd('\') + '\'
    $cimProcs = @(Get-CimInstance Win32_Process -Filter "Name LIKE 'Tools3000%' OR Name='tools3000-cli.exe'" -ErrorAction SilentlyContinue | Where-Object {
        $ep = [string]$_.ExecutablePath
        (-not [string]::IsNullOrWhiteSpace($ep)) -and $ep.Replace('/', '\').StartsWith($repoNorm, [System.StringComparison]::OrdinalIgnoreCase)
    })
    $byId = @{}
    foreach ($p in $cimProcs) { $byId[[int]$p.ProcessId] = $p }

    $roots = if ($RootPid -gt 0 -and $byId.ContainsKey($RootPid)) {
        @($byId[$RootPid])
    } else {
        @($cimProcs | Where-Object { $_.Name -ieq 'Tools3000.exe' })
    }
    $rootIdSet = [System.Collections.Generic.HashSet[int]]::new()
    foreach ($r in $roots) { [void]$rootIdSet.Add([int]$r.ProcessId) }

    # 递归收拢归属于目标 Tools3000 主进程的所有子孙进程 (P2 GpuiHost / P3 Overlay / P4 Worker / P5 Service / P6 Viewer/CLI)
    $treeIds = [System.Collections.Generic.HashSet[int]]::new($rootIdSet)
    if ($RootPid -gt 0) {
        foreach ($r in $roots) {
            foreach ($p in $cimProcs) {
                if ([int]$p.ParentProcessId -eq [int]$r.ProcessId) {
                    [void]$treeIds.Add([int]$p.ProcessId)
                }
            }
        }
    }
    $changed = $true
    while ($changed) {
        $changed = $false
        foreach ($p in $cimProcs) {
            $pidInt = [int]$p.ProcessId
            $ppidInt = [int]$p.ParentProcessId
            if (-not $treeIds.Contains($pidInt) -and $treeIds.Contains($ppidInt)) {
                [void]$treeIds.Add($pidInt)
                $changed = $true
            }
        }
    }

    $perfMap = @{}
    foreach ($perf in @(Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "Name LIKE 'Tools3000%'" -ErrorAction SilentlyContinue)) {
        $perfMap[[int]$perf.IDProcess] = [double]$perf.WorkingSetPrivate
    }

    $entries = @()
    foreach ($p in $cimProcs) {
        $pidInt = [int]$p.ProcessId
        $isService = $p.Name -ieq 'Tools3000_Service.exe'
        if (-not $isService -and $rootIdSet.Count -gt 0 -and -not $treeIds.Contains($pidInt)) {
            continue
        }
        $procObj = Get-Process -Id $pidInt -ErrorAction SilentlyContinue
        if (-not $procObj) { continue }
        $cmd = [string]$p.CommandLine
        $role = if ($p.Name -ieq 'Tools3000_Service.exe') {
            'search-service'
        } elseif ($p.Name -ieq 'Tools3000_GpuiHost.exe') {
            'gpui-host'
        } elseif ($p.Name -ieq 'Tools3000_Overlay.exe') {
            'overlay-host'
        } elseif ($p.Name -ieq 'Tools3000_Worker.exe') {
            if ($cmd -match '--worker=([a-zA-Z0-9_-]+)') { "worker:$($Matches[1])" } else { 'worker' }
        } elseif ($p.Name -ieq 'Tools3000_Picasa_Viewer.exe') {
            'picasa-viewer'
        } elseif ($p.Name -ieq 'tools3000-cli.exe') {
            'cli'
        } elseif ($p.Name -ieq 'Tools3000.exe') {
            'host'
        } else {
            $p.Name
        }
        $privWsBytes = if ($perfMap.ContainsKey($pidInt)) { $perfMap[$pidInt] } else { [double]$procObj.WorkingSet64 }
        $entries += [pscustomobject]@{
            pid = $pidInt
            parentPid = [int]$p.ParentProcessId
            name = $p.Name
            role = $role
            privateWorkingSetMB = [math]::Round($privWsBytes / 1MB, 2)
            workingSetMB = [math]::Round($procObj.WorkingSet64 / 1MB, 2)
            privateMB = [math]::Round($procObj.PrivateMemorySize64 / 1MB, 2)
            cpuSec = [math]::Round($(try { $procObj.TotalProcessorTime.TotalSeconds } catch { 0 }), 3)
            handles = $procObj.HandleCount
        }
    }

    $groups = @($entries | Group-Object role | Sort-Object Name | ForEach-Object {
        [pscustomobject]@{
            role = $_.Name
            count = $_.Count
            privateWorkingSetMB = [math]::Round(($_.Group | Measure-Object privateWorkingSetMB -Sum).Sum, 2)
            workingSetMB = [math]::Round(($_.Group | Measure-Object workingSetMB -Sum).Sum, 2)
            privateMB = [math]::Round(($_.Group | Measure-Object privateMB -Sum).Sum, 2)
            cpuSec = [math]::Round(($_.Group | Measure-Object cpuSec -Sum).Sum, 3)
        }
    })

    return [pscustomobject]@{
        timestampUtc = [DateTime]::UtcNow.ToString('o')
        rootPids = @($rootIdSet)
        processes = $entries
        groups = $groups
        totalWithoutService = [pscustomobject]@{
            count = @($entries | Where-Object { $_.role -ne 'search-service' }).Count
            privateWorkingSetMB = [math]::Round((($entries | Where-Object { $_.role -ne 'search-service' }) | Measure-Object privateWorkingSetMB -Sum).Sum, 2)
            workingSetMB = [math]::Round((($entries | Where-Object { $_.role -ne 'search-service' }) | Measure-Object workingSetMB -Sum).Sum, 2)
            privateMB = [math]::Round((($entries | Where-Object { $_.role -ne 'search-service' }) | Measure-Object privateMB -Sum).Sum, 2)
        }
    }
}

function Invoke-ColdModuleGateCheck {
    param([int]$RootPid = 0)

    $repoNorm = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path.Replace('/', '\').TrimEnd('\') + '\'
    $target = if ($RootPid -gt 0) {
        Get-Process -Id $RootPid -ErrorAction SilentlyContinue
    } else {
        Get-Process -Name 'Tools3000' -ErrorAction SilentlyContinue | Where-Object {
            try { ([string]$_.Path).Replace('/', '\').StartsWith($repoNorm, [System.StringComparison]::OrdinalIgnoreCase) } catch { $false }
        } | Select-Object -First 1
    }
    if (-not $target) {
        throw '未找到运行中的 Tools3000.exe 进程，无法校验冷启动 DLL 加载门禁。'
    }

    $forbiddenColdPrefixes = @(
        'd3d11', 'dxgi', 'd2d1', 'dcomp', 'onnxruntime',
        'avcodec', 'avformat', 'avutil', 'swscale', 'swresample',
        'opencv', 'webview2loader', 'msedgewebview2',
        'libwebp', 'libprotobuf', 'directml',
        'clr', 'mscorlib.ni', 'coreclr', 'mscoree'
    )
    $loadedNames = @($target.Modules | ForEach-Object { $_.ModuleName })
    $violations = @()
    foreach ($n in $loadedNames) {
        $stem = [System.IO.Path]::GetFileNameWithoutExtension($n).ToLowerInvariant()
        foreach ($pfx in $forbiddenColdPrefixes) {
            if ($stem -eq $pfx -or $stem.StartsWith($pfx)) {
                $violations += $n
                break
            }
        }
    }
    $violations = @($violations | Select-Object -Unique)
    return [pscustomobject]@{
        pid = $target.Id
        totalLoadedModules = $loadedNames.Count
        checkedDeferredDllCount = $forbiddenColdPrefixes.Count
        violations = $violations
        passed = ($violations.Count -eq 0)
    }
}

$paths = Get-BaselinePaths -Directory $OutputDirectory
switch ($Action) {
    'SnapshotProcessTree' {
        $snap = Get-Tools3000ProcessTreeSnapshot -RootPid $TargetPid
        $snap | ConvertTo-Json -Depth 8
        exit 0
    }
    'CheckColdModules' {
        $check = Invoke-ColdModuleGateCheck -RootPid $TargetPid
        $check | ConvertTo-Json -Depth 6
        if (-not $check.passed) { exit 2 }
        exit 0
    }
    'Sample' {
        Start-Sampler -Paths $paths -IntervalMilliseconds $SampleIntervalMilliseconds
        exit 0
    }
    'Summarize' {
        Write-ResourceSummary -Paths $paths
        Write-Host "资源摘要已写入：$($paths.Summary)"
        exit 0
    }
    'MeasureColdStart' {
        Measure-ColdStart -Paths $paths -Program $ExecutablePath -RunCount $Iterations
        Write-Host "冷启动基线已写入：$($paths.ColdStart)"
        exit 0
    }
    'MeasureSearchFirstOpen' {
        Measure-SearchFirstOpen -Paths $paths -Program $ExecutablePath -RunCount $Iterations
        Write-Host "搜索首开基线已写入：$($paths.SearchFirstOpen)"
        exit 0
    }
    'Start' {
        if (Test-Path -LiteralPath $paths.Metadata) {
            throw "已有 Tools3000 基线会话元数据：$($paths.Metadata)。请先执行 -Action Stop，避免接管未知会话。"
        }
        New-Item -ItemType Directory -Force -Path $paths.Directory | Out-Null
        Get-MachineMetadata | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $paths.Machine -Encoding utf8
        Remove-Item -LiteralPath $paths.StopFile -Force -ErrorAction SilentlyContinue

        # A fixed machine-wide logman session name makes concurrent collections
        # unsafe: a failed create could otherwise delete another run's trace.
        # The generated name is persisted in metadata and Stop only owns that
        # exact session.
        $sessionName = "$sessionPrefix-$PID-$([guid]::NewGuid().ToString('N'))"
        $etwActive = $false
        $etwSessionCreated = $false
        try {
            # Create/start only this fixed, documented session. The TraceLogging
            # provider is best-effort in the host; logman can still start before
            # Tools3000 registers it.
            & logman create trace $sessionName -o $paths.Etl -p $providerGuid 0xFFFFFFFFFFFFFFFF 0xFF | Out-Null
            if ($LASTEXITCODE -ne 0) { throw "logman create failed ($LASTEXITCODE)" }
            $etwSessionCreated = $true
            & logman start $sessionName -ets | Out-Null
            if ($LASTEXITCODE -ne 0) { throw "logman start failed ($LASTEXITCODE)" }
            $etwActive = $true
        } catch {
            # A non-elevated or policy-restricted machine may reject ETW. The
            # process-resource CSV is still useful and the metadata makes the
            # missing trace explicit instead of silently pretending it exists.
            Write-Warning "无法启动 ETW，会继续采集资源 CSV：$($_.Exception.Message)"
            if ($etwSessionCreated) { & logman delete $sessionName 2>$null | Out-Null }
        }

        try {

            # Start-Process joins ArgumentList into a Windows command line. Quote
            # the two filesystem arguments explicitly so a custom directory such
            # as "D:\Performance Results" remains one argument in the sampler.
            $quotedScriptPath = '"' + $PSCommandPath.Replace('"', '""') + '"'
            $quotedOutputDirectory = '"' + $paths.Directory.Replace('"', '""') + '"'
            # pwsh preserves UTF-8 source encoding; Windows PowerShell 5.1 can
            # misparse a UTF-8 Chinese-language script without a BOM.
            $samplerShell = if (Get-Command pwsh.exe -ErrorAction SilentlyContinue) { 'pwsh.exe' } else { 'powershell.exe' }
            $sampler = Start-Process -FilePath $samplerShell -WindowStyle Hidden -PassThru `
                -RedirectStandardOutput $paths.SamplerStdout -RedirectStandardError $paths.SamplerStderr -ArgumentList @(
                '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $quotedScriptPath,
                '-Action', 'Sample', '-OutputDirectory', $quotedOutputDirectory,
                '-SampleIntervalMilliseconds', $SampleIntervalMilliseconds)
            [pscustomobject]@{
                sessionName = $sessionName
                samplerProcessId = $sampler.Id
                startedUtc = [DateTime]::UtcNow.ToString('o')
                etlPath = $paths.Etl
                csvPath = $paths.Csv
                machinePath = $paths.Machine
                summaryPath = $paths.Summary
                providerGuid = $providerGuid
                etwActive = $etwActive
                samplerStdout = $paths.SamplerStdout
                samplerStderr = $paths.SamplerStderr
            } | ConvertTo-Json | Set-Content -LiteralPath $paths.Metadata -Encoding utf8
        } catch {
            if ($etwActive) { & logman stop $sessionName -ets 2>$null | Out-Null }
            if ($etwSessionCreated) { & logman delete $sessionName 2>$null | Out-Null }
            throw
        }
        Write-Host "基线采集已启动：$($paths.Directory)"
        Write-Host '现在按 docs/performance-baseline.md 执行场景；结束时运行同一脚本 -Action Stop。'
        exit 0
    }
    'Stop' {
        if (-not (Test-Path -LiteralPath $paths.Metadata)) {
            throw "找不到本脚本创建的会话元数据：$($paths.Metadata)"
        }
        $metadata = Get-Content -LiteralPath $paths.Metadata -Raw | ConvertFrom-Json
        if ([string]::IsNullOrWhiteSpace($metadata.sessionName) -or
            -not $metadata.sessionName.StartsWith("$sessionPrefix-", [StringComparison]::Ordinal)) {
            throw '会话元数据不匹配，拒绝停止未知 ETW 会话。'
        }
        $sessionName = [string]$metadata.sessionName
        New-Item -ItemType File -Force -Path $paths.StopFile | Out-Null
        $sampler = Get-Process -Id $metadata.samplerProcessId -ErrorAction SilentlyContinue
        if ($sampler) {
            if (-not $sampler.WaitForExit(5000)) {
                Stop-Process -Id $sampler.Id -Force
            }
        }
        if ($metadata.etwActive) {
            & logman stop $sessionName -ets | Out-Null
            if ($LASTEXITCODE -ne 0) { throw "logman stop failed ($LASTEXITCODE)" }
            & logman delete $sessionName | Out-Null
            if ($LASTEXITCODE -ne 0) { throw "logman delete failed ($LASTEXITCODE)" }
        }
        Write-ResourceSummary -Paths $paths
        Remove-Item -LiteralPath $paths.Metadata -Force
        Write-Host "基线采集已停止：ETW=$($metadata.etwActive)；资源样本=$($paths.Csv)"
        exit 0
    }
}
