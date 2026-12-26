[CmdletBinding()]
param([switch]$Offline)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root 'crates/Cargo.toml'
$cargoArgs = @('--manifest-path', $manifest, '--locked', '--all-features')
if ($Offline) { $cargoArgs += '--offline' }

$generic = @('video_hub', 'audio_hub', 'controller_port', 'vision_ops', 'ecs_assets', 'table_and_logs', 'arbiter', 'ecs_runtime', 'notifier')
$domain = @('bdsp_rng', 'bdsp_config_store', 'bdsp_actions', 'bdsp_automation', 'bdsp_ledger')
$production = $generic + $domain
# 火红叶绿领域模块与 BDSP 领域并列，只依赖通用底座，只由网关接入，不被 BDSP 模块依赖。
$frlgDomain = @('frlg_rng', 'frlg_automation')
# audio_hub 为跨游戏通用录音底座，共用 video_hub 的单调时钟；P10 接入流程前暂不引入网关与 BDSP 场景套件依赖。
$gatewayProduction = @($production | Where-Object { $_ -ne 'audio_hub' })
$expected = @{
    audio_hub = @('video_hub')
    ecs_runtime = @('ecs_assets')
    bdsp_ledger = @('table_and_logs')
    bdsp_actions = @('bdsp_rng', 'vision_ops', 'video_hub', 'controller_port', 'ecs_runtime')
    bdsp_automation = @('bdsp_actions', 'bdsp_rng', 'bdsp_config_store', 'bdsp_ledger', 'ecs_runtime', 'arbiter')
    bdsp_core_gateway = $gatewayProduction + $frlgDomain
    frlg_automation = @('frlg_rng')
    core_scenarios = $gatewayProduction + 'bdsp_core_gateway'
}

# 以 Cargo 实际可解析的依赖为准，包含目标特定、构建及测试依赖。
$json = & cargo metadata --format-version 1 @cargoArgs
if ($LASTEXITCODE -ne 0) { throw 'Cargo metadata failed.' }
$metadata = ($json -join "`n") | ConvertFrom-Json
$members = @($metadata.packages | Where-Object { $_.id -in $metadata.workspace_members })
$expectedMembers = $production + @('bdsp_core_gateway', 'core_scenarios') + $frlgDomain
if ((@($members.name | Sort-Object) -join ',') -ne (($expectedMembers | Sort-Object) -join ',')) {
    throw 'The Rust workspace must contain the 18 architecture members.'
}
foreach ($member in $members) {
    $local = @($member.dependencies | Where-Object { $_.path } | ForEach-Object name | Sort-Object -Unique)
    $allowed = @($expected[$member.name] | Sort-Object)
    if (($local -join ',') -ne ($allowed -join ',')) {
        throw "Unexpected workspace dependencies for $($member.name). Actual [$($local -join ', ')] expected [$($allowed -join ', ')]."
    }
    if ($member.name -in $generic -and $null -eq $member.features.specta) {
        throw "Missing opt-in specta feature on $($member.name)."
    }
}
$gui = @($metadata.packages.name | Where-Object {
    $_ -match '^(?:tauri|wry|tao|winit|gtk[34]?|gdk[34]?|webkit2gtk|webview2-com|eframe|egui|iced|slint)(?:[-_]|$)'
})
if ($gui.Count -ne 0) { throw "GUI crates in the Rust workspace: $($gui -join ', ')" }

# 词表只列领域专用标识。协议、脚本语法和视觉算法可由通用模块实现。
$forbidden = '(?:bdsp|frlg|ten[_ -]?lines|seed_?[01]|munchlax|pokefinder|project[_ -]?xs|reverse_?guard|delay_?sample|hunt_?runner|tid_?runner|493\s*\u56fe\u9274|\u6027\u683c\u8bcd\u8868|\u5c0f\u5361\u6bd4\u517d|\u706b\u7ea2|\u53f6\u7eff)'
$paths = @($generic | ForEach-Object { "crates/$_/" })
$files = & git -C $root -c core.quotepath=false ls-files --cached --others --exclude-standard -- @paths
if ($LASTEXITCODE -ne 0) { throw 'Git could not list generic crate files.' }
$matchesFound = foreach ($file in ($files | Sort-Object -Unique)) {
    $path = Join-Path $root $file
    if (Test-Path -LiteralPath $path -PathType Leaf) {
        if ($file -match '\.(rs|toml|md|txt|json|ya?ml|tsv|csv)$') {
            Select-String -LiteralPath $path -Encoding UTF8 -Pattern $forbidden
        }
    }
}
if ($matchesFound) {
    $matchesFound | ForEach-Object { Write-Host "${_}" }
    throw 'Game-specific vocabulary found in a generic crate.'
}

# 火红叶绿运行时不编译也不执行任何脚本（见 docs/decisions/2026-12-26-frlg-no-runtime-scripts.md）。
# 仅给将来 P11「导出复现脚本」保留写明位置的导出模块例外，其余火叶源码与测试一律禁止脚本编译、加载和执行。
$frlgScriptExportAllowlist = @(
    'crates/frlg_automation/src/export_script.rs',
    'crates/bdsp_core_gateway/src/frlg/export_script.rs'
)
$frlgScriptForbidden = '\b(compile_bundle|compile_script|ScriptRuntime|ScriptBundle|ScriptProgram|ScriptExternal|ScriptRepository|ScriptProgress|ScriptRecorder|TextDocument|start_script_bundle|run_editor_script)\b|ecs_runtime::(?:compile|runtime)'
$frlgPaths = @(
    'crates/frlg_rng/',
    'crates/frlg_automation/',
    'crates/bdsp_core_gateway/src/frlg.rs',
    'crates/bdsp_core_gateway/src/frlg/',
    'crates/bdsp_core_gateway/tests/frlg.rs'
)
$frlgFiles = & git -C $root -c core.quotepath=false ls-files --cached --others --exclude-standard -- @frlgPaths
if ($LASTEXITCODE -ne 0) { throw 'Git could not list FRLG source files.' }
$frlgScriptMatches = foreach ($file in ($frlgFiles | Sort-Object -Unique)) {
    if ($file -in $frlgScriptExportAllowlist) { continue }
    $path = Join-Path $root $file
    if ((Test-Path -LiteralPath $path -PathType Leaf) -and $file -match '\.rs$') {
        Select-String -LiteralPath $path -Encoding UTF8 -Pattern $frlgScriptForbidden
    }
}
if ($frlgScriptMatches) {
    $frlgScriptMatches | ForEach-Object { Write-Host "${_}" }
    throw 'Script compilation or execution found in FRLG code (only the P11 export_script allowlist may emit replay scripts).'
}
Write-Host 'Architecture OK (18 workspace members, 9 generic crates, approved Cargo topology, no GUI dependencies, forbidden vocabulary, or FRLG runtime scripts).'
