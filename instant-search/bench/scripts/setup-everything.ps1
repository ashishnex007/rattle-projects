<#
.SYNOPSIS
  One-time setup of portable Everything 1.5 for the baselines: index only the
  benchmark volumes (R:, S:, T:), never C: or D:. Run elevated.

.DESCRIPTION
  The portable copy runs as its own named instance ("isbench"), so it never
  touches an installed Everything: separate settings, database and IPC name,
  and es.exe is pointed at it with -instance.

  Everything writes its volume list to its settings file when it exits. So
  this script starts it once (it may index C: and D: read-only during that
  minute), checks es.exe reaches the 1.5 instance, exits it, then marks every
  volume other than the benchmark volumes as excluded. It prints the volume
  lines before and after.
#>
param(
    [string] $Tools = 'D:\isbench\tools',
    [string] $Instance = 'isbench',
    [string[]] $Keep = @('R:', 'S:', 'T:')
)
$ErrorActionPreference = 'Stop'
$everything = Join-Path $Tools 'everything\Everything.exe'
$es = Join-Path $Tools 'es\es.exe'
$dir = Split-Path $everything

$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin) { throw 'Run this script elevated: Everything needs administrator rights to read NTFS.' }

function Get-Ours { Get-Process Everything -ErrorAction SilentlyContinue | Where-Object Path -eq $everything }
if (Get-Ours) { throw 'The portable Everything is already running; exit it first.' }

"starting portable Everything (instance '$Instance') once to let it write its volume list..."
Start-Process $everything -ArgumentList '-instance', $Instance | Out-Null
$version = $null
$deadline = (Get-Date).AddSeconds(120)
while (-not $version -and (Get-Date) -lt $deadline) {
    $v = & $es -instance $Instance -get-everything-version 2>$null
    if ($LASTEXITCODE -eq 0 -and "$v" -like '1.5*') { $version = "$v" } else { Start-Sleep -Milliseconds 500 }
}
if (-not $version) { throw "es.exe could not reach Everything 1.5 instance '$Instance' within 2 minutes (is a first-run dialog open?)." }
"es.exe reaches Everything $version (instance '$Instance')"
Set-Content (Join-Path $dir 'es-instance.txt') -Value $Instance -NoNewline

Start-Sleep -Seconds 5
& $es -instance $Instance -exit | Out-Null
$deadline = (Get-Date).AddSeconds(60)
while ((Get-Ours) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 250 }
if (Get-Ours) { throw 'The portable Everything did not exit.' }

# Find the settings file it wrote: next to the exe (portable default) or in
# %APPDATA%\Everything, named after the instance.
$written = Get-ChildItem $dir, (Join-Path $env:APPDATA 'Everything') -Filter '*.ini' -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -like "*$Instance*" -or $_.DirectoryName -eq $dir } |
    Where-Object { Select-String -Path $_.FullName -Pattern '^ntfs_volume_paths=' -Quiet } |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (-not $written) { throw "No settings file with ntfs_volume_paths found next to $everything or in %APPDATA%\Everything." }
"settings file: $($written.FullName)"

$lines = Get-Content $written.FullName
$pathsLine = $lines | Where-Object { $_ -like 'ntfs_volume_paths=*' }
$includesIndex = [array]::FindIndex([string[]]$lines, [Predicate[string]] { param($l) $l -like 'ntfs_volume_includes=*' })
if ($includesIndex -lt 0) { throw 'ntfs_volume_includes= not found.' }
"before: $pathsLine"
"before: $($lines[$includesIndex])"

$paths = ($pathsLine -replace '^ntfs_volume_paths=', '') -split ',' | ForEach-Object { $_.Trim('"').TrimEnd('\') }
$includes = ($lines[$includesIndex] -replace '^ntfs_volume_includes=', '') -split ','
if ($paths.Count -ne $includes.Count) { throw "ntfs_volume_paths has $($paths.Count) items but ntfs_volume_includes has $($includes.Count)." }
for ($i = 0; $i -lt $paths.Count; $i++) {
    $includes[$i] = if ($Keep -contains $paths[$i].ToUpper()) { '1' } else { '0' }
}
$lines[$includesIndex] = 'ntfs_volume_includes=' + ($includes -join ',')
"after:  $($lines[$includesIndex])"

# New fixed volumes are still included automatically, so a benchmark disk
# attached later is indexed; C: and D: stay excluded by the line above.
Set-Content $written.FullName -Value $lines -Encoding utf8
"database files of this instance:"
Get-ChildItem $dir, (Join-Path $env:LOCALAPPDATA 'Everything') -Filter '*.db' -ErrorAction SilentlyContinue |
    Where-Object { $_.DirectoryName -eq $dir -or $_.Name -like "*$Instance*" } | ForEach-Object { "  $($_.FullName)" }
"done"
