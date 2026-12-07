<#
.SYNOPSIS
Tests scripts\activate.ps1 without touching the machine's activation: the
registry under a throwaway key in HKCU, the data root under a throwaway
folder in TEMP.

Runs under Windows PowerShell 5.1 and PowerShell 7. Exits with the number of
failed checks.
#>
Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'

. (Join-Path $PSScriptRoot '..\activate.ps1')

$failures = 0
function Test-That {
    param([bool]$Holds, [string]$What)
    if ($Holds) {
        Write-Host "ok    $What"
    } else {
        Write-Host "FAIL  $What"
        $script:failures++
    }
}

$run = [guid]::NewGuid().ToString('N')
$hive = [Microsoft.Win32.RegistryHive]::CurrentUser
$parent = "Software\pengu-rust-tests\$run"
$subKey = "$parent\LeagueClientUx.exe"
$temp = Join-Path ([IO.Path]::GetTempPath()) "pengu-rust-tests-$run"

function Read-Key {
    $base = Open-BaseKey $hive
    try { $base.OpenSubKey($subKey) } finally { $base.Dispose() }
}

try {
    # The value, as v1.1.6's loader wrote it: $"rundll32 \"{ModulePath}\", #6000 "
    $core = 'C:\Program Files\Pengu Loader\core.dll'
    $value = Format-DebuggerValue $core
    Test-That ($value -ceq 'rundll32 "C:\Program Files\Pengu Loader\core.dll", #6000 ') 'the value is v1.1.6''s, trailing space included'
    Test-That ((Get-CoreFromValue $value) -ceq $core) 'the value names its core.dll'
    Test-That ($null -eq (Get-CoreFromValue 'vsjitdebugger.exe')) 'another debugger names no core.dll'
    Test-That ($null -eq (Get-CoreFromValue $null)) 'no value names no core.dll'

    Set-Debugger -Value $value -Hive $hive -SubKey $subKey
    $key = Read-Key
    try {
        Test-That ($key.GetValue('Debugger') -ceq $value) 'the value written reads back the same'
        Test-That ($key.GetValueKind('Debugger') -eq [Microsoft.Win32.RegistryValueKind]::String) 'the value is a REG_SZ'
    } finally {
        $key.Dispose()
    }
    Test-That ((Get-Debugger -Hive $hive -SubKey $subKey) -ceq $value) 'the value is read back by name'

    Remove-Debugger -Hive $hive -SubKey $subKey
    Test-That ($null -eq (Read-Key)) 'disabling removes the value, and the key it was alone in'
    Remove-Debugger -Hive $hive -SubKey $subKey
    Test-That $true 'disabling twice is harmless'

    Set-Debugger -Value $value -Hive $hive -SubKey $subKey
    $base = Open-BaseKey $hive
    try {
        $key = $base.CreateSubKey("$subKey\PerfOptions")
        $key.SetValue('CpuPriorityClass', 3, [Microsoft.Win32.RegistryValueKind]::DWord)
        $key.Dispose()
    } finally {
        $base.Dispose()
    }
    Remove-Debugger -Hive $hive -SubKey $subKey
    $key = Read-Key
    try {
        Test-That ($null -ne $key -and $null -eq $key.GetValue('Debugger') -and $key.SubKeyCount -eq 1) 'disabling leaves the client''s other options'
    } finally {
        if ($key) { $key.Dispose() }
    }

    # An earlier install, as v1.1.6 laid it out: plugins and the datastore
    # beside its core.dll.
    $install = Join-Path $temp 'Pengu Loader'
    New-Item -ItemType Directory -Path (Join-Path $install 'plugins\theme') -Force | Out-Null
    Set-Content -LiteralPath (Join-Path $install 'plugins\theme\index.js') -Value 'export function init() {}'
    Set-Content -LiteralPath (Join-Path $install 'plugins\loose.js') -Value '// loose'
    Set-Content -LiteralPath (Join-Path $install 'datastore') -Value 'stored'
    Set-Content -LiteralPath (Join-Path $install 'config') -Value 'OptimizeClient=1'
    $previous = Format-DebuggerValue (Join-Path $install 'core.dll')

    $root = Join-Path $temp '.pengu'
    $copied = @(Initialize-DataRoot -Root $root -Previous $previous)
    Test-That ($copied.Count -eq 3) "the run that creates the data root copies the install's files ($($copied.Count))"
    Test-That ((Get-Content -LiteralPath (Join-Path $root 'plugins\theme\index.js')) -ceq 'export function init() {}') 'a folder plugin is copied'
    Test-That (Test-Path -LiteralPath (Join-Path $root 'plugins\loose.js')) 'a file plugin is copied'
    Test-That ((Get-Content -LiteralPath (Join-Path $root 'datastore')) -ceq 'stored') 'the datastore is copied'
    Test-That ((Get-Item -LiteralPath (Join-Path $root 'config')).Length -eq 0) 'the config is created empty, the old one left behind'
    Test-That (Test-Path -LiteralPath (Join-Path $install 'datastore')) 'nothing is moved'

    Set-Content -LiteralPath (Join-Path $install 'datastore') -Value 'changed since'
    Set-Content -LiteralPath (Join-Path $install 'plugins\new.js') -Value '// new'
    $copied = @(Initialize-DataRoot -Root $root -Previous $previous)
    Test-That ($copied.Count -eq 0) 'a second run copies nothing'
    Test-That ((Get-Content -LiteralPath (Join-Path $root 'datastore')) -ceq 'stored') 'a second run leaves the data root''s files untouched'

    $fresh = Join-Path $temp 'fresh'
    $copied = @(Initialize-DataRoot -Root $fresh -Previous $null)
    Test-That ($copied.Count -eq 0 -and (Test-Path -LiteralPath (Join-Path $fresh 'plugins')) -and (Test-Path -LiteralPath (Join-Path $fresh 'config'))) 'with no earlier install, the data root is created empty'

    $existing = Join-Path $temp 'existing'
    New-Item -ItemType Directory -Path $existing | Out-Null
    Set-Content -LiteralPath (Join-Path $existing 'config') -Value 'use_devtools = true'
    $copied = @(Initialize-DataRoot -Root $existing -Previous $previous)
    Test-That ($copied.Count -eq 0) 'a data root that already exists gets nothing copied'
    Test-That ((Get-Content -LiteralPath (Join-Path $existing 'config')) -ceq 'use_devtools = true') 'an existing config is kept'
    Test-That (Test-Path -LiteralPath (Join-Path $existing 'plugins')) 'a missing plugins folder is created'
} finally {
    $base = Open-BaseKey $hive
    try {
        $base.DeleteSubKeyTree($parent, $false)
        $tests = $base.OpenSubKey('Software\pengu-rust-tests')
        if ($tests) {
            $left = $tests.SubKeyCount + $tests.ValueCount
            $tests.Dispose()
            if ($left -eq 0) { $base.DeleteSubKey('Software\pengu-rust-tests', $false) }
        }
    } finally {
        $base.Dispose()
    }
    Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host "$failures failed, PowerShell $($PSVersionTable.PSVersion)"
exit $failures
