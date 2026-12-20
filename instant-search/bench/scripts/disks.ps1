<#
.SYNOPSIS
  Creates, attaches or detaches the benchmark virtual disks (docs/ASSESSMENT.md §7.2).

.DESCRIPTION
  One expandable VHDX per dataset, formatted NTFS and given a fixed drive letter,
  so indexers see a real NTFS volume with its own MFT and USN journal:

    syn-100k  ->  R:   D:\isbench\syn-100k.vhdx
    syn-500k  ->  S:   D:\isbench\syn-500k.vhdx
    syn-1m    ->  T:   D:\isbench\syn-1m.vhdx

  Uses diskpart, which works on Windows 11 Home (Mount-VHD needs Hyper-V).
  Must run elevated. Attachments do not survive a reboot: run -Action Attach again.
  The script only ever touches the VHDX files above; it refuses to create one
  that already exists, and to use a drive letter that is taken.

.EXAMPLE
  .\disks.ps1 -Action Create -Dataset syn-100k
  .\disks.ps1 -Action Attach -Dataset all
  .\disks.ps1 -Action Detach -Dataset all
#>
param(
    [Parameter(Mandatory)] [ValidateSet('Create', 'Attach', 'Detach')] [string] $Action,
    [Parameter(Mandatory)] [ValidateSet('syn-100k', 'syn-500k', 'syn-1m', 'all')] [string] $Dataset,
    [string] $Folder = 'D:\isbench',
    [int] $MaxSizeMB = 16384
)
$ErrorActionPreference = 'Stop'

$letters = [ordered]@{ 'syn-100k' = 'R'; 'syn-500k' = 'S'; 'syn-1m' = 'T' }

$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin) { throw 'Run this script elevated (diskpart needs administrator rights).' }

function Invoke-Diskpart([string[]] $Lines) {
    $script = New-TemporaryFile
    try {
        Set-Content -Path $script -Value $Lines -Encoding ascii
        $out = & diskpart.exe /s $script.FullName
        if ($LASTEXITCODE -ne 0) { throw "diskpart failed:`n$($out -join "`n")" }
    } finally {
        Remove-Item $script -Force
    }
}

$names = if ($Dataset -eq 'all') { @($letters.Keys) } else { @($Dataset) }
foreach ($name in $names) {
    $letter = $letters[$name]
    $vhdx = Join-Path $Folder "$name.vhdx"
    switch ($Action) {
        'Create' {
            if (Test-Path $vhdx) { throw "$vhdx already exists; refusing to overwrite it." }
            if (Test-Path "${letter}:\") { throw "Drive ${letter}: is already in use." }
            New-Item -ItemType Directory -Force $Folder | Out-Null
            Invoke-Diskpart @(
                "create vdisk file=`"$vhdx`" maximum=$MaxSizeMB type=expandable",
                "select vdisk file=`"$vhdx`"",
                'attach vdisk',
                'convert gpt',
                'create partition primary',
                "format fs=ntfs quick label=`"isb-$($name.Substring(4))`"",
                "assign letter=$letter"
            )
            "created $vhdx as ${letter}:"
        }
        'Attach' {
            if (-not (Test-Path $vhdx)) { throw "$vhdx does not exist; create it first." }
            if (Test-Path "${letter}:\") { "${letter}: already attached"; continue }
            Invoke-Diskpart @("select vdisk file=`"$vhdx`"", 'attach vdisk')
            # Windows usually restores the letter; assign it if it did not.
            Start-Sleep -Seconds 2
            if (-not (Test-Path "${letter}:\")) {
                $part = Get-DiskImage -ImagePath $vhdx | Get-Disk | Get-Partition |
                    Where-Object Type -eq 'Basic' | Select-Object -First 1
                $part | Set-Partition -NewDriveLetter $letter
            }
            "attached $vhdx as ${letter}:"
        }
        'Detach' {
            if (-not (Test-Path $vhdx)) { "$vhdx does not exist"; continue }
            if (-not (Test-Path "${letter}:\")) { "$vhdx is not attached"; continue }
            Invoke-Diskpart @("select vdisk file=`"$vhdx`"", 'detach vdisk')
            "detached $vhdx"
        }
    }
}
