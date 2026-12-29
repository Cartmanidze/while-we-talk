param([string]$OutputDirectory, [switch]$Installer)

$ErrorActionPreference = 'Stop'

$buildRoot = $PSScriptRoot
$cargoBin = Join-Path ([Environment]::GetFolderPath('UserProfile')) '.cargo\bin'
$targetRoot = Join-Path $buildRoot 'src-tauri\target'
$workerSource = Join-Path $buildRoot 'src-tauri\resources\whisper_worker.py'
$agySource = Join-Path $buildRoot 'vendor\agy.exe'
$whisperSource = Join-Path $buildRoot 'vendor\whisper'
if (-not $OutputDirectory) { $OutputDirectory = if ($Installer) { 'installer-dist' } else { 'desktop-dist' } }
$outputRoot = [IO.Path]::GetFullPath((Join-Path $buildRoot $OutputDirectory))
if (-not $outputRoot.StartsWith($buildRoot + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'The output directory must stay inside the project.'
}
$originalPath = $env:PATH
$originalCargoTarget = $env:CARGO_TARGET_DIR
$originalRustFlags = $env:CARGO_ENCODED_RUSTFLAGS
$originalUpdateSite = $env:WWT_UPDATE_SITE
$originalUpdateKey = $env:WWT_UPDATE_KEY

if (-not (Test-Path -LiteralPath (Join-Path $cargoBin 'cargo.exe') -PathType Leaf)) {
    throw 'Rust Cargo was not found in the current user .cargo\bin directory.'
}
if (-not (Test-Path -LiteralPath $workerSource -PathType Leaf)) {
    throw 'The local Whisper worker is missing: src-tauri\resources\whisper_worker.py'
}

Push-Location -LiteralPath $buildRoot
try {
    $env:PATH = $cargoBin + [IO.Path]::PathSeparator + $originalPath
    # Keep the expected output path even when another project set CARGO_TARGET_DIR.
    $env:CARGO_TARGET_DIR = $targetRoot
    # Only for checks: a build with them takes its updates from another place and trusts another key.
    $env:WWT_UPDATE_SITE = $null
    $env:WWT_UPDATE_KEY = $null
    # Rust keeps the source paths of libraries in the program for its error messages. Those sources lie
    # in the user folder, so its name would ship in every build: the flag writes that folder as ~.
    # The encoded form keeps a user folder with spaces in one flag.
    $flagSeparator = [string][char]0x1f
    $rustFlags = if ($originalRustFlags) { $originalRustFlags -split $flagSeparator }
        elseif ($env:RUSTFLAGS) { $env:RUSTFLAGS.Trim() -split '\s+' }
        else { @() }
    $userProfile = [Environment]::GetFolderPath('UserProfile')
    $env:CARGO_ENCODED_RUSTFLAGS = (@($rustFlags) + "--remap-path-prefix=$userProfile=~") -join $flagSeparator
    $npmCommand = (Get-Command npm.cmd -ErrorAction Stop).Source

    if (-not (Test-Path -LiteralPath (Join-Path $buildRoot 'node_modules') -PathType Container)) {
        & $npmCommand ci
        if ($LASTEXITCODE -ne 0) { throw "npm ci failed with exit code $LASTEXITCODE" }
    }

    if ($Installer) {
        if (-not (Test-Path -LiteralPath $agySource -PathType Leaf)) {
            throw 'Antigravity CLI is missing: vendor\agy.exe'
        }
        & (Join-Path $buildRoot 'scripts\prepare-whisper.ps1')
        & $npmCommand run tauri -- build --bundles nsis --config src-tauri/tauri.installer.conf.json --ci
        if ($LASTEXITCODE -ne 0) { throw "Tauri installer build failed with exit code $LASTEXITCODE" }

        $config = Get-Content -Raw -LiteralPath 'src-tauri\tauri.conf.json' | ConvertFrom-Json
        $package = Join-Path $targetRoot "release\bundle\nsis\$($config.productName)_$($config.version)_x64-setup.exe"
        if (-not (Test-Path -LiteralPath $package -PathType Leaf)) { throw "The Windows x64 installer was not found: $package" }
        New-Item -ItemType Directory -Path $outputRoot -Force | Out-Null
        $setup = Join-Path $outputRoot "WhileWeTalk-$($config.version)-x64-setup.exe"
        Copy-Item -LiteralPath $package -Destination $setup -Force
        Write-Host "Installer ready: $setup"
        return
    }

    & $npmCommand run tauri -- build --no-bundle
    if ($LASTEXITCODE -ne 0) { throw "Tauri build failed with exit code $LASTEXITCODE" }

    $executableSource = Join-Path $targetRoot 'release\while-we-talk.exe'
    if (-not (Test-Path -LiteralPath $executableSource -PathType Leaf)) {
        throw 'The build finished without src-tauri\target\release\while-we-talk.exe'
    }

    $resourcesOutput = Join-Path $outputRoot 'resources'
    New-Item -ItemType Directory -Path $resourcesOutput -Force | Out-Null
    Copy-Item -LiteralPath $executableSource -Destination (Join-Path $outputRoot 'WhileWeTalk.exe') -Force
    foreach ($name in @('whisper_worker.py', 'graphics_card.py', 'probe_phrase.wav', 'probe_phrase.txt')) {
        Copy-Item -LiteralPath (Join-Path $buildRoot "src-tauri\resources\$name") -Destination (Join-Path $resourcesOutput $name) -Force
    }
    foreach ($guideName in @('README.md', 'README-build.md')) {
        $guideSource = Join-Path $buildRoot $guideName
        if (Test-Path -LiteralPath $guideSource -PathType Leaf) {
            Copy-Item -LiteralPath $guideSource -Destination (Join-Path $outputRoot $guideName) -Force
        }
    }

    if (Test-Path -LiteralPath $agySource -PathType Leaf) {
        $vendorOutput = Join-Path $outputRoot 'vendor'
        New-Item -ItemType Directory -Path $vendorOutput -Force | Out-Null
        Copy-Item -LiteralPath $agySource -Destination (Join-Path $vendorOutput 'agy.exe') -Force
    } else {
        Write-Warning 'Antigravity CLI was not copied. Set the path to an installed official client in the app.'
    }

    # prepare-whisper.ps1 leaves set.json in the folders it makes. A folder without this mark is somebody else's.
    $whisperOutput = Join-Path $outputRoot 'whisper'
    if (-not (Test-Path -LiteralPath (Join-Path $whisperSource 'set.json') -PathType Leaf)) {
        Write-Warning 'The built-in Python was not copied. Speech recognition will not start in this folder. Run scripts\prepare-whisper.ps1 and build again.'
    } elseif ((Test-Path -LiteralPath $whisperOutput) -and -not (Test-Path -LiteralPath (Join-Path $whisperOutput 'set.json') -PathType Leaf)) {
        Write-Warning "The built-in Python was not copied: this folder was not made by the build. Move it away: $whisperOutput"
    } else {
        if (Test-Path -LiteralPath $whisperOutput) { Remove-Item -LiteralPath $whisperOutput -Recurse -Force }
        Copy-Item -LiteralPath $whisperSource -Destination $whisperOutput -Recurse
    }

    Write-Host "Build ready: $(Join-Path $outputRoot 'WhileWeTalk.exe')"
    if (Test-Path -LiteralPath (Join-Path $whisperOutput 'python.exe') -PathType Leaf) {
        Write-Host 'This folder has a Python of its own. The app itself offers to download the Whisper model.'
    } else {
        Write-Host 'This folder has no Python of its own, so speech recognition will not start here.'
    }
} finally {
    $env:PATH = $originalPath
    $env:CARGO_TARGET_DIR = $originalCargoTarget
    $env:CARGO_ENCODED_RUSTFLAGS = $originalRustFlags
    $env:WWT_UPDATE_SITE = $originalUpdateSite
    $env:WWT_UPDATE_KEY = $originalUpdateKey
    Pop-Location
}
