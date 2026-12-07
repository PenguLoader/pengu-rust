<#
.SYNOPSIS
Activates Pengu Loader: Windows starts League's client through core.dll.

.DESCRIPTION
Writes the Image File Execution Options value that makes Windows start
LeagueClientUx.exe through core.dll:

    HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\LeagueClientUx.exe
        Debugger = rundll32 "<core.dll>", #6000

and creates the data root, %LOCALAPPDATA%\.pengu, with an empty config file
and a plugins folder.

When the script creates the data root and the value it replaces names the
core.dll of an earlier install, that install's plugins folder and datastore
are copied into the data root. Nothing is moved, and nothing is overwritten.

Writing the value needs an administrator, so the script asks once, through
UAC. The data root is written as the user who runs the script.

.PARAMETER Path
The core.dll to activate. By default, the one beside this script.

.PARAMETER Disable
Remove the value, so that League starts on its own.

.EXAMPLE
.\activate.ps1

.EXAMPLE
.\activate.ps1 -Path ..\target\release\core.dll

.EXAMPLE
.\activate.ps1 -Disable
#>
[CmdletBinding()]
param(
    [string]$Path = (Join-Path $PSScriptRoot 'core.dll'),
    [switch]$Disable,
    # Set on the elevated run, which writes the registry and nothing else.
    [Parameter(DontShow)]
    [switch]$Elevated
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'

$IfeoKey = 'SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\LeagueClientUx.exe'

function Format-DebuggerValue {
    # The value names core.dll exactly as Pengu Loader has always written
    # it, the trailing space included.
    param([Parameter(Mandatory)][string]$CorePath)
    "rundll32 `"$CorePath`", #6000 "
}

function Get-CoreFromValue {
    # The core.dll a value of that shape names, or nothing.
    param([AllowNull()][string]$Value)
    if ($Value -match '^\s*rundll32(\.exe)?\s+"([^"]+)"\s*,\s*#6000\s*$') {
        $Matches[2]
    }
}

function Open-BaseKey {
    # The 64-bit view, which LeagueClientUx.exe's options live in, even from
    # a 32-bit PowerShell.
    param([Microsoft.Win32.RegistryHive]$Hive)
    [Microsoft.Win32.RegistryKey]::OpenBaseKey($Hive, [Microsoft.Win32.RegistryView]::Registry64)
}

function Get-Debugger {
    param(
        [Microsoft.Win32.RegistryHive]$Hive = 'LocalMachine',
        [string]$SubKey = $IfeoKey
    )
    $base = Open-BaseKey $Hive
    try {
        $key = $base.OpenSubKey($SubKey)
        if ($key) {
            try { $key.GetValue('Debugger') } finally { $key.Dispose() }
        }
    } finally {
        $base.Dispose()
    }
}

function Set-Debugger {
    param(
        [Parameter(Mandatory)][string]$Value,
        [Microsoft.Win32.RegistryHive]$Hive = 'LocalMachine',
        [string]$SubKey = $IfeoKey
    )
    $base = Open-BaseKey $Hive
    try {
        $key = $base.CreateSubKey($SubKey)
        try {
            $key.SetValue('Debugger', $Value, [Microsoft.Win32.RegistryValueKind]::String)
        } finally {
            $key.Dispose()
        }
    } finally {
        $base.Dispose()
    }
}

function Remove-Debugger {
    # Remove the value. The key goes too when nothing else is in it; other
    # options for the client stay.
    param(
        [Microsoft.Win32.RegistryHive]$Hive = 'LocalMachine',
        [string]$SubKey = $IfeoKey
    )
    $base = Open-BaseKey $Hive
    try {
        $key = $base.OpenSubKey($SubKey, $true)
        if (-not $key) {
            return
        }
        try {
            $key.DeleteValue('Debugger', $false)
            $empty = $key.ValueCount -eq 0 -and $key.SubKeyCount -eq 0
        } finally {
            $key.Dispose()
        }
        if ($empty) {
            $base.DeleteSubKey($SubKey, $false)
        }
    } finally {
        $base.Dispose()
    }
}

function Copy-Missing {
    # Copy $From to $To, file by file, skipping every file $To already has.
    # Returns the files copied.
    param([string]$From, [string]$To)
    if (Test-Path -LiteralPath $From -PathType Leaf) {
        if (-not (Test-Path -LiteralPath $To)) {
            Copy-Item -LiteralPath $From -Destination $To
            $To
        }
        return
    }
    # Relative names are cut from the full names the listing gives, so the
    # root is spelled the way the listing spells it.
    $From = (Get-Item -LiteralPath $From).FullName.TrimEnd('\')
    foreach ($item in Get-ChildItem -LiteralPath $From -Recurse -Force) {
        $target = Join-Path $To $item.FullName.Substring($From.Length).TrimStart('\')
        if ($item.PSIsContainer) {
            if (-not (Test-Path -LiteralPath $target)) {
                New-Item -ItemType Directory -Path $target | Out-Null
            }
        } elseif (-not (Test-Path -LiteralPath $target)) {
            Copy-Item -LiteralPath $item.FullName -Destination $target
            $target
        }
    }
}

function Initialize-DataRoot {
    # Create the data root, its config and its plugins folder, each when
    # absent. On the run that creates the root, copy in the plugins and
    # datastore beside the core.dll that $Previous names. Returns the files
    # copied.
    param(
        [Parameter(Mandatory)][string]$Root,
        [AllowNull()][string]$Previous
    )
    $created = -not (Test-Path -LiteralPath $Root)
    New-Item -ItemType Directory -Path (Join-Path $Root 'plugins') -Force | Out-Null
    $config = Join-Path $Root 'config'
    if (-not (Test-Path -LiteralPath $config)) {
        New-Item -ItemType File -Path $config | Out-Null
    }

    $core = Get-CoreFromValue $Previous
    if (-not $created -or -not $core) {
        return
    }
    # The config stays behind: its keys are not the ones this core reads.
    $install = Split-Path -Parent $core
    foreach ($name in 'plugins', 'datastore') {
        $from = Join-Path $install $name
        if (Test-Path -LiteralPath $from) {
            Copy-Missing -From $from -To (Join-Path $Root $name)
        }
    }
}

function Test-Administrator {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    ([Security.Principal.WindowsPrincipal]$identity).IsInRole(
        [Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Invoke-Elevated {
    # Run this script again, elevated, with $Arguments. Returns its exit code.
    param([string[]]$Arguments)
    $shell = (Get-Process -Id $PID).Path
    $quoted = $Arguments | ForEach-Object { if ($_ -match '\s') { "`"$_`"" } else { $_ } }
    $command = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"") + $quoted
    try {
        $process = Start-Process -FilePath $shell -ArgumentList $command -Verb RunAs -Wait -PassThru
    } catch {
        Write-Host "Administrator rights were not granted: $($_.Exception.Message)"
        return 1
    }
    $process.ExitCode
}

function Invoke-Activation {
    if ($Disable) {
        if (-not (Test-Administrator)) {
            return Invoke-Elevated @('-Disable')
        }
        Remove-Debugger
        Write-Host 'Pengu Loader is off: League starts on its own.'
        return 0
    }

    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        Write-Host "No core.dll at $Path. Nothing was changed."
        return 1
    }
    $core = (Resolve-Path -LiteralPath $Path).ProviderPath

    if (-not $Elevated) {
        $root = Join-Path $env:LOCALAPPDATA '.pengu'
        $copied = @(Initialize-DataRoot -Root $root -Previous (Get-Debugger))
        Write-Host "Data root: $root"
        foreach ($file in $copied) {
            Write-Host "  copied $file"
        }
    }

    if (-not (Test-Administrator)) {
        $code = Invoke-Elevated @('-Path', $core, '-Elevated')
        if ($code -ne 0) {
            Write-Host "Pengu Loader was not activated: the elevated run failed, exit code $code."
            return $code
        }
    } else {
        Set-Debugger -Value (Format-DebuggerValue $core)
    }

    if (-not $Elevated) {
        Write-Host "Pengu Loader is on: League starts through $core"
        Write-Host ''
        Write-Host 'While it is on, moving or deleting that core.dll stops League from starting,'
        Write-Host 'and so does deleting the build it belongs to, until you run this script with -Disable.'
    }
    0
}

# Dot-sourced, the script only defines its functions, for its tests.
if ($MyInvocation.InvocationName -ne '.') {
    exit (Invoke-Activation)
}
