import { describe, expect, it } from 'vitest';
import reference from '../../../crates/frlg_rng/tests/fixtures/planner-reference.json';
import planner from '../../../crates/frlg_rng/src/planner.rs?raw';
import seedMode from '../../../crates/frlg_rng/src/seed_mode.rs?raw';
import target from '../../../crates/frlg_rng/src/target.rs?raw';
import project from '../../../crates/frlg_automation/src/project.rs?raw';
import grass from '../../../crates/frlg_automation/src/grass.rs?raw';
import routes from '../../../crates/frlg_automation/src/flow/routes.rs?raw';
import safari from '../../../crates/frlg_automation/src/flow/routes/safari.rs?raw';
import stationary from '../../../crates/frlg_automation/src/flow/routes/stationary.rs?raw';
import images from '../../../crates/frlg_automation/src/builtin_images.rs?raw';
import gateway from '../../../crates/bdsp_core_gateway/src/frlg.rs?raw';
import { frlgSay } from './frlg-words';

/** 原版语料里会显示给玩家的说明：搜索失败的原因、方案的提醒、不能运行的原因。 */
function corpus() {
  const texts = new Set<string>();
  const walk = (value: any) => {
    if (Array.isArray(value)) return value.forEach(walk);
    if (!value || typeof value !== 'object') return;
    if (typeof value.message === 'string') texts.add(value.message);
    if (Array.isArray(value.warnings)) value.warnings.forEach((text: string) => texts.add(text));
    if (value.route_support?.can_start === false) texts.add(value.route_support.summary);
    Object.values(value).forEach(walk);
  };
  walk(reference);
  return [...texts];
}
// 语料特意构造的非法请求，界面的下拉框和数字框给不出这样的值。
const UNREACHABLE = /^(?:Unknown |TID|SID|最[小大] Advance 不能为负数|初始 Seed 候选数|搜索工作量上限|Seed 模式必须|个体值范围必须|全国图鉴|土龙弟弟三节|不支持的|首版只支持)/;
// 开发者的说法、内部代码，以及界面上没有的操作。
const INTERNAL = /Ten Lines|Advance|首版|命令行|白名单|RNG|2\.0|mono|stereo|[fl][rg]_|-/;
const numbers = (text: string) => (text.replace(/[\u2009,]/g, '').match(/\d+/g) ?? []).sort();

describe('火叶说明的界面用语', () => {
  const texts = corpus().filter((text) => !UNREACHABLE.test(text));

  it('原版语料中玩家会看到的说明全部改写，不留内部说法', () => {
    expect(texts.length).toBeGreaterThan(20);
    for (const text of texts) {
      const said = frlgSay(text);
      expect(said, text).not.toBe(text);
      expect(said, text).not.toMatch(INTERNAL);
      expect(said, text).toMatch(/。$/);
    }
  });

  it('属性：个数、帧数、模式和 Seed 照原文给出', () => {
    let seed = 20261227;
    const pick = (max: number) => { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return seed % max; };
    for (let i = 0; i < 400; i += 1) {
      const [count, min, max, mode, ms] = [pick(1e7), pick(1e7), pick(1e7), pick(10), pick(1e5)].map(String);
      const target = pick(0x10000).toString(16).toUpperCase().padStart(4, '0');
      for (const [text, want] of [
        [`找到了 ${count} 个个体结果，但没有初始 Seed 方案落在 Advance ${min}-${max}`, [count, min, max]],
        [`指定 Seed 在 ${mode} 个模式中可达；已按启动等待最短选择 Seed 模式 ${mode}（${ms} ms）。`, [mode, mode, ms]],
        [`指定 Seed 在 1 个模式中可达；已按启动等待最短选择 Seed 模式 10（日版 mono_h_a）（${ms} ms）。`, ['1', '10', ms]],
        [`已自动选择 Seed 模式 ${mode}；运行前必须确认游戏内 SOUND/BUTTON MODE 与该模式一致。`, [mode]],
      ] as const) expect(numbers(frlgSay(text)), text).toEqual([...want].sort());
      expect(frlgSay(`指定 Seed ${target} 不在 fr_nx2 的 Seed 表/模式 ${mode} 中`)).toBe(`模式 ${mode} 的 Seed 表中没有 ${target}，请更换 Seed 或模式。`);
    }
  });

  it('后端其余来源的原文都还在，改动任何一句都要同步这里', () => {
    const sources = [planner, target, project, grass, routes, safari, gateway].join('\n');
    for (const text of [
      '该游戏版本、静态类别与宝可梦组合不在 2.0 支持白名单中。', '2.0 主脚本明确暂不支持碎岩；只允许搜索，不开放自动运行。', '2.0 未把狩猎区冲浪列入已声明范围；只允许生成计划，不开放运行。',
      '该狩猎区地点与遭遇方式目前没有可验证的自动路线。', '该狩猎区路线会进入 Teachy TV 长流程；启动前确认游戏内钓竿/道具快捷键设置。', '日版当前只支持静态御三家（妙蛙种子/小火龙/杰尼龟）',
      '野生搜索必须选择遭遇地点', '游走搜索必须选择星形闪光、方形闪光或星形/方形闪光', '游走兽的攻击个体值只能是 0-7，请降低攻击最低值', '游走兽的防御、特攻、特防和速度个体值固定为 0',
      '日版目前只支持搜索方案，自动运行暂未接入', '原生校准的路线表里没有这个目标', '上水途中遇到野生宝可梦时，可能在判闪之前误投一球，须先实机量出抓捕菜单出现的时间', '存档开启过神秘礼物，继续菜单多出一行，缺少这种继续菜单的实录画面', '定点目标请用 Static 1 搜索', '目标帧低于反查下界 100', '当前启动方式的表内没有该 Seed',
      '目标 Seed 时间不足以完成肩键启动', '当前设备实测固定耗时超过目标帧预算',
      '最小 Advance 不能大于最大 Advance', '每项个体值必须满足 0 <= 最小值 <= 最大值 <= 31',
    ]) {
      expect(sources, text).toContain(text);
      expect(frlgSay(text), text).not.toBe(text);
      expect(frlgSay(text), text).not.toMatch(INTERNAL);
      expect(frlgSay(text), text).toMatch(/。$/);
    }
  });

  it('日版指定 Seed 提醒（含日版 mono_h_a 分组）正确改写且不露内部字段', () => {
    expect(planner).toContain('10（日版 mono_h_a）');
    const said = frlgSay('指定 Seed 在 1 个模式中可达；已按启动等待最短选择 Seed 模式 10（日版 mono_h_a）（30775 ms）。');
    expect(said).toBe('指定的 Seed 可由 1 种模式得到，已选启动等待最短的模式 10（30\u2009775 毫秒）。');
    expect(said).not.toMatch(INTERNAL);
    expect(said).toMatch(/。$/);
  });

  it('后端无效指定 Seed 原文如实改写为 1 至 4 位十六进制（可带 0x 前缀）', () => {
    const expected = '初始 Seed 须为 1 至 4 位十六进制数（可带 0x 前缀），范围 0000 至 FFFF。';
    const cases: Array<[string, string]> = [
      ['指定 Seed 必须是十六进制数', planner],
      ['指定 Seed 必须在 0000-FFFF 范围内', planner],
      ['指定 Seed 必须是 0000-FFFF 的十六进制数', seedMode],
    ];
    for (const [raw, source] of cases) {
      expect(source, raw).toContain(raw);
      const said = frlgSay(raw);
      expect(said, raw).toBe(expected);
      expect(said, raw).not.toContain('四位十六进制数');
      expect(said, raw).not.toMatch(INTERNAL);
    }
  });

  it('自动选出的启动设置没有对应模式时，说明原因并指出去哪里改', () => {
    expect(gateway).toMatch(/自动搜索选中的启动设置（.+）没有对应的 Seed 模式，/);
    const said = frlgSay('自动搜索选中的启动设置（声音 stereo、按键模式 l=a、Seed 按键 a、附加键 none，Seed 20E4 帧数 5120）没有对应的 Seed 模式，流程无法执行。这是原版自动搜索也有的限制。');
    expect(said).toBe('自动选出的启动设置没有对应的 Seed 模式，无法自动运行。请在「Seed 模式」中指定 0 至 9 之一后重新搜索。');
  });

  it('开启过神秘礼物的存档说明只影响这个目标，配信目标不受限', () => {
    expect(routes).toMatch(/if options\.mystery_gift_enabled && !route\.event_save\(\) \{\s+return Err\(GIFT_SAVE/);
    expect(frlgSay('存档开启过神秘礼物，继续菜单多出一行，缺少这种继续菜单的实录画面')).toBe('存档已开启神秘礼物，继续菜单与平时不同，尚不能识别，暂不能自动运行此目标。');
  });

  it('缺图的宝可梦写明补什么，不露图鉴编号与标签', () => {
    expect(images).toContain('暂不支持：缺少字符');
    const said = frlgSay("物种 Ho-Oh (250) 暂不支持：缺少字符 '-' 的内置识图标签和精灵图，须在战斗画面截取");
    expect(said).toBe('尚无识别此宝可梦名称与样貌的图片，暂不能自动运行。补齐需要其战斗画面的截图。');
    const forme = '缺少代欧奇希斯防御形态的普通和闪光精灵图，须在叶绿的战斗画面截取';
    expect(stationary).toContain(forme);
    expect(frlgSay(forme)).toBe('叶绿遇到的是防御形态的代欧奇希斯，尚无识别其普通与异色样貌的图片，暂不能自动运行。补齐需要其战斗画面的截图。');
  });

  it('搜索被拒与不能运行是两回事，说法不同', () => {
    expect(frlgSay('2.0 不支持该版本的静态组合: Legends / Mew')).toBe('暂不支持此版本与宝可梦的组合，请另选目标。');
    expect(frlgSay('该游戏版本、静态类别与宝可梦组合不在 2.0 支持白名单中。')).toBe('此版本与宝可梦的组合暂不支持自动运行。');
  });

  it('认不出的说明原样显示', () => {
    for (const text of ['', '方案已过期，请重新搜索。', '请先搜索方案']) expect(frlgSay(text)).toBe(text);
  });
});
