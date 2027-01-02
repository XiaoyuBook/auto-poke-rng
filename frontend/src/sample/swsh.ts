/**
 * 剑盾搜索的样例后端。选项目录是从正式版截取的几个区域，关菜单消耗照内核的公式推算；
 * 搜索结果由 Seed 和推进数打散得到，只用来演示界面，不是游戏里的真实结果。
 */
import type { BackendEvent, Commands, SwshForm, SwshMenuCloseRequest, SwshOptions, SwshRow, SwshSearchRequest, SwshSettings } from '../contract/types';
import { copyText, downloadText } from '../lib/format';
import { normalizeSwshSaves, swshSavesError } from '../lib/swsh-saves';
import { draftOf, markPossible, problemsOf, seedProblem } from '../lib/swsh-search';
import catalog from './swsh-options.json';

export const SAMPLE_SWSH_OPTIONS = catalog as unknown as SwshOptions;
const { limits } = SAMPLE_SWSH_OPTIONS;
/** 每批推算的帧数，与定点数据样例一样分批上报，才看得到进度和取消。 */
const STEP = 40_000;

const coded = (code: string, message: string) => Object.assign(new Error(message), { code });

// ───────── 关菜单 ─────────
const U64 = 0xffff_ffff_ffff_ffffn;
const rotl = (x: bigint, k: bigint) => ((x << k) | (x >> (64n - k))) & U64;
/** 剑盾用的 xoroshiro128+，与 `crates/swsh_rng` 的 `prng` 一致。 */
class Xoroshiro {
  constructor(private a: bigint, private b: bigint) {}
  /** 取 `times` 次小于 `bound` 的数，返回一共推进了多少次：取到范围外的会重抽。 */
  skip(bound: bigint, times: number) {
    const mask = (1n << BigInt((bound - 1n).toString(2).length)) - 1n;
    let used = 0;
    for (let i = 0; i < times; i += 1) {
      let value: bigint;
      do {
        value = (this.a + this.b) & mask;
        const mixed = this.a ^ this.b;
        this.a = (rotl(this.a, 24n) ^ mixed ^ (mixed << 16n)) & U64;
        this.b = rotl(mixed, 37n);
        used += 1;
      } while (value >= bound);
    }
    return used;
  }
}
/** 公式与 `swsh_rng::menu_close` 相同：每个 NPC 一次，没推方向时主角另有一到两次。 */
export function sampleMenuClose({ seed0, seed1, weather, holding, npcs, closes, observed }: SwshMenuCloseRequest) {
  const problem = seedProblem({ seed0: seed0.toUpperCase(), seed1: seed1.toUpperCase() });
  if (problem) throw coded('INVALID_SEARCH', problem);
  const start = () => new Xoroshiro(BigInt(`0x${seed0}`), BigInt(`0x${seed1}`));
  const close = (rng: Xoroshiro, count: number) => rng.skip(91n, count)
    + (holding ? 0 : (['Normal Weather', 'Overcast', 'Heavy Fog'].includes(weather) ? rng.skip(0xffff_ffffn, 1) : 0) + rng.skip(61n, 1));
  const line = start();
  return {
    consumed: Array.from({ length: closes }, () => close(line, npcs)),
    candidates: observed === null ? null : Array.from({ length: limits.npcs + 1 }, (_, count) => count).filter((count) => close(start(), count) === observed),
  };
}

// ───────── 搜索 ─────────
/** 把几个数打散成 32 位。 */
function mix(...words: number[]) {
  let h = 0x9e3779b9;
  for (const word of words) { h = Math.imul(h ^ word, 0x85ebca6b); h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35); h ^= h >>> 16; }
  return h >>> 0;
}
const hex8 = (n: number) => n.toString(16).toUpperCase().padStart(8, '0');
const ABILITIES = ['威吓', '同步', '静电', '复眼', '叶绿素', '穿透'], ITEMS = ['橙橙果', '文柚果', '金属膜', '奇异熏香'], MOVES = ['龙之舞', '同步干扰', '偷懒'];

/** 一次搜索里只和请求有关的部分先算好，逐帧时只打散随机数。 */
function sampler(request: SwshSearchRequest) {
  const { kind, filter: f } = request, options = SAMPLE_SWSH_OPTIONS;
  const table = options.areas[request.profile.version][kind].find((area) => area.key === request.area)!.tables.find((entry) => entry.weather === request.weather)!;
  const marks = options.marks.filter((mark) => markPossible(request, mark.key));
  const seed = [0, 8].flatMap((at) => [request.seed0, request.seed1].map((word) => parseInt(word.slice(at, at + 8), 16)));
  const aura = kind === 'symbol' || kind === 'fishing';
  return (adv: number): SwshRow | null => {
    const roll = (salt: number, n: number) => mix(...seed, adv, salt) % n;
    const species = kind === 'static' ? request.species! : table.species[roll(1, table.species.length)];
    if (request.species && species !== request.species) return null;
    const sh = table.shinyLocked.includes(species) ? 1 : roll(2, 2000), shiny = sh === 0 ? 'square' : sh > 1 && sh < 12 ? 'star' : 'none';
    if (f.shiny.length && !f.shiny.includes(shiny)) return null;
    const ivs = [3, 4, 5, 6, 7, 8].map((salt) => roll(salt, 32));
    if (ivs.some((v, i) => (f.ivOr[i] ? v !== f.ivMin[i] && v !== f.ivMax[i] : v < f.ivMin[i] || v > f.ivMax[i]))) return null;
    const nature = options.natures[roll(9, 25)];
    if (f.nature && nature.key !== f.nature) return null;
    const brilliant = aura ? roll(10, 30) === 0 : null;
    if (f.brilliant !== null && brilliant !== f.brilliant) return null;
    const height = roll(11, 256), band = options.heights.find((item) => height >= item.min && height <= item.max)!;
    if (f.heights.length && !f.heights.includes(band.key)) return null;
    const mark = roll(12, 15) === 0 ? marks[roll(13, marks.length)] : undefined;
    if (f.marks.length && !f.marks.includes(mark?.key ?? 'none')) return null;
    const step = kind === 'hidden' ? 1 + roll(14, 5) : null;
    if (f.maxStep && step! > f.maxStep) return null;
    const ec = mix(...seed, adv, 15);
    if (f.rareEc && ec % 100) return null;
    const entry = options.species.find((item) => item.key === species)!;
    return {
      adv, motion: roll(16, 2) ? 'physical' : 'special', step, species, speciesName: entry.name, level: 36 + roll(17, 25), shiny,
      gender: request.lead === 'Cute Charm' && roll(18, 3) ? 'opposite' : roll(19, 2) ? 'male' : 'female', natureName: request.lead === 'Synchronize' ? null : nature.name,
      ability: roll(20, 2) as 0 | 1, abilityName: ABILITIES[roll(21, ABILITIES.length)], itemName: kind !== 'static' && roll(22, 20) === 0 ? ITEMS[roll(23, ITEMS.length)] : null,
      ec: hex8(ec), pid: hex8(mix(...seed, adv, 24)), ivs, height, markName: mark?.name ?? null, brilliant,
      eggMoveName: brilliant ? MOVES[roll(25, MOVES.length)] : null, consumed: request.menuClose ? request.menuClose.npcs + (request.menuClose.holding ? 0 : 2) : 0,
      seed0: hex8(mix(...seed, adv, 26)) + hex8(mix(...seed, adv, 27)), seed1: hex8(mix(...seed, adv, 28)) + hex8(mix(...seed, adv, 29)),
    };
  };
}

const HEADERS = ['推进数', '宝可梦', '等级', '闪光', '性格', 'HP', '攻击', '防御', '特攻', '特防', '速度', '特性', '体型', '证章', 'PID', 'EC', 'Seed 0', 'Seed 1'];
const SHINY = { none: '', star: '星闪', square: '方闪' };
const fields = (row: SwshRow) => [row.adv, row.speciesName, row.level, SHINY[row.shiny], row.natureName ?? '与队首相同', ...row.ivs, row.abilityName, row.height, row.markName ?? '', row.pid, row.ec, row.seed0, row.seed1];

interface Job { id: string; rows: SwshRow[]; scanned: number; range: number; done: boolean }
type Name = Extract<keyof Commands, `swsh.${string}`>;

export class SampleSwsh {
  private settings: SwshSettings = {};
  private job: Job | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private count = 0;
  constructor(private emit: (event: BackendEvent) => void) {}

  dispose() { clearTimeout(this.timer); }

  async request(command: Name, payload: Record<string, any>): Promise<unknown> {
    switch (command) {
      case 'swsh.options': return structuredClone(SAMPLE_SWSH_OPTIONS);
      case 'swsh.settings': return structuredClone(this.settings);
      case 'swsh.saveSettings': return this.save(payload.settings);
      case 'swsh.menuClose': return sampleMenuClose(payload as SwshMenuCloseRequest);
      case 'swsh.search': return { jobId: this.search(payload.request) };
      case 'swsh.cancelSearch':
        if (this.job?.id === payload.jobId) this.finish(true);
        return null;
      case 'swsh.page': {
        const job = this.find(payload.jobId);
        return { jobId: job.id, offset: payload.offset, scanned: job.scanned, total: job.rows.length, rows: job.rows.slice(payload.offset, payload.offset + payload.limit) };
      }
      case 'swsh.copy': {
        const rows = this.find(payload.jobId).rows.filter((row) => payload.adv === undefined || row.adv === payload.adv);
        await copyText([HEADERS, ...rows.map(fields)].map((line) => line.join('\t')).join('\n'));
        return { rows: rows.length };
      }
      case 'swsh.export': {
        const { rows } = this.find(payload.jobId), path = `剑盾搜索结果.${payload.format}`, sep = payload.format === 'csv' ? ',' : '\t';
        downloadText(path, [HEADERS, ...rows.map(fields)].map((line) => line.join(sep)).join('\r\n'));
        return { path, rows: rows.length };
      }
    }
  }

  /** 与桌面一致：整体校验通过才替换，失败时整次不写。 */
  private save({ saves, search, anchor }: SwshSettings) {
    const problem = (saves && swshSavesError(saves)) || (search && formProblem(search)) || (anchor && (anchor.confirmed ? '手动填写的 Seed 不能标为已确认' : seedProblem(anchor)));
    if (problem) throw coded('INVALID_PAYLOAD', `设置无效：${problem}`);
    this.settings = structuredClone({ ...this.settings, ...(saves && { saves: normalizeSwshSaves(saves) }), ...(search && { search }), ...(anchor && { anchor }) });
    return null;
  }

  private find(id: string) {
    if (this.job?.id !== id) throw coded('SEARCH_EXPIRED', '搜索结果已失效，请重新搜索');
    return this.job;
  }

  private search(request: SwshSearchRequest) {
    const problem = seedProblem(request) || Object.values(problemsOf(SAMPLE_SWSH_OPTIONS, request.profile.version, { ...draftOf({}).form, ...request, menuClose: !!request.menuClose, rain: !!request.rain, fly: !!request.fly }))[0];
    if (problem) throw coded('INVALID_SEARCH', problem);
    if (this.job && !this.job.done) this.finish(true);
    const job: Job = this.job = { id: `swsh-${++this.count}`, rows: [], scanned: 0, range: request.count, done: false }, frame = sampler(request);
    const scan = () => {
      const to = Math.min(job.range, job.scanned + STEP);
      for (; job.scanned < to && job.rows.length <= limits.results; job.scanned += 1) {
        const row = frame(request.start + job.scanned);
        if (row) job.rows.push(row);
      }
      if (job.scanned >= job.range || job.rows.length > limits.results) { this.finish(false); return; }
      this.emit({ type: 'swsh.search.progress', jobId: job.id, scanned: job.scanned, range: job.range, done: false });
      this.timer = setTimeout(scan, 16);
    };
    this.timer = setTimeout(scan, 60);
    return job.id;
  }

  /** SPEC-SWSH：最多列 10 万条，多出来的截掉并标明。取消时保留已经得到的。 */
  private finish(cancelled: boolean) {
    const job = this.job!;
    clearTimeout(this.timer);
    if (job.done) return;
    job.done = true;
    const truncated = job.rows.length > limits.results;
    if (truncated) job.rows.length = limits.results;
    this.emit({ type: 'swsh.search.progress', jobId: job.id, scanned: job.scanned, range: job.range, done: true, matched: job.rows.length, truncated, cancelled });
  }
}

const formProblem = (form: SwshForm) => (form.start > limits.advances || form.count < 1 || form.count > limits.advances ? '搜索范围超出上限' : '');
