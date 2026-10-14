$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path $PSScriptRoot -Parent
$fuzzDeps = Join-Path $projectRoot '.deps'
$fuzzRoot = Join-Path $fuzzDeps 'rapidfuzz-cpp-3.3.4'
$fuzzArchive = Join-Path $fuzzDeps 'rapidfuzz-cpp-3.3.4.zip'
New-Item -ItemType Directory -Force $fuzzDeps | Out-Null
if (-not (Test-Path -LiteralPath $fuzzArchive)) {
    Invoke-WebRequest 'https://codeload.github.com/rapidfuzz/rapidfuzz-cpp/zip/refs/tags/v3.3.4' -OutFile $fuzzArchive
}
if ((Get-FileHash -LiteralPath $fuzzArchive -Algorithm SHA256).Hash -ne 'B6BF06F5787AF4F20C2D9EEE5ADFE7DBE8034260DD65F4FD9568E87CA245EDE9') {
    throw 'Official RapidFuzz C++ 3.3.4 checksum mismatch.'
}
if (-not (Test-Path -LiteralPath "$fuzzRoot/rapidfuzz/distance/Levenshtein.hpp")) {
    Expand-Archive -LiteralPath $fuzzArchive -DestinationPath $fuzzDeps -Force
}
# Verify all compiled headers, CMake metadata and redistributed license against
# the checksum-pinned archive, including an already-extracted local SDK.
Add-Type -AssemblyName System.IO.Compression.FileSystem
$fuzzZip = [IO.Compression.ZipFile]::OpenRead($fuzzArchive)
try {
    foreach ($entry in $fuzzZip.Entries) {
        $name = $entry.FullName.Replace('\', '/')
        if (-not $entry.Name) { continue }
        if (-not ($name.StartsWith('rapidfuzz-cpp-3.3.4/rapidfuzz/') -or $name.EndsWith('/CMakeLists.txt') -or $name.EndsWith('/LICENSE'))) { continue }
        $file = Join-Path $fuzzDeps $name
        if (-not (Test-Path -LiteralPath $file)) { throw "RapidFuzz file missing: $name" }
        $stream = $entry.Open()
        $hasher = [Security.Cryptography.SHA256]::Create()
        try { $expected = [BitConverter]::ToString($hasher.ComputeHash($stream)).Replace('-', '') }
        finally { $stream.Dispose(); $hasher.Dispose() }
        if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $expected) { throw "RapidFuzz file changed: $name" }
    }
} finally { $fuzzZip.Dispose() }
