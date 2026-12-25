# Puts together the Python that the Windows installer carries: vendor\whisper. What it is made of, with addresses
# and sums, is in whisper-packages.json. A ready set stays as it is until one of its sources changes.
# This computer needs no Python of its own for it.
# Only ASCII here: Windows PowerShell 5.1 reads other letters wrong.
param([switch]$Force)

$ErrorActionPreference = 'Stop'
# With the progress bar Invoke-WebRequest spends most of the time on drawing it.
$ProgressPreference = 'SilentlyContinue'
Add-Type -AssemblyName System.IO.Compression.FileSystem

$projectRoot = Split-Path -Parent $PSScriptRoot
$listPath = Join-Path $PSScriptRoot 'whisper-packages.json'
$checkPath = Join-Path $PSScriptRoot 'check_whisper_set.py'
$workerPath = Join-Path $projectRoot 'src-tauri\resources\whisper_worker.py'
$licenses = @(Get-ChildItem -LiteralPath (Join-Path $PSScriptRoot 'whisper-licenses') -File | Sort-Object Name)
$downloadsRoot = Join-Path $projectRoot 'vendor\whisper-downloads'
$newRoot = Join-Path $projectRoot 'vendor\whisper.new'
$readyRoot = Join-Path $projectRoot 'vendor\whisper'
# The mark of a folder made by this script. The build and the installer look for it before they delete a folder.
$markName = 'set.json'

function Get-Sum([string]$Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash
}

# The path of a file from the list. It is downloaded only if it is not here yet or is damaged.
function Get-Package($Item) {
    $path = Join-Path $downloadsRoot ($Item.url -split '/')[-1]
    if ((Test-Path -LiteralPath $path -PathType Leaf) -and (Get-Sum $path) -eq $Item.sha256) { return $path }
    Write-Host ('Downloading {0} {1}, {2:N1} MB' -f $Item.name, $Item.version, ($Item.size / 1e6))
    Invoke-WebRequest -UseBasicParsing -Uri $Item.url -OutFile $path
    if ((Get-Sum $path) -ne $Item.sha256) {
        Remove-Item -LiteralPath $path
        throw "The site sent another file than the one in the list, so it was deleted: $path"
    }
    $path
}

# Unpacks an archive into the new set. $Place gets a name from the archive and answers with a path in the set,
# or with nothing if the file is not needed. A file that is already there stops the script.
function Expand-Package([string]$Archive, [scriptblock]$Place) {
    $zip = [IO.Compression.ZipFile]::OpenRead($Archive)
    try {
        foreach ($entry in $zip.Entries) {
            if ($entry.FullName.EndsWith('/')) { continue }
            $target = & $Place $entry.FullName
            if (-not $target) { continue }
            $path = [IO.Path]::Combine($newRoot, $target.Replace('/', '\'))
            [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $path)
        }
    } finally {
        $zip.Dispose()
    }
}

function Assert-Signature([string]$Name, [string]$Owner) {
    $signature = Get-AuthenticodeSignature -LiteralPath (Join-Path $newRoot $Name)
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch "\bO=$Owner,") {
        throw "$Name is not signed by $Owner`: $($signature.Status), $($signature.SignerCertificate.Subject)"
    }
}

# Starts the worker the way the app does, on a computer that seems to have nothing but Windows.
function Assert-Set {
    $empty = Join-Path ([IO.Path]::GetTempPath()) "whisper-set-$([guid]::NewGuid())"
    [void][IO.Directory]::CreateDirectory($empty)
    try {
        $start = New-Object Diagnostics.ProcessStartInfo (Join-Path $newRoot 'python.exe')
        $start.Arguments = '-X utf8 -B "{0}" "{1}" "{2}"' -f $checkPath, $workerPath, $empty
        $start.UseShellExecute = $false
        $start.RedirectStandardOutput = $true
        $start.StandardOutputEncoding = [Text.Encoding]::UTF8
        $start.EnvironmentVariables.Clear()
        $start.EnvironmentVariables['SystemRoot'] = $env:SystemRoot
        $start.EnvironmentVariables['PATH'] = "$env:SystemRoot\System32;$env:SystemRoot"
        $start.EnvironmentVariables['TEMP'] = $empty
        $start.EnvironmentVariables['USERPROFILE'] = $empty
        $process = [Diagnostics.Process]::Start($start)
        $told = $process.StandardOutput.ReadToEnd().Trim()
        $process.WaitForExit()
        if ($process.ExitCode -ne 0) { throw "The set did not pass its check, exit code $($process.ExitCode):`n$told" }
        Write-Host $told
    } finally {
        Remove-Item -LiteralPath $empty -Recurse -Force
    }
}

# The worker is a source too: a set is checked together with the worker it will run.
$sources = @($listPath, $PSCommandPath, $checkPath, $workerPath) + @($licenses | ForEach-Object FullName)
$sum = @($sources | ForEach-Object { Get-Sum $_ }) -join ' '
$markPath = Join-Path $readyRoot $markName
if (Test-Path -LiteralPath $markPath -PathType Leaf) {
    if (-not $Force -and (Get-Content -Raw -LiteralPath $markPath | ConvertFrom-Json).sources -eq $sum) {
        Write-Host "The Python for the installer is ready: $readyRoot"
        return
    }
} elseif (Test-Path -LiteralPath $readyRoot) {
    throw "This folder was not made by the script, so it stays as it is. Move it away: $readyRoot"
}

$list = Get-Content -Raw -LiteralPath $listPath | ConvertFrom-Json
[void][IO.Directory]::CreateDirectory($downloadsRoot)
if (Test-Path -LiteralPath $newRoot) { Remove-Item -LiteralPath $newRoot -Recurse -Force }

Expand-Package (Get-Package $list.python) { param($name) if ($name -ne 'pythonw.exe') { $name } }
foreach ($item in $list.packages) {
    $archive = Get-Package $item
    if ($item.name -eq 'msvc-runtime') {
        # The packages need two of these libraries. Windows looks for them next to python.exe first.
        Expand-Package $archive {
            param($name)
            if ($name -match '^[^/]+\.data/data/(msvcp140(_1)?\.dll)$') { $Matches[1] }
            elseif ($name -match '^[^/]+\.dist-info/') { "Lib/site-packages/$name" }
        }
        continue
    }
    Expand-Package $archive {
        param($name)
        if ($name -match '^[^/]+\.data/') { throw "$($item.name) has files for other folders, and nobody has decided which: $name" }
        if ($name -notmatch '(^|/)(tests?|__pycache__)/') { "Lib/site-packages/$name" }
    }
}
# Two packages come without the text of their license.
foreach ($license in $licenses) {
    $item = $list.packages | Where-Object { $_.name -eq $license.BaseName }
    Copy-Item -LiteralPath $license.FullName -Destination (Join-Path $newRoot "Lib\site-packages\$($item.name)-$($item.version).dist-info\LICENSE.txt")
}
# Where this Python looks for modules: only in its own folder, whatever else is on the computer.
$short = ($list.python.version -split '\.')[0..1] -join ''
[IO.File]::WriteAllText((Join-Path $newRoot "python$short._pth"), "python$short.zip`r`n.`r`nLib\site-packages`r`n")
[IO.File]::WriteAllText((Join-Path $newRoot 'Lib\site-packages\av.py'),
    "# faster-whisper reads sound files with PyAV. The app sends sound itself, so an empty module is enough.`r`n")

Assert-Signature 'python.exe' 'Python Software Foundation'
Assert-Signature "python$short.dll" 'Python Software Foundation'
Assert-Signature 'msvcp140.dll' 'Microsoft Corporation'
Assert-Signature 'msvcp140_1.dll' 'Microsoft Corporation'
Assert-Set

$packages = [ordered]@{}
foreach ($item in $list.packages) { $packages[$item.name] = $item.version }
$mark = [ordered]@{ sources = $sum; python = $list.python.version; packages = $packages }
[IO.File]::WriteAllText((Join-Path $newRoot $markName), ($mark | ConvertTo-Json))
if (Test-Path -LiteralPath $readyRoot) { Remove-Item -LiteralPath $readyRoot -Recurse -Force }
Move-Item -LiteralPath $newRoot -Destination $readyRoot
$files = @(Get-ChildItem -LiteralPath $readyRoot -Recurse -File)
Write-Host ('The Python for the installer is ready: {0}, {1} files, {2:N0} MB' -f $readyRoot, $files.Count, (($files | Measure-Object Length -Sum).Sum / 1e6))
