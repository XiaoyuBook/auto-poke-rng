import { describe, expect, it } from 'vitest';
import type { FrlgPackageInfo, FrlgPlan } from '../contract/types';
import frlgData from '../../../crates/frlg_rng/src/data.rs?raw';
import { frlgNatureZh, runBlocker, runChecks, type RunCheckInput } from './Frlg';

const plan = {
  planId: 1,
  initial_seed: { seed: '7422', advances: 25296, total_time: '00:10' },
  runSupport: { canRun: true, reason: null, captureOptions: true, itemRngMode: false },
  route_support: { level: 'full', summary: '支持自动运行', can_start: true },
} as unknown as FrlgPlan;
const pkg: FrlgPackageInfo = { dir: 'pkg', formal: true, timeline: false, libraries: 31, labels: 10, problem: null, version: '0.0.4' };
const ready: RunCheckInput = {
  plan, pkg, entry: 'formal', eligibilityKey: 'k', eligibilitySeq: 1, eligibility: { seq: 1, key: 'k', reason: null }, devicesReady: true, running: false,
};

describe('火红叶绿启动检查清单', () => {
  it('就绪时五项全部满足，按钮不阻塞', () => {
    const checks = runChecks(ready);
    expect(checks.map((check) => check.id)).toEqual(['plan', 'package', 'eligibility', 'devices', 'slot']);
    expect(checks.every((check) => check.status === 'ok')).toBe(true);
    expect(checks[0].detail).toBe('Seed 7422 · 第 25296 帧');
    expect(runBlocker(ready)).toBe('');
  });

  it('前面的项未满足时资格检查显示为待检查，不算缺项；缺项数与按钮原因一致（R.3）', () => {
    const input: RunCheckInput = { ...ready, plan: null, pkg: null, eligibilityKey: '', eligibility: null, devicesReady: false };
    const checks = runChecks(input);
    expect(checks.find((check) => check.id === 'eligibility')?.status).toBe('idle');
    const open = checks.filter((check) => check.status === 'missing' || check.status === 'pending');
    expect(open.map((check) => check.id)).toEqual(['plan', 'package', 'devices']);
    expect(runBlocker(input)).toBe(open[0].detail);
  });

  it('性质：任意组合下按钮的阻塞原因都是清单中第一项缺项或等待项，没有时为空', () => {
    const plans = [null, plan, { ...plan, runSupport: { ...plan.runSupport, canRun: false, reason: '日版只能搜索' } } as FrlgPlan];
    const pkgs: Array<FrlgPackageInfo | null> = [null, pkg, { ...pkg, problem: '缺少 lib' }];
    const eligibilities = [null, { seq: 1, key: 'k', reason: null }, { seq: 1, key: 'k', reason: '目标帧低于 100' }, { seq: 0, key: 'k', reason: null }];
    for (const p of plans) for (const k of pkgs) for (const entry of ['formal', 'timeline'] as const) for (const e of eligibilities)
      for (const devicesReady of [true, false]) for (const running of [true, false]) for (const key of ['', 'k']) {
        const input: RunCheckInput = { plan: p, pkg: k, entry, eligibilityKey: key, eligibilitySeq: 1, eligibility: e, devicesReady, running };
        const first = runChecks(input).find((check) => check.status === 'missing' || check.status === 'pending');
        expect(runBlocker(input)).toBe(first?.detail ?? '');
      }
  });

  it('脚本包缺少所选入口时在脚本包一项说明', () => {
    const checks = runChecks({ ...ready, entry: 'timeline' });
    expect(checks[1]).toMatchObject({ status: 'missing', detail: '脚本包缺少时间轴版入口' });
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
