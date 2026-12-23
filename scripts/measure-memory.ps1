param(
    [string]$ProcessName = "twinkle-lite",
    [string]$Label = "",
    [int]$Seconds = 1,
    [string]$OutFile = ""
)

# Measures all processes with the given image name and aggregates their
# working set, private bytes, handles and threads. When -Seconds > 0, also
# measures CPU time consumed during that window (idle app should use ~0).
$procs = @(Get-Process -Name $ProcessName -ErrorAction SilentlyContinue)
if ($procs.Count -eq 0) {
    Write-Error "No process named '$ProcessName' is running."
    exit 1
}

$cpuBefore = ($procs | Measure-Object -Property CPU -Sum).Sum
if ($Seconds -gt 0) {
    Start-Sleep -Seconds $Seconds
}
$procs = @(Get-Process -Name $ProcessName -ErrorAction SilentlyContinue | Where-Object { $_.Id -in $procs.Id })
$cpuAfter = ($procs | Measure-Object -Property CPU -Sum).Sum

$ws = ($procs | Measure-Object -Property WorkingSet64 -Sum).Sum
$private = ($procs | Measure-Object -Property PrivateMemorySize64 -Sum).Sum
$handles = ($procs | Measure-Object -Property HandleCount -Sum).Sum
$threads = ($procs | ForEach-Object { $_.Threads.Count } | Measure-Object -Sum).Sum
$cpuDelta = [math]::Round($cpuAfter - $cpuBefore, 3)
$elapsed = [math]::Max($Seconds, 1)
$cpuPct = if ($Seconds -gt 0) { [math]::Round(($cpuDelta / $elapsed) * 100, 2) } else { 0 }
$name = if ($Label) { $Label } else { $ProcessName }

$result = [pscustomobject]@{
    Label        = $name
    Processes    = $procs.Count
    Pids         = ($procs.Id -join ",")
    WorkingSetMB = [math]::Round($ws / 1MB, 2)
    PrivateMB    = [math]::Round($private / 1MB, 2)
    Handles      = $handles
    Threads      = $threads
    CpuDeltaSec  = $cpuDelta
    CpuPctOneCore = $cpuPct
    WindowSec    = $Seconds
}

$result | Format-List
if ($OutFile) {
    $result | Export-Csv -Path $OutFile -NoTypeInformation -Encoding UTF8
}
