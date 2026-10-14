# Preserve the old manual setup entry point; the script host is now native.
param([string]$OpenCVDir, [string]$CMake)
$ErrorActionPreference = 'Stop'
& "$PSScriptRoot/build-runtime.ps1" @PSBoundParameters
