<#
.SYNOPSIS
  Phase 1b baselines (docs/ASSESSMENT.md §7): cold index, memory, query latency,
  update latency and warm start for Everything 1.5 or goz on the synthetic
  datasets. Run elevated, one tool at a time.

.DESCRIPTION
  For each dataset only its own disk is attached (disks.ps1), so the tool
  indexes one benchmark volume.

  Everything indexes only the benchmark volumes (setup-everything.ps1). Its
  cold index is timed from process start (database deleted) until the volume
  returns every entry of the manifest.

  goz always indexes C: and D: too and cannot be told otherwise. So it is
  started with no benchmark disk attached, left to finish C: and D:, and then
  the disk is attached: the cold index is timed from the moment goz lists the
  volume until it is live with every entry (the discovery delay is reported
  separately). Its memory is reported with and without that C:/D: baseline.
  goz keeps no index on disk, so its warm start is a full rebuild of every
  volume, as users would see it.

  Every query is a separate process start of es.exe or goz.exe, the way
  their CLI benchmarks measure, scoped with -path to the dataset folder.
  The client's start-up cost is measured on its own (spawn_ms).

  Results: one JSON file per tool and dataset, plus machine.json, under
  bench/results/<date>/.
#>
param(
    [Parameter(Mandatory)] [ValidateSet('everything', 'goz')] [string] $Tool,
    [ValidateSet('syn-100k', 'syn-500k', 'syn-1m')] [string[]] $Datasets = @('syn-100k', 'syn-500k', 'syn-1m'),
    [int] $Runs = 10,
    [int] $Warmup = 2,
    [int] $Restarts = 3,
    [int] $Probes = 10,
    # folder: queries limited with -path X:\data (goz walks the folder's subtree).
    # volume: a leading "X:\" term instead, which both tools treat as "this
    # volume only" (goz folds it to a constant and keeps its name-level path).
    [ValidateSet('folder', 'volume')] [string] $Scope = 'folder',
    [string] $Tools = 'D:\isbench\tools',
    [string] $Data = 'D:\isbench',
    [string] $Out
)
$ErrorActionPreference = 'Stop'
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin) { throw 'Run this script elevated: both tools need administrator rights to read NTFS.' }

$letters = @{ 'syn-100k' = 'R'; 'syn-500k' = 'S'; 'syn-1m' = 'T' }
$disks = Join-Path $PSScriptRoot 'disks.ps1'
if (-not $Out) { $Out = Join-Path (Split-Path $PSScriptRoot) "results\$(Get-Date -Format yyyy-MM-dd)" }
New-Item -ItemType Directory -Force $Out | Out-Null

# The portable Everything runs as its own named instance (setup-everything.ps1),
# so an installed Everything is never touched. Processes are matched by path.
if ($Tool -eq 'everything') {
    $client = Join-Path $Tools 'es\es.exe'
    $toolExe = Join-Path $Tools 'everything\Everything.exe'
    $instanceFile = Join-Path $Tools 'everything\es-instance.txt'
    if (-not (Test-Path $instanceFile)) { throw 'Run setup-everything.ps1 first.' }
    $instance = Get-Content $instanceFile -Raw
    $prefix = @('-instance', $instance)
    $procName = 'Everything'
} else {
    $client = Join-Path $Tools 'goz\goz.exe'
    $toolExe = Join-Path $Tools 'goz\gozd.exe'
    $prefix = @()
    $procName = 'gozd'
}
function Get-ToolProcess { @(Get-Process $procName -ErrorAction SilentlyContinue | Where-Object Path -eq $toolExe) }

function Write-Step([string] $text) { "[{0:HH:mm:ss}] {1}" -f (Get-Date), $text }

function Invoke-Client([string[]] $a) { & $client @prefix @a 2>$null }

# Result count for a query scoped to a folder; -1 while the tool is not answering.
function Get-Count([string] $path, [string] $query) {
    $terms = if ($query) { $query -split ' ' } else { @() }
    $o = Invoke-Client (@('-path', $path, '-get-result-count') + $terms)
    if ($LASTEXITCODE -ne 0 -or -not $o) { return -1 }
    $last = ($o | Select-Object -Last 1).ToString().Trim() -replace '[^\d]', ''
    if ($last) { [int64] $last } else { -1 }
}

# One client run, its output thrown away as raw bytes; wall time includes process start.
function Measure-Run([string[]] $a) {
    $psi = [Diagnostics.ProcessStartInfo]::new($client)
    foreach ($x in @($prefix) + @($a)) { $psi.ArgumentList.Add($x) }
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $p = [Diagnostics.Process]::Start($psi)
    $null = $p.StandardError.ReadToEndAsync()
    $p.StandardOutput.BaseStream.CopyTo([IO.Stream]::Null)
    $p.WaitForExit()
    $sw.Stop()
    [pscustomobject]@{ ms = $sw.Elapsed.TotalMilliseconds; exit = $p.ExitCode }
}

function Get-Stats([double[]] $xs) {
    $s = $xs | Sort-Object
    $n = $s.Count
    [ordered]@{
        median_ms = [math]::Round($s[[int][math]::Floor(($n - 1) / 2)], 1)
        p95_ms    = [math]::Round($s[[math]::Max(0, [int][math]::Ceiling(0.95 * $n) - 1)], 1)
        min_ms    = [math]::Round($s[0], 1)
        samples   = @($xs | ForEach-Object { [math]::Round($_, 1) })
    }
}

function Get-Mem {
    $p = Get-ToolProcess
    if (-not $p) { return $null }
    [pscustomobject]@{
        private_mb = [math]::Round(($p | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB, 1)
        ws_mb      = [math]::Round(($p | Measure-Object WorkingSet64 -Sum).Sum / 1MB, 1)
    }
}

$script:peak = $null
function Update-Peak {
    $m = Get-Mem
    if (-not $m) { return }
    if (-not $script:peak) { $script:peak = $m; return }
    $script:peak = [pscustomobject]@{
        private_mb = [math]::Max($script:peak.private_mb, $m.private_mb)
        ws_mb      = [math]::Max($script:peak.ws_mb, $m.ws_mb)
    }
}

function Start-Tool {
    if ($Tool -eq 'everything') {
        Start-Process $toolExe -ArgumentList '-instance', $instance | Out-Null
    } else {
        Start-Process $toolExe -ArgumentList 'run', '--console' -WindowStyle Hidden | Out-Null
    }
}

function Wait-ToolExit([int] $seconds) {
    $deadline = (Get-Date).AddSeconds($seconds)
    while ((Get-ToolProcess) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 250 }
}

function Stop-Tool {
    if (-not (Get-ToolProcess)) { return }
    if ($Tool -eq 'everything') {
        Invoke-Client @('-exit') | Out-Null   # saves its database
        Wait-ToolExit 120
    }
    Get-ToolProcess | Stop-Process -Force
    Wait-ToolExit 30
}

# Only this instance's database: files next to the portable exe, or named
# after the instance under %LOCALAPPDATA%\Everything. Never an installed copy's.
function Remove-EverythingDb {
    $dir = Split-Path $toolExe
    Get-ChildItem $dir, (Join-Path $env:LOCALAPPDATA 'Everything') -Filter '*.db' -ErrorAction SilentlyContinue |
        Where-Object { $_.DirectoryName -eq $dir -or $_.Name -like "*$instance*" } |
        Remove-Item
}

# Polls until the folder returns every expected entry. Returns seconds, or throws.
function Wait-Complete([string] $path, [int64] $expected, [int] $timeoutSec = 3600) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalSeconds -lt $timeoutSec) {
        Update-Peak
        if ((Get-Count $path '') -eq $expected) { return $sw.Elapsed.TotalSeconds }
        Start-Sleep -Milliseconds 100
    }
    throw "$path did not reach $expected entries within $timeoutSec s"
}

# goz --status: one line per volume, "  R:\   110000 entries  phase=live".
function Get-GozVolumes {
    $text = & (Join-Path $Tools 'goz\goz.exe') --status 2>$null
    if ($LASTEXITCODE -ne 0) { return $null }
    foreach ($line in $text) {
        if ($line -match '^\s+(\S+)\s+(\d+) entries\s+phase=(\S+)') {
            [pscustomobject]@{ mount = $Matches[1]; entries = [int64]$Matches[2]; phase = $Matches[3] }
        }
    }
}

$queries = @(
    @{ id = 'substring';    q = 'report' },
    @{ id = 'rare';         q = 'user_token' },   # 2 / 5 / 10 files in syn-100k / 500k / 1m
    @{ id = 'broad';        q = 'e' },
    @{ id = 'ext';          q = 'ext:pdf' },
    @{ id = 'wildcard';     q = '*.dll' },
    @{ id = 'size';         q = 'size:>1gb' },
    @{ id = 'large-videos'; q = 'ext:mp4;mkv;mov size:>100mb' },
    @{ id = 'date';         q = 'dm:2024' },
    @{ id = 'boolean';      q = 'report|invoice !draft' },
    @{ id = 'regex';        q = 'regex:^IMG_0\d\d\d\.jpg$' },
    @{ id = 'all';          q = '' }
)
$modes = [ordered]@{ count = @('-get-result-count'); page100 = @('-n', '100'); full = @() }

# Machine and tool versions, once per run.
$machineFile = Join-Path $Out 'machine.json'
if (-not (Test-Path $machineFile)) {
    $cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
    $os = Get-CimInstance Win32_OperatingSystem
    [ordered]@{
        cpu        = $cpu.Name.Trim()
        cores      = $cpu.NumberOfCores
        threads    = $cpu.NumberOfLogicalProcessors
        ram_gb     = [math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB, 1)
        os         = "$($os.Caption) build $($os.BuildNumber)"
        disk_d     = (Get-Partition -DriveLetter D | Get-Disk).FriendlyName
        date       = (Get-Date).ToString('s')
    } | ConvertTo-Json | Set-Content $machineFile
}

foreach ($ds in $Datasets) {
    $L = $letters[$ds]
    $path = "${L}:\data"
    $manifest = Join-Path $Data "$ds.manifest.tsv"
    $header = Get-Content $manifest -TotalCount 1
    if ($header -notmatch 'files=(\d+) dirs=(\d+)') { throw "bad manifest header in $manifest" }
    $expected = [int64]$Matches[1] + [int64]$Matches[2]
    $result = [ordered]@{
        tool = $Tool; dataset = $ds; volume = "${L}:"; expected_entries = $expected
        scope = $Scope; runs = $Runs; warmup = $Warmup; started = (Get-Date).ToString('s')
    }
    Write-Step "$Tool / $ds ($expected entries on ${L}:)"

    Stop-Tool
    & $disks -Action Detach -Dataset all | Out-Null
    $script:peak = $null

    if ($Tool -eq 'everything') {
        Remove-EverythingDb
        & $disks -Action Attach -Dataset $ds | Out-Null
        Start-Tool
        $result.cold_index_s = [math]::Round((Wait-Complete $path $expected), 2)
        $result.client_version = (Invoke-Client @('-get-everything-version')) -join ' '
    } else {
        Start-Tool
        Write-Step '  goz: waiting for C: and D: to be live (baseline)'
        $deadline = (Get-Date).AddMinutes(30)
        do {
            Start-Sleep -Milliseconds 500
            $vols = @(Get-GozVolumes)
        } until (($vols.Count -gt 0 -and -not ($vols | Where-Object phase -ne 'live')) -or (Get-Date) -gt $deadline)
        Start-Sleep -Seconds 10
        $result.baseline_volumes = $vols
        $result.baseline_mem = Get-Mem
        $script:peak = $null
        & $disks -Action Attach -Dataset $ds | Out-Null
        $attached = [Diagnostics.Stopwatch]::StartNew()
        $seen = $null
        while ($attached.Elapsed.TotalMinutes -lt 60) {
            Update-Peak
            $v = Get-GozVolumes | Where-Object { $_.mount -like "${L}:*" }
            if ($v -and -not $seen) { $seen = $attached.Elapsed.TotalSeconds }
            if ($v -and $v.phase -eq 'live' -and (Get-Count $path '') -eq $expected) { break }
            Start-Sleep -Milliseconds 100
        }
        if (-not $seen) { throw "goz never listed ${L}:" }
        $result.discovery_s = [math]::Round($seen, 2)
        $result.cold_index_s = [math]::Round($attached.Elapsed.TotalSeconds - $seen, 2)
        $result.client_version = (& $client --version 2>$null) -join ' '
    }
    $result.peak_mem_during_index = $script:peak
    Write-Step "  cold index: $($result.cold_index_s) s"

    Start-Sleep -Seconds 10
    $result.idle_mem = Get-Mem
    if ($Tool -eq 'goz') {
        $result.idle_mem_minus_baseline = [ordered]@{
            private_mb = [math]::Round($result.idle_mem.private_mb - $result.baseline_mem.private_mb, 1)
            ws_mb      = [math]::Round($result.idle_mem.ws_mb - $result.baseline_mem.ws_mb, 1)
        }
        $result.status_text = (& $client --status 2>$null) -join "`n"
    }

    $spawnArgs = if ($Tool -eq 'everything') { @('-version') } else { @('--version') }
    $result.spawn = Get-Stats (1..$Runs | ForEach-Object { (Measure-Run $spawnArgs).ms })

    $result.queries = @()
    foreach ($q in $queries) {
        $terms = if ($q.q) { $q.q -split ' ' } else { @() }
        if ($Scope -eq 'volume') {
            $terms = @("${L}:\") + $terms
            $where = @()
            $o = Invoke-Client (@('-get-result-count') + $terms)
            $count = if ($LASTEXITCODE -eq 0 -and $o) { [int64](("$($o | Select-Object -Last 1)").Trim() -replace '[^\d]', '') } else { -1 }
        } else {
            $where = @('-path', $path)
            $count = Get-Count $path $q.q
        }
        foreach ($mode in $modes.Keys) {
            $a = $where + $modes[$mode] + $terms
            1..$Warmup | ForEach-Object { $null = Measure-Run $a }
            $samples = 1..$Runs | ForEach-Object {
                $r = Measure-Run $a
                if ($r.exit -ne 0) { throw "$($q.id)/$mode exited $($r.exit)" }
                $r.ms
            }
            $entry = [ordered]@{ id = $q.id; query = $q.q; mode = $mode; count = $count }
            $stats = Get-Stats $samples
            foreach ($k in $stats.Keys) { $entry[$k] = $stats[$k] }
            $result.queries += $entry
        }
        Write-Step ("  {0,-13} {1,9} matches  count {2,7} ms  page {3,7} ms  full {4,8} ms" -f $q.id, $count,
            $result.queries[-3].median_ms, $result.queries[-2].median_ms, $result.queries[-1].median_ms)
    }
    $result.mem_after_queries = Get-Mem

    # Update latency: a new file is created; time until a query finds it.
    $latencies = @()
    for ($i = 1; $i -le $Probes; $i++) {
        $name = "isbenchprobe$i" + (Get-Random -Maximum 1000000)
        $file = Join-Path $path "$name.txt"
        $sw = [Diagnostics.Stopwatch]::StartNew()
        New-Item -ItemType File $file | Out-Null
        while ((Get-Count $path $name) -ne 1) {
            if ($sw.Elapsed.TotalSeconds -gt 60) { throw "probe $name never appeared" }
        }
        $latencies += $sw.Elapsed.TotalMilliseconds
        Remove-Item $file
        $gone = [Diagnostics.Stopwatch]::StartNew()
        while ((Get-Count $path $name) -ne 0 -and $gone.Elapsed.TotalSeconds -lt 60) { }
        Start-Sleep -Milliseconds 200
    }
    if ($latencies) {
        $result.update_latency = Get-Stats $latencies
        Write-Step "  update latency median $($result.update_latency.median_ms) ms"
    }

    $warm = @()
    for ($i = 1; $i -le $Restarts; $i++) {
        Stop-Tool
        $script:peak = $null
        Start-Tool
        $warm += (Wait-Complete $path $expected) * 1000
    }
    if ($warm) {
        $result.warm_start = Get-Stats $warm
        $result.warm_start_note = if ($Tool -eq 'goz') { 'goz rebuilds every volume (C:, D: and this one) on start' } else { 'Everything loads its database' }
        Write-Step "  warm start median $([math]::Round($result.warm_start.median_ms / 1000, 2)) s"
    }

    Stop-Tool
    $result.finished = (Get-Date).ToString('s')
    $suffix = if ($Scope -eq 'volume') { '-volume' } else { '' }
    $result | ConvertTo-Json -Depth 6 | Set-Content (Join-Path $Out "$Tool-$ds$suffix.json")
}

& $disks -Action Attach -Dataset all | Out-Null
Write-Step "done; results in $Out"
