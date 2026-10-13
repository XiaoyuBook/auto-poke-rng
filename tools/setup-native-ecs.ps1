$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path $PSScriptRoot -Parent
$ecsBoostRoot = Join-Path $projectRoot '.deps/boost_1_90_0'
if (-not (Test-Path -LiteralPath "$ecsBoostRoot/native-ecs-headers.complete")) {
    $ecsBoostArchive = Join-Path $projectRoot '.deps/boost_1_90_0.zip'
    if (-not (Test-Path -LiteralPath $ecsBoostArchive)) {
        Invoke-WebRequest 'https://archives.boost.io/release/1.90.0/source/boost_1_90_0.zip' -OutFile $ecsBoostArchive
    }
    # Official release metadata: /release/1.90.0/source/boost_1_90_0.zip.json
    if ((Get-FileHash -LiteralPath $ecsBoostArchive -Algorithm SHA256).Hash -ne 'BDC79F179D1A4A60C10FE764172946D0EEAFAD65E576A8703C4D89D49949973C') {
        throw 'Official Boost 1.90.0 checksum mismatch.'
    }
    # Only header-only libraries are used. Avoid extracting unrelated docs,
    # compiled-library sources and examples from the full upstream archive.
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $ecsArchive = [System.IO.Compression.ZipFile]::OpenRead($ecsBoostArchive)
    try {
        foreach ($entry in $ecsArchive.Entries) {
            $name = $entry.FullName.Replace('\', '/')
            if (-not ($name.StartsWith('boost_1_90_0/boost/') -or $name -eq 'boost_1_90_0/LICENSE_1_0.txt')) { continue }
            if (-not $entry.Name) { continue }
            $destination = [IO.Path]::GetFullPath((Join-Path (Join-Path $projectRoot '.deps') $name))
            if (-not $destination.StartsWith([IO.Path]::GetFullPath($ecsBoostRoot) + [IO.Path]::DirectorySeparatorChar)) { throw 'Unexpected Boost archive path' }
            [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($destination)) | Out-Null
            [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $destination, $true)
        }
        New-Item -ItemType File -Path "$ecsBoostRoot/native-ecs-headers.complete" -Force | Out-Null
    } finally { $ecsArchive.Dispose() }
}
