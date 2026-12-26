/**
 * 浏览器样例的火红叶绿数据：选项目录、方案和脚本包检查都是固定或按请求推出的演示值，
 * 只为在开发服务器里走通一键乱数页的界面。真实搜索、脚本包补丁与运行资格由 Rust 网关完成。
 */
import type { FrlgOptions, FrlgPackageInfo, FrlgPlan, FrlgPlanRequest, FrlgSettings } from '../contract/types';

const NATURES = [
  'Hardy', 'Lonely', 'Brave', 'Adamant', 'Naughty', 'Bold', 'Docile', 'Relaxed', 'Impish', 'Lax',
  'Timid', 'Hasty', 'Serious', 'Jolly', 'Naive', 'Modest', 'Mild', 'Quiet', 'Bashful', 'Rash',
  'Calm', 'Gentle', 'Sassy', 'Careful', 'Quirky',
];
const TYPES = ['Fighting', 'Flying', 'Poison', 'Ground', 'Rock', 'Bug', 'Ghost', 'Steel', 'Fire', 'Water', 'Grass', 'Electric', 'Psychic', 'Ice', 'Dragon', 'Dark'];

/** 图鉴号 → 英文名、中文名、特性与性别（'-' 为无性别）。只列样例用到的物种。 */
const SPECIES: Record<number, [string, string, string[], boolean]> = {
  1: ['Bulbasaur', '妙蛙种子', ['Overgrow'], true], 4: ['Charmander', '小火龙', ['Blaze'], true], 7: ['Squirtle', '杰尼龟', ['Torrent'], true],
  10: ['Caterpie', '绿毛虫', ['Shield Dust'], true], 13: ['Weedle', '独角虫', ['Shield Dust'], true], 16: ['Pidgey', '波波', ['Keen Eye'], true],
  19: ['Rattata', '小拉达', ['Run Away', 'Guts'], true], 25: ['Pikachu', '皮卡丘', ['Static'], true], 42: ['Golbat', '大嘴蝠', ['Inner Focus'], true],
  47: ['Parasect', '派拉斯特', ['Effect Spore'], true], 131: ['Lapras', '拉普拉斯', ['Water Absorb', 'Shell Armor'], true], 133: ['Eevee', '伊布', ['Run Away'], true],
  143: ['Snorlax', '卡比兽', ['Immunity', 'Thick Fat'], true], 144: ['Articuno', '急冻鸟', ['Pressure'], false], 145: ['Zapdos', '闪电鸟', ['Pressure'], false],
  146: ['Moltres', '火焰鸟', ['Pressure'], false], 150: ['Mewtwo', '超梦', ['Pressure'], false],
};
const ABILITY_ZH: Record<string, string> = {
  Overgrow: '茂盛', Blaze: '猛火', Torrent: '激流', 'Shield Dust': '鳞粉', 'Keen Eye': '锐利目光', 'Run Away': '逃跑', Guts: '毅力', Static: '静电',
  'Inner Focus': '精神力', 'Effect Spore': '孢子', 'Water Absorb': '储水', 'Shell Armor': '硬壳盔甲', Immunity: '免疫', 'Thick Fat': '厚脂肪', Pressure: '压迫感',
};
const LOCATION_ZH: Record<string, string> = { 'Route 1': '1号道路', 'Viridian Forest': '常青森林', 'Cerulean Cave 1F': '华蓝洞窟 1F' };
const WILD: FrlgOptions['wild']['fr'] = [
  { location: 'Route 1', category: 'Grass', species: [16, 19] },
  { location: 'Viridian Forest', category: 'Grass', species: [10, 13, 25] },
  { location: 'Cerulean Cave 1F', category: 'Grass', species: [42, 47] },
  { location: 'Cerulean Cave 1F', category: 'Surfing', species: [42] },
];
const STATICS: Record<string, string[]> = {
  Starter: ['Bulbasaur', 'Charmander', 'Squirtle'], Gift: ['Lapras', 'Eevee'], Stationary: ['Snorlax'], Legend: ['Mewtwo', 'Articuno', 'Zapdos', 'Moltres'],
};

const nameToId = new Map(Object.entries(SPECIES).map(([id, [name]]) => [name, Number(id)]));

export function sampleFrlgOptions(): FrlgOptions {
  const species = Array.from({ length: 387 }, (_, id) => SPECIES[id]?.[0] ?? '');
  return {
    games: ['fr_nx', 'fr_nx2', 'lg_nx', 'lg_nx2', 'fr_jpn_nx', 'fr_jpn_nx2', 'lg_jpn_nx', 'lg_jpn_nx2'],
    methods: ['Static 1', 'All Wild Methods', 'Wild 1', 'Wild 2', 'Wild 4'],
    natures: NATURES,
    shinyFilters: ['Any', 'Star', 'Square', 'Star/Square'],
    shininess: ['None', 'Star', 'Square', 'Star/Square'],
    abilities: Array.from({ length: 387 }, (_, id) => SPECIES[id]?.[2] ?? []),
    abilityZh: ABILITY_ZH,
    captureSpecies: [143, 144, 145, 146, 150],
    genders: ['M', 'F', '-'],
    hiddenTypes: TYPES,
    statics: { fr: STATICS, lg: STATICS },
    wild: { fr: WILD, lg: WILD },
    species,
    speciesZh: Object.fromEntries(Object.values(SPECIES).map(([name, zh]) => [name, zh])),
    locationZh: LOCATION_ZH,
  };
}

/** 由请求推出一份固定的演示方案：同一请求总得到同一结果，满足个体值、性格与闪光筛选。 */
export function sampleFrlgPlan(request: FrlgPlanRequest, planId: number): FrlgPlan {
  let hash = 2166136261;
  for (const ch of `${request.pokemon}:${request.tid}:${request.sid}:${request.game}`) hash = Math.imul(hash ^ ch.charCodeAt(0), 16777619) >>> 0;
  const advances = request.directMode
    ? request.directAdvances ?? 0
    : Math.min(request.maxAdvances, request.minAdvances + (hash % 40000));
  const seed = request.directMode && request.directSeed ? request.directSeed : (hash >>> 16).toString(16).toUpperCase().padStart(4, '0');
  const seconds = Math.round(advances / 59.7275) + 24, two = (n: number) => String(n).padStart(2, '0');
  const iv = (i: number) => Math.min(request.ivMax[i], Math.max(request.ivMin[i], request.ivMax[i] - ((hash >>> (i * 3)) % 3)));
  const id = nameToId.get(request.pokemon) ?? 150;
  const [name, , abilities, gendered] = SPECIES[id] ?? SPECIES[150];
  const shiny = request.shiny === 'Square' ? 'Square' : request.shiny === 'Any' ? 'None' : 'Star';
  const wild = request.method.includes('Wild');
  const japanese = request.game.includes('_jpn_'), seedMode = request.seedMode ?? (japanese ? 0 : 2);
  return {
    target: {
      target_seed: seed, method: request.method, pokemon: name, level: wild ? 49 : 70,
      pid: ((hash * 2654435761) >>> 0).toString(16).toUpperCase().padStart(8, '0'),
      shiny, nature: request.nature !== 'Any' ? request.nature : 'Modest',
      ability: request.ability !== 'Any' ? request.ability : abilities[0],
      ivs: { hp: iv(0), attack: iv(1), defense: iv(2), sp_attack: iv(3), sp_defense: iv(4), speed: iv(5) },
      hidden_type: request.hiddenType !== 'Any' ? request.hiddenType : 'Ice', hidden_power: 70,
      gender: !gendered ? '-' : request.gender !== 'Any' ? request.gender : 'M',
    },
    initial_seed: { seed, advances, total_frames: advances, total_time: `${two(Math.floor(seconds / 3600))}:${two(Math.floor(seconds / 60) % 60)}:${two(seconds % 60)}.000`, seed_time: 24, settings: {} },
    selection: { iv_total: 0, iv_average: 0 },
    // 说明照后端的原文给，界面才会显示与真实运行相同的文字。
    route_support: { level: 'baseline_118', summary: wild ? '2.0 普通野生流程基线；自动路线按现有支持白名单判定。' : '2.0 定点流程基线；仍需按具体目标完成实机验收。', can_start: true },
    warnings: request.directMode ? ['指定 Seed/帧数模式未执行筛选搜索，直接使用用户输入的目标参数。']
      : request.seedMode == null ? [`已自动选择 Seed 模式 ${seedMode}；运行前必须确认游戏内 SOUND/BUTTON MODE 与该模式一致。`] : [],
    search_summary: { matching_outcomes: 12, reachable_outcomes: 3, feasible_routes: 1 },
    seedMode,
    planId,
    runSupport: {
      canRun: !japanese,
      reason: japanese ? '日版目前只支持搜索方案，自动运行（日版御三家模式 10）尚未接入' : null,
      captureOptions: wild || [143, 144, 145, 146, 150].includes(id),
      itemRngMode: wild,
    },
  };
}

/** 样例回放的一步：等多久（毫秒，比实机快得多），再写出这几行脚本输出。`count` 表示像真脚本的长等待那样报剩余时间。 */
export interface FrlgBeat { wait: number; count?: boolean; say: string[]; from?: 'frlg' }

/** 每轮离目标差几个 Seed、几帧：从偏得远调到对上。 */
const SAMPLE_SHOTS = [[6, -412], [-2, 88], [1, -23], [0, 3], [0, 0]];

/** 样例运行：检查设置、跑几轮、命中后停下。只写页面认得的那几种输出，不含脚本自己的明细。 */
export function sampleFrlgRun(capture: boolean): FrlgBeat[] {
  const mark = (kind: 'BEGIN' | 'END', id: string) => `FRLG_STAGE|${kind}|${id}|!`;
  const rounds = SAMPLE_SHOTS.flatMap(([seed, frame], i): FrlgBeat[] => [
    { wait: 1500, say: [`第${i + 1}轮开始`, mark('BEGIN', 'shutdown.await_close')] },
    { wait: 1200, say: [mark('END', 'shutdown.await_close')] },
    { wait: 1200, say: [mark('BEGIN', 'main.home_buffer')] },
    { wait: 1000, say: [mark('END', 'main.home_buffer')] },
    { wait: 7000, count: true, say: [] },
    { wait: 5600, count: true, say: capture ? [mark('BEGIN', 'capture.wait_ready')] : [mark('BEGIN', 'wild.data.level')] },
    ...(capture ? [{ wait: 1600, say: [mark('BEGIN', 'capture.ball_result')] }, { wait: 1800, say: [mark('BEGIN', 'wild.data.level')] }] : []),
    { wait: 2200, say: [`本轮结果: Seed 20E4（偏差 ${seed}），消耗帧 23296（偏差 ${frame}）`] },
  ]);
  return [
    { wait: 300, say: ['运行前确认: 队伍/背包/快捷键已按脚本说明准备'] },
    { wait: 1800, say: ['启动前检测', '第0轮：检查游戏设置', mark('BEGIN', 'settings.sound')] },
    { wait: 1800, say: ['游戏设置检查完成', '第0轮：初始化计时'] },
    { wait: 1200, say: ['固定延迟校准完成'] },
    ...rounds,
    { wait: 1400, say: ['已命中目标，脚本停止'] },
  ];
}

/** 样例的原生校准：每轮的写法与 `crates/bdsp_core_gateway/src/frlg/native.rs` 一致。单轮、复测一次只跑一两轮，连续跑到对上为止。 */
export function sampleFrlgNative(mode: 'single' | 'verify' | 'continuous', dex: number, name: string): FrlgBeat[] {
  const sign = (n: number) => (n < 0 ? '' : '+') + n, count = { single: 1, verify: 2, continuous: SAMPLE_SHOTS.length }[mode];
  const beats: FrlgBeat[] = [
    { wait: 300, say: ['初始化开始 游戏画面 按 Home → HOME'] },
    { wait: 1500, say: ['初始化结束 游戏画面 按 Home → HOME，HOME，1500 ms，Ok(())'] },
    { wait: 900, say: ['原生第 0 轮，模式 0，Seed 7422，请求 35120 ms'] },
    { wait: 2400, say: ['实测 F1 1009 ms、F2 7312 ms，指令开销 12 ms。正式轮 TV 52，F2 163，菜单 false'] },
    ...SAMPLE_SHOTS.slice(0, count).flatMap(([seed, frame], i): FrlgBeat[] => [
      { wait: 1200, say: [`原生第 ${i + 1} 轮，模式 0，Seed 7422，请求 35120 ms`] },
      { wait: 2600, say: ['甜甜香气推帧 163，固定段实耗 7310 ms'] },
      { wait: 2600, say: ['正在核对野生精灵与名称'] },
      { wait: 1200, say: ['甜甜香气到野生名称出现 5210 ms', `精灵和名称一致，${name}（${dex}）`] },
      { wait: 900, say: ['确认普通遭遇，使用球袋第一位'] },
      { wait: 1600, say: ['抓获成功，等待返回地图'] },
      { wait: 900, say: ['已回到地图，正在读取捕获个体'] },
      { wait: 1200, say: ['49 级，性格 Modest，性别 公', '能力值 [142, 88, 80, 74, 83, 101]'] },
      { wait: 600, say: ['原生反查 1 个候选，耗时 812 微秒', `反查 Seed 9748 / 25932，索引偏差 ${sign(seed)}，帧偏差 ${sign(frame)}，IV [31, 20, 14, 7, 25, 30]`,
        ...(!seed && !frame ? ['Seed、消耗帧与目标物种一致，保留现场'] : mode === 'verify' && i === 1 ? [] : ['校正后预计等待 35104 ms，TV 52，F2 171，菜单 false']),
        `${mode === 'verify' && i === 1 ? '自动复测' : i ? `第 ${i + 1} 轮校准` : '首轮校准'}完成，结果已写入 ${mode === 'verify' && i === 1 ? 'verification' : 'result'}.json`] },
    ]),
    { wait: 1000, say: [] },
  ];
  return beats.map((beat) => ({ ...beat, from: 'frlg' }));
}

/** 样例脚本包检查：目录不空即视为可用。 */
export function sampleFrlgPackage(dir: string): FrlgPackageInfo {
  const trimmed = dir.trim();
  if (!trimmed) return { dir: trimmed, formal: false, timeline: false, libraries: 0, labels: 0, problem: '请先填写脚本包目录' };
  return { dir: trimmed, formal: true, timeline: true, libraries: 31, labels: 10, problem: null, version: '2.0（样例）' };
}

/** 样例的已保存设置：预填脚本包目录与两个存档，打开页面即可看到检查通过的状态。 */
export const SAMPLE_FRLG_SETTINGS: FrlgSettings = {
  packageDir: 'D:\\NS火叶全自动一键乱数2.0',
  saves: {
    active: '1',
    saves: [
      { id: '1', name: '火红主存档', game: 'fr_nx2', tid: 24680, sid: 13579 },
      { id: '2', name: '叶绿日版', game: 'lg_jpn_nx', tid: 1024, sid: 40960 },
    ],
  },
};
