import { afterEach, describe, expect, it, vi } from 'vitest';
import type { FrlgPlan } from '../contract/types';
import frlgData from '../../../crates/frlg_rng/src/data.rs?raw';
import { frlgNatureZh, restoredRequest, runBlocker, runChecks, type RunCheckInput } from './Frlg';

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
    ['物种 Ho-Oh 暂不支持：缺少字符 -', 'species', '尚无法识别此宝可梦的名称，暂不能自动运行。'],
    ['缺少叶绿的 HOME 标题和标题画面图片', 'run', '叶绿暂不能自动运行：尚无识别其主页与标题画面的图片。'],
    ['缺少叶绿的 HOME 标题和标题画面图片，待实机确认站位', 'run', '叶绿暂不能自动运行：尚无识别其主页与标题画面的图片，此地点的站位亦待实机确认。'],
    ['缺少叶绿的 HOME 标题和标题画面图片、防御形态的精灵图，待实机确认存档画面', 'run', '叶绿暂不能自动运行：尚无识别其主页与标题画面的图片，也没有防御形态的图片，读档画面亦待实机确认。'],
    ['缺少叶绿的 HOME 标题和标题画面图片，缺少狩猎地带主菜单的识图图片，待实机确认站位与走路路线', 'run', '叶绿暂不能自动运行：尚无识别其主页与标题画面的图片，狩猎地带所需的图片与路线亦待补齐。'],
    ['缺少狩猎地带主菜单的识图图片，待实机确认站位与走路路线', 'species', '狩猎地带暂不能自动运行：尚无识别园内主菜单的图片，存档站位与走路路线亦待实机确认。'],
    ['缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片', 'run', 'Switch 1 暂不能自动运行：尚无识别其主页、关闭游戏与选择用户画面的图片。若实际使用 Switch 2，请更正存档的主机机型。'],
    ['缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片，待实机确认站位', 'run', 'Switch 1 暂不能自动运行：尚无识别其主页、关闭游戏与选择用户画面的图片。若实际使用 Switch 2，请更正存档的主机机型。此地点待实机确认站位，暂不能自动运行。'],
    ['缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片，缺少狩猎地带主菜单的识图图片，待实机确认站位与走路路线', 'run', 'Switch 1 暂不能自动运行：尚无识别其主页、关闭游戏与选择用户画面的图片。若实际使用 Switch 2，请更正存档的主机机型。狩猎地带暂不能自动运行：尚无识别园内主菜单的图片，存档站位与走路路线亦待实机确认。'],
    ['缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片，缺少喷雾用完提示的识图图片，走路路线待实机确认', 'run', 'Switch 1 暂不能自动运行：尚无识别其主页、关闭游戏与选择用户画面的图片。若实际使用 Switch 2，请更正存档的主机机型。寻找游走宝可梦所需的识图图片与路线尚待补齐，暂不能自动运行。'],
    ['缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片，缺少叶绿的 HOME 标题和标题画面图片，待实机确认领蛋站位与骑车路线', 'run', 'Switch 1 暂不能自动运行：尚无识别其主页、关闭游戏与选择用户画面的图片。若实际使用 Switch 2，请更正存档的主机机型。叶绿暂不能自动运行：尚无识别其主页与标题画面的图片，波克比的领蛋站位与骑车路线亦待实机确认。'],
    ['待实机确认站位', 'species', '此地点待实机确认站位，暂不能自动运行。'],
    ['待实机确认存档画面', 'species', '此目标需要特定存档，读档画面尚待实机确认，暂不能自动运行。'],
    ['缺少喷雾用完提示的识图图片，走路路线待实机确认', 'species', '寻找游走宝可梦所需的识图图片与路线尚待补齐，暂不能自动运行。'],
    ['待实机确认领蛋站位与骑车路线', 'species', '波克比的领蛋站位与骑车路线尚待实机确认，暂不能自动运行。'],
    ['缺少没有图鉴时的主菜单图片', 'species', '领取御三家时尚无图鉴，程序还不能识别此时的主菜单，暂不能自动运行。'],
    ['缺少叶绿的 HOME 标题和标题画面图片，缺少没有图鉴时的主菜单图片', 'run', '叶绿暂不能自动运行：尚无识别其主页与标题画面的图片，亦不能识别没有图鉴时的主菜单。'],
    ['缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片，缺少没有图鉴时的主菜单图片', 'run', 'Switch 1 暂不能自动运行：尚无识别其主页、关闭游戏与选择用户画面的图片。若实际使用 Switch 2，请更正存档的主机机型。领取御三家时尚无图鉴，程序还不能识别此时的主菜单，暂不能自动运行。'],
    ['原生校准使用英文火红 Switch 2 华蓝洞窟 1F 草丛、战斗类或领取类定点', 'run', '目前仅支持英文版火红、Switch 2 的华蓝洞窟 1F 草丛、战斗类定点（洛奇亚、凤王、代欧奇希斯除外）和 13 个领取类定点（化石、格斗道场、鲤鱼王、拉普拉斯、伊布、游戏厅），且存档须未开启神秘礼物。'],
  ])('资格不通过时原因用界面用语，点过去是能解决它的那一项：%s', (reason, at, detail) => {
    expect(runChecks({ ...ready, eligibility: { seq: 1, key: 'k', reason } })[1]).toMatchObject({ status: 'missing', at, detail });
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

// #37、#38：样例的资格结论与桌面路线表一致，冲浪和其他草丛都等实机确认站位。
it.each([
  ['fr_nx2', 'Grass', 'Cerulean Cave 1F', null], ['fr_nx2', 'Grass', 'Route 1', '待实机确认站位'], ['fr_nx2', 'Surfing', 'Cerulean Cave 1F', '待实机确认站位'],
  // #43：狩猎地带的草丛和钓鱼缺主菜单图片，冲浪不在路线表里。
  ['fr_nx2', 'Grass', 'Safari Zone Center', '缺少狩猎地带主菜单的识图图片，待实机确认站位与走路路线'],
  ['fr_nx2', 'OldRod', 'Safari Zone West', '缺少狩猎地带主菜单的识图图片，待实机确认站位与走路路线'],
  ['fr_nx2', 'Surfing', 'Safari Zone Center', '原生校准使用英文火红 Switch 2 华蓝洞窟 1F 草丛、战斗类或领取类定点'],
  ['lg_nx2', 'GoodRod', 'Safari Zone East', '缺少叶绿的 HOME 标题和标题画面图片，缺少狩猎地带主菜单的识图图片，待实机确认站位与走路路线'],
  // #45：叶绿连华蓝洞窟 1F 也不能运行。
  ['lg_nx2', 'Grass', 'Cerulean Cave 1F', '缺少叶绿的 HOME 标题和标题画面图片，待实机确认站位'],
  ['lg_nx2', 'SuperRod', 'Cerulean Cave 1F', '缺少叶绿的 HOME 标题和标题画面图片，待实机确认站位'],
  ['lg_nx2', 'Surfing', 'Cerulean Cave 1F', '缺少叶绿的 HOME 标题和标题画面图片，待实机确认站位'],
  // #46：Switch 1 都缺系统画面图片，火红的华蓝洞窟 1F 只差这一项。
  ['fr_nx', 'Grass', 'Cerulean Cave 1F', '缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片'],
  ['fr_nx', 'Surfing', 'Route 19', '缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片，待实机确认站位'],
  ['fr_nx', 'Grass', 'Safari Zone North', '缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片，缺少狩猎地带主菜单的识图图片，待实机确认站位与走路路线'],
  ['lg_nx', 'OldRod', 'Safari Zone Center', '缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片，缺少叶绿的 HOME 标题和标题画面图片，缺少狩猎地带主菜单的识图图片，待实机确认站位与走路路线'],
  ['lg_nx', 'SuperRod', 'Cerulean Cave 1F', '缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片，缺少叶绿的 HOME 标题和标题画面图片，待实机确认站位'],
])('样例资格检查：%s %s %s', async (game, category, location, reason) => {
  // 测试环境没有样例帧，走图片加载失败的就绪路径。
  vi.stubGlobal('Image', class {
    onerror?: () => void;
    set src(_url: string) { this.onerror?.(); }
  });
  const { SampleBackend } = await import('../sample/backend');
  const request = restoredRequest({ game, category, location }, []);
  expect(await new SampleBackend().request('frlg.eligibility', { request })).toEqual({ canRun: !reason, reason });
});

// #42：御三家在四个版本上都写明缺什么，界面与桌面用同一句原因。
it.each([
  ['fr_nx2', '缺少没有图鉴时的主菜单图片'],
  ['lg_nx2', '缺少叶绿的 HOME 标题和标题画面图片，缺少没有图鉴时的主菜单图片'],
  ['fr_nx', '缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片，缺少没有图鉴时的主菜单图片'],
  ['lg_nx', '缺少 Switch 1 的 HOME、关闭游戏和选择用户画面图片，缺少叶绿的 HOME 标题和标题画面图片，缺少没有图鉴时的主菜单图片'],
])('样例资格检查：御三家 %s', async (game, reason) => {
  vi.stubGlobal('Image', class {
    onerror?: () => void;
    set src(_url: string) { this.onerror?.(); }
  });
  const { SampleBackend } = await import('../sample/backend');
  for (const pokemon of ['Bulbasaur', 'Charmander', 'Squirtle']) {
    const request = restoredRequest({ game, method: 'Static 1', category: 'Starter', pokemon }, []);
    expect(await new SampleBackend().request('frlg.eligibility', { request })).toEqual({ canRun: false, reason });
  }
});
