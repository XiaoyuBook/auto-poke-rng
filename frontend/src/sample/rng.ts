import type { Candidate, Commands, IvResult, StaticQuery, StaticRow, TargetFilter, TidRow, TrainerProfile } from '../contract/types';
import { calcStats, characteristicOf, natureMods, NATURES, speciesById } from '../data/game';
import { DESKTOP_CHARACTERISTICS } from '../desktop/characteristics';

/** 游戏用的 Xorshift128，与 `crates/bdsp_rng` 的同名实现逐位一致。样例据此给出真实的推算结果，不另编数字。 */
export class Xorshift128 {
  private s: [number, number, number, number];
  constructor([seed0, seed1]: [string, string]) {
    const hex = [seed0, seed1].map((word) => word.padStart(16, '0'));
    this.s = [hex[0].slice(0, 8), hex[0].slice(8), hex[1].slice(0, 8), hex[1].slice(8)].map((part) => parseInt(part, 16) >>> 0) as typeof this.s;
  }
  next() {
    const [x, y, z, w] = this.s, t = (x ^ (x << 11)) >>> 0, out = (t ^ (t >>> 8) ^ w ^ (w >>> 19)) >>> 0;
    this.s = [y, z, w, out];
    return out;
  }
  /** 当前状态写成一对 Seed。 */
  pair(): [string, string] { const [x, y, z, w] = this.s.map(hex8); return [x + y, z + w]; }
  /** 游戏取整段随机数的写法：落在 [0x80000000, 0x7fffffff) 这一圈上。 */
  draw() { return ((this.next() % 0xffffffff) + 0x80000000) >>> 0; }
}

/** 自 Adv 0 起逐帧推算 TID/SID，走时按小卡比兽相邻两次眨眼的间隔累计，与网关的 `generate_tid` 同一套公式。 */
export function sampleTidRows(seed: [string, string], count: number, anchor = 0, measuredAt?: number): TidRow[] {
  const ids = new Xorshift128(seed), timing = new Xorshift128(seed);
  let elapsed = 0;
  return Array.from({ length: count }, (_, adv) => {
    const value = ids.draw(), tid = value & 0xffff, sid = value >>> 16, timed = adv >= anchor;
    const row: TidRow = { adv, tid, sid, tsv: (tid ^ sid) >>> 4, display: value % 1_000_000, elapsedMs: timed ? Math.round(elapsed) : null };
    if (timed && measuredAt !== undefined) row.arrivalAt = Math.round(measuredAt + elapsed);
    if (timed) { const f = (timing.next() & 0x7fffff) / 8_388_607; elapsed += (f * 3 + (1 - f) * 12 + 0.285) * 1_000; }
    return row;
  });
}

const U64 = 0xffff_ffff_ffff_ffffn;
/** 漫游宝可梦以 EC 为种子另起一条 xoroshiro128+，返回取高 32 位的函数。 */
function roamer(ec: number) {
  const mix = (x: bigint) => { x = ((x ^ (x >> 30n)) * 0xbf58476d1ce4e5b9n) & U64; x = ((x ^ (x >> 27n)) * 0x94d049bb133111ebn) & U64; return x ^ (x >> 31n); };
  const rotl = (x: bigint, k: bigint) => ((x << k) | (x >> (64n - k))) & U64;
  let a = mix((BigInt(ec) + 0x9e3779b97f4a7c15n) & U64), b = mix((BigInt(ec) + 0x3c6ef372fe94f82an) & U64);
  return () => { const out = (a + b) & U64, c = a ^ b; a = (rotl(a, 24n) ^ c ^ (c << 16n)) & U64; b = rotl(c, 37n); return Number(out >> 32n); };
}

const hex8 = (n: number) => n.toString(16).toUpperCase().padStart(8, '0');
/** 样例一次最多推算的帧数，再大就只算到这里。 */
const STATIC_LIMIT = 3_000_000;
/**
 * 定点推算，抽样顺序与 `crates/bdsp_rng` 的 `draw_static` 相同，数值因此与正式版一致。
 * `scan` 每次推进一段，由调用方分批安排，以便显示进度。
 */
export function sampleStatic(q: StaticQuery, profile: Pick<TrainerProfile, 'tid' | 'sid'>) {
  const sp = speciesById.get(q.species)!, total = Math.min(q.extraAdv, STATIC_LIMIT) + 1, wild = sp.kind === 'roamer', tsv = profile.tid ^ profile.sid;
  const rng = new Xorshift128([q.seed0, q.seed1]);
  for (let i = q.initialAdv + q.offset; i > 0; i -= 1) rng.next();
  // 相邻两帧只差一次推进，整条序列只需算一遍；末尾多备一截，供最后几帧抽样。
  const line = new Uint32Array(total + 512).map(() => rng.draw());
  const { shiny: want = 'any', natures, ivMin, ivMax } = q.filter;
  const row = (i: number): StaticRow | null => {
    let at = i;
    const ec = line[at++], own = wild ? roamer(ec) : null, draw = own ?? (() => line[at++]);
    const sidtid = own ? draw() % 0xffffffff : draw(), raw = own ? draw() % 0xffffffff : draw();
    const kind = (pid: number, id: number) => { const x = (pid & 0xffff) ^ (pid >>> 16) ^ id; return x === 0 ? 2 : x < 16 ? 1 : 0; };
    let shiny = kind(raw, (sidtid & 0xffff) ^ (sidtid >>> 16));
    if (!own) { if (sp.shinyRule === 'locked') shiny = 0; else if (sp.shinyRule === 'fateful' && shiny) shiny = 2; }
    const look = (['none', 'star', 'square'] as const)[shiny];
    if (want !== 'any' && (want === 'either' ? !shiny : want !== look)) return null;
    // 按本机训练家的 TID/SID 改写 PID，使同一只在对方眼中也保持应有的异色类别。
    const pid = kind(raw, tsv) === shiny ? raw : shiny === 0 ? (raw ^ 0x10000000) >>> 0 : (((((raw & 0xffff) ^ tsv ^ (2 - shiny)) << 16) | (raw & 0xffff)) >>> 0);
    const ivs = Array<number>(6).fill(-1);
    for (let left = own ? 3 : sp.flawless; left > 0;) { const k = draw() % 6; if (ivs[k] < 0) { ivs[k] = 31; left -= 1; } }
    for (let k = 0; k < 6; k += 1) if (ivs[k] < 0) ivs[k] = draw() % 32;
    const ability = (own ? draw() % 2 : sp.ability === 2 ? (draw(), 2) : sp.ability ?? draw() % 2) as 0 | 1 | 2;
    const r = sp.genderRatio, charm = q.lead === 'cuteCharm';
    const gender = own ? (q.species === 488 ? 'female' : 'genderless') : r === 255 ? 'genderless' : r === 0 ? 'male' : r === 254 ? 'female'
      : charm && draw() % 3 > 0 ? (q.leadGender === 'male' ? 'female' : 'male') : draw() % 253 + 1 < r ? 'female' : 'male';
    const nature = q.lead === 'synchronize' && q.syncNature ? q.syncNature : NATURES[draw() % 25];
    if (natures?.length && !natures.includes(nature)) return null;
    if (ivs.some((v, k) => v < (ivMin?.[k] ?? 0) || v > (ivMax?.[k] ?? 31))) return null;
    const height = draw() % 129 + draw() % 128, weight = draw() % 129 + draw() % 128;
    return { adv: q.initialAdv + i, species: q.species, shiny: look, nature, characteristic: characteristicOf(ivs, ec), ivs, ability, gender, ec: hex8(ec), pid: hex8(pid), height, weight, stats: calcStats(q.species, sp.level, ivs, nature) ?? undefined };
  };
  return {
    total,
    scan(from: number, count: number) {
      const out: StaticRow[] = [];
      for (let i = from; i < Math.min(total, from + count); i += 1) { const hit = row(i); if (hit) out.push(hit); }
      return out;
    },
  };
}

/** 场景里各候选距起点的帧数。间隔有疏有密，第 6 只固定在 485，各场景的倒计时按它写。 */
const POOL_STEPS = [0, 61, 205, 262, 398, 485, 633, 690, 811, 957, 1022, 1180, 1249, 1391, 1466];
/**
 * 场景回放用的候选。逐帧搜索要扫上百万帧才凑得齐十来只，打开页面等不起，因此只保证每一只自洽：
 * 异色与本机训练家的 TID/SID 相符，个性由个体值和 EC 得出，并依次满足各条件组。同样的参数每次得到同样的结果。
 */
export function samplePool(species: number, groups: TargetFilter[], count: number, base: number, salt: number, profile: Pick<TrainerProfile, 'tid' | 'sid'>): Omit<Candidate, 'id'>[] {
  const sp = speciesById.get(species)!, tsv = profile.tid ^ profile.sid, rng = new Xorshift128([hex8(species) + hex8(salt * 0x9e3779b9 >>> 0), hex8(base) + hex8(0x5bd1e995)]);
  for (let i = 0; i < 16; i += 1) rng.next();
  const pick = (n: number) => rng.next() % n;
  return Array.from({ length: count }, (_, i) => {
    const at = i % Math.max(1, groups.length), group = groups[at] ?? {}, want = group.shiny ?? 'any';
    const shiny = want === 'any' || want === 'none' || sp.shinyRule === 'locked' ? 'none' : sp.shinyRule === 'fateful' || want === 'square' ? 'square' : 'star';
    const low = rng.next() & 0xffff, pid = (((low ^ tsv ^ (shiny === 'square' ? 0 : shiny === 'star' ? 1 + pick(15) : 0x1000 + pick(0xe000))) << 16) | low) >>> 0;
    const ivs = Array.from({ length: 6 }, (_, k) => { const lo = group.ivMin?.[k] ?? 0; return lo + pick((group.ivMax?.[k] ?? 31) - lo + 1); });
    for (let left = sp.flawless; left > 0;) { const k = pick(6); if (ivs[k] !== 31) { ivs[k] = 31; left -= 1; } else if (ivs.every((v) => v === 31)) break; }
    const nature = group.natures?.length ? group.natures[pick(group.natures.length)] : NATURES[pick(25)], ec = rng.next(), r = sp.genderRatio;
    return {
      adv: base + (POOL_STEPS[i] ?? 97 * i), species, shiny, nature, characteristic: characteristicOf(ivs, ec), ivs, ability: sp.ability ?? (pick(2) as 0 | 1),
      gender: r === 255 ? 'genderless' : r === 0 ? 'male' : r === 254 ? 'female' : pick(253) + 1 < r ? 'female' : 'male',
      ec: hex8(ec), pid: hex8(pid), height: pick(129) + pick(128), weight: pick(129) + pick(128), matchedGroups: [at], source: 'normal',
    };
  });
}

export const HIDDEN_POWERS = ['格斗', '飞行', '毒', '地面', '岩石', '虫', '幽灵', '钢', '火', '水', '草', '电', '超能力', '冰', '龙', '恶'];
/** 觉醒力量取六项个体值最低位的次序：HP、攻击、防御、速度、特攻、特防。 */
const POWER_BIT = [0, 1, 2, 4, 5, 3];
/**
 * 由能力值反推个体值，与 `crates/bdsp_rng` 的 `calculate_ivs` 同一套规则：逐种性格筛出每项可能的取值，
 * 再用个性（最高一项及其除以 5 的余数）和觉醒力量（各项奇偶）进一步收窄。`base` 是六项种族值。
 */
export function sampleIvs(base: number[], q: Commands['iv.calc']['req']): IvResult[] {
  const seen = q.observations ?? [{ level: q.level!, stats: q.stats!, evs: q.evs }];
  const stat = (i: number, iv: number, level: number, ev: number, mods: number[]) => {
    const core = Math.floor(((base[i] * 2 + iv + Math.floor(ev / 4)) * level) / 100);
    return i === 0 ? core + level + 10 : Math.floor(((core + 5) * Math.round(mods[i] * 100)) / 100);
  };
  const latest = seen.reduce((a, b) => (b.level >= a.level ? b : a));
  const trait = DESKTOP_CHARACTERISTICS.flat().indexOf(q.characteristic as string), top = trait < 0 ? -1 : Math.floor(trait / 5), power = HIDDEN_POWERS.indexOf(q.hiddenPower as string);
  return NATURES.filter((n) => !q.nature || n === q.nature).flatMap((nature) => {
    const mods = natureMods(nature);
    const possible = base.map((_, i) => Array.from({ length: 32 }, (_, iv) => iv).filter((iv) => seen.every((o) => stat(i, iv, o.level, o.evs?.[i] ?? 0, mods) === o.stats[i])));
    if (possible.some((set) => !set.length)) return [];
    const kept = possible.map(() => new Set<number>());
    for (const maximum of top < 0 ? [31] : possible[top].filter((iv) => iv % 5 === trait % 5)) {
      for (let odd = 0; odd < 64; odd += 1) {
        if (power < 0 ? odd !== 0 : Math.floor((odd * 15) / 63) !== power) continue;
        const fit = possible.map((set, i) => set.filter((iv) => (i === top ? iv === maximum : iv <= maximum) && (power < 0 || ((odd >> POWER_BIT[i]) & 1) === (iv & 1))));
        if (fit.every((set) => set.length)) fit.forEach((set, i) => set.forEach((iv) => kept[i].add(iv)));
      }
    }
    const values = kept.map((set) => [...set].sort((a, b) => a - b));
    if (values.some((set) => !set.length)) return [];
    const ranges = values.map((set) => [set[0], set[set.length - 1]] as [number, number]);
    const nextLevels = ranges.map(([lo, hi], i) => {
      for (let level = latest.level + 1; level <= 100; level += 1) if (stat(i, lo, level, latest.evs?.[i] ?? 0, mods) !== stat(i, hi, level, latest.evs?.[i] ?? 0, mods)) return level;
      return null;
    });
    return [{ nature, ranges, values, nextLevels }];
  });
}
