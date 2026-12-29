[CmdletBinding()]
param([switch]$Offline)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root 'crates/Cargo.toml'
$cargoArgs = @('--manifest-path', $manifest, '--locked', '--all-features')
if ($Offline) { $cargoArgs += '--offline' }

$generic = @('video_hub', 'audio_hub', 'controller_port', 'vision_ops', 'ecs_assets', 'table_and_logs', 'arbiter', 'ecs_runtime', 'notifier', 'run_kit')
$domain = @('bdsp_rng', 'bdsp_config_store', 'bdsp_actions', 'bdsp_automation', 'bdsp_ledger')
$production = $generic + $domain
# 火红叶绿领域模块与 BDSP 领域并列，只依赖通用底座，只由网关接入，不被 BDSP 模块依赖。
$frlgDomain = @('frlg_rng', 'frlg_automation')
# audio_hub 为跨游戏通用录音底座，共用 video_hub 的单调时钟，由网关接入火红叶绿的声音判闪。BDSP 场景套件用不到它。
$scenarioProduction = @($production | Where-Object { $_ -ne 'audio_hub' })
$expected = @{
    audio_hub = @('video_hub')
    ecs_runtime = @('ecs_assets')
    run_kit = @('arbiter', 'controller_port', 'ecs_runtime', 'video_hub', 'vision_ops')
    bdsp_ledger = @('table_and_logs')
    bdsp_actions = @('bdsp_rng', 'vision_ops', 'video_hub', 'controller_port', 'run_kit')
    bdsp_automation = @('bdsp_actions', 'bdsp_rng', 'bdsp_config_store', 'bdsp_ledger', 'ecs_runtime', 'arbiter', 'run_kit')
    bdsp_core_gateway = $production + $frlgDomain
    frlg_automation = @('frlg_rng')
    core_scenarios = $scenarioProduction + 'bdsp_core_gateway'
}

# 以 Cargo 实际可解析的依赖为准，包含目标特定、构建及测试依赖。
$json = & cargo metadata --format-version 1 @cargoArgs
if ($LASTEXITCODE -ne 0) { throw 'Cargo metadata failed.' }
$metadata = ($json -join "`n") | ConvertFrom-Json
$members = @($metadata.packages | Where-Object { $_.id -in $metadata.workspace_members })
$expectedMembers = $production + @('bdsp_core_gateway', 'core_scenarios') + $frlgDomain
if ((@($members.name | Sort-Object) -join ',') -ne (($expectedMembers | Sort-Object) -join ',')) {
    throw 'The Rust workspace must contain the 19 architecture members.'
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
# 仅「导出复现脚本」模块例外：它只生成脚本，不读回来当输入，其余火叶源码与测试一律禁止脚本编译、加载和执行。
$frlgScriptExportAllowlist = @(
    'crates/frlg_automation/src/export_script.rs',
    'crates/bdsp_core_gateway/src/frlg/export_script.rs'
)
# 花括号导入可以跨行，所以对整份源码匹配，不逐行匹配。
$frlgScriptForbidden = '(?i)\b(?:compile_bundle|compile_script|compile_text|ScriptRuntime|ScriptBundle|ScriptProgram|ScriptExternal|ScriptRepository|script_repository|ScriptProgress|ScriptRecorder|TextDocument|FrozenScripts?|start_script_bundle|run_editor_script|drive_script|ScriptHost)\b|ecs_runtime::(?:\{[^}]*?\b)?(?:compile|runtime)'
$frlgScriptCommand = '(?i)"scripts\.(?:run|resume)"'
# 编辑器互斥测试只放行命令名。外置文件必须同时匹配路径和文件级测试属性；禁用标识符始终全文检查。
$interopTest = 'crates/bdsp_core_gateway/src/frlg/tests/interop.rs'
function Find-FrlgScriptUse([string]$Text, [string]$Path = '') {
    $production = ($Text -split '(?m)^#\[cfg\(test\)\]\s*^mod tests \{', 2)[0]
    if ($Path -ceq $interopTest -and $Text -cmatch '(?m)^#!\[cfg\(test\)\]\s*$') {
        $production = ''
    }
    foreach ($hit in @([regex]::Matches($Text, $frlgScriptForbidden)) + @([regex]::Matches($production, $frlgScriptCommand))) {
        $line = $Text.Substring(0, $hit.Index).Split("`n").Count
        '{0}: {1}' -f $line, ($hit.Value -replace '\s+', ' ')
    }
}
# R.6：每次检查先用反例证明门禁会命中，再用正例证明它不误伤原生流程仍在使用的写法。
foreach ($bad in @(
    'use bdsp_automation::scripts::FrozenScript;'
    'use bdsp_automation::scripts::{replace_save_layout, FrozenScripts};'
    'let program = ecs_runtime::compile_text("a.ecs", text)?;'
    "use ecs_runtime::{`n    AdapterError,`n    compile_text,`n};"
    "use ecs_runtime::{`n    AdapterError,`n    runtime::Interpreter,`n};"
    'use ecs_runtime::{compile::Compiler, GamepadSink};'
    'let doc = self.script_repository().read(path)?;'
    'use run_kit::script_loop::drive_script;'
    'gateway.request("scripts.run", payload)?;'
    'gateway.request("scripts.resume", payload)?;'
    "gateway.request(`"scripts.run`", payload)?;`n#[cfg(test)]`nmod tests {`n}"
    "#[cfg(test)]`nmod tests {`n    use ecs_runtime::compile_bundle;`n}"
)) {
    if (-not (Find-FrlgScriptUse $bad)) { throw "FRLG script gate missed a known violation: $bad" }
}
foreach ($good in @(
    'use ecs_runtime::{AdapterError, GamepadSink, ScriptInput, StickSide};'
    'use run_kit::script_bridge::LeaseGamepadSink;'
    'gateway.request("scripts.stop", json!({}))?;'
    "#[cfg(test)]`nmod tests {`n    rig.gateway.request(`"scripts.run`", editor);`n}"
)) {
    if (Find-FrlgScriptUse $good) { throw "FRLG script gate rejected allowed code: $good" }
}
$commands = 'gateway.request("scripts.run", editor); gateway.request("scripts.resume", editor);'
$testSource = "#![cfg(test)]`n$commands"
if (Find-FrlgScriptUse $testSource $interopTest) { throw 'FRLG gate rejected editor mutex tests.' }
foreach ($bad in @($commands, "// $testSource", "$testSource`ncompile_bundle();")) {
    if (-not (Find-FrlgScriptUse $bad $interopTest)) { throw "FRLG gate missed a violation in mutex tests: $bad" }
}
if (-not (Find-FrlgScriptUse $testSource 'crates/bdsp_core_gateway/src/frlg/tests/other.rs')) {
    throw 'FRLG gate allowed editor commands outside mutex tests.'
}
$frlgPaths = @(
    'crates/frlg_rng/',
    'crates/frlg_automation/',
    'crates/bdsp_core_gateway/src/frlg.rs',
    'crates/bdsp_core_gateway/src/frlg/',
    'crates/bdsp_core_gateway/tests/frlg*'
)
$frlgFiles = & git -C $root -c core.quotepath=false ls-files --cached --others --exclude-standard -- @frlgPaths
if ($LASTEXITCODE -ne 0) { throw 'Git could not list FRLG source files.' }
$frlgScriptMatches = foreach ($file in ($frlgFiles | Sort-Object -Unique)) {
    if ($file -in $frlgScriptExportAllowlist) { continue }
    $path = Join-Path $root $file
    if ((Test-Path -LiteralPath $path -PathType Leaf) -and $file -match '\.rs$') {
        Find-FrlgScriptUse (Get-Content -LiteralPath $path -Raw -Encoding UTF8) $file | ForEach-Object { "${file}:$_" }
    }
}
if ($frlgScriptMatches) {
    $frlgScriptMatches | ForEach-Object { Write-Host "${_}" }
    throw 'Script compilation or execution found in FRLG code (only the P11 export_script allowlist may emit replay scripts).'
}
# vision_ops 的 ocr feature 默认开启，工作区里的下游成员也会启用它；只单独选中该包才能发现关闭后的编译错误。
$noOcrArgs = @('check', '--manifest-path', $manifest, '--locked', '-p', 'vision_ops', '--no-default-features', '--all-targets')
if ($Offline) { $noOcrArgs += '--offline' }
& cargo @noOcrArgs
if ($LASTEXITCODE -ne 0) { throw 'vision_ops does not compile without the ocr feature.' }
Write-Host 'Architecture OK (19 workspace members, 10 generic crates, approved Cargo topology, no GUI dependencies, forbidden vocabulary, or FRLG runtime scripts).'
