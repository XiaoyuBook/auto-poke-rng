import { useEffect, useId, useState } from 'react';
import { frlgEffectiveRunOptions, frlgRunCapabilities, type FrlgRunOptions } from '../frlgExecution';
import type { FrlgStaticRequest } from '../frlgAutomation';

function ExpansionInput({ value, onChange }: { value?: number[]; onChange: (value?: number[]) => void }) {
  const serialized = value?.join(',') || '';
  const [text, setText] = useState(serialized);
  useEffect(() => setText(serialized), [serialized]);
  return <input value={text} placeholder="留空或三个整数，以逗号分隔" onChange={event => setText(event.target.value)}
    onBlur={() => onChange(text.trim() ? text.split(/[,，]/).map(Number) : undefined)} />;
}

function RunToggle({ label, accessibleLabel = label, description, checked, disabled, onChange }: {
  label: string; accessibleLabel?: string; description?: string; checked: boolean; disabled?: boolean; onChange: (checked: boolean) => void;
}) {
  const descriptionId = useId();
  return <label className="frlg-run-toggle">
    <span>{label}{description && <small id={descriptionId}>{description}</small>}</span>
    <input type="checkbox" role="switch" aria-label={accessibleLabel} aria-describedby={description ? descriptionId : undefined}
      checked={checked} disabled={disabled} onChange={event => onChange(event.target.checked)} />
  </label>;
}

export function FrlgRunSettings({ options, onChange, locked, request }: {
  options: FrlgRunOptions; onChange: (options: FrlgRunOptions) => void; locked: boolean;
  request: Pick<FrlgStaticRequest, 'method' | 'category' | 'location' | 'pokemon'>;
}) {
  const update = (key: keyof FrlgRunOptions, value: unknown) => onChange({ ...options, [key]: value });
  const capability = frlgRunCapabilities(request, options);
  const effective = frlgEffectiveRunOptions(request, options);
  const v2 = effective.controller_version === 2;
  const v2Menu = !['Bulbasaur','Charmander','Squirtle'].includes(request.pokemon);
  const skillDescription = capability.safari ? '狩猎区只投球，不能使用战斗技能'
    : !capability.battle ? '领取类目标没有抓捕战斗'
      : !capability.battleSkills ? '启用出闪后继续抓捕后可用；野生非目标闪光继续时也可用'
        : '仅对战斗画面已识别的闪光使用；普通校准样本不使用';
  const captureDescription = capability.safari ? '狩猎区固定继续投球，目标闪光抓获成功后停止'
    : capability.forcedCapture ? '携带道具模式固定继续抓捕，以确认并保存道具'
      : !capability.battle ? '领取类目标在能力页确认出闪后停止，无需抓捕' : '关闭时发现目标闪光即停下，留在战斗中';
  const groupId = useId();
  return <section className="automation-card automation-feature-card frlg-run-settings" aria-label="火叶运行设置">
    <div className="automation-feature-heading"><strong>运行与反查校准</strong><span>设置随当前存档保存</span></div>
    <fieldset disabled={locked} className="automation-feature-body frlg-run-settings-body">
      <p className="frlg-run-preparation">使用 1920×1080 原始画面。<br />运行前按脚本包说明准备存档起点、队伍、道具和游戏设置；具体要求见运行日志。</p>
      <div className="frlg-run-groups">
        <section className="frlg-run-group" aria-labelledby={`${groupId}-capture`}>
          <h3 id={`${groupId}-capture`}>捕获与出闪</h3>
          <RunToggle label="成功后自动完成图鉴" description="确认目标出闪或完整命中且流程正常结束后，标记本次存档的图鉴" checked={options.auto_complete_pokedex ?? false} onChange={value => update('auto_complete_pokedex', value)} />
          <label className="frlg-run-select-row"><span>脚本入口</span><select aria-label="脚本入口" value={options.entry ?? 'formal'} onChange={event => update('entry', event.target.value)}><option value="formal">正式入口（默认）</option><option value="timeline">时间轴入口</option></select></label>
          <RunToggle label="使用麻痹" description={skillDescription} disabled={!capability.battleSkills} checked={effective.paralysis ?? false} onChange={value => update('paralysis', value)} />
          <RunToggle label="使用点到为止" description={skillDescription} disabled={!capability.battleSkills} checked={effective.false_swipe ?? false} onChange={value => update('false_swipe', value)} />
          <RunToggle label="出闪后继续抓捕" description={captureDescription} disabled={!capability.battle || capability.forcedCapture} checked={effective.continue_capture_after_shiny ?? false} onChange={value => update('continue_capture_after_shiny', value)} />
          <RunToggle label="保存 Switch 录像" accessibleLabel="出闪后保存 Switch 录像" description="遇到闪光时保存录像" checked={options.record_shiny_video ?? false} onChange={value => update('record_shiny_video', value)} />
          {capability.wild && <>
            <RunToggle label="非目标闪光时停止" accessibleLabel="遇到非目标闪光时停止" checked={options.stop_on_non_target_shiny ?? true} onChange={value => update('stop_on_non_target_shiny', value)} />
            <RunToggle label="野生携带道具模式" checked={options.item_rng_mode ?? false} onChange={value => update('item_rng_mode', value)} />
            {options.item_rng_mode && <label className="frlg-run-select-row frlg-run-dependent"><span>队伍空位</span><input aria-label="队伍空位" type="number" min={1} max={5} value={options.party_empty_slots ?? 1} onChange={event => update('party_empty_slots', Number(event.target.value))} /></label>}
          </>}
        </section>
        <section className="frlg-run-group" aria-labelledby={`${groupId}-seed`}>
          <h3 id={`${groupId}-seed`}>Seed 与校准</h3>
          <label className="frlg-run-select-row"><span>校准控制器</span><select aria-label="校准控制器" value={effective.controller_version} onChange={event => {
            const controller_version = Number(event.target.value) as 1 | 2;
            const next: FrlgRunOptions = { ...options, controller_version, controller_selection_version: 2, ...(controller_version === 2 ? {
              precalibration_seed_ns1: undefined, precalibration_seed_ns2: undefined,
              precalibration_frame_ns1: undefined, precalibration_frame_ns2: undefined,
            } : {}) };
            if (controller_version === 1) {
              for (const key of ['policy_version','tv_adv_per_frame','calibration_max_attempts','calibration_f1_probe',
                'calibration_menu_probe','calibration_scene_id','calibration_transport_id'] as const) delete next[key];
            }
            onChange(next);
          }}><option value={2}>抗波动 V2 · 313 ADV/TV 帧（默认）</option><option value={1}>原版控制器 · 314（主动选择）</option></select></label>
          {v2 && <p className="frlg-run-lock-note">近区先保持，稳定偏差才调整；F1／TV 探测有界并可回退。各游戏、路线与场景分别积累证据。</p>}
          {v2 && <p className="frlg-run-lock-note">波克比领取孵化、连续道具模式尚不支持 V2，启动会提示错误；需要运行时请主动选择原版控制器。御三家只探测 F1。</p>}
          <label className="frlg-run-select-row"><span>Seed 启动方案</span><select aria-label="Seed 启动方案" value={options.seed_startup_scheme ?? 0} onChange={event => update('seed_startup_scheme', Number(event.target.value))}><option value={0}>HOME_BUFFER</option><option value={1}>固定用户选择</option></select></label>
          {!v2 && <label className="frlg-run-select-row"><span>Seed 校准方案</span><select aria-label="Seed 校准方案" value={options.seed_calibration_scheme ?? 0} onChange={event => update('seed_calibration_scheme', Number(event.target.value))}><option value={0}>方案 1</option><option value={1}>方案 2</option></select></label>}
          <RunToggle label="HOME 自适应阈值" accessibleLabel="HOME 画面自适应阈值" description={capability.homeAdaptive ? '适应 HOME 画面的亮度变化' : '固定用户选择方案不使用 HOME_BUFFER，切回后可用'} disabled={!capability.homeAdaptive} checked={effective.home_buffer_adaptive_threshold ?? false} onChange={value => update('home_buffer_adaptive_threshold', value)} />
          <RunToggle label={v2 ? '保存并复用 V2 检查点' : '复用成功预校准'} accessibleLabel="保存并复用当前存档的成功预校准" description={v2 ? '成功请求与未成功检查点分开保存；中断后恢复已有依据的请求并验证' : '目标出闪或完整命中，上下文一致且正常结束后保存'} checked={options.update_precalibration ?? false} onChange={value => update('update_precalibration', value)} />
          <p className="frlg-run-lock-note">{locked ? '当前流程进行中，设置暂不可修改。' : '运行期间设置锁定'}</p>
        </section>
      </div>
      <details className="automation-subsection frlg-run-advanced"><summary><strong>高级反查与校准参数</strong><span>输出 · 反查范围 · 预校准</span></summary>
        <section className="frlg-run-advanced-group" aria-label="输出与修正设置">
          <h4>输出与修正</h4>
          <p>默认使用精简 ECS 输出。需要排查脚本时再切换完整调试。</p>
          <div className="automation-fields frlg-run-advanced-fields">
            <label>ECS 输出<select value={options.debug_log_output ?? 0} onChange={event => update('debug_log_output', Number(event.target.value))}><option value={0}>精简</option><option value={1}>完整调试</option></select></label>
            {!v2 && <label>帧奇偶修正方案<select value={options.frame_parity_scheme ?? 1} onChange={event => update('frame_parity_scheme', Number(event.target.value))}><option value={0}>方案 0</option><option value={1}>方案 1</option></select></label>}
            {v2 && <>
              <label>V2 实际尝试上限<input aria-label="V2 实际尝试上限" type="number" min={0} max={100000} value={options.calibration_max_attempts ?? 0} onChange={event => update('calibration_max_attempts', Number(event.target.value))} /><small>0 表示沿用现有运行上限；保持和探测都计入轮数</small></label>
              <label>场景标识<input aria-label="场景标识" value={options.calibration_scene_id ?? 'default'} maxLength={256} onChange={event => update('calibration_scene_id', event.target.value)} /><small>存档起点或计时条件变化后使用新标识</small></label>
              <RunToggle label="F1 奇偶探测" checked={options.calibration_f1_probe ?? true} onChange={value => update('calibration_f1_probe', value)} />
              <RunToggle label="菜单分支探测" description={!v2Menu ? '御三家使用独立菜单计时' : undefined} disabled={!v2Menu} checked={v2Menu && (options.calibration_menu_probe ?? true)} onChange={value => update('calibration_menu_probe', value)} />
            </>}
          </div>
        </section>
        <section className="frlg-run-advanced-group" aria-label="反查范围设置">
          <h4>反查范围</h4>
          <p>扩窗覆盖需同时填写层数和两组三层数值；留空使用原版默认。</p>
          <div className="automation-fields frlg-run-advanced-fields">
            <label>反查扩窗层数<input type="number" min={0} max={3} value={options.reverse_expansion_layers ?? ''} placeholder="原版默认" onChange={event => update('reverse_expansion_layers', event.target.value === '' ? undefined : Number(event.target.value))} /></label>
            <label>波克比 Seed 反查帧半宽<input type="number" min={0} disabled={request.pokemon !== 'Togepi'} value={options.togepi_seed_reverse_frame_half_width ?? ''} placeholder={request.pokemon === 'Togepi' ? '原版默认' : '仅波克比流程可用'} onChange={event => update('togepi_seed_reverse_frame_half_width', event.target.value === '' ? undefined : Number(event.target.value))} /></label>
            {(['reverse_expansion_seed_tolerances', 'reverse_expansion_frame_half_widths'] as const).map(key => <label key={key}>{key.includes('seed') ? '三层 Seed 容差' : '三层帧半宽'}<ExpansionInput value={options[key]} onChange={value => update(key, value)} /></label>)}
          </div>
        </section>
        <section className="frlg-run-advanced-group" aria-label="候选细分预算设置">
          <h4>候选细分预算</h4>
          <p>普通野生／定点按后续等级的能力值差异继续喂糖。0 颗表示由信息量决定，最高到 LV100；每只默认最多 10 分钟。预算耗尽且仍有歧义时保留候选，等待跨轮筛选。</p>
          <div className="automation-fields frlg-run-advanced-fields">
            <label>每只糖果预算<input type="number" min={0} max={99} step={1} value={options.refinement_candy_budget ?? 0} onChange={event => update('refinement_candy_budget', event.target.value === '' ? undefined : Number(event.target.value))} /></label>
            <label>每只细分时间（秒）<input type="number" min={1} max={21600} step={1} value={(options.refinement_time_budget_ms ?? 600000) / 1000} onChange={event => update('refinement_time_budget_ms', event.target.value === '' ? undefined : Number(event.target.value) * 1000)} /></label>
          </div>
        </section>
        {!v2 && <section className="frlg-run-advanced-group" aria-label="预校准覆盖设置">
          <h4>预校准覆盖</h4>
          <p>帧预校准填写总执行修正（ADV），启动时替换初始基线。旧版无完整执行上下文的缓存保留在原文件中，不自动加载。</p>
          <div className="automation-fields frlg-run-advanced-fields">
            {(['precalibration_seed_ns1', 'precalibration_seed_ns2', 'precalibration_frame_ns1', 'precalibration_frame_ns2'] as const).map((key, index) => <label key={key}>{['Switch 1 Seed 预校准', 'Switch 2 Seed 预校准', 'Switch 1 帧预校准', 'Switch 2 帧预校准'][index]}<input type="number" value={options[key] ?? ''} placeholder="原版默认" onChange={event => update(key, event.target.value === '' ? undefined : Number(event.target.value))} /></label>)}
          </div>
        </section>}
      </details>
    </fieldset>
  </section>;
}
