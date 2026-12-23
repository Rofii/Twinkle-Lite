param(
    [string]$Exe = (Join-Path $PSScriptRoot "..\target\release\twinkle-lite.exe"),
    [int]$MonitorNum = 2
)

# Safe end-to-end smoke test. Restores the selected monitor's brightness before
# exiting and only closes UI windows it opened. If Settings or the brightness
# panel is already open when the test starts, the UI open/close checks are skipped
# so an existing user window is never closed. If the app was not running, the
# script starts it minimized and quits it at the end.

$ErrorActionPreference = "Stop"
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class WSmoke {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr FindWindowW(string className, string windowName);
    [DllImport("user32.dll")]
    public static extern bool PostMessageW(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam);
}
"@

$script:failed = 0
function Step([string]$name, [scriptblock]$body) {
    try {
        & $body
        Write-Output "PASS: $name"
    } catch {
        $script:failed++
        Write-Output "FAIL: $name - $($_.Exception.Message)"
    }
}
function Invoke-App([string[]]$arguments) {
    $previous = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $output = & $Exe @arguments 2>&1 | Out-String
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
    return [pscustomobject]@{ Output = $output.Trim(); Code = $code }
}
function Wait-Window([string]$className, [int]$timeoutMs = 3000) {
    $deadline = [DateTime]::UtcNow.AddMilliseconds($timeoutMs)
    do {
        $hwnd = [WSmoke]::FindWindowW($className, [NullString]::Value)
        if ($hwnd -ne [IntPtr]::Zero) { return $hwnd }
        Start-Sleep -Milliseconds 40
    } while ([DateTime]::UtcNow -lt $deadline)
    return [IntPtr]::Zero
}
function Wait-WindowGone([string]$className, [int]$timeoutMs = 3000) {
    $deadline = [DateTime]::UtcNow.AddMilliseconds($timeoutMs)
    do {
        $hwnd = [WSmoke]::FindWindowW($className, [NullString]::Value)
        if ($hwnd -eq [IntPtr]::Zero) { return $true }
        Start-Sleep -Milliseconds 40
    } while ([DateTime]::UtcNow -lt $deadline)
    return $false
}
function Close-Window([string]$className) {
    $hwnd = [WSmoke]::FindWindowW($className, [NullString]::Value)
    if ($hwnd -ne [IntPtr]::Zero) {
        [WSmoke]::PostMessageW($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    }
}

if (-not (Test-Path -LiteralPath $Exe)) {
    Write-Output "FAIL: executable not found: $Exe"
    exit 1
}
$Exe = (Resolve-Path -LiteralPath $Exe).Path

$started = $false
$hostHwnd = [WSmoke]::FindWindowW("TwinkleLite.Host", [NullString]::Value)
if ($hostHwnd -eq [IntPtr]::Zero) {
    Start-Process -FilePath $Exe -ArgumentList "--minimized" | Out-Null
    $hostHwnd = Wait-Window "TwinkleLite.Host" 5000
    if ($hostHwnd -eq [IntPtr]::Zero) {
        Write-Output "FAIL: Twinkle Lite did not start"
        exit 1
    }
    $started = $true
    Start-Sleep -Milliseconds 800
}

$script:settingsOpenedByTest = $false
$script:flyoutOpenedByTest = $false
$script:uiPreOpen = ([WSmoke]::FindWindowW("TwinkleLite.Settings", [NullString]::Value) -ne [IntPtr]::Zero) -or ([WSmoke]::FindWindowW("TwinkleLite.Flyout", [NullString]::Value) -ne [IntPtr]::Zero)

$initial = $null
$script:savedBrightness = $null
try {
    Step "single-instance --List lists DDC/CI displays" {
        $result = Invoke-App @("--List")
        if ($result.Code -ne 0) { throw "exit code $($result.Code): $($result.Output)" }
        if ($result.Output -notmatch "MonitorNum:") { throw "no MonitorNum blocks in output" }
        $script:initial = $result.Output
    }

    Step "select monitor $MonitorNum and read starting brightness" {
        $pattern = "(?ms)^MonitorNum:\s+$MonitorNum\s*$.*?(?=^MonitorNum:|\z)"
        $match = [regex]::Match($script:initial, $pattern)
        if (-not $match.Success) { throw "monitor $MonitorNum not found" }
        $m = [regex]::Match($match.Value, "Brightness:\s*(\d+)")
        if (-not $m.Success) { throw "brightness not listed for monitor $MonitorNum" }
        $script:savedBrightness = [int]$m.Groups[1].Value
    }

    Step "--Set changes brightness" {
        if ($null -eq $script:savedBrightness) { throw "starting brightness was not read" }
        $target = if ($script:savedBrightness -le 50) { 55 } else { 45 }
        $set = Invoke-App @("--MonitorNum=$MonitorNum", "--Set=$target")
        if ($set.Code -ne 0) { throw "--Set failed: $($set.Output)" }
    }

    Step "readback after --Set" {
        if ($null -eq $script:savedBrightness) { throw "starting brightness was not read" }
        $target = if ($script:savedBrightness -le 50) { 55 } else { 45 }
        $list = Invoke-App @("--List")
        $pattern = "(?ms)^MonitorNum:\s+$MonitorNum\s*$.*?(?=^MonitorNum:|\z)"
        $block = [regex]::Match($list.Output, $pattern).Value
        if ($block -notmatch "Brightness:\s*$target\b") { throw "expected $target, got: $block" }
    }

    Step "--Offset changes brightness by +5" {
        if ($null -eq $script:savedBrightness) { throw "starting brightness was not read" }
        $target = if ($script:savedBrightness -le 50) { 55 } else { 45 }
        $expected = [Math]::Min(100, $target + 5)
        $off = Invoke-App @("--MonitorNum=$MonitorNum", "--Offset=5")
        if ($off.Code -ne 0) { throw "--Offset failed: $($off.Output)" }
        $list = Invoke-App @("--List")
        $pattern = "(?ms)^MonitorNum:\s+$MonitorNum\s*$.*?(?=^MonitorNum:|\z)"
        $block = [regex]::Match($list.Output, $pattern).Value
        if ($block -notmatch "Brightness:\s*$expected\b") { throw "expected $expected, got: $block" }
    }

    Step "invalid arguments are rejected" {
        $bad = Invoke-App @("--Bogus")
        if ($bad.Code -eq 0) { throw "--Bogus unexpectedly succeeded" }
        $bad2 = Invoke-App @("--MonitorNum=99", "--Set=10")
        if ($bad2.Code -eq 0) { throw "out-of-range monitor unexpectedly succeeded" }
    }

    Step "Settings window opens and closes" {
        if ($script:uiPreOpen) {
            Write-Output "  skipped: a Settings or panel window was already open before the test"
            return
        }
        $open = Invoke-App @("--Settings")
        if ($open.Code -ne 0) { throw "--Settings failed: $($open.Output)" }
        if ((Wait-Window "TwinkleLite.Settings") -eq [IntPtr]::Zero) { throw "Settings window missing" }
        $script:settingsOpenedByTest = $true
        Close-Window "TwinkleLite.Settings"
        if (-not (Wait-WindowGone "TwinkleLite.Settings")) { throw "Settings window did not close" }
        $script:settingsOpenedByTest = $false
    }

    Step "Brightness panel opens and closes" {
        if ($script:uiPreOpen) {
            Write-Output "  skipped: a Settings or panel window was already open before the test"
            return
        }
        $open = Invoke-App @("--Show")
        if ($open.Code -ne 0) { throw "--Show failed: $($open.Output)" }
        if ((Wait-Window "TwinkleLite.Flyout") -eq [IntPtr]::Zero) { throw "Flyout window missing" }
        $script:flyoutOpenedByTest = $true
        Close-Window "TwinkleLite.Flyout"
        if (-not (Wait-WindowGone "TwinkleLite.Flyout")) { throw "Flyout window did not close" }
        $script:flyoutOpenedByTest = $false
    }

    Step "second process forwards --List and exits" {
        $second = Invoke-App @("--List")
        if ($second.Code -ne 0 -or $second.Output -notmatch "MonitorNum:") { throw "forwarded --List failed" }
    }
} finally {
    if ($null -ne $script:savedBrightness) {
        Step "restore brightness to $($script:savedBrightness)" {
            $restore = Invoke-App @("--MonitorNum=$MonitorNum", "--Set=$($script:savedBrightness)")
            if ($restore.Code -ne 0) { throw "restore failed: $($restore.Output)" }
            Start-Sleep -Milliseconds 700
        }
    } else {
        Write-Output "SKIP: restore brightness (starting value was not read)"
    }
    if ($script:flyoutOpenedByTest) { Close-Window "TwinkleLite.Flyout" }
    if ($script:settingsOpenedByTest) { Close-Window "TwinkleLite.Settings" }
    if ($started) {
        Start-Sleep -Milliseconds 300
        Invoke-App @("--Quit") | Out-Null
        $deadline = [DateTime]::UtcNow.AddMilliseconds(3000)
        while ([DateTime]::UtcNow -lt $deadline) {
            if ([WSmoke]::FindWindowW("TwinkleLite.Host", [NullString]::Value) -eq [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 50
        }
    }
}

if ($script:failed -gt 0) {
    Write-Output "$($script:failed) smoke check(s) FAILED"
    exit 1
}
Write-Output "All smoke checks passed"
exit 0
