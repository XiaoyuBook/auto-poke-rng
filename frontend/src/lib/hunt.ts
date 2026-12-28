import type { DelayStrategy, HuntConfig, HuntDelay, HuntDelayUpdate, StarterDelaysBySpecies, TrainerProfile } from '../contract/types';
import { fmtInt } from './format';
import { normalizeTargetFilter } from './target';

type HuntConfigInput = Omit<HuntConfig, 'autoRecordOnShiny' | 'scripts'> & {
  autoRecordOnShiny?: boolean;
  scripts: HuntConfig['scripts'] & { record?: unknown };
};

export const DEFAULT_HUNT_PROFILE: Readonly<TrainerProfile> = { version: 'BD', tid: 12345, sid: 54321 };
export const HUNT_VERSION_LABELS: Record<TrainerProfile['version'], string> = { BD: '晶灿钻石', SP: '明亮珍珠' };
export const MAX_HUNT_TRAINER_ID = 65535;
export const HUNT_PROFILE_ERROR = '请选择有效的游戏版本；TID 与 SID 须为 0 至 65535 的整数。';

/** SPEC-32: 检查档案的版本和两个 16 位 ID，超界或非整数均返回 false。 */
export function validHuntProfile(profile: TrainerProfile): boolean {
  return Object.hasOwn(HUNT_VERSION_LABELS, profile.version)
    && [profile.tid, profile.sid].every((id) => Number.isInteger(id) && id >= 0 && id <= MAX_HUNT_TRAINER_ID);
}

/** 读取配置时整理历史字段，不修改传入的草稿。 */
export function normalizeHuntConfig(config: HuntConfigInput): HuntConfig {
  // SPEC-20: 内建录像不读取历史槽位，忽略任何旧路径值；未保存开关的旧配置默认开启。
  const { record: _legacyRecord, ...scripts } = config.scripts;
  // SPEC-09: 清除覆盖 0–255 全范围的残留身高/体重字段，与原版及后端体型筛选判定保持一致。
  const target = { ...config.target, groups: config.target.groups.map(normalizeTargetFilter) };
  // SPEC-32: 缺少档案的配置按晶灿钻石和默认训练家 ID 读取，页面随后用当前存档覆盖。
  return { ...config, target, autoRecordOnShiny: config.autoRecordOnShiny ?? true, scripts, profile: config.profile ?? { ...DEFAULT_HUNT_PROFILE } };
}

/** 预留量单位为 RNG 帧，返回过场边界说明。 */
export function huntTransitionHint(reserve: number): string {
  // SPEC-02: 高速过帧先逼近预留边界，进到边界内才切过场，避免过头。正好等于预留时也过场。
  if (reserve === 0) return '设为 0 时不过场，按普通过帧处理。';
  return `距目标 ${fmtInt(reserve)} 帧以内即过场；更远时先以过帧脚本推进至此范围，校正后再过场。`;
}

export const STARTER_DELAY_LIMIT = 78;
/** 默认狩猎等待上限（RNG 帧），与后端 `HuntConfig::default().max_wait` 对齐（R.3）；仅作默认基准与样例初值，不覆盖玩家已保存值（R.2）。 */
export const DEFAULT_HUNT_MAX_WAIT = 500;
export const MAX_HUNT_DELAY = 2_147_483_647;
export const MAX_HUNT_SEARCH_RANGE = 1_000_000_000;
export const MAX_HUNT_REVERSE_WINDOW = 10_000;
export const DEFAULT_HUNT_DELAY: HuntDelay = { strategy: 'fixed', base: 100, nextEstimate: 100, window: 5 };
export const DEFAULT_STARTER_DELAY: HuntDelay = { ...DEFAULT_HUNT_DELAY, base: 66, nextEstimate: 66 };

export const STRATEGY: Record<DelayStrategy, string> = { fixed: '固定 delay', last: '上次实际', mode: '众数', median: '中位数', rolling: '滚动平均', ema: '指数平滑', trimmed: '截尾平均', dense: '密集区间' };

export function huntDelay(config: HuntConfig, starter: boolean, effective?: HuntDelay, species = config.target.species): HuntDelay {
  if (effective) return effective;
  const initialProfile = config.delay;
  const legacyWasEdited = initialProfile.strategy !== 'fixed' || initialProfile.base !== DEFAULT_HUNT_DELAY.base || initialProfile.window !== DEFAULT_HUNT_DELAY.window
    || (initialProfile.multiCandidatePolicy ?? 'ignore') !== 'ignore' || (initialProfile.ewmaAlpha ?? 0.5) !== 0.5 || (initialProfile.denseIntervalWidth ?? 2) !== 2;
  const legacy = config.delaySpecies === species || (config.delaySpecies == null && config.target.species === species && legacyWasEdited)
    ? initialProfile : undefined;
  const ordinary = config.delaysBySpecies?.[species] ?? legacy;
  if (!starter) return ordinary ?? DEFAULT_HUNT_DELAY;
  return config.starterDelaysBySpecies?.[species] ?? ordinary ?? DEFAULT_STARTER_DELAY;
}

function profileChanges(draft: StarterDelaysBySpecies = {}, saved: StarterDelaysBySpecies = {}): StarterDelaysBySpecies {
  const changes: StarterDelaysBySpecies = {};
  for (const [key, delay] of Object.entries(draft)) {
    if (!delay) continue;
    const species = Number(key);
    const previous = saved[species];
    if (!previous || previous.strategy !== delay.strategy || previous.base !== delay.base || previous.window !== delay.window
      || (previous.multiCandidatePolicy ?? 'ignore') !== (delay.multiCandidatePolicy ?? 'ignore')
      || (previous.ewmaAlpha ?? 0.5) !== (delay.ewmaAlpha ?? 0.5)
      || (previous.denseIntervalWidth ?? 2) !== (delay.denseIntervalWidth ?? 2)) changes[species] = delay;
  }
  return changes;
}

export function huntDelayUpdates(draft: HuntConfig, saved: HuntConfig): HuntDelayUpdate[] {
  return ([false, true] as const).flatMap((starter) => {
    const key = starter ? 'starterDelaysBySpecies' : 'delaysBySpecies';
    return Object.entries(profileChanges(draft[key], saved[key])).flatMap(([species, delay]) =>
      delay ? [{ species: Number(species), starter, delay }] : []);
  });
}

export function applyHuntDelayUpdates(config: HuntConfig, updates: HuntDelayUpdate[]): HuntConfig {
  return updates.reduce((result, { species, starter, delay }) => {
    const key = starter ? 'starterDelaysBySpecies' : 'delaysBySpecies';
    return { ...result, [key]: { ...result[key], [species]: delay } };
  }, config);
}

export function huntShinyThreshold(config: HuntConfig, starter: boolean): number {
  if (starter) return config.starterShinyThresholdSec ?? 5;
  return config.shinyThresholdSec ?? 4;
}

export function shinyThresholdText(seconds: number): string {
  return seconds === 0 ? '自动判闪已关闭' : `${seconds.toFixed(2)} 秒`;
}
