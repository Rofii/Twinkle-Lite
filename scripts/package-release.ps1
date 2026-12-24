param(
    [string]$ExpectedVersion = "",
    [string]$OutDir = "",
    [switch]$SkipBuild,
    [string]$IsccPath = ""
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $repoRoot "dist"
} elseif (-not [System.IO.Path]::IsPathRooted($OutDir)) {
    $OutDir = Join-Path $repoRoot $OutDir
}

function Write-Utf8NoBom([string]$Path, [string]$Content) {
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Content, $utf8NoBom)
}

function Get-CargoVersion([string]$CargoTomlPath) {
    $inPackage = $false
    foreach ($line in (Get-Content -LiteralPath $CargoTomlPath)) {
        $trimmed = $line.Trim()
        if ($trimmed -match '^\[(.+)\]$') {
            $inPackage = ($Matches[1] -eq 'package')
            continue
        }
        if ($inPackage -and $trimmed -match '^version\s*=\s*"([^"]+)"') {
            return $Matches[1]
        }
    }
    throw "Could not find [package] version in $CargoTomlPath"
}

function Find-Iscc([string]$ExplicitPath) {
    if (-not [string]::IsNullOrWhiteSpace($ExplicitPath)) {
        if (-not (Test-Path -LiteralPath $ExplicitPath)) {
            throw "ISCC.exe not found at explicit path: $ExplicitPath"
        }
        return (Resolve-Path -LiteralPath $ExplicitPath).Path
    }
    $cmd = Get-Command iscc -ErrorAction SilentlyContinue
    if ($cmd) {
        return $cmd.Source
    }
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
        (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"),
        (Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe")
    )
    foreach ($candidate in $candidates) {
        if (-not [string]::IsNullOrWhiteSpace($candidate) -and (Test-Path -LiteralPath $candidate)) {
            return $candidate
        }
    }
    throw "Inno Setup 6 compiler (ISCC.exe) not found. Install Inno Setup 6 or pass -IsccPath."
}

$cargoToml = Join-Path $repoRoot "Cargo.toml"
$version = Get-CargoVersion $cargoToml
if ($version -notmatch '^\d+\.\d+\.\d+$') {
    throw "Cargo.toml version '$version' must be semver MAJOR.MINOR.PATCH for Windows packaging."
}

if (-not [string]::IsNullOrWhiteSpace($ExpectedVersion)) {
    $normalizedExpected = $ExpectedVersion.Trim().TrimStart('v', 'V')
    if ($normalizedExpected -ne $version) {
        throw "Version mismatch: Cargo.toml has '$version', expected '$normalizedExpected'."
    }
}

Write-Output "Packaging Twinkle Lite v$version"

if (-not $SkipBuild) {
    $prevRustFlags = $env:RUSTFLAGS
    $hadRustFlags = Test-Path Env:RUSTFLAGS
    $env:RUSTFLAGS = "-D warnings"
    Push-Location $repoRoot
    try {
        Write-Output "Running cargo test --locked..."
        & cargo test --locked
        if ($LASTEXITCODE -ne 0) { throw "cargo test failed with exit code $LASTEXITCODE" }

        Write-Output "Running cargo build --release --locked..."
        & cargo build --release --locked
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed with exit code $LASTEXITCODE" }
    } finally {
        Pop-Location
        if ($hadRustFlags) {
            $env:RUSTFLAGS = $prevRustFlags
        } else {
            Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
        }
    }
}

$exePath = Join-Path $repoRoot "target\release\twinkle-lite.exe"
if (-not (Test-Path -LiteralPath $exePath)) {
    throw "Release binary not found: $exePath"
}

$verInfo = (Get-Item -LiteralPath $exePath).VersionInfo
if ($verInfo.ProductVersion -ne $version) {
    throw "Embedded PE ProductVersion '$($verInfo.ProductVersion)' does not match Cargo.toml '$version'. Rebuild release binary first."
}
Write-Output "Verified binary PE metadata: ProductName='$($verInfo.ProductName)', FileVersion='$($verInfo.FileVersion)', CompanyName='$($verInfo.CompanyName)'"

$iscc = Find-Iscc $IsccPath
Write-Output "Using Inno Setup compiler: $iscc"

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$outDirFull = (Resolve-Path -LiteralPath $OutDir).Path

$installerName = "TwinkleLite-Setup-$version-x64.exe"
$portableName = "TwinkleLite-Portable-$version-x64.zip"
$installerPath = Join-Path $outDirFull $installerName
$portablePath = Join-Path $outDirFull $portableName
$checksumsPath = Join-Path $outDirFull "SHA256SUMS.txt"

Remove-Item -LiteralPath $installerPath, $portablePath, $checksumsPath -Force -ErrorAction SilentlyContinue

# 1. Build Inno Setup installer
$issPath = Join-Path $repoRoot "packaging\innosetup\twinkle-lite.iss"
Write-Output "Compiling installer: $installerName"
& $iscc "/Q" "/DAppVersion=$version" "/DRepoRoot=$repoRoot" "/DSourceExe=$exePath" "/DOutputDir=$outDirFull" $issPath
if ($LASTEXITCODE -ne 0) {
    throw "ISCC.exe failed with exit code $LASTEXITCODE"
}
if (-not (Test-Path -LiteralPath $installerPath)) {
    throw "Expected installer was not created: $installerPath"
}

# 2. Build Portable ZIP
Write-Output "Creating portable archive: $portableName"
$stagingDir = Join-Path $outDirFull ".portable-staging-$version"
if (Test-Path -LiteralPath $stagingDir) {
    Remove-Item -LiteralPath $stagingDir -Recurse -Force
}
New-Item -ItemType Directory -Path $stagingDir -Force | Out-Null
try {
    Copy-Item -LiteralPath $exePath -Destination (Join-Path $stagingDir "twinkle-lite.exe")
    Copy-Item -LiteralPath (Join-Path $repoRoot "README.md") -Destination (Join-Path $stagingDir "README.md")
    Copy-Item -LiteralPath (Join-Path $repoRoot "LICENSE") -Destination (Join-Path $stagingDir "LICENSE")
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::CreateFromDirectory(
        $stagingDir,
        $portablePath,
        [System.IO.Compression.CompressionLevel]::Optimal,
        $false
    )
} finally {
    Remove-Item -LiteralPath $stagingDir -Recurse -Force -ErrorAction SilentlyContinue
}

# 3. Compute SHA-256 checksums
$installerHashLower = (Get-FileHash -LiteralPath $installerPath -Algorithm SHA256).Hash.ToLowerInvariant()
$portableHashLower = (Get-FileHash -LiteralPath $portablePath -Algorithm SHA256).Hash.ToLowerInvariant()
$installerHashUpper = $installerHashLower.ToUpperInvariant()

$checksumLines = @(
    "$installerHashLower  $installerName",
    "$portableHashLower  $portableName"
)
Write-Utf8NoBom -Path $checksumsPath -Content (($checksumLines -join "`n") + "`n")

# 4. Render WinGet & Scoop manifests
$wingetOutDir = Join-Path $outDirFull "winget"
$scoopOutDir = Join-Path $outDirFull "scoop"
New-Item -ItemType Directory -Path $wingetOutDir -Force | Out-Null
New-Item -ItemType Directory -Path $scoopOutDir -Force | Out-Null

$wingetTemplates = Get-ChildItem -LiteralPath (Join-Path $repoRoot "packaging\winget") -Filter "*.yaml"
foreach ($tpl in $wingetTemplates) {
    $rendered = [System.IO.File]::ReadAllText($tpl.FullName)
    $rendered = $rendered.Replace("{{VERSION}}", $version)
    $rendered = $rendered.Replace("{{INSTALLER_SHA256}}", $installerHashUpper)
    if ($rendered -match '\{\{') {
        throw "Unreplaced template placeholder remained in $($tpl.Name)"
    }
    Write-Utf8NoBom -Path (Join-Path $wingetOutDir $tpl.Name) -Content $rendered
}

$scoopTemplate = Join-Path $repoRoot "packaging\scoop\twinkle-lite.json"
$scoopRendered = [System.IO.File]::ReadAllText($scoopTemplate)
$scoopRendered = $scoopRendered.Replace("{{VERSION}}", $version)
$scoopRendered = $scoopRendered.Replace("{{PORTABLE_SHA256}}", $portableHashLower)
if ($scoopRendered -match '\{\{') {
    throw "Unreplaced template placeholder remained in twinkle-lite.json"
}
Write-Utf8NoBom -Path (Join-Path $scoopOutDir "twinkle-lite.json") -Content $scoopRendered

# 5. Summary
Write-Output ""
Write-Output "Release artifacts created in $outDirFull`:"
foreach ($item in @($installerPath, $portablePath, $checksumsPath)) {
    $info = Get-Item -LiteralPath $item
    $kb = [Math]::Round($info.Length / 1KB, 1)
    Write-Output ("  {0,-40} {1,8:N1} KB" -f $info.Name, $kb)
}
Write-Output "  winget\  ($($wingetTemplates.Count) manifest files rendered)"
Write-Output "  scoop\   (twinkle-lite.json rendered)"
Write-Output ""
Write-Output "SHA256SUMS.txt:"
foreach ($line in $checksumLines) {
    Write-Output "  $line"
}
