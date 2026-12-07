<#
.SYNOPSIS
Checks a built core.dll: its export table, its imports and its version
resource.

.DESCRIPTION
- The export table holds ordinal 6000 alone, without a name: rundll32 calls
  the bootstrap by it, and nothing calls anything else.
- The imports name none of the functions antivirus heuristics flag in a
  module that loads itself into other processes (the core resolves them when
  it uses them), and no C runtime that a machine would need installed.
- The version resource names Pengu Loader, with the workspace's version.

Exits with the number of failed checks.

.PARAMETER Path
The core.dll to check. By default, the release build's.
#>
[CmdletBinding()]
param(
    [string]$Path = (Join-Path $PSScriptRoot '..\target\release\core.dll')
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'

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

$Path = (Resolve-Path -LiteralPath $Path).ProviderPath
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$dumpbin = & $vswhere -latest -products * -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' |
    Select-Object -First 1
if (-not $dumpbin) {
    throw 'dumpbin.exe not found: install the MSVC build tools'
}
Write-Host "checking $Path"

$exports = & $dumpbin /nologo /exports $Path
$functions = $exports | Select-String '^\s+(\d+) number of functions' | ForEach-Object { $_.Matches[0].Groups[1].Value }
$names = $exports | Select-String '^\s+(\d+) number of names' | ForEach-Object { $_.Matches[0].Groups[1].Value }
$ordinal = $exports | Select-String '^\s+6000\s+[0-9A-F]+\s+\[NONAME\]'
Test-That ($functions -eq '1' -and $names -eq '0' -and $ordinal) 'exports ordinal 6000 alone, without a name'

$imports = & $dumpbin /nologo /imports $Path
$flagged = 'VirtualAllocEx', 'WriteProcessMemory', 'CreateRemoteThread', 'ShellExecuteA', 'ShellExecuteW', 'ShellExecuteExW'
$named = $flagged | Where-Object { $imports -match "\s$_$" }
Test-That (-not $named) "imports none of $($flagged -join ', ')"
$runtimes = $imports | Select-String '^\s+(vcruntime\S*|msvcp\S*|ucrtbase\S*|api-ms-win-crt-\S*)\.dll$'
Test-That (-not $runtimes) 'imports no C runtime'

$cargo = Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\Cargo.toml')
$version = $cargo | Select-String '^version = "([^"]+)"' | Select-Object -First 1 |
    ForEach-Object { $_.Matches[0].Groups[1].Value }
$info = (Get-Item -LiteralPath $Path).VersionInfo
Test-That ($info.CompanyName -eq 'PenguLoader') 'company is PenguLoader'
Test-That ($info.ProductName -eq 'Pengu Loader') 'product is Pengu Loader'
Test-That ($info.FileDescription -eq 'Pengu Loader core module') 'description is the core module'
Test-That ($info.OriginalFilename -eq 'core.dll') 'original file name is core.dll'
Test-That ($info.FileVersion -eq $version -and $info.ProductVersion -eq $version) "version is the workspace's, $version"

exit $failures
