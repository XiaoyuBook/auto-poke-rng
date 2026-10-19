// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { FrlgAutomationWorkspace } from './FrlgAutomationWorkspace';
import { defaultFrlgSaveProfile } from '../frlgProfile';
import type { DesktopApi } from '../desktop';
import type { FrlgPlannerResult } from '../frlgAutomation';
import type { FrlgRunState } from '../frlgExecution';
import golbatPlan from '../../tests/fixtures/frlg-golbat-plan.json';
import starterPlan from '../../tests/fixtures/frlg-starter-plan.json';

const profile = { ...defaultFrlgSaveProfile, sid: 38448 };
HTMLDialogElement.prototype.showModal = function () { this.open = true; };
HTMLDialogElement.prototype.close = function () { this.open = false; };
const change = (label: string, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } });
const openSettings = () => fireEvent.click(screen.getByRole('button', { name: '目标设置' }));
const searchButton = () => {
  if (!screen.queryByRole('dialog', { name: '火叶目标与筛选条件' })) openSettings();
  return screen.getByRole('button', { name: '搜索并生成方案' });
};
function mockApi(result: FrlgPlannerResult = golbatPlan) {
  const api = { validate: vi.fn(async () => ({ valid: true, source: 'bundled' })), search: vi.fn(async () => result), cancel: vi.fn(async () => {}) };
  window.desktop = { frlgRng: api } as unknown as DesktopApi;
  return api;
}
function chooseGolbat() {
  openSettings();
  change('搜索方法', 'All Wild Methods');
  change('野生遭遇地点', 'Cerulean Cave 1F');
  change('火叶自动目标宝可梦', 'Golbat');
}
afterEach(() => { cleanup(); delete window.desktop; localStorage.clear(); });

describe('real FRLG planner result contract', () => {
  it('enables V2 per save, removes scalar overrides and sends its actual-attempt budget', async () => {
    mockApi();
    localStorage.setItem('auto-poke-frlg-run:' + profile.id, JSON.stringify({ precalibration_frame_ns1: 20, precalibration_seed_ns2: 1 }));
    const start = vi.fn(async () => ({ status: 'running' as const, runId: 'v2', profileId: profile.id, message: '执行中', logs: [] }));
    window.desktop!.frlgAutomation = { getState: vi.fn(async () => ({ status: 'idle' as const, runId: null, profileId: null, message: '待命', logs: [] })), onState: vi.fn(() => () => {}), start, stop: vi.fn() };
    render(<FrlgAutomationWorkspace profile={profile} />);
    fireEvent.click(document.querySelector('.frlg-run-settings-fold > summary')!);
    change('校准控制器','2');
    expect(screen.queryByLabelText('Seed 校准方案')).toBeNull();
    expect(screen.queryByText('帧奇偶修正方案')).toBeNull();
    expect(screen.queryByLabelText('Switch 1 帧预校准')).toBeNull();
    fireEvent.click(document.querySelector('.frlg-run-advanced > summary')!);
    change('V2 实际尝试上限','8');
    expect(JSON.parse(localStorage.getItem('auto-poke-frlg-run:' + profile.id)!)).toMatchObject({ controller_version:2,calibration_max_attempts:8 });
    expect(JSON.parse(localStorage.getItem('auto-poke-frlg-run:' + profile.id)!)).not.toHaveProperty('precalibration_frame_ns1');
    chooseGolbat();fireEvent.click(searchButton());await screen.findByRole('region',{name:'火叶推荐方案'});
    await act(async () => fireEvent.click(screen.getByRole('button',{name:'开始运行'})));
    expect(start).toHaveBeenCalledWith(expect.objectContaining({options:expect.objectContaining({controller_version:2,calibration_max_attempts:8})}));
  });
  it('shows full ADV and circle evidence in V2 while retaining unknown Seed error', async () => {
    mockApi();localStorage.setItem('auto-poke-frlg-run:' + profile.id,JSON.stringify({controller_version:2}));
    const state:FrlgRunState={status:'running',runId:'v2-evidence',profileId:profile.id,message:'运行中',logs:[],
      calibration:{version:2,state:'OBSERVE',reason:'相邻圈观察，继续积累',attempts:3,holdRemaining:0,probeRemaining:0,
        observation:{confidence:'independent_landing',seedError:null,advError:313,q:1,r:0}}};
    window.desktop!.frlgAutomation={getState:vi.fn(async()=>state),onState:vi.fn(()=>()=>{}),start:vi.fn(),stop:vi.fn()};
    render(<FrlgAutomationWorkspace profile={profile}/>);
    const panel=await screen.findByRole('region',{name:'V2 校准状态'});
    await within(panel).findByText('313');
    expect(within(panel).getAllByText('未判定').length).toBeGreaterThan(0);
    expect(within(panel).getByText('整圈 q')).toBeTruthy();expect(within(panel).getByText('圈内 r')).toBeTruthy();
    expect(screen.queryByText('开始运行后，校准落点将在这里汇集')).toBeNull();
  });
  it('shows a resolved far landing and policy version without a near-zone claim', async () => {
    mockApi();
    const state:FrlgRunState={status:'running',runId:'far-evidence',profileId:profile.id,message:'运行中',logs:[],
      executionIdentity:{controllerVersion:2,policyVersion:3,tvAdvPerFrame:313,buildId:'test-build',runtimePath:'runtime.exe',runtimeSha256:'a'.repeat(64),scriptSha256:'b'.repeat(64)},
      calibration:{version:2,state:'VERIFY',reason:'恢复后收集新的独立观察，尚未确认目标近区',attempts:1,holdRemaining:0,probeRemaining:0,
        observation:{confidence:'independent_landing',seedError:-1,seedIndex:1490,actualAdv:30141,advError:7236,q:23,r:37}}};
    window.desktop!.frlgAutomation={getState:vi.fn(async()=>state),onState:vi.fn(()=>()=>{}),start:vi.fn(),stop:vi.fn()};
    render(<FrlgAutomationWorkspace profile={profile}/>);
    const panel=await screen.findByRole('region',{name:'V2 校准状态'});
    for(const value of ['30141','1490','7236','23','37'])expect(within(panel).getByText(value)).toBeTruthy();
    expect(screen.getByText(/实际执行：V2\/P3/)).toBeTruthy();
    expect(within(panel).queryByText('目标圈近区，保持剩余真实尝试；相邻圈不打断')).toBeNull();
  });
  it('shows common candidate bounds while keeping the actual ADV unresolved',async()=>{
    mockApi();
    const state:FrlgRunState={status:'running',runId:'bounded',profileId:profile.id,message:'运行中',logs:[],
      calibration:{version:2,state:'PROBE',reason:'有界比较相邻 TV',attempts:3,holdRemaining:0,probeRemaining:12,
        observation:{confidence:'seed_only',seedError:0,seedIndex:1491,actualAdv:null,advError:null,q:null,r:null,
          frameBounds:{advErrorMin:-314,advErrorMax:-294,circleMin:-1,circleMax:-1}}}};
    window.desktop!.frlgAutomation={getState:vi.fn(async()=>state),onState:vi.fn(()=>()=>{}),start:vi.fn(),stop:vi.fn()};
    render(<FrlgAutomationWorkspace profile={profile}/>);
    const panel=await screen.findByRole('region',{name:'V2 校准状态'});
    expect(await within(panel).findByText(/ADV 误差 -314\.\.-294；圈位 -1\.\.-1。实际 ADV 仍未确定/)).toBeTruthy();
    const actual=within(panel).getByText('实际 ADV').closest('div')!;
    expect(within(actual).getByText('未判定')).toBeTruthy();
    expect(within(panel).getByText('观察：仅 Seed 可判定')).toBeTruthy();
  });
  it('disables unsupported received-target options and sends only effective options without losing saved preferences', async () => {
    mockApi(starterPlan);
    const saved = { paralysis: true, false_swipe: true, continue_capture_after_shiny: true,
      home_buffer_adaptive_threshold: true, seed_startup_scheme: 1 };
    localStorage.setItem('auto-poke-frlg-run:' + profile.id, JSON.stringify(saved));
    const start = vi.fn(async () => ({ status: 'running' as const, runId: 'test', profileId: profile.id, message: '执行中', logs: [] }));
    window.desktop!.frlgAutomation = { getState: vi.fn(async () => ({ status: 'idle' as const, runId: null, profileId: null, message: '待命', logs: [] })), onState: vi.fn(() => () => {}), start, stop: vi.fn() };
    render(<FrlgAutomationWorkspace profile={profile} />);
    fireEvent.click(document.querySelector('.frlg-run-settings-fold > summary')!);
    for (const label of ['使用麻痹', '使用点到为止', '出闪后继续抓捕', 'HOME 画面自适应阈值']) {
      const toggle = screen.getByRole('switch', { name: label }) as HTMLInputElement;
      expect(toggle.disabled).toBe(true);
      expect(toggle.checked).toBe(false);
    }
    expect(screen.getByText('固定用户选择方案不使用 HOME_BUFFER，切回后可用')).toBeTruthy();
    expect(JSON.parse(localStorage.getItem('auto-poke-frlg-run:' + profile.id)!)).toMatchObject({ ...saved, controller_version: 2, controller_selection_version: 2, tv_adv_per_frame: 313 });
    fireEvent.click(searchButton());
    await screen.findByRole('region', { name: '火叶推荐方案' });
    await act(async () => fireEvent.click(screen.getByRole('button', { name: '开始运行' })));
    expect(start).toHaveBeenCalledWith(expect.objectContaining({ options: expect.objectContaining({
      paralysis: false, false_swipe: false, continue_capture_after_shiny: false, home_buffer_adaptive_threshold: false }) }));
    expect(JSON.parse(localStorage.getItem('auto-poke-frlg-run:' + profile.id)!)).toMatchObject({ ...saved, controller_version: 2, controller_selection_version: 2, tv_adv_per_frame: 313 });
  });

  it('shows enforced Safari capture and enables battle skills only for eligible continued encounters', () => {
    mockApi();
    localStorage.setItem('auto-poke-frlg-run:' + profile.id, JSON.stringify({ paralysis: true, false_swipe: true, home_buffer_adaptive_threshold: true }));
    render(<FrlgAutomationWorkspace profile={profile} />);
    fireEvent.click(document.querySelector('.frlg-run-settings-fold > summary')!);
    chooseGolbat();
    const toggle = (name: string) => screen.getByRole('switch', { name }) as HTMLInputElement;
    expect(toggle('使用麻痹').disabled).toBe(true);
    fireEvent.click(toggle('遇到非目标闪光时停止'));
    expect(toggle('使用麻痹').disabled).toBe(false);
    expect(toggle('使用麻痹').checked).toBe(true);
    fireEvent.click(toggle('遇到非目标闪光时停止'));
    expect(toggle('使用麻痹').disabled).toBe(true);
    fireEvent.click(toggle('出闪后继续抓捕'));
    expect(toggle('使用点到为止').disabled).toBe(false);
    change('野生遭遇地点', 'Safari Zone Center');
    expect(toggle('出闪后继续抓捕').disabled).toBe(true);
    expect(toggle('出闪后继续抓捕').checked).toBe(true);
    expect(toggle('使用麻痹').disabled).toBe(true);
    expect(toggle('使用点到为止').checked).toBe(false);
    expect(screen.getByText('狩猎区固定继续投球，目标闪光抓获成功后停止')).toBeTruthy();
    change('野生遭遇地点', 'Cerulean Cave 1F');
    fireEvent.click(toggle('出闪后继续抓捕'));
    fireEvent.click(toggle('野生携带道具模式'));
    expect(toggle('出闪后继续抓捕').disabled).toBe(true);
    expect(toggle('出闪后继续抓捕').checked).toBe(true);
    expect(toggle('使用麻痹').disabled).toBe(false);
    change('Seed 启动方案', '1');
    expect(toggle('HOME 画面自适应阈值').disabled).toBe(true);
    expect(toggle('HOME 画面自适应阈值').checked).toBe(false);
    change('Seed 启动方案', '0');
    expect(toggle('HOME 画面自适应阈值').disabled).toBe(false);
    expect(toggle('HOME 画面自适应阈值').checked).toBe(true);
  });

  it('persists the pokedex switch per save and sends it with the searched run', async () => {
    mockApi();
    const start = vi.fn(async () => ({ status: 'running' as const, runId: 'frlg-1', profileId: profile.id, message: '执行中', logs: [] }));
    window.desktop!.frlgAutomation = { getState: vi.fn(async () => ({ status: 'idle' as const, runId: null, profileId: null, message: '待命', logs: [] })), onState: vi.fn(() => () => {}), start, stop: vi.fn() };
    const view = render(<FrlgAutomationWorkspace profile={profile} />);
    fireEvent.click(document.querySelector('.frlg-run-settings-fold > summary')!);
    const toggle = () => screen.getByRole('switch', { name: '成功后自动完成图鉴' }) as HTMLInputElement;
    expect(toggle().checked).toBe(false);
    fireEvent.click(toggle());
    expect(JSON.parse(localStorage.getItem('auto-poke-frlg-run:' + profile.id)!)).toMatchObject({ auto_complete_pokedex: true });
    view.rerender(<FrlgAutomationWorkspace profile={{ ...profile, id: 'save-b' }} />);
    fireEvent.click(document.querySelector('.frlg-run-settings-fold > summary')!);
    expect(toggle().checked).toBe(false);
    view.rerender(<FrlgAutomationWorkspace profile={profile} />);
    fireEvent.click(document.querySelector('.frlg-run-settings-fold > summary')!);
    expect(toggle().checked).toBe(true);
    chooseGolbat();
    fireEvent.click(searchButton());
    await screen.findByRole('region', { name: '火叶推荐方案' });
    await act(async () => fireEvent.click(screen.getByRole('button', { name: '开始运行' })));
    expect(start).toHaveBeenCalledWith(expect.objectContaining({ options: expect.objectContaining({ auto_complete_pokedex: true }) }));
    expect(toggle().matches(':disabled')).toBe(true);
  });
  it('prefills a dex target without starting a search or execution', async () => {
    const api = mockApi();
    const consumed = vi.fn();
    render(<FrlgAutomationWorkspace profile={profile} targetIntent={{profileId:profile.id,route:{pokemon:'Pikachu',method:'All Wild Methods',category:'Grass',location:'Power Plant'}}} onTargetConsumed={consumed}/>);
    const dialog = await screen.findByRole('dialog', {name:'火叶目标与筛选条件'});
    expect((within(dialog).getByLabelText('火叶自动目标宝可梦') as HTMLSelectElement).value).toBe('Pikachu');
    expect((within(dialog).getByLabelText('野生遭遇地点') as HTMLSelectElement).value).toBe('Power Plant');
    expect(api.search).not.toHaveBeenCalled();
    expect(consumed).toHaveBeenCalledOnce();
  });
  it('does not replace a running target while the initial execution snapshot is still loading', async () => {
    mockApi();
    window.desktop!.frlgAutomation = {getState:vi.fn(async()=>({status:'running' as const,runId:'live',profileId:profile.id,message:'正在运行',logs:[]})),onState:vi.fn(()=>()=>{}),start:vi.fn(),stop:vi.fn()};
    render(<FrlgAutomationWorkspace profile={profile} targetIntent={{profileId:profile.id,route:{pokemon:'Pikachu',method:'All Wild Methods',category:'Grass',location:'Power Plant'}}} onTargetConsumed={vi.fn()}/>);
    await screen.findByText('当前流程正在执行，请结束运行或搜索后再更换图鉴目标。');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(window.desktop!.frlgAutomation.start).not.toHaveBeenCalled();
  });
  it('keeps run status in the toolbar and opens the centralized logs without a duplicate log card', async () => {
    mockApi();
    const onOpenLogs = vi.fn();
    window.desktop!.frlgAutomation = { getState: vi.fn(async () => ({ status: 'running' as const, runId: 'frlg-1', profileId: profile.id, message: '正在执行火叶自动流程', logs: ['已开始'], progress: { source: 'main.ecs', line: 10, action: 'settings.check', text: '' } })), onState: vi.fn(() => () => {}), start: vi.fn(), stop: vi.fn() };
    render(<FrlgAutomationWorkspace profile={profile} onOpenLogs={onOpenLogs}/>);
    await screen.findByText('正在检查游戏设置');
    expect(screen.queryByRole('region', { name: '火叶运行状态' })).toBeNull();
    expect(screen.queryByLabelText('火叶运行日志')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: '打开日志中心' }));
    expect(onOpenLogs).toHaveBeenCalledOnce();
    expect(JSON.parse(localStorage.getItem('auto-poke-rng:log-context')!)).toEqual({ runId: 'frlg-1' });
  });
  it('handles damaged saved options and restores expansion settings when switching saves', () => {
    mockApi();
    localStorage.setItem('auto-poke-frlg-run:' + profile.id, 'null');
    localStorage.setItem('auto-poke-frlg-run:save-b', JSON.stringify({ entry: 'timeline', reverse_expansion_seed_tolerances: [2, 4, 8] }));
    const view = render(<FrlgAutomationWorkspace profile={profile} />);
    expect((screen.getByLabelText('脚本入口') as HTMLSelectElement).value).toBe('formal');
    view.rerender(<FrlgAutomationWorkspace profile={{ ...profile, id: 'save-b' }} />);
    expect((screen.getByLabelText('脚本入口') as HTMLSelectElement).value).toBe('timeline');
    expect((screen.getByLabelText('三层 Seed 容差') as HTMLInputElement).value).toBe('2,4,8');
    view.rerender(<FrlgAutomationWorkspace profile={profile} />);
    expect((screen.getByLabelText('三层 Seed 容差') as HTMLInputElement).value).toBe('');
  });

  it('shows static target attributes without inventing an uncomputed level', async () => {
    mockApi(starterPlan);
    render(<FrlgAutomationWorkspace profile={profile} />);
    fireEvent.click(searchButton());
    const card = await screen.findByRole('region', { name: '火叶推荐方案' });
    expect(screen.queryByRole('dialog', { name: '火叶目标与筛选条件' })).toBeNull();
    expect(screen.queryByRole('region', { name: '当前火叶目标与筛选条件' })).toBeNull();
    expect(screen.getByRole('region', { name: 'V2 校准状态' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: '搜索并生成方案' })).toBeNull();
    expect(within(card).getByText('闪光妙蛙种子')).toBeTruthy();
    expect(within(card).getByText('定点目标')).toBeTruthy();
    expect(within(card).getByText('25,359')).toBeTruthy();
    expect(within(card).getByText('勤奋 · 茂盛 · 雌性')).toBeTruthy();
    expect(within(card).queryByText(/LV 0/)).toBeNull();
  });

  it('renders the original flat search result with a concrete target and all plan details', async () => {
    const api = mockApi();
    const start = vi.fn(async () => ({status:'running' as const,runId:'frlg-1',profileId:profile.id,message:'执行中',logs:[]}));
    window.desktop!.frlgAutomation = {getState:vi.fn(async()=>({status:'idle' as const,runId:null,profileId:null,message:'待命',logs:[]})),onState:vi.fn(()=>()=>{}),start,stop:vi.fn()};
    render(<FrlgAutomationWorkspace profile={profile} />);
    chooseGolbat();
    for (const label of ['游戏版本','TID','SID']) expect(screen.queryByLabelText(label)).toBeNull();
    fireEvent.click(searchButton());
    const card = await screen.findByRole('region', { name: '火叶推荐方案' });
    for (const value of ['闪光大嘴蝠', '华蓝洞窟1F · LV 46', '7422', '25,296', '181', 'IV 30 / 28 / 31 / 31 / 31 / 30', '勤奋 · 精神力 · 雌性']) {
      expect(within(card).getByText(value)).toBeTruthy();
    }
    const { dunsparce_three_segment: _unused, ...request } = golbatPlan.request;
    expect(api.search).toHaveBeenCalledWith(request);
    expect((screen.getByRole('button', { name: '开始运行' }) as HTMLButtonElement).disabled).toBe(false);
    expect(screen.queryByText('预检通过')).toBeNull();
    await act(async()=>fireEvent.click(screen.getByRole('button',{name:'开始运行'})));
    expect(start).toHaveBeenCalledWith(expect.objectContaining({profileId:profile.id,request:expect.objectContaining({game:profile.game,tid:profile.tid,sid:profile.sid})}));
    fireEvent.click(within(card).getByRole('button', { name: '查看方案详情' }));
    const dialog = screen.getByRole('dialog', { name: '火叶推荐方案详情' });
    const fields = Object.fromEntries([...dialog.querySelectorAll('dl > div')].map(row => [row.querySelector('dt')?.textContent, row.querySelector('dd')?.textContent]));
    expect(fields).toMatchObject({ 宝可梦: '大嘴蝠', 地点: '华蓝洞窟1F', 等级: '46', PID: 'EE2F781E', 闪光: '星形闪光', 性格: '勤奋', 特性: '精神力', 性别: '雌性', 隐藏力量: '超能力 · 68', '目标 Seed': '95594272', '初始 Seed': '7422', Advance: '25,296', 'Seed 模式': '0', SOUND: '单声道 (mono)', 'BUTTON MODE': '帮助 (h)', 'Seed 按键': 'A', 额外按键: '无', 总等待: '00:08:11.027' });
    expect(Object.values(fields)).not.toContain('—');
    expect(within(dialog).getByText(golbatPlan.warnings[0])).toBeTruthy();
    expect(within(dialog).getByText('开始运行时生成独立脚本，并检查标签、OCR、视频源和伊机控。')).toBeTruthy();
  });

  it('does not turn direct-mode filter placeholders into a calculated Pokémon', async () => {
    const direct = { ...golbatPlan, request: { ...golbatPlan.request, direct_mode: true, direct_seed: '0000', direct_advances: 0 }, initial_seed: { ...golbatPlan.initial_seed, seed: '0000', advances: 0 }, target: { ...golbatPlan.target, pid: '', level: 0, shiny: 'Star/Square', nature: 'Any', ability: 'Any', gender: 'Any', ivs: { hp: 0, attack: 0, defense: 0, sp_attack: 0, sp_defense: 0, speed: 0 } }, selection: { ...golbatPlan.selection, iv_total: 0 } };
    mockApi(direct);
    render(<FrlgAutomationWorkspace profile={profile} />);
    chooseGolbat();
    fireEvent.click(screen.getByLabelText('指定 Seed / Advance'));
    change('指定 Seed', '0000'); change('指定 Advance', '0');
    fireEvent.click(searchButton());
    const card = await screen.findByRole('region', { name: '火叶推荐方案' });
    expect(within(card).getByText('大嘴蝠')).toBeTruthy();
    expect(within(card).getByText(/指定模式不计算个体与闪光结果/)).toBeTruthy();
    expect(within(card).queryByText(/LV 0|IV 0|闪光大嘴蝠/)).toBeNull();
    fireEvent.click(within(card).getByRole('button', { name: '查看方案详情' }));
    expect(within(screen.getByRole('dialog')).getAllByText('指定模式未计算').length).toBeGreaterThan(5);
  });

  it('offers real ability names and keeps the target when switching within wild methods', () => {
    mockApi(); render(<FrlgAutomationWorkspace />);
    chooseGolbat(); openSettings();
    const ability = screen.getByLabelText('特性筛选') as HTMLSelectElement;
    expect([...ability.options].map(option => [option.value, option.textContent])).toEqual([['Any', '任意'], ['Inner Focus', '精神力 · Inner Focus']]);
    change('特性筛选', 'Inner Focus'); change('搜索方法', 'Wild 4');
    expect((screen.getByLabelText('野生遭遇地点') as HTMLSelectElement).value).toBe('Cerulean Cave 1F');
    expect((screen.getByLabelText('火叶自动目标宝可梦') as HTMLSelectElement).value).toBe('Golbat');
    change('搜索方法', 'Static 1');
    expect(ability.value).toBe('Any');
    expect(within(ability).getByRole('option', { name: '茂盛 · Overgrow' })).toBeTruthy();
  });

  it('applies IV presets atomically, validates ranges and sends the selected preset to search', async () => {
    const api = mockApi(); render(<FrlgAutomationWorkspace profile={profile}/>);
    chooseGolbat();
    change('性格筛选', 'Timid');
    fireEvent.click(screen.getByRole('button', {name:'6V'}));
    for (const label of ['HP','攻击','防御','特攻','特防','速度']) {
      expect((screen.getByLabelText(`${label}最小IV`) as HTMLInputElement).value).toBe('31');
      expect((screen.getByLabelText(`${label}最大IV`) as HTMLInputElement).value).toBe('31');
    }
    change('HP最大IV', '30');
    expect(screen.getByRole('button', {name:'6V'}).getAttribute('aria-pressed')).toBe('false');
    expect(screen.getByRole('alert').textContent).toContain('每项个体值');
    expect((searchButton() as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole('button', {name:'不限'}));
    expect(screen.queryByRole('alert')).toBeNull();
    expect((screen.getByLabelText('HP最小IV') as HTMLInputElement).value).toBe('0');
    expect((screen.getByLabelText('HP最大IV') as HTMLInputElement).value).toBe('31');
    expect((screen.getByLabelText('性格筛选') as HTMLSelectElement).value).toBe('Timid');
    for (const [name, values] of [
      ['0A', [31,0,31,31,31,31]], ['0S', [31,31,31,31,31,0]], ['0A0S', [31,0,31,31,31,0]],
    ] as const) {
      fireEvent.click(screen.getByRole('button', {name}));
      expect(screen.getByRole('button', {name}).getAttribute('aria-pressed')).toBe('true');
      for (const [index, label] of ['HP','攻击','防御','特攻','特防','速度'].entries()) {
        expect((screen.getByLabelText(`${label}最小IV`) as HTMLInputElement).value).toBe(String(values[index]));
        expect((screen.getByLabelText(`${label}最大IV`) as HTMLInputElement).value).toBe(String(values[index]));
      }
    }
    fireEvent.click(searchButton());
    await screen.findByRole('region', {name:'火叶推荐方案'});
    expect(api.search).toHaveBeenCalledWith(expect.objectContaining({iv_min:[31,0,31,31,31,0],iv_max:[31,0,31,31,31,0],nature:'Timid'}));
  });

  it('invalidates completed and in-flight results when the active save changes', async () => {
    const api = mockApi();
    const view = render(<FrlgAutomationWorkspace profile={profile} />);
    chooseGolbat(); fireEvent.click(searchButton());
    await screen.findByRole('region', { name: '火叶推荐方案' });
    view.rerender(<FrlgAutomationWorkspace profile={{ ...profile, id: 'other', game:'lg_nx2', tid:22222, sid: 5 }} />);
    expect(screen.queryByRole('region', { name: '火叶推荐方案' })).toBeNull();
    let finish!: (value: FrlgPlannerResult) => void;
    api.search.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    openSettings();
    await act(async () => { fireEvent.click(searchButton()); });
    expect(api.search).toHaveBeenLastCalledWith(expect.objectContaining({game:'lg_nx2',tid:22222,sid:5}));
    view.rerender(<FrlgAutomationWorkspace profile={profile} />);
    await act(async () => { finish(golbatPlan); });
    expect(api.cancel).toHaveBeenCalled();
    expect(screen.queryByRole('region', { name: '火叶推荐方案' })).toBeNull();
  });

  it('keeps search failures in the settings dialog and allows retrying with the same parameters', async () => {
    const api = mockApi();
    api.search.mockRejectedValueOnce(Error('没有符合条件的可达方案'));
    render(<FrlgAutomationWorkspace profile={profile}/>);
    chooseGolbat();
    expect(screen.getByRole('dialog').contains(screen.getByLabelText('最大 Advance'))).toBe(true);
    fireEvent.click(searchButton());
    await screen.findByText('没有符合条件的可达方案');
    expect(screen.getByRole('dialog', { name: '火叶目标与筛选条件' })).toBeTruthy();
    expect((screen.getByRole('button', { name: '开始运行' }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(searchButton());
    await screen.findByRole('region', { name: '火叶推荐方案' });
    expect(api.search).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('cancels an in-flight dialog search without accepting its late result', async () => {
    const api = mockApi();
    let finish!: (value: FrlgPlannerResult) => void;
    api.search.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    render(<FrlgAutomationWorkspace profile={profile}/>);
    chooseGolbat();
    await act(async () => { fireEvent.click(searchButton()); });
    expect(!!screen.getByLabelText('最大 Advance').closest('fieldset:disabled')).toBe(true);
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: '取消搜索' })); });
    await act(async () => { finish(golbatPlan); });
    expect(api.cancel).toHaveBeenCalledOnce();
    expect(screen.queryByRole('region', { name: '火叶推荐方案' })).toBeNull();
    expect(screen.getByRole('button', { name: '搜索并生成方案' })).toBeTruthy();
  });

  it('updates the workspace BINGO from run events and isolates it by save', async () => {
    mockApi();
    for (const id of [profile.id, 'save-b']) localStorage.setItem('auto-poke-frlg-run:' + id, JSON.stringify({ controller_version: 1, controller_selection_version: 2 }));
    const axis = [-4,-3,-2,-1,0,1,2,3,4];
    const bingo = {version:1,observed:true,axis,seedText:[],grid:axis.map(seed=>axis.map(frame=>({seed,frame,count:seed===1&&frame===0?1:0,marker:''}))),tv:{enabled:true,current:1,prediction:0,radius:1,counts:[],cells:axis.map(frame=>({seed:0,frame,count:frame===1?1:0,marker:''}))},current:{seed:1,frame:0,hitSeed:1,hitFrame:314,inRange:true,inDeadZone:false},context:{seedTolerance:1,targetIndex:0,seedMaxIndex:1,game:0,seedMode:0,enterTv:true,tvFrameCost:314},stable:{type:0,count:0,threshold:5,seed:0,frame:0,result:false},count:1};
    const state = {status:'running' as const,runId:'frlg-1',profileId:profile.id,message:'执行中',logs:[],bingo};
    const onState = vi.fn((_listener: (value: FrlgRunState) => void) => () => {});
    window.desktop!.frlgAutomation = {getState:vi.fn(async()=>state),onState,start:vi.fn(),stop:vi.fn()};
    const view = render(<FrlgAutomationWorkspace profile={profile}/>);
    await screen.findByRole('button', { name:'Seed 偏差 +1，剩余帧偏差 0，累计命中 1 次，本轮落点' });
    await act(async()=>onState.mock.calls[0][0]({...state,bingo:{...bingo,grid:bingo.grid.map(row=>row.map(cell=>({...cell,count:cell.count*2})))}}));
    expect(screen.getByRole('button', {name:'Seed 偏差 +1，剩余帧偏差 0，累计命中 2 次，本轮落点'})).toBeTruthy();
    expect(screen.queryByText(/本轮帧偏差拆分/)).toBeNull();
    view.rerender(<FrlgAutomationWorkspace profile={{...profile,id:'save-b'}}/>);
    expect(screen.getByText('等待首次命中数据')).toBeTruthy();
    expect(screen.queryByRole('button', {name:/累计命中 2 次/})).toBeNull();
  });
});
