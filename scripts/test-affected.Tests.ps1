[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$suite = {
$selector = Join-Path $PSScriptRoot 'test-affected.ps1'
$architecture = '.\scripts\check-rust-architecture.ps1'
$coreTest = 'cargo test --manifest-path crates/Cargo.toml --locked'
# R.6/R.7：文档门禁在每个计划的最前面运行，改到门禁本身或全量验收时再加上门禁的测试。
$docGate = 'node scripts/verify-docs.mjs'
$docGateTests = 'node --test scripts/verify-docs.test.mjs'
$frontendAndShell = @(
    'npm.cmd --prefix frontend test'
    'npm.cmd --prefix frontend run build'
    'node frontend/scripts/verify-pad-pixels.mjs'
    'cargo test --offline -j 2 --manifest-path tauri-shell/Cargo.toml --locked'
)

# 从 Cargo metadata 读取真实集成测试目标，防止脚本输出不存在的 --test 名称。
function Get-CargoCommand {
    $cargo = Get-Command cargo -ErrorAction SilentlyContinue
    if ($cargo) { return $cargo.Source }
    $fallback = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
    if (Test-Path -LiteralPath $fallback) { return $fallback }
    throw 'cargo.exe is required for scenario target property tests.'
}

$cargoCommand = Get-CargoCommand
$metadata = & $cargoCommand metadata --locked --no-deps --format-version 1 --manifest-path (Join-Path $PSScriptRoot '..\crates\Cargo.toml') | ConvertFrom-Json
$coreScenarioTargets = @($metadata.packages | Where-Object name -eq 'core_scenarios' | Select-Object -ExpandProperty targets | Where-Object { $_.kind -contains 'test' } | Select-Object -ExpandProperty name)
if ($coreScenarioTargets.Count -eq 0) { throw 'Cargo metadata returned no core_scenarios test targets.' }

# SPEC-24/30：标签解析、引用、评分和自动准入的公开契约变化，都要跑文字标签的真实网关回放。
# 主要公共入口的场景组合属性。每个被选出的目标必须存在，且模块变更不能漏掉其覆盖场景。
$scenarioCases = [ordered]@{
    'crates/bdsp_core_gateway/src/lib.rs' = @('a_core', 'advance_parameters', 'blink', 'frlg_notifications', 'hunt', 'ocr_readiness', 'script', 'spec26_calibration', 'spec_lock', 'starter', 'tid')
    # SPEC-05/09/31：可注入性和真实首键跨越脚本编译、运行器与网关，任一公开契约改变均需复验。
    'crates/ecs_runtime/src/lib.rs' = @('advance_parameters', 'ocr_readiness', 'script')
    'crates/bdsp_automation/src/lib.rs' = @('advance_parameters', 'hunt', 'ocr_readiness', 'player_text', 'spec26_calibration', 'spec_lock', 'starter', 'tid')
    'crates/bdsp_rng/src/lib.rs' = @('hunt', 'player_text', 'spec26_calibration', 'spec_lock', 'starter', 'tid')
    'crates/bdsp_config_store/src/lib.rs' = @('blink', 'hunt', 'spec_lock', 'starter', 'tid')
    'crates/vision_ops/src/lib.rs' = @('hunt', 'ocr_readiness', 'player_text', 'script', 'spec26_calibration', 'starter', 'tid')
    'crates/ecs_assets/src/lib.rs' = @('ocr_readiness', 'script')
    'crates/bdsp_actions/src/lib.rs' = @('ocr_readiness', 'player_text', 'script')
    'crates/run_kit/src/lib.rs' = @('blink', 'hunt', 'ocr_readiness', 'player_text', 'script', 'spec_lock', 'starter', 'tid')
    'crates/arbiter/src/lib.rs' = @('frlg_notifications', 'player_text')
    'crates/notifier/src/lib.rs' = @('frlg_notifications')
    'crates/controller_port/src/lib.rs' = @('player_text')
    'crates/video_hub/src/lib.rs' = @('player_text', 'frlg_notifications')
}
foreach ($case in $scenarioCases.GetEnumerator()) {
    $lines = @(& $selector -DryRun -ChangedFiles $case.Key 6>&1 | ForEach-Object { $_.ToString() })
    $selected = @($lines | ForEach-Object {
        if ($_ -match '--test\s+([^\s]+)') { $Matches[1] }
    })
    foreach ($target in $selected) {
        if ($coreScenarioTargets -notcontains $target) {
            throw "Selected core_scenarios target '$target' does not exist in Cargo metadata."
        }
    }
    foreach ($required in $case.Value) {
        if ($selected -notcontains $required) {
            throw "Scenario '$required' was omitted for $($case.Key)."
        }
    }
}
Write-Host "PASS core_scenarios target existence and coverage property ($($coreScenarioTargets -join ', '))"

# 比较实际执行命令及其顺序，忽略场景提示，避免依赖 Pester 或 Git 工作区状态。
function Assert-Plan([string]$Name, [hashtable]$Options, [string[]]$Expected, [string]$Jobs = '', [string[]]$Gate = @($docGate)) {
    $Expected = @($Gate) + @($Expected)
    # 宿主默认限制并行链接。显式指定 Cargo 并发时不得覆盖，验证后恢复调用方环境。
    $previous = $env:CARGO_BUILD_JOBS
    try {
        $env:CARGO_BUILD_JOBS = $Jobs
        $actual = @(& $selector -DryRun @Options 6>&1 | ForEach-Object { $_.ToString() } |
            Where-Object { $_ -match '^(?:npm\.cmd |node |cargo |\.\\scripts\\)' })
    } finally {
        $env:CARGO_BUILD_JOBS = $previous
    }
    if (($actual -join "`n") -cne ($Expected -join "`n")) {
        throw "Unexpected test plan for ${Name}.`nExpected:`n$($Expected -join "`n")`nActual:`n$($actual -join "`n")"
    }
    Write-Host "PASS $Name"
}

foreach ($jobs in '1', '2', '4') {
    Assert-Plan "host respects CARGO_BUILD_JOBS=$jobs" @{ ChangedFiles = @('tauri-shell/tests/gateway_host.rs') } (
        $frontendAndShell[0..2] + 'cargo test --offline --manifest-path tauri-shell/Cargo.toml --locked'
    ) $jobs
}
Assert-Plan 'frontend bridge' @{ ChangedFiles = @('frontend/src/desktop/tauri.ts') } $frontendAndShell
# 检查反方向的遗漏。新增真实测试文件应能直接选中，不能只靠工作区全量偶然执行。
foreach ($target in $coreScenarioTargets) {
    Assert-Plan "scenario $target" @{ ChangedFiles = @("crates/core_scenarios/tests/$target.rs") } @(
        $architecture
        "$coreTest -p core_scenarios --test $target"
    )
}
Assert-Plan 'Tauri integration test' @{ ChangedFiles = @('tauri-shell/tests/gateway_host.rs') } $frontendAndShell
# R.6：逐个计算真实反向闭包，防止漏掉新依赖。宿主清单须单独核验，不能被网关传递路径掩盖。
$libs = @($metadata.packages | Where-Object name -ne 'core_scenarios')
$rootDir = Split-Path $PSScriptRoot
$hostMeta = & $cargoCommand metadata --locked --no-deps --format-version 1 --manifest-path "$rootDir/tauri-shell/Cargo.toml" | ConvertFrom-Json
$shell = @($hostMeta.packages.dependencies | Where-Object path | Select-Object -ExpandProperty name)
$null = . $selector -DryRun -ChangedFiles @() 6>&1
if (!$shell -or (Compare-Object $shell $shellDeps)) { throw 'Shell dependencies differ from Cargo metadata.' }
foreach ($lib in $libs) {
    $closure = @($lib.name)
    do {
        $count = $closure.Count
        foreach ($other in $libs) {
            if ($other.name -notin $closure -and ($other.dependencies | Where-Object { $_.name -in $closure })) { $closure += $other.name }
        }
    } while ($closure.Count -gt $count)
    $plan = & $selector -DryRun -ChangedFiles "crates/$($lib.name)/src/nested/module.rs" 6>&1 | Out-String
    foreach ($dep in $closure) {
        if ($plan -notmatch "-p $dep\b") { throw "$($lib.name) missed $dep" }
    }
    if (($closure | Where-Object { $_ -in $shell }) -and $plan -notmatch 'tauri-shell/Cargo.toml') { throw "Missed shell for $($lib.name)" }
}
$imports = Get-ChildItem "$rootDir/tauri-shell/src", "$rootDir/tauri-shell/tests" -Filter *.rs -Recurse | Select-String '#\[path\s*=\s*"(?:\.\./)+(crates/[^" ]+)"'
if (!$imports) { throw 'No cross-crate host imports detected.' }
foreach ($import in $imports) {
    $file = $import.Matches[0].Groups[1].Value
    $pkg = if ($file -like 'crates/core_scenarios/*') { 'core_scenarios' } else { 'bdsp_core_gateway --features specta' }
    Assert-Plan $file @{ChangedFiles = @($file)} ($frontendAndShell[0..2] + @($architecture, "$coreTest -p $pkg", $frontendAndShell[3]))
}
foreach ($file in 'Cargo.toml','Cargo.lock') {
    Assert-Plan $file @{ ChangedFiles = @("crates/$file") } ($frontendAndShell[0..2] + @($architecture, "$coreTest --workspace --all-features", $frontendAndShell[3]))
}
foreach ($testPath in 'tests/a.rs','src/tests.rs','src/tests/sub.rs','src/x/tests.rs','src/x/tests/sub.rs') {
    Assert-Plan $testPath @{ChangedFiles = @("crates/bdsp_core_gateway/$testPath")} @($architecture, "$coreTest -p bdsp_core_gateway --features specta")
}
# 精确比较包、场景和宿主顺序，防止上游变动无差别跑网关的全部场景。
function Assert-Contract($files, $pkgs, $targets) {
    $expected = $frontendAndShell[0..2] + $architecture
    foreach ($pkg in $pkgs) {
        $line = "$coreTest -p $pkg"
        if ($pkg -eq 'bdsp_core_gateway') { $line += ' --features specta' }
        $expected += $line
    }
    foreach ($target in $targets) { $expected += "$coreTest -p core_scenarios --test $target" }
    Assert-Plan ($files -join ',') @{ChangedFiles = @($files)} ($expected + $frontendAndShell[3])
}
$auto = @('bdsp_automation','bdsp_core_gateway')
$actions = @('bdsp_actions') + $auto
$kit = @('run_kit') + $actions
$flowTests = @('advance_parameters','hunt','ocr_readiness','player_text','spec26_calibration','spec_lock','starter','tid')
$actionTests = $flowTests[0..3] + 'script' + $flowTests[4..7]
$kitTests = @('advance_parameters','blink') + $actionTests[1..8]
Assert-Contract 'crates/bdsp_rng/src/lib.rs' (@('bdsp_rng') + $actions) $actionTests
foreach ($path in 'crates/filter_names.rs','third_party/Project_Xs_CHN','third_party/Project_Xs_CHN/a.py') {
    Assert-Contract $path (@('bdsp_rng','bdsp_config_store') + $actions) $kitTests
}
foreach ($path in 'lib','timing','script_loop') { Assert-Contract "crates/run_kit/src/$path.rs" $kit $kitTests }
foreach ($path in 'lib','session') { Assert-Contract "crates/audio_hub/src/$path.rs" @('audio_hub','bdsp_core_gateway') @() }
foreach ($path in 'crates/ecs_assets/src/lib.rs','script/a.ecs') { Assert-Contract $path (@('ecs_assets','ecs_runtime') + $kit) $kitTests }
Assert-Contract 'data/bdsp-starter/seed.ecs' $auto $flowTests
foreach ($path in 'lib','planner') { Assert-Contract "crates/frlg_rng/src/$path.rs" @('bdsp_core_gateway','frlg_rng','frlg_automation') @('frlg_notifications') }
foreach ($path in 'lib','project','flow') { Assert-Contract "crates/frlg_automation/src/$path.rs" @('bdsp_core_gateway','frlg_automation') @('frlg_notifications') }
foreach ($path in 'src/lib.rs','resources/names_zh.json','resources/owoow/personal.json') {
    Assert-Contract "crates/swsh_rng/$path" @('bdsp_core_gateway','swsh_rng','swsh_automation') @()
}
Assert-Contract 'crates/swsh_automation/src/lib.rs' @('bdsp_core_gateway','swsh_automation') @()
# 内嵌资源与源码一样编译进下游，火叶的内置图片和数据也走同一条规则。
Assert-Contract 'crates/frlg_rng/resources/data/game_text.json' @('bdsp_core_gateway','frlg_rng','frlg_automation') @('frlg_notifications')
Assert-Contract 'crates/frlg_automation/resources/a.png' @('bdsp_core_gateway','frlg_automation') @('frlg_notifications')
Assert-Plan 'crate tests stay local' @{ ChangedFiles = @('crates/swsh_rng/tests/resources/a.json') } @($architecture, "$coreTest -p swsh_rng")
$prod = 'crates\frlg_rng\src\planner.rs'
$test = 'crates/frlg_rng/tests/a.rs'
foreach ($paths in @(@($test,$prod,$prod), @($prod,$test))) { Assert-Contract $paths @('bdsp_core_gateway','frlg_rng','frlg_automation') @('frlg_notifications') }
# 显式指定契约时，即使没有改动文件也要展开全链。
$publicPlan = & $selector -DryRun -ChangedFiles @() -PublicContract 'ecs_assets' 6>&1 | Out-String
$assetPlan = & $selector -DryRun -ChangedFiles 'crates/ecs_assets/src/lib.rs' 6>&1 | Out-String
if ($publicPlan -cne $assetPlan) { throw 'PublicContract differs from the production closure.' }
$gatewayTests = $scenarioCases['crates/bdsp_core_gateway/src/lib.rs']
Assert-Contract 'crates/bdsp_core_gateway/src/gateway.rs' @('bdsp_core_gateway') $gatewayTests
Assert-Contract @($prod,'crates/bdsp_core_gateway/Cargo.toml') @('bdsp_core_gateway','frlg_rng','frlg_automation') $gatewayTests
Assert-Plan 'generated TypeScript contract' @{ ChangedFiles = @('frontend/src/contract/generated/core-contract.ts') } @(
    $frontendAndShell[0]
    $frontendAndShell[1]
    $frontendAndShell[2]
    $architecture
    "$coreTest -p bdsp_core_gateway --features specta"
    $frontendAndShell[3]
)
Assert-Plan 'full CI suite' @{ Full = $true } -Gate @($docGate, $docGateTests) -Expected @(
    $frontendAndShell[0]
    $frontendAndShell[1]
    $frontendAndShell[2]
    'npm.cmd --prefix frontend run verify:build-order'
    "$architecture -Offline"
    "$coreTest --offline --workspace --all-features"
    $frontendAndShell[3]
)
Assert-Plan 'unrelated file' @{ ChangedFiles = @('LICENSE.txt') } @()
Assert-Plan 'documentation only' @{ ChangedFiles = @('docs/BEHAVIOR_SPEC.md', 'docs/records/README.md') } @()
foreach ($gateFile in 'scripts/verify-docs.mjs', 'scripts/verify-docs.test.mjs', 'scripts/verify-docs.baseline.json', 'scripts/doc-budgets.json') {
    Assert-Plan "doc gate $gateFile" @{ ChangedFiles = @($gateFile) } -Gate @($docGate, $docGateTests) -Expected @()
}
}

# CI 直接运行脚本；Pester 的发现与执行共用同一组断言。
if ((Get-PSCallStack).Command -contains 'Invoke-Pester') {
    Describe 'test-affected' {
        It 'checks selection against Cargo and exact plans' -TestCases @(@{ cases = $suite }) { param($cases) & $cases }
    }
} else { & $suite }
