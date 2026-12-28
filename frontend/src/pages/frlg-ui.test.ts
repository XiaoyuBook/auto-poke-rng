import { afterEach, describe, expect, it, vi } from 'vitest';
import type { FrlgPlan } from '../contract/types';
import frlgData from '../../../crates/frlg_rng/src/data.rs?raw';
import { frlgNatureZh, restoredRequest, runBlocker, runChecks, unverifiedPlan, type RunCheckInput } from './Frlg';

const plan = {
  planId: 1,
  initial_seed: { seed: '7422', advances: 25296, total_time: '00:10' },
  runSupport: { canRun: true, reason: null },
  route_support: { level: 'full', summary: '支持自动运行', can_start: true },
} as unknown as FrlgPlan;
const ready: RunCheckInput = {
  plan, eligibilityKey: 'k', eligibilitySeq: 1, eligibility: { seq: 1, key: 'k', reason: null }, devicesReady: true, running: false,
};

describe('火红叶绿启动检查清单', () => {
  it('就绪时四项全部满足，按钮不阻塞', () => {
    const checks = runChecks(ready);
    expect(checks.map((check) => check.id)).toEqual(['plan', 'eligibility', 'devices', 'slot']);
    expect(checks.every((check) => check.status === 'ok')).toBe(true);
    expect(checks[0].detail).toBe('Seed 7422，第 25296 帧');
    expect(runBlocker(ready)).toBe('');
  });

  it('前面的项未满足时资格检查显示为待检查，不算缺项；缺项数与按钮原因一致（R.3）', () => {
    const input: RunCheckInput = { ...ready, plan: null, eligibilityKey: '', eligibility: null, devicesReady: false };
    const checks = runChecks(input);
    expect(checks.find((check) => check.id === 'eligibility')?.status).toBe('idle');
    const open = checks.filter((check) => check.status === 'missing' || check.status === 'pending');
    expect(open.map((check) => check.id)).toEqual(['plan', 'devices']);
    expect(runBlocker(input)).toBe(open[0].detail);
  });

  it('性质：任意组合下按钮的阻塞原因都是清单中第一项缺项或等待项，没有时为空', () => {
    const plans = [null, plan, { ...plan, runSupport: { ...plan.runSupport, canRun: false, reason: '日版只能搜索' } } as FrlgPlan];
    const eligibilities = [null, { seq: 1, key: 'k', reason: null }, { seq: 1, key: 'k', reason: '目标帧低于 100' }, { seq: 0, key: 'k', reason: null }];
    for (const p of plans) for (const e of eligibilities)
      for (const devicesReady of [true, false]) for (const running of [true, false]) for (const key of ['', 'k']) {
        const input: RunCheckInput = { plan: p, eligibilityKey: key, eligibilitySeq: 1, eligibility: e, devicesReady, running };
        const first = runChecks(input).find((check) => check.status === 'missing' || check.status === 'pending');
        expect(runBlocker(input)).toBe(first?.detail ?? '');
      }
  });

  // 后端给出的原因各在一处能改：点过去要正好是那一处。
  it.each([
    ['目标帧低于反查下界 100', 'plan', '目标帧低于 100，无法反查，请调高最小帧数后重新搜索。'],
    ['当前启动方式的表内没有该 Seed', 'plan', '所选 Seed 模式的表中没有该 Seed，请重新搜索方案。'],
    ['目标 Seed 时间不足以完成肩键启动', 'plan', '该 Seed 的启动等待过短，来不及完成肩键操作，请改选其他 Seed 模式。'],
    ["物种 Ho-Oh (250) 暂不支持：缺少字符 '-' 的内置识图标签和精灵图，须在战斗画面截取", 'species', '尚无识别此宝可梦名称与样貌的图片，暂不能自动运行。补齐需要其战斗画面的截图。'],
    ['缺少代欧奇希斯防御形态的普通和闪光精灵图，须在叶绿的战斗画面截取', 'species', '叶绿遇到的是防御形态的代欧奇希斯，尚无识别其普通与异色样貌的图片，暂不能自动运行。补齐需要其战斗画面的截图。'],
    ['原生校准的路线表里没有这个目标', 'species', '此目标暂不支持自动运行，请另选目标。'],
    ['存档开启过神秘礼物，继续菜单多出一行，缺少这种继续菜单的实录画面', 'run', '存档已开启神秘礼物，继续菜单与平时不同，尚不能识别，暂不能自动运行此目标。'],
    ['上水途中遇到野生宝可梦时，可能在判闪之前误投一球，须先实机量出抓捕菜单出现的时间', 'species', '此处须涉水而行，途中若遇野生宝可梦，可能在辨明是否异色之前误投一球。实测抓捕菜单的出现时间之前，暂不能自动运行。'],
  ])('资格不通过时原因用界面用语，点过去是能解决它的那一项：%s', (reason, at, detail) => {
    expect(runChecks({ ...ready, eligibility: { seq: 1, key: 'k', reason } })[1]).toMatchObject({ status: 'missing', at, detail });
  });

  // #104：未验证不是阻塞原因，照常能开始。标记只取自这次检查的回执，换了组合或还没返回时不沿用旧的。
  it('未经实机验证的目标能够开始，标记只跟着自己的回执', () => {
    const marked = { ...ready, eligibility: { seq: 1, key: 'k', reason: null, unverified: true } };
    expect(runBlocker(marked)).toBe('');
    expect(runChecks(marked)[1]).toMatchObject({ status: 'ok', detail: '可以运行，未经实机验证' });
    expect(unverifiedPlan(marked)).toBe(true);
    for (const other of [ready, { ...marked, plan: null }, { ...marked, eligibilitySeq: 2 }, { ...marked, eligibilityKey: 'j' }, { ...marked, eligibility: null },
      { ...marked, eligibility: { ...marked.eligibility, reason: '不能运行' } }]) expect(unverifiedPlan(other)).toBe(false);
    expect(runChecks(ready)[1]).toMatchObject({ status: 'ok', detail: '可以运行' });
  });
});

describe('火红叶绿中文名称', () => {
  // 后端选项里的性格来自 frlg_rng 的 NATURES，按标准顺序排列；界面按下标换成中文名。
  const rustNatures = [...new RegExp('pub const NATURES[^=]*=\\s*\\[([^\\]]*)\\]').exec(frlgData)![1].matchAll(/"([^"]+)"/g)].map(([, v]) => v);

  it('后端的英文性格逐个对应到中文名，提交值仍是英文', () => {
    const zh = frlgNatureZh(rustNatures);
    expect(rustNatures).toHaveLength(25);
    expect(zh).toMatchObject({ Hardy: '勤奋', Adamant: '固执', Bold: '大胆', Timid: '胆小', Jolly: '爽朗', Modest: '内敛', Calm: '温和', Quirky: '浮躁' });
  });

  it('数量对不上时不猜测顺序，保留英文名', () => {
    expect(frlgNatureZh(rustNatures.slice(1))).toEqual({});
  });
});

afterEach(() => { vi.unstubAllGlobals(); });

// #104：样例的资格结论与桌面路线表一致。只有火红 Switch 2 的华蓝洞窟 1F 草丛有实测站位，其余野生地点带未验证标记。
it.each([
  ['fr_nx2', 'Grass', 'Cerulean Cave 1F', false], ['fr_nx2', 'Grass', 'Route 1', true], ['fr_nx2', 'Surfing', 'Cerulean Cave 1F', true],
  ['lg_nx2', 'Grass', 'Cerulean Cave 1F', true], ['lg_nx2', 'SuperRod', 'Cerulean Cave 1F', true], ['lg_nx2', 'Surfing', 'Cerulean Cave 1F', true],
  ['fr_nx', 'Grass', 'Cerulean Cave 1F', true], ['fr_nx', 'Surfing', 'Route 19', true], ['lg_nx', 'SuperRod', 'Cerulean Cave 1F', true],
  // #43：狩猎地带的草丛和钓鱼同样未经实机验证。
  ['fr_nx2', 'Grass', 'Safari Zone Center', true], ['lg_nx2', 'GoodRod', 'Safari Zone North', true], ['lg_nx', 'OldRod', 'Safari Zone West', true],
])('样例资格检查：%s %s %s', async (game, category, location, unverified) => {
  // 测试环境没有样例帧，走图片加载失败的就绪路径。
  vi.stubGlobal('Image', class {
    onerror?: () => void;
    set src(_url: string) { this.onerror?.(); }
  });
  const { SampleBackend } = await import('../sample/backend');
  const request = restoredRequest({ game, category, location }, []);
  expect(await new SampleBackend().request('frlg.eligibility', { request })).toEqual({ canRun: true, reason: null, ...(unverified && { unverified }) });
});

// #104：定点的资格结论。缺图的写明缺什么，配信目标不受神秘礼物限制，火红 Switch 2 原先就能运行的不带标记。
it.each(['fr_nx2', 'lg_nx2', 'fr_nx', 'lg_nx'])('样例资格检查：定点 %s', async (game) => {
  vi.stubGlobal('Image', class {
    onerror?: () => void;
    set src(_url: string) { this.onerror?.(); }
  });
  const { SampleBackend } = await import('../sample/backend');
  const ask = (category: string, pokemon: string, mysteryGiftEnabled = false) => {
    const request = restoredRequest({ game, method: 'Static 1', category, pokemon }, []);
    return new SampleBackend().request('frlg.eligibility', { request, options: { mysteryGiftEnabled } });
  };
  const known = game === 'fr_nx2' ? {} : { unverified: true };
  for (const [category, pokemon] of [['Legend', 'Mewtwo'], ['Fossil', 'Omanyte']]) {
    expect(await ask(category, pokemon), pokemon).toEqual({ canRun: true, reason: null, ...known });
    expect(await ask(category, pokemon, true), pokemon).toMatchObject({ canRun: false, reason: expect.stringMatching(/^存档开启过神秘礼物/) });
  }
  for (const [category, pokemon] of [['Starter', 'Bulbasaur'], ['Roaming', 'Raikou'], ['Gift', 'Togepi'], ['Event', 'Lugia']]) {
    expect(await ask(category, pokemon), pokemon).toEqual({ canRun: true, reason: null, unverified: true });
  }
  expect(await ask('Event', 'Lugia', true)).toEqual({ canRun: true, reason: null, unverified: true });
  expect(await ask('Event', 'Ho-Oh')).toMatchObject({ canRun: false, reason: expect.stringContaining('须在战斗画面截取') });
  expect(await ask('Event', 'Deoxys')).toEqual(game.startsWith('lg')
    ? { canRun: false, reason: '缺少代欧奇希斯防御形态的普通和闪光精灵图，须在叶绿的战斗画面截取' }
    : { canRun: true, reason: null, unverified: true });
});
