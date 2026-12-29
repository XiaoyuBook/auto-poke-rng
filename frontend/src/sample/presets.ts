import type {
  UpdateCheck, Commands, Devices, HuntConfig, HuntDelay, HuntScriptSlot, OcrRegion, Phase,
  PreflightItem, SeedConfig, TidConfig, Rect, ImageLabel,
} from '../contract/types';
import { DEFAULT_HUNT_MAX_WAIT } from '../lib/hunt';

// SPEC-08: 固定策略直接回显输入，动态策略只显示夹具或已有响应，不在浏览器估算。
export const displayDelay = (delay: HuntDelay): HuntDelay => ({ ...delay, nextEstimate: delay.strategy === 'fixed' ? delay.base : delay.nextEstimate });

export function isObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

/** 与网关的 `preflight_wire` 同构：已就绪的项目只写「已就绪」，未就绪的才带原因和补齐入口，当前取值由页面自行补上。 */
export function check(item: Pick<PreflightItem, 'id' | 'group' | 'label'> & { required?: boolean; ok: boolean; why: string; fix?: PreflightItem['fix'] }): PreflightItem {
  const { ok, why, fix, required = true, ...rest } = item;
  return { ...rest, required, status: ok ? 'ok' : required ? 'missing' : 'warn', why: ok ? '已就绪' : why, ...(!ok && fix ? { fix } : {}) };
}
// SPEC-05/09/31：选择器从脚本目录回显参数，样例预检只展示槽位选择。声明和执行条件由桌面端检查。
export const scriptSelection = (id: HuntScriptSlot | 'tidSeed' | 'tidNaming', label: string, path?: string | null, required = false) =>
  check({ id, group: 'script', label, required, ok: !!path, why: id === 'shiny' ? '撞闪脚本未选定或无法编译' : '脚本未选定或无法编译', fix: { kind: 'pickScript', slot: id } });

/** 阶段说明与网关逐字一致，运行页直接拿它作标题；没有列出的沿用前端的名称。 */
export const STAGE_TEXT: Partial<Record<Phase, string>> = {
  capture: '记录 40 次眨眼', reseed: '补救重测 Seed', advance: '运行过帧脚本', transition: '运行过场脚本', correction: '校正当前帧', shiny: '运行撞闪脚本',
  ocr: '识别对话，判断是否出闪', reverse: '运行反查脚本', escape: '运行逃跑脚本，继续本轮搜索', naming: '运行取名脚本',
};
export const TID_STAGE_TEXT: Partial<Record<Phase, string>> = { capture: '记录 64 次眨眼', search: '搜索目标号码' };

/** 回放时第 `done` 次眨眼之后等多久：开头慢，中间快，末几次又慢下来，看得清最后几颗珠子。 */
export const blinkWait = (done: number, total: number) => (done === 0 ? 1_100 : done >= total ? 700 : total <= 20 ? 900 : done < 5 ? 600 : done < total * 0.3 ? 320 : done < total - 4 ? 9_000 / total : 560);
export type SceneId = 'setup' | 'capture' | 'waiting' | 'shiny' | 'ocr' | 'guard' | 'starter' | 'starterUnknown' | 'tid' | 'tidDone' | 'fresh';

export const PREVIEW_PREFERENCES_KEY = 'auto-poke-rng.sample.preview';
export const UPDATE_SETTINGS_KEY = 'auto-poke-rng.sample.update';
export const SAMPLE_WORKSPACE_PREFERENCES_KEY = 'auto-poke-rng.sample.workspace';

export function sampleWorkspacePreferences(): Commands['prefs.get']['res'] {
  try {
    const saved = JSON.parse(globalThis.localStorage?.getItem(SAMPLE_WORKSPACE_PREFERENCES_KEY) ?? '{}');
    return { previewAlwaysOnTop: false, previewShowRegions: true, zoomFactor: null, monitorCollapsed: false, monitorWidth: typeof saved?.monitorWidth === 'number' ? saved.monitorWidth : null };
  } catch {
    return { previewAlwaysOnTop: false, previewShowRegions: true, zoomFactor: null, monitorCollapsed: false, monitorWidth: null };
  }
}

export function samplePreviewPreferences(): Commands['preview.prefs.get']['res'] {
  try {
    const saved = JSON.parse(globalThis.localStorage?.getItem(PREVIEW_PREFERENCES_KEY) ?? '{}');
    return { alwaysOnTop: saved?.alwaysOnTop === true, showOverlay: saved?.showOverlay !== false };
  } catch {
    return { alwaysOnTop: false, showOverlay: true };
  }
}

/** 自动检查开关存在浏览器本地，刷新页面相当于重新启动。没有保存过时默认打开。 */
export function sampleUpdateSettings(): Commands['app.getUpdateSettings']['res'] {
  try {
    return { autoCheck: JSON.parse(globalThis.localStorage?.getItem(UPDATE_SETTINGS_KEY) ?? '{}')?.autoCheck !== false };
  } catch {
    return { autoCheck: true };
  }
}

/** 样例的检查结果，手动和自动检查共用。写死在本地，不访问外网。 */
export const SAMPLE_UPDATE: UpdateCheck = { latest: '0.0.2', current: '0.0.1-ui-preview', hasUpdate: true, site: 'github', notes: '· 修复 TID 等待阶段倒计时偶发的跳变\n· 轮次记录可按停机原因筛选' };

export const SAMPLE_DIALOG = '野生的阿尔宙斯出现了！';
export const SAMPLE_FRAME = { url: './sample/frame-cave.jpg', sourceWidth: 1920, sourceHeight: 1080 };
/** 样例帧中眼睛模板所在位置（源像素） */
export const EYE_TEMPLATE: Rect = { x: 884, y: 426, w: 156, h: 63 };

/** 单调递增序号，保证同毫秒内连续或跨实例创建的样例任务、ID 表与定点查询编号严格唯一。 */
let ridSeq = 0;
export const rid = () => `R${Date.now().toString(36).slice(-5).toUpperCase()}_${(++ridSeq).toString(36).toUpperCase()}`;

// 每个样例实例独占可变配置，切换场景时不复用其他实例的修改。
export function createInitialDevices(): Devices {
  return {
    video: { status: 'connected', sourceId: 'sample-0', device: 'USB3.0 HD Video Capture', api: 'mf', sourceWidth: 1920, sourceHeight: 1080, fps: 30 },
    easycon: { status: 'connected', port: 'COM3', busyBy: null },
    ports: ['COM3', 'COM5'],
    cameras: ['USB3.0 HD Video Capture', 'OBS Virtual Camera'],
  };
}

export function createSeedConfigs(): SeedConfig[] {
  return [
    {
      id: 'config_cave.json', kind: 'normal', roi: { x: 840, y: 392, w: 250, h: 128 }, threshold: 0.8, hasTemplate: true,
      npc: 0, advanced: { timeDelay: 3, advanceDelay: 0, advanceDelay2: 0, timelineNpc: 0, pokemonNpc: 0 }, onePkNpc: false,
      usedBy: ['定点乱数', '手动测种'],
    },
    {
      id: 'config_bebe.json', kind: 'normal', roi: { x: 860, y: 400, w: 210, h: 110 }, threshold: 0.75, hasTemplate: true,
      npc: 1, advanced: { timeDelay: 3, advanceDelay: 0, advanceDelay2: 0, timelineNpc: 0, pokemonNpc: 0 }, onePkNpc: false, usedBy: [],
    },
    {
      id: 'config_munchlax.json', kind: 'tid', roi: { x: 840, y: 392, w: 250, h: 128 }, threshold: 0.8, hasTemplate: true,
      npc: 0, advanced: { timeDelay: 3, advanceDelay: 0, advanceDelay2: 0, timelineNpc: 0, pokemonNpc: 0 }, onePkNpc: false, usedBy: ['TID 乱数'],
    },
    {
      id: 'config_transition.json', kind: 'transition', roi: { x: 840, y: 392, w: 250, h: 128 }, threshold: 0.8, hasTemplate: true,
      npc: 1, advanced: { timeDelay: 3, advanceDelay: 0, advanceDelay2: 0, timelineNpc: 0, pokemonNpc: 1 }, onePkNpc: false, usedBy: ['定点乱数（过场后）'],
    },
    {
      id: 'config_starter.json', kind: 'starter', roi: { x: 846, y: 398, w: 236, h: 118 }, threshold: 0.78, hasTemplate: true,
      npc: 1, advanced: { timeDelay: 0, advanceDelay: 41, advanceDelay2: 48, timelineNpc: -1, pokemonNpc: 2 }, onePkNpc: false,
      locked: ['npc', 'advanced', 'onePkNpc'],
      lockedReason: '御三家的 NPC 数与流程时序均已固定，请自行截取眼睛模板，并设定眼睛范围与匹配阈值。',
      usedBy: ['御三家全自动'],
    },
  ];
}

export function createInitialHunt(): HuntConfig {
  return {
    target: { species: 493, groups: [{ shiny: 'either', natures: ['胆小'] }, { shiny: 'square', natures: ['内敛'] }] },
    seedConfigId: 'config_cave.json',
    transitionConfigId: 'config_transition.json',
    range: 1_000_000,
    maxWait: DEFAULT_HUNT_MAX_WAIT,
    start: 'script',
    loop: { kind: 'infinite' },
    delay: { strategy: 'fixed', base: 100, nextEstimate: 100, window: 5 },
    scripts: { seed: 'BDSP测种.txt', advance: 'bdsp过帧.txt', shiny: null, reverse: '捕捉反查脚本.txt' },
    starterAuto: false,
    autoRecordOnShiny: true,
    wakeBeforeCapture: true,
    starterShinyThresholdSec: 5,
    syncMode: 'off',
    shinyThresholdSec: 4,
    escapeContinue: false,
    correction: { maxAdv: 900_000, attempts: 2, onFail: 'nextRound', reseedAttempts: 1 },
    transitionReserve: 500_000,
  };
}

export function createInitialTid(): TidConfig {
  return {
    targets: [123, 777777, 202612],
    seedConfigId: 'config_munchlax.json',
    range: 30_000,
    delay: 118,
    start: 'script',
    loop: { kind: 'infinite' },
    scripts: { seed: 'id测种.txt', naming: '取名.txt' },
    wakeBeforeCapture: true,
  };
}

export function createOcrRegions(): OcrRegion[] {
  return [
    { id: 'nature', label: '性格', group: 'pokemon', rect: { x: 1320, y: 168, w: 260, h: 56 }, isDefault: true },
    { id: 'characteristic', label: '个性', group: 'pokemon', rect: { x: 1180, y: 812, w: 560, h: 60 }, isDefault: true },
    { id: 'hp', label: 'HP', group: 'pokemon', rect: { x: 1500, y: 300, w: 180, h: 50 }, isDefault: true },
    { id: 'atk', label: '攻击', group: 'pokemon', rect: { x: 1500, y: 370, w: 180, h: 50 }, isDefault: true },
    { id: 'def', label: '防御', group: 'pokemon', rect: { x: 1500, y: 440, w: 180, h: 50 }, isDefault: true },
    { id: 'spa', label: '特攻', group: 'pokemon', rect: { x: 1500, y: 510, w: 180, h: 50 }, isDefault: true },
    { id: 'spd', label: '特防', group: 'pokemon', rect: { x: 1500, y: 580, w: 180, h: 50 }, isDefault: true },
    { id: 'spe', label: '速度', group: 'pokemon', rect: { x: 1500, y: 650, w: 180, h: 50 }, isDefault: true },
    { id: 'shinyDialog', label: '判闪对话', group: 'shiny', rect: { x: 6, y: 895, w: 1914, h: 175 }, isDefault: true },
    { id: 'starterBattle', label: '御三家战斗按钮', group: 'shiny', rect: { x: 1560, y: 700, w: 320, h: 320 }, isDefault: true },
  ];
}

export function createInitialQqNotify(): Commands['notify.getQqSettings']['res'] {
  return {
    appId: '', hasSecret: false, rememberSecret: false, enabled: false, userBound: false, groupBound: false, groupOpenidCount: 0,
    userEnabled: false, groupEnabled: false, onCompleted: true, onFailed: true, onStopped: false, attachImage: false,
  };
}

export function createInitialQqBinding(): Commands['notify.getQqBinding']['res'] {
  return { ok: true, status: 'idle', remainingSeconds: 0, generation: 0 };
}

export function createSampleLabels(): ImageLabel[] {
  return [
    ['白色帽子', [800, 236, 350, 190], [868, 266, 208, 118], []],
    ['上吧嘴', [149, 893, 372, 78], [163, 901, 58, 61], ['红圣菇.txt', '美梦神.txt']],
    ['喷雾消失了', [416, 893, 288, 69], [433, 901, 58, 52], []],
    ['宝可表', [1850, 170, 60, 150], [1864, 199, 31, 76], ['红圣菇.txt', '美梦神.txt']],
    ['站在艾姆利多面前', [872, 305, 177, 105], [922, 334, 82, 55], []],
    ['艾姆利多出现了', [146, 890, 441, 84], [163, 898, 58, 61], []],
    ['艾姆利多在202路', [1478, 218, 75, 69], [1501, 241, 25, 25], []],
    ['艾姆利多在水域', [1454, 194, 66, 78], [1471, 220, 25, 28], []],
  ].map(([name, range, target, usedBy]) => {
    const rect = (v: unknown) => { const [x, y, w, h] = v as number[]; return { x, y, w, h }; };
    return { name: name as string, method: 1, range: rect(range), target: rect(target), matchDegree: 101, usedBy: usedBy as string[] };
  });
}
