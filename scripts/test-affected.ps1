[CmdletBinding()]
param(
    [AllowEmptyCollection()]
    [string[]]$ChangedFiles,
    [string[]]$PublicContract = @(),
    [switch]$DryRun,
    [switch]$Full
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
# 非测试源码可能改变下游行为；其他路径可用 -PublicContract 指定扩测起点。
# 场景名称必须与 crates/core_scenarios/tests/*.rs 的 Cargo target 同名。
# 这些映射覆盖公共模块入口触及的场景，避免只跑旧的分组别名。
$contracts = [ordered]@{
    video_hub = @{ Consumers = @('audio_hub', 'vision_ops', 'run_kit', 'bdsp_actions', 'bdsp_core_gateway'); Scenarios = @('a_core', 'blink', 'frlg_notifications', 'hunt', 'player_text', 'script', 'spec_lock', 'starter', 'tid') }
    audio_hub = @{ Consumers = @('bdsp_core_gateway'); Scenarios = @() }
    controller_port = @{ Consumers = @('run_kit', 'bdsp_actions', 'bdsp_core_gateway'); Scenarios = @('a_core', 'blink', 'hunt', 'player_text', 'script', 'spec26_calibration', 'spec_lock', 'starter', 'tid') }
    vision_ops = @{ Consumers = @('run_kit', 'bdsp_actions', 'bdsp_core_gateway'); Scenarios = @('hunt', 'ocr_readiness', 'player_text', 'script', 'spec26_calibration', 'starter', 'tid') }
    ecs_assets = @{ Consumers = @('ecs_runtime', 'bdsp_core_gateway'); Scenarios = @('ocr_readiness', 'script') }
    table_and_logs = @{ Consumers = @('bdsp_ledger', 'bdsp_core_gateway'); Scenarios = @('hunt', 'tid') }
    arbiter = @{ Consumers = @('run_kit', 'bdsp_automation', 'bdsp_core_gateway'); Scenarios = @('a_core', 'blink', 'frlg_notifications', 'hunt', 'player_text', 'script', 'spec26_calibration', 'spec_lock', 'starter', 'tid') }
    ecs_runtime = @{ Consumers = @('run_kit', 'bdsp_automation', 'bdsp_core_gateway'); Scenarios = @('advance_parameters', 'ocr_readiness', 'script') }
    notifier = @{ Consumers = @('bdsp_core_gateway'); Scenarios = @('blink', 'frlg_notifications', 'script') }
    # 时钟、帧游标和脚本适配由各游戏流程、手动工具共用，公开契约变化覆盖全部脚本与采集场景。
    run_kit = @{ Consumers = @('bdsp_actions', 'bdsp_automation', 'bdsp_core_gateway'); Scenarios = @('blink', 'hunt', 'ocr_readiness', 'player_text', 'script', 'spec_lock', 'starter', 'tid') }
    bdsp_rng = @{ Consumers = @('bdsp_actions', 'bdsp_automation', 'bdsp_core_gateway'); Scenarios = @('hunt', 'player_text', 'spec26_calibration', 'spec_lock', 'starter', 'tid') }
    bdsp_config_store = @{ Consumers = @('bdsp_automation', 'bdsp_core_gateway'); Scenarios = @('blink', 'hunt', 'spec_lock', 'starter', 'tid') }
    bdsp_actions = @{ Consumers = @('bdsp_automation', 'bdsp_core_gateway'); Scenarios = @('ocr_readiness', 'player_text', 'script') }
    bdsp_automation = @{ Consumers = @('bdsp_core_gateway'); Scenarios = @('advance_parameters', 'hunt', 'ocr_readiness', 'player_text', 'spec26_calibration', 'spec_lock', 'starter', 'tid') }
    bdsp_ledger = @{ Consumers = @('bdsp_automation', 'bdsp_core_gateway'); Scenarios = @('hunt', 'tid') }
    bdsp_core_gateway = @{ Consumers = @(); Scenarios = @('a_core', 'advance_parameters', 'blink', 'frlg_notifications', 'hunt', 'ocr_readiness', 'script', 'spec26_calibration', 'spec_lock', 'starter', 'tid') }
    core_scenarios = @{ Consumers = @(); Scenarios = @() }
    # 火叶终态通知由网关转发。
    frlg_rng = @{ Consumers = @('frlg_automation', 'bdsp_core_gateway'); Scenarios = @('frlg_notifications') }
    frlg_automation = @{ Consumers = @('bdsp_core_gateway'); Scenarios = @('frlg_notifications') }
    # 剑盾还没有接入全链路场景，由自身测试和网关测试覆盖。
    swsh_rng = @{ Consumers = @('swsh_automation', 'bdsp_core_gateway'); Scenarios = @() }
    swsh_automation = @{ Consumers = @('bdsp_core_gateway'); Scenarios = @() }
}
# SPEC-05/09/31：过帧参数与撞闪副本通过生产网关验证。文件匹配和生成命令共用同一张 Cargo 目标表。
$names = [ordered]@{
    a_core = 'A-core'
    advance_parameters = 'Advance parameters'
    blink = 'Blink'
    # SPEC-16：火红叶绿运行终态经网关和通知模块送达弹窗与 QQ。
    frlg_notifications = 'FRLG notifications'
    hunt = 'Hunt'
    # SPEC-24/30：自动启动验文字标签，手动脚本按实际分支取帧。
    ocr_readiness = 'OCR readiness'
    # 各层错误的说明会原样写进停机报告，任何一层的公开错误变化都要复验玩家看到的文字。
    player_text = 'Player text'
    script = 'Script'
    spec26_calibration = 'Spec26 calibration'
    spec_lock = 'Spec lock'
    starter = 'Starter'
    tid = 'TID'
}
# 宿主直接依赖（含 dev）以及绕过 Cargo、经 #[path] 编译的测试源。
[string[]]$shellDeps = 'arbiter','bdsp_config_store','bdsp_core_gateway','controller_port','notifier','video_hub','vision_ops','bdsp_rng'
$shellImports = @(
    'crates/core_scenarios/tests/hunt/replay.rs'
    'crates/bdsp_core_gateway/tests/support/idle.rs'
    'crates/bdsp_core_gateway/tests/support/synthetic_tasks.rs'
)
$expanded = [System.Collections.Generic.HashSet[string]]::new()
$packages = [System.Collections.Generic.HashSet[string]]::new()
$scenarios = [System.Collections.Generic.HashSet[string]]::new()
$checkCore = $Full.IsPresent
$allCore = $Full.IsPresent
$checkShell = $Full.IsPresent
$checkWindows = $Full.IsPresent
$offline = $Full.IsPresent
# R.6/R.7：文档门禁很快，代码移动也会让文档里的行号链接失效，所以每次都运行；改到门禁本身时再跑它的测试。
$checkDocGate = $Full.IsPresent

function Add-ContractTests([string]$Name, [switch]$Downstream) {
    if (-not $contracts.Contains($Name)) { throw "Unknown Rust crate: $Name" }
    # 网关接入所有库；只有直接改网关才需要它的全套场景，即使它已作为下游展开。
    if (!$Downstream -or $Name -ne 'bdsp_core_gateway') {
        foreach ($scenario in $contracts[$Name].Scenarios) { [void]$scenarios.Add($scenario) }
    }
    if (!$expanded.Add($Name)) { return }
    [void]$packages.Add($Name)
    foreach ($consumer in $contracts[$Name].Consumers) { Add-ContractTests $consumer -Downstream }
}

function Invoke-TestPlan([string]$Command, [string[]]$Arguments) {
    Write-Host ($Command + ' ' + ($Arguments -join ' '))
    if (-not $DryRun) {
        & $Command @Arguments
        if ($LASTEXITCODE -ne 0) { throw "$Command failed with exit code $LASTEXITCODE." }
    }
}

Push-Location -LiteralPath $root
try {
    if (-not $Full -and -not $PSBoundParameters.ContainsKey('ChangedFiles')) {
        # HEAD 对比同时覆盖已暂存和未暂存改动。未跟踪文件来自第二条命令。
        $tracked = & git -c core.quotepath=false diff --name-only --no-renames HEAD --
        if ($LASTEXITCODE -ne 0) { throw 'Could not read Git diff.' }
        $untracked = & git -c core.quotepath=false ls-files --others --exclude-standard
        if ($LASTEXITCODE -ne 0) { throw 'Could not list untracked files.' }
        $ChangedFiles = @($tracked) + @($untracked)
    }

    foreach ($name in $PublicContract) {
        Add-ContractTests $name
        $checkCore = $true
    }
    foreach ($path in $ChangedFiles) {
        $file = $path -replace '\\', '/' -replace '^\./', ''
        if ($file -match '^scripts/(?:verify-docs(?:\.test)?\.mjs|verify-docs\.baseline\.json|doc-budgets\.json)$') { $checkDocGate = $true }
        if ($file -in @('rust-toolchain.toml', 'scripts/test-affected.ps1', 'scripts/test-affected.Tests.ps1', 'scripts/check-rust-architecture.ps1', '.github/workflows/rust-tauri-ci.yml')) {
            $checkCore = $allCore = $checkShell = $true
        } elseif ($file -match '^crates/(Cargo\.(?:toml|lock)$|test_corpus/)') {
            $checkCore = $allCore = $true
            if ($file -like 'crates/Cargo.*') { $checkShell = $true }
        } elseif ($file -eq 'crates/filter_names.rs') {
            # SPEC-21/9C：自动配置与定点搜索从同一份词表编译，两个入口及对应场景都要检查。
            $checkCore = $true
            Add-ContractTests 'bdsp_rng'
            Add-ContractTests 'bdsp_config_store'
        } elseif ($file -match '^crates/([^/]+)/(.+)$' -and $contracts.Contains($Matches[1])) {
            $checkCore = $true
            $crate = $Matches[1]
            $relative = $Matches[2]
            if ($file -in $shellImports) { $checkShell = $true }
            if ($crate -eq 'core_scenarios' -and $relative -match '^tests/([^/]+)\.rs$' -and $names.Contains($Matches[1])) {
                [void]$scenarios.Add($Matches[1])
            # resources/ 下的数据编译进二进制，改数据与改源码一样会影响下游。
            } elseif ($relative -eq 'Cargo.toml' -or $relative -match '^resources/' -or ($relative -match '^src/' -and $relative -notmatch '/tests(?:/|\.rs$)')) {
                Add-ContractTests $crate
            } else {
                [void]$packages.Add($crate)
            }
        } elseif ($file -match '^(?:(?:frontend|tauri-shell|docs/assets|script|data)/|third_party/Project_Xs_CHN(?:/|$)|\.gitmodules$)') {
            $checkShell = $true
            # 内置脚本、御三家资源和兼容配置也由 Rust 单测或场景直接读取。
            if ($file -like 'script/*') { Add-ContractTests 'ecs_assets' }
            if ($file -like 'data/*') { Add-ContractTests 'bdsp_automation' }
            if ($file -match '^third_party/Project_Xs_CHN(?:/|$)') {
                Add-ContractTests 'bdsp_config_store'
                Add-ContractTests 'bdsp_rng'
                Add-ContractTests 'bdsp_actions'
            }
            if ($file -eq 'frontend/src/contract/generated/core-contract.ts') {
                $checkCore = $true
                [void]$packages.Add('bdsp_core_gateway')
            }
            if ($file -match '^tauri-shell/.*(?:keyboard|hook|focus|manual[_-]?input)') {
                $checkWindows = $checkCore = $true
                [void]$scenarios.Add('a_core')
            }
        }
    }

    if ($expanded.Count) { $checkCore = $true }
    if ($expanded.Overlaps($shellDeps)) { $checkShell = $true }
    Invoke-TestPlan 'node' @('scripts/verify-docs.mjs')
    if ($checkDocGate) { Invoke-TestPlan 'node' @('--test', 'scripts/verify-docs.test.mjs') }

    if ($checkShell) {
        # 宿主会编译嵌入 React 产物，先验证前端并生成最新的 dist。
        Invoke-TestPlan 'npm.cmd' @('--prefix', 'frontend', 'test')
        Invoke-TestPlan 'npm.cmd' @('--prefix', 'frontend', 'run', 'build')
        Invoke-TestPlan 'node' @('frontend/scripts/verify-pad-pixels.mjs')
        # 四次隔离构建放在全量验收，快速资源保护检查随 frontend test 执行。
        if ($Full) { Invoke-TestPlan 'npm.cmd' @('--prefix', 'frontend', 'run', 'verify:build-order') }
    }

    if ($checkCore) {
        $auditArgs = @{}
        if ($offline) { $auditArgs.Offline = $true }
        $suffix = if ($offline) { ' -Offline' } else { '' }
        Write-Host ('.\scripts\check-rust-architecture.ps1' + $suffix)
        if (-not $DryRun) { & (Join-Path $PSScriptRoot 'check-rust-architecture.ps1') @auditArgs }
    }

    $coreArgs = @('test', '--manifest-path', 'crates/Cargo.toml', '--locked')
    if ($offline) { $coreArgs += '--offline' }
    if ($allCore) {
        Invoke-TestPlan 'cargo' ($coreArgs + @('--workspace', '--all-features'))
    } else {
        foreach ($crate in $contracts.Keys) {
            if (-not $packages.Contains($crate)) { continue }
            $arguments = $coreArgs + @('-p', $crate)
            if ($crate -eq 'bdsp_core_gateway') { $arguments += @('--features', 'specta') }
            Invoke-TestPlan 'cargo' $arguments
        }
        if (-not $packages.Contains('core_scenarios')) {
            foreach ($group in $names.Keys) {
                if ($scenarios.Contains($group)) {
                    Write-Host ('Scenario ' + $names[$group])
                    Invoke-TestPlan 'cargo' ($coreArgs + @('-p', 'core_scenarios', '--test', $group))
                }
            }
        }
    }
    if ($checkShell) {
        # 宿主多个测试同时链接 OCR 和 WebView2 时可能耗尽可提交内存。默认同时编译两项，
        # 已指定 CARGO_BUILD_JOBS 时由 Cargo 读取，不能用命令行强行覆盖。测试选择和执行不变。
        $hostArgs = @('test', '--offline')
        if (-not $env:CARGO_BUILD_JOBS) { $hostArgs += @('-j', '2') }
        Invoke-TestPlan 'cargo' ($hostArgs + @('--manifest-path', 'tauri-shell/Cargo.toml', '--locked'))
    }
    if ($checkWindows) { Write-Host 'Scenario A-win requires interactive Windows acceptance.' }
    if (-not ($checkCore -or $checkShell)) { Write-Host 'No Rust/Tauri tests selected.' }
} finally {
    Pop-Location
}
