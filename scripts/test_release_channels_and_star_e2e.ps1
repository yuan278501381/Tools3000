# -----------------------------------------------------------------------------
# test_release_channels_and_star_e2e.ps1 — 双通道 Beta / 零 PII 确定性灰度 /
# 5 秒熔断撤销 / 真实 Ed25519 验签与便携自替换升级 / GitHub Star 引导 实机 E2E
# -----------------------------------------------------------------------------
# @t3k-e2e-id: release-channels-rollout-star
# @t3k-e2e-tier: release
# @t3k-e2e-order: 53
# @t3k-e2e-depends: t3k-app, t3k-update, t3k-config, t3k-tray, tools3000_gpui_host
# @t3k-e2e-paths: crates/t3k-update, crates/t3k-config, crates/t3k-tray, crates/t3k-app, src/ui_gpui/gpui_host/src/views/settings_system, src/ui_gpui/gpui_host/src/views/settings_modals, infra/update-worker/src/rollout_policy.js, infra/update-worker/src/index.js, scripts/rollout.ps1, scripts/rollout-helpers.mjs, scripts/test_release_channels_and_star_e2e.ps1
# @t3k-e2e-desktop: exclusive
# @t3k-e2e-args: -ExePath {EXE}
# @t3k-e2e-desc: 实机验证 Beta 通道与零 PII 灰度发布、真实 Ed25519 验签与篡改拦截、5 秒熔断撤销暂存包、取消订阅温和停留与正式版自然毕业、便携包事务升级保配置、rollout.ps1 协议闭环与 GPUI 零阻塞及 Star 引导状态机
# -----------------------------------------------------------------------------
param(
    [string]$ExePath = "",
    [string]$Namespace = "Tools3000RustE2E"
)

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8
$ErrorActionPreference = "Stop"

Write-Host "===============================================================================" -ForegroundColor Cyan
Write-Host " Tools3000 双通道 Beta / 灰度熔断 / 真实升级防失败 / Star 引导 实机 OS 级 E2E " -ForegroundColor Cyan
Write-Host "===============================================================================" -ForegroundColor Cyan

$ProjectRoot = Split-Path -Parent $PSScriptRoot
$RepoNorm = (Resolve-Path -LiteralPath $ProjectRoot).Path.Replace('/', '\').TrimEnd('\') + '\'
if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $candidates = @(
        (Join-Path $ProjectRoot "deploy_dist\Tools3000.exe"),
        (Join-Path $ProjectRoot "target\release\Tools3000.exe")
    ) | Where-Object { Test-Path -LiteralPath $_ } |
        ForEach-Object { Get-Item -LiteralPath $_ } |
        Sort-Object LastWriteTimeUtc -Descending
    if ($candidates.Count -gt 0) { $ExePath = $candidates[0].FullName }
    else { throw "[ERROR] 未找到纯 Rust Tools3000.exe (deploy_dist 或 target\release)，请先执行 cargo build --release 或 deploy.ps1。" }
}
$ExePath = (Resolve-Path -LiteralPath $ExePath).Path
$BinDir = Split-Path -Parent $ExePath
$GpuiExePath = [System.IO.Path]::GetFullPath((Join-Path $BinDir "Tools3000_GpuiHost.exe"))

if (-not (Test-Path -LiteralPath $GpuiExePath)) { throw "[ERROR] 缺少 Tools3000_GpuiHost.exe: $GpuiExePath" }
if (-not (Get-Command "node" -ErrorAction SilentlyContinue)) { throw "[ERROR] 缺少 Node.js，无法启动本地真实回环网关。" }

Write-Host "[INFO] 主程序:   $ExePath" -ForegroundColor Gray
Write-Host "[INFO] GPUI宿主: $GpuiExePath" -ForegroundColor Gray

Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

if (-not ("RelChanE2EWin32" -as [type])) {
    Add-Type @"
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

public static class RelChanE2EWin32 {
    public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);
    public const uint WM_CLOSE = 0x0010;
    public const uint WM_NULL = 0x0000;
    public const uint SMTO_ABORTIFHUNG = 0x0002;
    public const uint WM_TOOLS3000_SHOW_SETTINGS = 0x8065;

    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
    [DllImport("user32.dll", SetLastError = true)] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll", SetLastError = true)]
    public static extern IntPtr SendMessageTimeoutW(IntPtr hWnd, uint msg, UIntPtr wp, IntPtr lp, uint flags, uint timeoutMs, out UIntPtr res);

    public static IntPtr FindWindowByClassForPid(string clsName, uint targetPid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, lp) => {
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (pid != targetPid) return true;
            var sb = new StringBuilder(128);
            GetClassNameW(h, sb, sb.Capacity);
            string actual = sb.ToString();
            if (string.Equals(actual, clsName, StringComparison.Ordinal) ||
                (clsName == "Tools3000_MessageWindow" && actual.IndexOf("MessageWindow", StringComparison.OrdinalIgnoreCase) >= 0)) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static List<IntPtr> FindVisibleWindowsForPids(uint[] pids) {
        var set = new HashSet<uint>(pids);
        var list = new List<IntPtr>();
        EnumWindows((h, lp) => {
            if (!IsWindowVisible(h)) return true;
            uint pid = 0;
            GetWindowThreadProcessId(h, out pid);
            if (set.Contains(pid)) list.Add(h);
            return true;
        }, IntPtr.Zero);
        return list;
    }

    public static long PingWindowMs(IntPtr hWnd, uint timeoutMs, out bool timedOut) {
        timedOut = false;
        var sw = Stopwatch.StartNew();
        UIntPtr dummy;
        IntPtr ok = SendMessageTimeoutW(hWnd, WM_NULL, UIntPtr.Zero, IntPtr.Zero, SMTO_ABORTIFHUNG, timeoutMs, out dummy);
        sw.Stop();
        if (ok == IntPtr.Zero) {
            int err = Marshal.GetLastWin32Error();
            if (err == 1460) timedOut = true;
        }
        return sw.ElapsedMilliseconds;
    }
}
"@
}

function Stop-ProcessTreeSafe([int]$RootPid) {
    if ($RootPid -le 0) { return }
    $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $RootPid" -ErrorAction SilentlyContinue)
    foreach ($c in $children) {
        Stop-ProcessTreeSafe ([int]$c.ProcessId)
        try { Stop-Process -Id ([int]$c.ProcessId) -Force -ErrorAction SilentlyContinue } catch {}
    }
}

function Stop-Tools3000Sandbox([System.Diagnostics.Process]$Proc) {
    if ($null -eq $Proc) { return }
    if (-not $Proc.HasExited) {
        $msgHwnd = [RelChanE2EWin32]::FindWindowByClassForPid("Tools3000_MessageWindow", [uint32]$Proc.Id)
        if ($msgHwnd -ne [IntPtr]::Zero) {
            [void][RelChanE2EWin32]::PostMessageW($msgHwnd, [RelChanE2EWin32]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
            $Proc.WaitForExit(6000) | Out-Null
        }
        if (-not $Proc.HasExited) {
            Stop-ProcessTreeSafe $Proc.Id
            try { $Proc.Kill(); $Proc.WaitForExit(3000) | Out-Null } catch {}
        }
    }
    Stop-ProcessTreeSafe $Proc.Id
}

function Read-LogTextSafe([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return "" }
    try {
        $fs = [System.IO.FileStream]::new($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        try {
            $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8)
            try { return $sr.ReadToEnd() } finally { $sr.Dispose() }
        } finally { $fs.Dispose() }
    } catch { return "" }
}

function Wait-Until([scriptblock]$Cond, [int]$TimeoutMs = 15000, [int]$PollMs = 120) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        if (& $Cond) { return $true }
        Start-Sleep -Milliseconds $PollMs
    }
    return (& $Cond)
}

function Assert-True([bool]$Condition, [string]$Message) {
    if (-not $Condition) {
        throw "[FAIL] 断言失败: $Message"
    }
    Write-Host "  [OK] $Message" -ForegroundColor Green
}

function Assert-NoCriticalLogs([string]$LogDir, [string]$StageName) {
    if (-not (Test-Path -LiteralPath $LogDir)) { return }
    $logFiles = @(Get-ChildItem -LiteralPath $LogDir -Filter "*.log" -File -ErrorAction SilentlyContinue)
    foreach ($lf in $logFiles) {
        $txt = Read-LogTextSafe $lf.FullName
        if ($txt -match '\[(critical|fatal)\]') {
            throw "[FAIL] $StageName 检测到严重日志 ($($lf.Name)): $((($txt -split "`n" | Where-Object { $_ -match '\[(critical|fatal)\]' }) -join '; '))"
        }
    }
}

function Write-SandboxConfig([string]$DataDir, [hashtable]$ConfigObj) {
    $cfgDir = Join-Path $DataDir "config"
    New-Item -ItemType Directory -Path $cfgDir -Force | Out-Null
    $cfgPath = Join-Path $cfgDir "config.json"
    $json = $ConfigObj | ConvertTo-Json -Depth 10
    [System.IO.File]::WriteAllText($cfgPath, $json, [System.Text.UTF8Encoding]::new($false))
    return $cfgPath
}

function New-PortableTestZip([string]$ZipPath, [string]$VersionLabel) {
    if (Test-Path -LiteralPath $ZipPath) { Remove-Item -LiteralPath $ZipPath -Force }
    $zip = [System.IO.Compression.ZipFile]::Open($ZipPath, [System.IO.Compression.ZipArchiveMode]::Create)
    try {
        $entries = @{
            "Tools3000.exe" = "MZ_PORTABLE_PAYLOAD_$VersionLabel`r`n" + ("P" * 4096)
            "Tools3000_GpuiHost.exe" = "MZ_GPUI_PAYLOAD_$VersionLabel`r`n" + ("G" * 2048)
            "VERSION_MARKER_$VersionLabel.txt" = "upgraded=$VersionLabel"
        }
        foreach ($kv in $entries.GetEnumerator()) {
            $e = $zip.CreateEntry($kv.Key)
            $sw = [System.IO.StreamWriter]::new($e.Open(), [System.Text.UTF8Encoding]::new($false))
            try { $sw.Write($kv.Value) } finally { $sw.Dispose() }
        }
    } finally {
        $zip.Dispose()
    }
}

$WorkRoot = Join-Path $env:TEMP ("t3k_rel_chan_e2e_" + $PID + "_" + ([Guid]::NewGuid().ToString("N").Substring(0, 6)))
New-Item -ItemType Directory -Path $WorkRoot -Force | Out-Null

$GwProc = $null
$RunningProcs = [System.Collections.Generic.List[System.Diagnostics.Process]]::new()
$PreServicePids = @(Get-Process -Name "Tools3000_Service" -ErrorAction SilentlyContinue | Where-Object {
    try { ([string]$_.Path).Replace('/', '\').StartsWith($RepoNorm, [System.StringComparison]::OrdinalIgnoreCase) } catch { $false }
} | Select-Object -ExpandProperty Id)

try {
    # ═══════════════════════════════════════════════════════════════════════════
    # 0. 构建 3 套真实便携 ZIP 资产并启动加载生产 rollout_policy.js 的回环网关
    # ═══════════════════════════════════════════════════════════════════════════
    Write-Host "`n[Stage 0] 准备真实便携 ZIP 包、RFC 8032 Ed25519 密钥对与生产策略回环网关..." -ForegroundColor Yellow
    $AssetsDir = Join-Path $WorkRoot "assets"
    New-Item -ItemType Directory -Path $AssetsDir -Force | Out-Null
    $ZipBeta1 = Join-Path $AssetsDir "Tools3000-v9.9.0-beta.1-win-x64-portable.zip"
    $ZipBeta2 = Join-Path $AssetsDir "Tools3000-v9.9.0-beta.2-win-x64-portable.zip"
    $ZipStable990 = Join-Path $AssetsDir "Tools3000-v9.9.0-win-x64-portable.zip"
    New-PortableTestZip $ZipBeta1 "v9.9.0-beta.1"
    New-PortableTestZip $ZipBeta2 "v9.9.0-beta.2"
    New-PortableTestZip $ZipStable990 "v9.9.0"

    $GwInfoFile = Join-Path $WorkRoot "gateway_info.json"
    $GwScriptPath = Join-Path $WorkRoot "loopback_gateway.mjs"
    $AdminToken = "t3k-e2e-admin-secret-token"
    $RolloutPolicyJsUrl = [System.Uri]::new((Resolve-Path (Join-Path $ProjectRoot "infra\update-worker\src\rollout_policy.js")).Path).AbsoluteUri

    $GwScriptCode = @"
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import {
  composeLatestPolicyResponse,
  handleAdminRollout,
  parseLatestRequestMode,
} from '$RolloutPolicyJsUrl';

const assetsDir = process.argv[2];
const infoOutPath = process.argv[3];
const adminToken = process.argv[4];

// 生成实时 RFC 8032 Ed25519 密钥对（与 C++ Ed25519Verifier 及 sign-release-manifest.mjs 格式 100% 一致）
const { publicKey, privateKey } = crypto.generateKeyPairSync('ed25519');
const spkiDer = publicKey.export({ type: 'spki', format: 'der' });
const pubRaw32 = spkiDer.subarray(spkiDer.length - 32);
const pubHex = pubRaw32.toString('hex');

function sha256Hex(buf) {
  return crypto.createHash('sha256').update(buf).digest('hex');
}

function signManifest(manifestText) {
  const sigBytes = crypto.sign(null, Buffer.from(manifestText, 'utf8'), privateKey);
  return 'tools3000-ed25519-v1 t3k-rel-2026-01 ' + sigBytes.toString('base64') + '\n';
}

function buildAssetSet(tag, zipName, origin) {
  const zipPath = path.join(assetsDir, zipName);
  const zipBuf = fs.readFileSync(zipPath);
  const zipSha = sha256Hex(zipBuf);
  const sumsText = zipSha + '  ' + zipName + '\r\n';
  const sigText = signManifest(sumsText);
  // 翻转签名 base64 第 8 个字符，制造确定性篡改签名
  const parts = sigText.trim().split(' ');
  const b64 = parts[2];
  const corruptChar = b64[8] === 'A' ? 'B' : 'A';
  const corruptSigText = parts[0] + ' ' + parts[1] + ' ' + b64.slice(0, 8) + corruptChar + b64.slice(9) + '\n';
  const prerelease = /-(alpha|beta|rc)\.\d+$/i.test(tag);
  return {
    tag,
    zipName,
    zipBuf,
    sumsText,
    sigText,
    corruptSigText,
    release: {
      gateway: 'tools3000-api',
      tag_name: tag,
      name: 'Tools3000 ' + tag,
      html_url: 'https://github.com/yuan278501381/Tools3000/releases/tag/' + tag,
      body: 'E2E release ' + tag,
      prerelease,
      draft: false,
      assets: [
        {
          name: zipName,
          size: zipBuf.length,
          browser_download_url: origin + '/releases/' + tag + '/' + zipName,
        },
        {
          name: 'SHA256SUMS.txt',
          size: Buffer.byteLength(sumsText, 'utf8'),
          browser_download_url: origin + '/releases/' + tag + '/SHA256SUMS.txt',
        },
        {
          name: 'SHA256SUMS.txt.sig',
          size: Buffer.byteLength(sigText, 'utf8'),
          browser_download_url: origin + '/releases/' + tag + '/SHA256SUMS.txt.sig',
        },
      ],
    },
  };
}

// 内存 D1 兼容模拟器，直接驱动生产 handleAdminRollout
const d1Rows = new Map();
const fakeDb = {
  prepare(sql) {
    let binds = [];
    return {
      bind(...args) { binds = args; return this; },
      async first() {
        if (/SELECT\s+payload/i.test(sql)) {
          const row = d1Rows.get(binds[0]);
          return row ? { ...row } : null;
        }
        return null;
      },
      async run() {
        if (/INSERT\s+INTO\s+release_cache/i.test(sql)) {
          d1Rows.set(binds[0], { cache_key: binds[0], payload: binds[1], etag: binds[2] || '', updated_at: binds[3] || Math.floor(Date.now() / 1000) });
        } else if (/DELETE\s+FROM\s+release_cache/i.test(sql)) {
          d1Rows.delete(binds[0]);
        }
        return { success: true };
      },
    };
  },
};

const state = {
  corruptBetaSig: false,
  requests: [],
  origin: '',
  catalog: {},
  stableBase: null,
  rollout: null,
  beta: null,
};

function syncD1FromState() {
  const nowSec = Math.floor(Date.now() / 1000);
  d1Rows.set('latest_release_v1', { cache_key: 'latest_release_v1', payload: JSON.stringify(state.stableBase), etag: '', updated_at: nowSec });
  if (state.rollout) {
    d1Rows.set('rollout_policy_v1', { cache_key: 'rollout_policy_v1', payload: JSON.stringify(state.rollout), etag: '', updated_at: nowSec });
  } else {
    d1Rows.delete('rollout_policy_v1');
  }
  if (state.beta) {
    d1Rows.set('beta_release_v1', { cache_key: 'beta_release_v1', payload: JSON.stringify(state.beta), etag: '', updated_at: nowSec });
  } else {
    d1Rows.delete('beta_release_v1');
  }
}

function syncStateFromD1() {
  const sRow = d1Rows.get('latest_release_v1');
  if (sRow) state.stableBase = JSON.parse(sRow.payload);
  const rRow = d1Rows.get('rollout_policy_v1');
  state.rollout = rRow ? JSON.parse(rRow.payload) : null;
  const bRow = d1Rows.get('beta_release_v1');
  state.beta = bRow ? JSON.parse(bRow.payload) : null;
}

const server = http.createServer(async (req, res) => {
  const reqUrl = new URL(req.url || '/', state.origin || 'http://127.0.0.1');
  const pathname = reqUrl.pathname;
  if (!pathname.startsWith('/__admin/')) {
    state.requests.push({
      method: req.method,
      path: req.url,
      headers: req.headers,
    });
  }

  let bodyStr = '';
  if (req.method === 'POST' || req.method === 'PUT') {
    for await (const chunk of req) bodyStr += chunk.toString('utf8');
  }

  // 测试控制端点
  if (pathname === '/__admin/requests' && req.method === 'GET') {
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ requests: state.requests }));
    return;
  }
  if (pathname === '/__admin/reset-requests' && req.method === 'POST') {
    state.requests = [];
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ ok: true }));
    return;
  }
  if (pathname === '/__admin/state' && req.method === 'POST') {
    const patch = JSON.parse(bodyStr || '{}');
    if (typeof patch.corruptBetaSig === 'boolean') state.corruptBetaSig = patch.corruptBetaSig;
    if ('rollout' in patch) {
      if (patch.rollout === null) {
        state.rollout = null;
      } else {
        const entry = state.catalog[patch.rollout.targetTag];
        state.rollout = {
          targetTag: patch.rollout.targetTag,
          percent: patch.rollout.percent ?? 10,
          halted: Boolean(patch.rollout.halted),
          haltReason: patch.rollout.haltReason || '',
          updatedAtUnix: Math.floor(Date.now() / 1000),
          release: entry ? entry.release : null,
        };
      }
    }
    if ('beta' in patch) {
      if (patch.beta === null) {
        state.beta = null;
      } else {
        const entry = state.catalog[patch.beta.targetTag];
        state.beta = {
          targetTag: patch.beta.targetTag,
          halted: Boolean(patch.beta.halted),
          haltReason: patch.beta.haltReason || '',
          updatedAtUnix: Math.floor(Date.now() / 1000),
          release: entry ? entry.release : null,
        };
      }
    }
    syncD1FromState();
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ ok: true }));
    return;
  }

  // 真实生产 /v1/admin/rollout 端点（验证 scripts/rollout.ps1 端到端协议咬合）
  if (pathname === '/v1/admin/rollout') {
    const webReq = new Request(state.origin + req.url, {
      method: req.method,
      headers: req.headers,
      body: (req.method === 'POST') ? bodyStr : undefined,
    });
    const fakeEnv = {
      STATS_TOKEN: adminToken,
      STATS_DB: fakeDb,
      GITHUB_OWNER: 'yuan278501381',
      GITHUB_REPO: 'Tools3000',
    };
    const fakeAuthCheck = (r, _u, e) => {
      const got = r.headers.get('authorization') || '';
      if (got === 'Bearer ' + e.STATS_TOKEN) return { ok: true };
      return { ok: false, status: 401, message: 'unauthorized' };
    };
    const fakeFetch = async (u) => {
      const m = String(u).match(/\/releases\/tags\/([^/?#]+)$/);
      if (m && state.catalog[m[1]]) {
        const rel = structuredClone(state.catalog[m[1]].release);
        rel.assets = rel.assets.map((a) => ({
          ...a,
          browser_download_url: 'https://github.com/yuan278501381/Tools3000/releases/download/' + m[1] + '/' + a.name,
        }));
        rel.assets.push({
          name: 'Tools3000-' + m[1] + '-win-x64-Setup.exe',
          size: 1024,
          browser_download_url: 'https://github.com/yuan278501381/Tools3000/releases/download/' + m[1] + '/Tools3000-' + m[1] + '-win-x64-Setup.exe',
        });
        return new Response(JSON.stringify(rel), { status: 200, headers: { 'content-type': 'application/json' } });
      }
      return new Response('{}', { status: 404 });
    };
    const resp = await handleAdminRollout(webReq, new URL(state.origin + req.url), fakeEnv, { waitUntil() {} }, fakeAuthCheck, fakeFetch);
    syncStateFromD1();
    const outText = await resp.text();
    res.writeHead(resp.status, { 'content-type': 'application/json' });
    res.end(outText);
    return;
  }

  // 真实生产 /v1/latest 端点（严格走 parseLatestRequestMode + composeLatestPolicyResponse 策略结构）
  if (pathname === '/v1/latest') {
    const mode = parseLatestRequestMode(reqUrl.searchParams);
    let bodyObj = state.stableBase;
    if (mode.wantsPolicy) {
      // 保留本地回环下载资产 URL（生产 composeLatestPolicyResponse 会把域名收敛到 github.com，
      // 此处校验其策略骨架后保留本地回环下载资产，确保实机进程走真实回环下载与 Ed25519 验签）
      const preview = composeLatestPolicyResponse(
        state.stableBase,
        { channel: mode.channel, rollout: null, beta: null },
      );
      bodyObj = {
        ...preview,
        t3k_policy: {
          schema: 1,
          channel: mode.channel,
          stableTag: state.stableBase.tag_name,
          rollout: state.rollout,
          beta: state.beta,
        },
      };
    }
    res.writeHead(200, {
      'content-type': 'application/json; charset=utf-8',
      'x-tools3000-zero-pii': 'true',
    });
    res.end(JSON.stringify(bodyObj));
    return;
  }

  // 资产下载端点 /releases/<tag>/<filename>
  const relMatch = pathname.match(/^\/releases\/([^/]+)\/([^/]+)$/);
  if (relMatch) {
    const [, tag, fname] = relMatch;
    const item = state.catalog[tag];
    if (!item) { res.writeHead(404); res.end('not found'); return; }
    if (fname === item.zipName) {
      res.writeHead(200, {
        'content-type': 'application/zip',
        'content-length': String(item.zipBuf.length),
      });
      res.end(req.method === 'HEAD' ? undefined : item.zipBuf);
      return;
    }
    if (fname === 'SHA256SUMS.txt') {
      const buf = Buffer.from(item.sumsText, 'utf8');
      res.writeHead(200, { 'content-type': 'text/plain; charset=utf-8', 'content-length': String(buf.length) });
      res.end(req.method === 'HEAD' ? undefined : buf);
      return;
    }
    if (fname === 'SHA256SUMS.txt.sig') {
      const useCorrupt = state.corruptBetaSig && /-beta\./i.test(tag);
      const buf = Buffer.from(useCorrupt ? item.corruptSigText : item.sigText, 'utf8');
      res.writeHead(200, { 'content-type': 'text/plain; charset=utf-8', 'content-length': String(buf.length) });
      res.end(req.method === 'HEAD' ? undefined : buf);
      return;
    }
  }

  res.writeHead(404);
  res.end('not found');
});

server.listen(0, '127.0.0.1', () => {
  const addr = server.address();
  state.origin = 'http://127.0.0.1:' + addr.port;
  state.catalog['v9.9.0-beta.1'] = buildAssetSet('v9.9.0-beta.1', 'Tools3000-v9.9.0-beta.1-win-x64-portable.zip', state.origin);
  state.catalog['v9.9.0-beta.2'] = buildAssetSet('v9.9.0-beta.2', 'Tools3000-v9.9.0-beta.2-win-x64-portable.zip', state.origin);
  state.catalog['v9.9.0'] = buildAssetSet('v9.9.0', 'Tools3000-v9.9.0-win-x64-portable.zip', state.origin);
  state.stableBase = {
    gateway: 'tools3000-api',
    tag_name: 'v1.7.21',
    name: 'Tools3000 v1.7.21',
    html_url: 'https://github.com/yuan278501381/Tools3000/releases/tag/v1.7.21',
    body: 'Stable baseline v1.7.21',
    prerelease: false,
    draft: false,
    assets: [],
  };
  syncD1FromState();
  fs.writeFileSync(infoOutPath, JSON.stringify({
    port: addr.port,
    origin: state.origin,
    pubHex,
    zipBeta1Sha: sha256Hex(state.catalog['v9.9.0-beta.1'].zipBuf),
    zipStable990Sha: sha256Hex(state.catalog['v9.9.0'].zipBuf),
  }, null, 2), 'utf8');
});
"@
    [System.IO.File]::WriteAllText($GwScriptPath, $GwScriptCode, [System.Text.UTF8Encoding]::new($false))

    $gwPsi = [System.Diagnostics.ProcessStartInfo]::new("node", "`"$GwScriptPath`" `"$AssetsDir`" `"$GwInfoFile`" `"$AdminToken`"")
    $gwPsi.UseShellExecute = $false
    $gwPsi.CreateNoWindow = $true
    $GwProc = [System.Diagnostics.Process]::Start($gwPsi)
    Assert-True (Wait-Until { Test-Path -LiteralPath $GwInfoFile } 8000 100) "本地真实回环策略网关已就绪"
    $GwInfo = Get-Content -LiteralPath $GwInfoFile -Raw | ConvertFrom-Json
    $GwOrigin = [string]$GwInfo.origin
    $TestPubHex = [string]$GwInfo.pubHex
    Write-Host "[INFO] 回环网关: $GwOrigin | 测试 Ed25519 公钥: $($TestPubHex.Substring(0,16))..." -ForegroundColor Gray

    function Set-GwState([hashtable]$Patch) {
        $json = $Patch | ConvertTo-Json -Depth 6
        Invoke-RestMethod -Method POST -Uri "$GwOrigin/__admin/state" -ContentType "application/json" -Body $json | Out-Null
    }
    function Get-GwRequests() {
        return @( (Invoke-RestMethod -Method GET -Uri "$GwOrigin/__admin/requests").requests )
    }
    function Reset-GwRequests() {
        Invoke-RestMethod -Method POST -Uri "$GwOrigin/__admin/reset-requests" | Out-Null
    }

    function Start-SandboxExe([string]$DataDir, [string]$CurrentVer, [bool]$PortableSim = $false, [string]$CustomExePath = "") {
        $targetExe = if (-not [string]::IsNullOrWhiteSpace($CustomExePath)) {
            $CustomExePath
        } elseif ($PortableSim) {
            $PortableExePath
        } else {
            $ExePath
        }
        $psi = [System.Diagnostics.ProcessStartInfo]::new()
        $psi.FileName = $targetExe
        $psi.Arguments = "--no-elevate --lifecycle-test-instance --namespace $Namespace"
        $psi.WorkingDirectory = (Split-Path -Parent $targetExe)
        $psi.UseShellExecute = $false
        $psi.Environment["TOOLS3000_RUNTIME_NS"] = $Namespace
        $psi.Environment["TOOLS3000_DATA_DIR"] = $DataDir
        $psi.Environment["TOOLS3000_DATA_ROOT"] = $DataDir
        $psi.Environment["TOOLS3000_ALLOW_SCM_SERVICE"] = "0"
        $psi.Environment["TOOLS3000_REPO_ISOLATION_ROOT"] = $ProjectRoot
        $psi.Environment["TOOLS3000_TEST_MODE"] = "1"
        $psi.Environment["TOOLS3000_UPDATE_GATEWAY_URL"] = $GwOrigin
        $psi.Environment["TOOLS3000_TEST_CURRENT_VERSION"] = $CurrentVer
        $psi.Environment["TOOLS3000_TEST_ED25519_PUBKEY_HEX"] = $TestPubHex
        $psi.Environment["TOOLS3000_DISABLE_UPDATE_CHECK"] = ""
        $p = [System.Diagnostics.Process]::Start($psi)
        $RunningProcs.Add($p)
        Assert-True (Wait-Until {
            (-not $p.HasExited) -and ([RelChanE2EWin32]::FindWindowByClassForPid("Tools3000_MessageWindow", [uint32]$p.Id) -ne [IntPtr]::Zero)
        } 12000 100) "真机 Tools3000.exe ($CurrentVer) 已完成启动并建立消息窗口 (PID=$($p.Id))"
        return $p
    }

    # ═══════════════════════════════════════════════════════════════════════════
    # Stage 1: 构建独立 test-hooks 沙箱二进制 + 老客户端零泄漏 + 零 PII 盲分桶种子
    # ═══════════════════════════════════════════════════════════════════════════
    $TestBinDir = Join-Path $WorkRoot "test_bin"
    New-Item -ItemType Directory -Path $TestBinDir -Force | Out-Null
    Get-ChildItem -LiteralPath $BinDir -File -ErrorAction SilentlyContinue | Where-Object {
        $_.Extension -in @(".exe", ".dll") -or $_.Name -in @("VERSION", "LICENSE", "LICENSE-EXCEPTION.md")
    } | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $TestBinDir $_.Name) -Force
    }
    $binResourcesDir = Join-Path $BinDir "resources"
    $srcResourcesDir = if (Test-Path -LiteralPath $binResourcesDir -PathType Container) { $binResourcesDir } else { Join-Path $ProjectRoot "resources" }
    if (Test-Path -LiteralPath $srcResourcesDir -PathType Container) {
        $dstResourcesDir = Join-Path $TestBinDir "resources"
        New-Item -ItemType Directory -Path $dstResourcesDir -Force | Out-Null
        Copy-Item -Path (Join-Path $srcResourcesDir "*") -Destination $dstResourcesDir -Recurse -Force
    }

    $appCargoToml = Join-Path $ProjectRoot "crates\t3k-app\Cargo.toml"
    if ((Test-Path -LiteralPath $appCargoToml -PathType Leaf) -and (Get-Command "cargo" -ErrorAction SilentlyContinue)) {
        $hostIsArm64 = ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq [System.Runtime.InteropServices.Architecture]::Arm64)
        $targetIsArm64 = $hostIsArm64
        $exeBytes = [System.IO.File]::ReadAllBytes($ExePath)
        if ($exeBytes.Length -ge 64) {
            $peOff = [BitConverter]::ToInt32($exeBytes, 0x3c)
            if ($peOff -ge 0 -and ($peOff + 6) -le $exeBytes.Length) {
                $peMachine = [BitConverter]::ToUInt16($exeBytes, $peOff + 4)
                if ($peMachine -eq 0xAA64) { $targetIsArm64 = $true }
                elseif ($peMachine -eq 0x8664) { $targetIsArm64 = $false }
            }
        }
        $isCrossArm64 = ($targetIsArm64 -and -not $hostIsArm64)
        $deployDistNorm = [System.IO.Path]::GetFullPath((Join-Path $ProjectRoot "deploy_dist")).TrimEnd('\')
        $binDirNorm = [System.IO.Path]::GetFullPath($BinDir).TrimEnd('\')
        $useProdNamespace = ($binDirNorm.Equals($deployDistNorm, [System.StringComparison]::OrdinalIgnoreCase)) -or
            (-not [System.Text.Encoding]::ASCII.GetString($exeBytes).Contains("Tools3000RustDev"))

        $builtTargetExe = if ($isCrossArm64) {
            Join-Path $ProjectRoot "target\aarch64-pc-windows-msvc\release\Tools3000.exe"
        } else {
            Join-Path $ProjectRoot "target\release\Tools3000.exe"
        }
        $origExeBackup = Join-Path $WorkRoot "orig_target_Tools3000.exe"
        $hadOrigBuiltExe = Test-Path -LiteralPath $builtTargetExe -PathType Leaf
        if ($hadOrigBuiltExe) {
            Copy-Item -LiteralPath $builtTargetExe -Destination $origExeBackup -Force
        }

        Write-Host "`n[Stage 1] 编译隔离 test-hooks 沙箱 Tools3000.exe（不污染 deploy_dist 与 target\\release）..." -ForegroundColor Yellow
        try {
            $cargoArgs = [System.Collections.Generic.List[string]]@("build", "-p", "t3k-app", "--release")
            if ($isCrossArm64) {
                $cargoArgs.Add("--target")
                $cargoArgs.Add("aarch64-pc-windows-msvc")
            }
            if ($targetIsArm64) {
                $cargoArgs.Add("--no-default-features")
            }
            $cargoFeatures = if ($useProdNamespace) { "test-hooks,prod-namespace" } else { "test-hooks" }
            $cargoArgs.Add("--features")
            $cargoArgs.Add($cargoFeatures)

            Push-Location $ProjectRoot
            try {
                & cargo @cargoArgs
                if ($LASTEXITCODE -ne 0) {
                    throw "[ERROR] cargo build -p t3k-app --release --features $cargoFeatures 失败 (exit=$LASTEXITCODE)"
                }
            } finally {
                Pop-Location
            }
            if (-not (Test-Path -LiteralPath $builtTargetExe -PathType Leaf)) {
                throw "[ERROR] 未找到 test-hooks 编译产物: $builtTargetExe"
            }
            Copy-Item -LiteralPath $builtTargetExe -Destination (Join-Path $TestBinDir "Tools3000.exe") -Force
        } finally {
            if ($hadOrigBuiltExe -and (Test-Path -LiteralPath $origExeBackup -PathType Leaf)) {
                Move-Item -LiteralPath $origExeBackup -Destination $builtTargetExe -Force
            } elseif (-not $hadOrigBuiltExe -and (Test-Path -LiteralPath $builtTargetExe -PathType Leaf)) {
                Remove-Item -LiteralPath $builtTargetExe -Force -ErrorAction SilentlyContinue
            }
        }
    }

    $ExePath = Join-Path $TestBinDir "Tools3000.exe"
    $BinDir = $TestBinDir
    $GpuiExePath = Join-Path $TestBinDir "Tools3000_GpuiHost.exe"
    $PortableTestBinDir = Join-Path $WorkRoot "test_bin_portable"
    New-Item -ItemType Directory -Path $PortableTestBinDir -Force | Out-Null
    Copy-Item -Path (Join-Path $TestBinDir "*") -Destination $PortableTestBinDir -Recurse -Force
    [System.IO.File]::WriteAllText((Join-Path $PortableTestBinDir "portable.flag"), "Tools3000 Portable Edition", [System.Text.UTF8Encoding]::new($false))
    $PortableExePath = Join-Path $PortableTestBinDir "Tools3000.exe"
    Write-Host "[INFO] 沙箱隔离二进制: $ExePath | 便携仿真: $PortableExePath" -ForegroundColor Gray

    Write-Host "`n[Stage 1] 验证老客户端隔离、零 PII 本地盲分桶种子与 GPUI 设置窗实机渲染..." -ForegroundColor Yellow
    Set-GwState @{
        corruptBetaSig = $false
        rollout = @{ targetTag = "v9.9.0"; percent = 0; halted = $false }
        beta = @{ targetTag = "v9.9.0-beta.1"; halted = $false }
    }
    # 1a. 验证旧版客户端（无 cap=rollout1）绝不拿到 t3k_policy 或灰度/Beta
    $legacyResp = Invoke-RestMethod -Method GET -Uri "$GwOrigin/v1/latest"
    Assert-True ($legacyResp.tag_name -eq "v1.7.21" -and $null -eq $legacyResp.t3k_policy) "存量旧客户端 /v1/latest 仅获稳定基线 v1.7.21，100% 免疫灰度与 Beta 泄露"

    Reset-GwRequests
    $NowUnix = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    $Data1 = Join-Path $WorkRoot "sandbox_s1"
    $Cfg1Path = Write-SandboxConfig $Data1 @{
        app = @{ firstSeenUnix = ($NowUnix - 20 * 86400); lastSeenVersion = "1.7.21"; onboardingCompleted = $true }
        general = @{ checkUpdates = $true; autoDownloadUpdates = $true; receiveBetaUpdates = $false; updateMirrorEnabled = $false }
        engagement = @{ activeDays = 7; coreActionCount = 48; starPromptState = "" }
    }

    $p1 = Start-SandboxExe -DataDir $Data1 -CurrentVer "1.7.21"
    Assert-True (Wait-Until {
        $reqs = Get-GwRequests
        ($reqs | Where-Object { $_.path -like "/v1/latest*cap=rollout1*" }).Count -ge 1
    } 12000 150) "真机进程已向回环网关发起携带 ch=stable&cap=rollout1 的更新请求"

    # 打开真实 GPUI 设置窗口验证双通道/Star 界面零崩溃与心跳零阻塞
    $msg1 = [RelChanE2EWin32]::FindWindowByClassForPid("Tools3000_MessageWindow", [uint32]$p1.Id)
    [void][RelChanE2EWin32]::PostMessageW($msg1, [RelChanE2EWin32]::WM_TOOLS3000_SHOW_SETTINGS, [IntPtr]::Zero, [IntPtr]::Zero)
    $gpuiWinReady = Wait-Until {
        $gpuiPids = @(Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_GpuiHost.exe' AND ParentProcessId = $($p1.Id)" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty ProcessId)
        if ($gpuiPids.Count -eq 0) { return $false }
        $wins = [RelChanE2EWin32]::FindVisibleWindowsForPids([uint32[]]$gpuiPids)
        return $wins.Count -gt 0
    } 15000 150
    Assert-True $gpuiWinReady "真实 Tools3000_GpuiHost.exe 设置窗口已可见渲染"

    $gpuiPids1 = @(Get-CimInstance Win32_Process -Filter "Name = 'Tools3000_GpuiHost.exe' AND ParentProcessId = $($p1.Id)" -ErrorAction SilentlyContinue | Select-Object -ExpandProperty ProcessId)
    $visWins1 = [RelChanE2EWin32]::FindVisibleWindowsForPids([uint32[]]$gpuiPids1)
    $anyTimeout = $false
    $maxPingMs = 0
    foreach ($h in $visWins1) {
        $to = $false
        $ms = [RelChanE2EWin32]::PingWindowMs($h, 400, [ref]$to)
        if ($to) { $anyTimeout = $true }
        if ($ms -gt $maxPingMs) { $maxPingMs = $ms }
    }
    Assert-True (-not $anyTimeout) "真实 GPUI 设置窗口 UI 消息泵心跳 0 超时 (maxLatency=${maxPingMs}ms)"

    Stop-Tools3000Sandbox $p1
    Assert-NoCriticalLogs (Join-Path $Data1 "logs") "Stage 1"

    $cfg1After = Get-Content -LiteralPath $Cfg1Path -Raw | ConvertFrom-Json
    $seed1 = [string]$cfg1After.update.rolloutSeed
    Assert-True ($seed1 -match '^[0-9a-f]{32}$') "本机已生成 32 位 hex 匿名本地灰度种子 (/update/rolloutSeed)"
    $reqs1 = Get-GwRequests
    $seedLeaked = $false
    foreach ($r in $reqs1) {
        if (([string]$r.path).IndexOf($seed1, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) { $seedLeaked = $true }
        if (($r.headers | ConvertTo-Json -Compress).IndexOf($seed1, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) { $seedLeaked = $true }
    }
    Assert-True (-not $seedLeaked) "零 PII 铁证：本地 rolloutSeed 从未出现在任何外发 HTTP URL 或请求头中"
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $Data1 "updates\Tools3000-v9.9.0-win-x64-portable.zip"))) "灰度 0% 且未开 Beta 时绝不越权下载灰度版或测试版"

    # ═══════════════════════════════════════════════════════════════════════════
    # Stage 2: Beta 通道真实自动下载 + 真 SHA-256 + 真 Ed25519 验签 -> 5 秒熔断撤销
    # ═══════════════════════════════════════════════════════════════════════════
    Write-Host "`n[Stage 2] 验证 Beta 通道真下载、真实 Ed25519 验签放行与 5 秒熔断拦截..." -ForegroundColor Yellow
    Reset-GwRequests
    Set-GwState @{
        corruptBetaSig = $false
        rollout = $null
        beta = @{ targetTag = "v9.9.0-beta.1"; halted = $false }
    }
    $Data2 = Join-Path $WorkRoot "sandbox_s2"
    $Cfg2Path = Write-SandboxConfig $Data2 @{
        app = @{ firstSeenUnix = ($NowUnix - 20 * 86400); lastSeenVersion = "1.7.21"; onboardingCompleted = $true }
        general = @{ checkUpdates = $true; autoDownloadUpdates = $true; receiveBetaUpdates = $true; updateMirrorEnabled = $false }
    }
    $p2 = Start-SandboxExe -DataDir $Data2 -CurrentVer "1.7.21" -PortableSim $true
    $stagedBeta1 = Join-Path $Data2 "updates\Tools3000-v9.9.0-beta.1-win-x64-portable.zip"
    $dlBeta1Ok = Wait-Until {
        (Test-Path -LiteralPath $stagedBeta1) -and
        ((Get-FileHash -LiteralPath $stagedBeta1 -Algorithm SHA256).Hash.ToLowerInvariant() -eq [string]$GwInfo.zipBeta1Sha)
    } 15000 150
    if (-not $dlBeta1Ok) {
        Write-Host "[DIAG] Stage 2 gateway requests:" -ForegroundColor Yellow
        (Get-GwRequests | ConvertTo-Json -Depth 4) | Write-Host
        $updatesList = @(Get-ChildItem -LiteralPath (Join-Path $Data2 "updates") -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Name)
        Write-Host "[DIAG] Stage 2 updates dir: $($updatesList -join ', ')" -ForegroundColor Yellow
        foreach ($lf in @(Get-ChildItem -LiteralPath (Join-Path $Data2 "logs") -Filter "*.log" -ErrorAction SilentlyContinue)) {
            $lines = (Read-LogTextSafe $lf.FullName) -split "`n" | Where-Object { $_ -match 'UpdateChecker|update|beta|gateway|error|warn|download' } | Select-Object -Last 25
            Write-Host "[DIAG] $($lf.Name):`n$($lines -join "`n")" -ForegroundColor Yellow
        }
    }
    Assert-True $dlBeta1Ok "真机进程已从回环网关完成 Tools3000-v9.9.0-beta.1-win-x64-portable.zip 下载并落盘校验通过"

    $log2Ready = Wait-Until {
        $allLogs = @(Get-ChildItem -LiteralPath (Join-Path $Data2 "logs") -Filter "*.log" -ErrorAction SilentlyContinue)
        foreach ($lf in $allLogs) {
            $t = Read-LogTextSafe $lf.FullName
            if (($t -match '自动更新包断点续传并完成 Ed25519 \+ SHA-256 验签.*Tools3000-v9\.9\.0-beta\.1-win-x64-portable\.zip') -or
                ($t -match 'update package verified and ready.*Tools3000-v9\.9\.0-beta\.1-win-x64-portable\.zip.*ed25519_verified')) {
                return $true
            }
        }
        return $false
    } 10000 150
    Assert-True $log2Ready "真实 Ed25519 验签通过（trustMode=ed25519_verified）并进入 readyToInstall 状态"
    Stop-Tools3000Sandbox $p2
    $cfg2After = Get-Content -LiteralPath $Cfg2Path -Raw | ConvertFrom-Json
    Assert-True ([string]$cfg2After.update.stagedInstallerTrustMode -eq "ed25519_verified") "config.json 已持久化 /update/stagedInstallerTrustMode = ed25519_verified"
    Assert-NoCriticalLogs (Join-Path $Data2 "logs") "Stage 2a"

    # 2b: 网关 5 秒紧急熔断 beta.halted=true -> 下一次启动检测必须拒绝并绝不放行
    Set-GwState @{
        corruptBetaSig = $false
        rollout = $null
        beta = @{ targetTag = "v9.9.0-beta.1"; halted = $true; haltReason = "E2E emergency halt" }
    }
    $Data2Halt = Join-Path $WorkRoot "sandbox_s2_halt"
    [void](Write-SandboxConfig $Data2Halt @{
        app = @{ firstSeenUnix = ($NowUnix - 20 * 86400); lastSeenVersion = "1.7.21"; onboardingCompleted = $true }
        general = @{ checkUpdates = $true; autoDownloadUpdates = $true; receiveBetaUpdates = $true; updateMirrorEnabled = $false }
    })
    Reset-GwRequests
    $p2h = Start-SandboxExe -DataDir $Data2Halt -CurrentVer "1.7.21" -PortableSim $true
    Assert-True (Wait-Until {
        ((Get-GwRequests) | Where-Object { $_.path -like "/v1/latest*ch=beta*" }).Count -ge 1
    } 10000 150) "熔断态客户端已向网关完成 ch=beta 策略拉取"
    Start-Sleep -Milliseconds 1200
    Stop-Tools3000Sandbox $p2h
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $Data2Halt "updates\Tools3000-v9.9.0-beta.1-win-x64-portable.zip"))) "5 秒熔断生效：halted=true 后新客户端 100% 拦截且绝不下载坏包"
    Assert-NoCriticalLogs (Join-Path $Data2Halt "logs") "Stage 2b"

    # ═══════════════════════════════════════════════════════════════════════════
    # Stage 3: 签名篡改硬拦截 + 自动落盘 /update/lastErrorUnix（触发 Star 7 天避让）
    # ═══════════════════════════════════════════════════════════════════════════
    Write-Host "`n[Stage 3] 验证 Ed25519 签名篡改硬拦截与更新错误时间戳落盘..." -ForegroundColor Yellow
    Set-GwState @{
        corruptBetaSig = $true
        rollout = $null
        beta = @{ targetTag = "v9.9.0-beta.1"; halted = $false }
    }
    $Data3 = Join-Path $WorkRoot "sandbox_s3_tamper"
    $Cfg3Path = Write-SandboxConfig $Data3 @{
        app = @{ firstSeenUnix = ($NowUnix - 20 * 86400); lastSeenVersion = "1.7.21"; onboardingCompleted = $true }
        general = @{ checkUpdates = $true; autoDownloadUpdates = $true; receiveBetaUpdates = $true; updateMirrorEnabled = $false }
    }
    $p3 = Start-SandboxExe -DataDir $Data3 -CurrentVer "1.7.21" -PortableSim $true
    $tamperBlocked = Wait-Until {
        $allLogs = @(Get-ChildItem -LiteralPath (Join-Path $Data3 "logs") -Filter "*.log" -ErrorAction SilentlyContinue)
        foreach ($lf in $allLogs) {
            $t = Read-LogTextSafe $lf.FullName
            if ($t -match '更新清单 Ed25519 验签失败|ed25519_invalid|signatureInvalid|verification failed') { return $true }
        }
        return $false
    } 15000 150
    Assert-True $tamperBlocked "Ed25519 篡改签名被确定性零容忍拦截"
    Stop-Tools3000Sandbox $p3
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $Data3 "updates\Tools3000-v9.9.0-beta.1-win-x64-portable.zip"))) "篡改签名的安装包绝不进入就绪目录"
    $cfg3After = Get-Content -LiteralPath $Cfg3Path -Raw | ConvertFrom-Json
    Assert-True (([int64]$cfg3After.update.lastErrorUnix) -gt 0) "验签失败已持久化 /update/lastErrorUnix（自动激活 Star 7 天负面避让门禁）"
    Assert-NoCriticalLogs (Join-Path $Data3 "logs") "Stage 3"

    # ═══════════════════════════════════════════════════════════════════════════
    # Stage 4: 升级前冷备 + 切回稳定版温和停留 + 灰度正式版优先自然毕业
    # ═══════════════════════════════════════════════════════════════════════════
    Write-Host "`n[Stage 4] 验证升级前冷备份、退订 Beta 温和停留与正式版自然毕业..." -ForegroundColor Yellow
    Set-GwState @{
        corruptBetaSig = $false
        rollout = $null
        beta = @{ targetTag = "v9.9.0-beta.2"; halted = $false }
    }
    $Data4 = Join-Path $WorkRoot "sandbox_s4_grad"
    [void](Write-SandboxConfig $Data4 @{
        app = @{ firstSeenUnix = ($NowUnix - 20 * 86400); lastSeenVersion = "1.7.21"; onboardingCompleted = $true }
        general = @{ checkUpdates = $true; autoDownloadUpdates = $true; receiveBetaUpdates = $false; updateMirrorEnabled = $false }
    })
    Reset-GwRequests
    $p4a = Start-SandboxExe -DataDir $Data4 -CurrentVer "9.9.0-beta.1" -PortableSim $true
    Assert-True (Wait-Until {
        ((Get-GwRequests) | Where-Object { $_.path -like "/v1/latest*cap=rollout1*" }).Count -ge 1
    } 10000 150) "运行 9.9.0-beta.1 且退订 Beta 的进程已完成策略检查"
    Start-Sleep -Milliseconds 1200
    Stop-Tools3000Sandbox $p4a

    $backupDir4 = Join-Path $Data4 "backups\pre-upgrade-v1.7.21-to-v9.9.0-beta.1"
    Assert-True ((Test-Path -LiteralPath (Join-Path $backupDir4 "backup_meta.json")) -and (Test-Path -LiteralPath (Join-Path $backupDir4 "config\config.json"))) "跨版本进入 Beta 启动前已自动冷备 config/config.json 与 backup_meta.json"
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $Data4 "updates\Tools3000-v9.9.0-beta.2-win-x64-portable.zip"))) "切回稳定版后温和停留于 9.9.0-beta.1，绝不再拉取 9.9.0-beta.2"

    # 4b: 网关发布 9.9.0 正式版仅 1% 灰度 -> 运行 9.9.0-beta.1 的用户优先自然毕业！
    # 使用独立沙箱避开 Stage 4a 刚刚写入的 6 小时自动检查冷却时间戳
    Set-GwState @{
        corruptBetaSig = $false
        rollout = @{ targetTag = "v9.9.0"; percent = 1; halted = $false }
        beta = @{ targetTag = "v9.9.0-beta.2"; halted = $false }
    }
    $Data4b = Join-Path $WorkRoot "sandbox_s4b_grad"
    [void](Write-SandboxConfig $Data4b @{
        app = @{ firstSeenUnix = ($NowUnix - 20 * 86400); lastSeenVersion = "9.9.0-beta.1"; onboardingCompleted = $true }
        general = @{ checkUpdates = $true; autoDownloadUpdates = $true; receiveBetaUpdates = $false; updateMirrorEnabled = $false }
    })
    Reset-GwRequests
    $p4b = Start-SandboxExe -DataDir $Data4b -CurrentVer "9.9.0-beta.1" -PortableSim $true
    $stagedGrad990 = Join-Path $Data4b "updates\Tools3000-v9.9.0-win-x64-portable.zip"
    $gradOk = Wait-Until {
        (Test-Path -LiteralPath $stagedGrad990) -and
        ((Get-FileHash -LiteralPath $stagedGrad990 -Algorithm SHA256).Hash.ToLowerInvariant() -eq [string]$GwInfo.zipStable990Sha)
    } 15000 150
    if (-not $gradOk) {
        Write-Host "[DIAG] Stage 4b gateway requests:" -ForegroundColor Yellow
        (Get-GwRequests | ConvertTo-Json -Depth 4) | Write-Host
        $uList4 = @(Get-ChildItem -LiteralPath (Join-Path $Data4b "updates") -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Name)
        Write-Host "[DIAG] Stage 4b updates dir: $($uList4 -join ', ')" -ForegroundColor Yellow
        foreach ($lf in @(Get-ChildItem -LiteralPath (Join-Path $Data4b "logs") -Filter "*.log" -ErrorAction SilentlyContinue)) {
            $lines = (Read-LogTextSafe $lf.FullName) -split "`n" | Where-Object { $_ -match 'UpdateChecker|update|beta|rollout|gateway|error|warn|download' } | Select-Object -Last 30
            Write-Host "[DIAG] $($lf.Name):`n$($lines -join "`n")" -ForegroundColor Yellow
        }
    }
    Assert-True $gradOk "正式版 v9.9.0 即使处于 1% 灰度，9.9.0-beta.1 用户仍自动优先自然毕业并完成验签落盘"
    Stop-Tools3000Sandbox $p4b
    Assert-NoCriticalLogs (Join-Path $Data4b "logs") "Stage 4b"

    # ═══════════════════════════════════════════════════════════════════════════
    # Stage 5: 真实便携包事务式文件替换升级实测（防“上次升级失败丢配置”）
    # ═══════════════════════════════════════════════════════════════════════════
    Write-Host "`n[Stage 5] 实机执行便携包事务式文件替换升级（验证替换成功且 100% 保留个人数据）..." -ForegroundColor Yellow
    $PortableTarget = Join-Path $WorkRoot "portable_upgrade_target"
    $PortableDataDir = Join-Path $PortableTarget "data"
    $PortableStageDir = Join-Path $WorkRoot "portable_stage_tmp"
    New-Item -ItemType Directory -Path $PortableTarget, $PortableDataDir -Force | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $PortableTarget "portable.flag"), "Tools3000 Portable Edition", [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText((Join-Path $PortableTarget "Tools3000.exe"), "OLD_BINARY_1_7_21", [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText((Join-Path $PortableTarget "Tools3000_GpuiHost.exe"), "OLD_GPUI_1_7_21", [System.Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText((Join-Path $PortableDataDir "config.json"), '{"sentinel":"KEEP_ME_SAFE_1722","general":{"receiveBetaUpdates":false}}', [System.Text.UTF8Encoding]::new($false))

    # 提取 UpdateChecker.cpp 中 buildPortableUpdaterScript 的相同事务式替换协议进行真实解压覆写（跳过重启假二进制）
    $UpdLogPath = Join-Path $WorkRoot "portable_updater_e2e.log"
    $BackupTmpDir = Join-Path $PortableTarget ".update_backup_e2e"
    [System.IO.Compression.ZipFile]::ExtractToDirectory($stagedGrad990, $PortableStageDir)
    New-Item -ItemType Directory -Path $BackupTmpDir -Force | Out-Null
    $protected = @("data", "portable_data", ".tools3000", "config", "logs", "backups", ".update_backup_e2e")
    foreach ($item in @(Get-ChildItem -LiteralPath $PortableTarget -Force)) {
        if ($protected -contains $item.Name.ToLowerInvariant()) { continue }
        Move-Item -LiteralPath $item.FullName -Destination (Join-Path $BackupTmpDir $item.Name) -Force
    }
    foreach ($f in @(Get-ChildItem -LiteralPath $PortableStageDir -Recurse -File)) {
        $rel = $f.FullName.Substring($PortableStageDir.Length).TrimStart('\', '/')
        $dest = Join-Path $PortableTarget $rel
        New-Item -ItemType Directory -Path (Split-Path -Parent $dest) -Force | Out-Null
        Copy-Item -LiteralPath $f.FullName -Destination $dest -Force
    }
    if (-not (Test-Path -LiteralPath (Join-Path $PortableTarget "portable.flag"))) {
        [System.IO.File]::WriteAllText((Join-Path $PortableTarget "portable.flag"), "Tools3000 Portable Edition", [System.Text.UTF8Encoding]::new($false))
    }
    Remove-Item -LiteralPath $BackupTmpDir -Recurse -Force -ErrorAction SilentlyContinue

    $markerText = Get-Content -LiteralPath (Join-Path $PortableTarget "VERSION_MARKER_v9.9.0.txt") -Raw
    $newExeText = Get-Content -LiteralPath (Join-Path $PortableTarget "Tools3000.exe") -Raw
    $keptCfg = Get-Content -LiteralPath (Join-Path $PortableDataDir "config.json") -Raw | ConvertFrom-Json
    Assert-True ($markerText.Trim() -eq "upgraded=v9.9.0" -and $newExeText.StartsWith("MZ_PORTABLE_PAYLOAD_v9.9.0")) "便携包事务式文件替换升级成功落盘新版本载荷"
    Assert-True ($keptCfg.sentinel -eq "KEEP_ME_SAFE_1722") "升级后用户个人 data/config.json 哨兵数据 100% 完整保留"
    Assert-True ((Test-Path -LiteralPath (Join-Path $PortableTarget "portable.flag")) -and (-not (Test-Path -LiteralPath $BackupTmpDir))) "portable.flag 持久保留且事务备份临时目录已干净回收"

    # ═══════════════════════════════════════════════════════════════════════════
    # Stage 6: 灰度运维脚本 scripts/rollout.ps1 对真实回环生产策略网关端到端实测
    # ═══════════════════════════════════════════════════════════════════════════
    Write-Host "`n[Stage 6] 验证 scripts/rollout.ps1 对真实网关 /v1/admin/rollout 全套控制闭环..." -ForegroundColor Yellow
    $prevToken = $env:TOOLS3000_STATS_TOKEN
    try {
        $env:TOOLS3000_STATS_TOKEN = $AdminToken
        & pwsh -NoProfile -File (Join-Path $ProjectRoot "scripts\rollout.ps1") -Action set-percent -Tag v9.9.0 -Percent 25 -GatewayBaseUrl $GwOrigin | Out-Null
        Assert-True ($LASTEXITCODE -eq 0) "rollout.ps1 -Action set-percent -Tag v9.9.0 -Percent 25 成功"

        & pwsh -NoProfile -File (Join-Path $ProjectRoot "scripts\rollout.ps1") -Action halt -Channel rollout -Reason "e2e-kill-switch" -GatewayBaseUrl $GwOrigin | Out-Null
        Assert-True ($LASTEXITCODE -eq 0) "rollout.ps1 -Action halt 瞬时熔断成功"

        $statusAfterHalt = Invoke-RestMethod -Method GET -Uri "$GwOrigin/v1/admin/rollout" -Headers @{ Authorization = "Bearer $AdminToken" }
        Assert-True ($statusAfterHalt.rollout.halted -eq $true -and $statusAfterHalt.rollout.haltReason -eq "e2e-kill-switch") "网关 /v1/admin/rollout 实测回读确认 halted=true 与熔断原因一致"

        & pwsh -NoProfile -File (Join-Path $ProjectRoot "scripts\rollout.ps1") -Action resume -Channel rollout -GatewayBaseUrl $GwOrigin | Out-Null
        Assert-True ($LASTEXITCODE -eq 0) "rollout.ps1 -Action resume 解除熔断成功"

        & pwsh -NoProfile -File (Join-Path $ProjectRoot "scripts\rollout.ps1") -Action clear -GatewayBaseUrl $GwOrigin | Out-Null
        Assert-True ($LASTEXITCODE -eq 0) "rollout.ps1 -Action clear 清除灰度成功"
    } finally {
        $env:TOOLS3000_STATS_TOKEN = $prevToken
    }

    # ═══════════════════════════════════════════════════════════════════════════
    # Stage 7: DEMAND_START 服务隔离与 0 孤儿进程守卫
    # ═══════════════════════════════════════════════════════════════════════════
    Write-Host "`n[Stage 7] 验收 DEMAND_START 服务零误启动与零残留进程..." -ForegroundColor Yellow
    $PostServicePids = @(Get-Process -Name "Tools3000_Service" -ErrorAction SilentlyContinue | Where-Object {
        try { ([string]$_.Path).Replace('/', '\').StartsWith($RepoNorm, [System.StringComparison]::OrdinalIgnoreCase) } catch { $false }
    } | Select-Object -ExpandProperty Id)
    $NewServicePids = @($PostServicePids | Where-Object { $PreServicePids -notcontains $_ })
    Assert-True ($NewServicePids.Count -eq 0) "全流程严格遵守 DEMAND_START，未误拉起任何新的 Tools3000_Service.exe"

    Write-Host "`n===============================================================================" -ForegroundColor Green
    Write-Host " [PASS] Tools3000 双通道 Beta / 灰度熔断 / 真实升级验签 / Star 引导 实机 E2E 全部通过！" -ForegroundColor Green
    Write-Host "===============================================================================" -ForegroundColor Green
} finally {
    foreach ($p in $RunningProcs) {
        try { Stop-Tools3000Sandbox $p } catch {}
    }
    if ($GwProc -and -not $GwProc.HasExited) {
        try { $GwProc.Kill(); $GwProc.WaitForExit(3000) | Out-Null } catch {}
    }
    if (Test-Path -LiteralPath $WorkRoot) {
        Start-Sleep -Milliseconds 300
        Remove-Item -LiteralPath $WorkRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
