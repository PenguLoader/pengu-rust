# Reads OutputDebugString output the way DebugView does (DBWIN_BUFFER), and
# appends each [pengu] line, with the process that wrote it, to $Out. Runs
# until stopped, or for $MaxMinutes.
#
# A line reads: time, pid, process name, Chromium process type, then the
# core's own line. A process's command line carries the client's tokens, so
# only its --type is taken from it.
param([Parameter(Mandatory)][string]$Out, [int]$MaxMinutes = 120)

$ErrorActionPreference = 'Stop'
$created = $false
$bufferReady = [Threading.EventWaitHandle]::new($false, [Threading.EventResetMode]::AutoReset, 'DBWIN_BUFFER_READY', [ref]$created)
$dataReady = [Threading.EventWaitHandle]::new($false, [Threading.EventResetMode]::AutoReset, 'DBWIN_DATA_READY', [ref]$created)
$map = [IO.MemoryMappedFiles.MemoryMappedFile]::CreateOrOpen('DBWIN_BUFFER', 4096)
$view = $map.CreateViewAccessor(0, 4096)
$bytes = [byte[]]::new(4092)
$deadline = [DateTime]::UtcNow.AddMinutes($MaxMinutes)
# Each writer's name and type, looked up once: a writer waits on this reader.
$writers = @{}
Set-Content -LiteralPath $Out -Value "listening since $(Get-Date -Format HH:mm:ss)"

while ([DateTime]::UtcNow -lt $deadline) {
    [void]$bufferReady.Set()
    if (-not $dataReady.WaitOne(1000)) { continue }
    $writer = $view.ReadInt32(0)
    [void]$view.ReadArray(4, $bytes, 0, $bytes.Length)
    $len = [Array]::IndexOf($bytes, [byte]0)
    if ($len -lt 0) { $len = $bytes.Length }
    $text = [Text.Encoding]::Default.GetString($bytes, 0, $len).TrimEnd()
    if (-not $text.Contains('[pengu]')) { continue }
    if (-not $writers.ContainsKey($writer)) {
        $name = try { (Get-Process -Id $writer -ErrorAction Stop).ProcessName } catch { '(exited)' }
        $kind = try {
            $line = (Get-CimInstance Win32_Process -Filter "ProcessId=$writer").CommandLine
            if ($line -match '--type=([\w-]+)') { $Matches[1] } else { '' }
        } catch { '' }
        $writers[$writer] = '{0} {1}' -f $name, $kind
    }
    Add-Content -LiteralPath $Out -Value ('{0:HH:mm:ss.fff} {1,6} {2} {3}' -f (Get-Date), $writer, $writers[$writer], $text)
}
