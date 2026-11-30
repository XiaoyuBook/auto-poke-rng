// @vitest-environment node
import { createRequire } from 'node:module';
import { describe, expect, it } from 'vitest';
import { deriveFeature, deriveStaticReadiness, outcomeSteps, outcomeText, willRun } from '../src/staticFeatures';

const require = createRequire(import.meta.url);
const { defaults } = require('../electron/automation-store.cjs');
const { projectStaticConfig } = require('../electron/automation-config.cjs');

type Mutate = (config: any) => void;
const cases: [string, Mutate][] = [
  ['nothing added', () => {}],
  ['escape added without a script', c => { c.features.escape.added = true; }],
  ['escape added with a script', c => { c.features.escape.added = true; c.scripts.escape = '珍钻复刻/逃跑/逃跑.txt'; }],
  ['escape script kept while the feature is off', c => { c.scripts.escape = '珍钻复刻/逃跑/逃跑.txt'; }],
  ['reverse added with a script', c => { c.features.reverse.added = true; c.scripts.reverse = '珍钻复刻/反查/反查.txt'; }],
  ['exit added without a script', c => { c.features.exit.added = true; c.parameters.exit_blink_name = '过场'; }],
  ['exit added with a script', c => { c.features.exit.added = true; c.scripts.exit = '珍钻复刻/过场/过场.txt'; }],
  ['sync added with a fixed lead', c => { c.features.sync.added = true; c.parameters.lead = 3; }],
  ['sync added without a lead', c => { c.features.sync.added = true; }],
  ['starter automation with optional features', c => { c.parameters.target = 'Piplup'; c.parameters.starter_automation = true; for (const key of ['escape', 'exit', 'sync']) c.features[key].added = true; c.scripts.escape = 'x.txt'; c.parameters.lead = 3; }],
  ['starter switch on a non-starter target', c => { c.parameters.target = 'Giratina'; c.parameters.starter_automation = true; c.features.escape.added = true; c.scripts.escape = 'x.txt'; }],
];

describe('the UI answer to "will this run" matches the runtime projection', () => {
  it.each(cases)('%s', (_label, mutate) => {
    const config = structuredClone(defaults().static);
    mutate(config);
    const runtime = projectStaticConfig(config);
    expect(willRun(deriveFeature('escape', config))).toBe(runtime.parameters.escape_continue);
    expect(willRun(deriveFeature('reverse', config))).toBe(runtime.parameters.auto_reverse);
    expect(willRun(deriveFeature('exit', config))).toBe(!!runtime.scripts.exit);
    expect(willRun(deriveFeature('sync', config))).toBe(runtime.parameters.sync_mode > 0 || runtime.parameters.lead !== 255);
  });
});

describe('optional feature states', () => {
  it('separates selected-but-missing from active and keeps the script when switched off', () => {
    const config = structuredClone(defaults().static);
    config.features.escape.added = true;
    expect(deriveFeature('escape', config)).toMatchObject({ state: 'missing', missing: '缺少逃跑脚本' });
    expect(outcomeSteps(config)[0]).toEqual({ label: '仍有更晚候选时逃跑续搜', skipped: '缺少逃跑脚本' });
    expect(outcomeText(config)).toBe('结束运行');
    config.scripts.escape = '珍钻复刻/逃跑/逃跑.txt';
    expect(deriveFeature('escape', config).state).toBe('active');
    expect(outcomeText(config)).toBe('仍有更晚候选时逃跑续搜 → 结束运行');
    config.features.escape.added = false;
    expect(deriveFeature('escape', config)).toMatchObject({ state: 'off', retained: '逃跑/逃跑.txt' });
  });
  it('marks starter-only incompatibilities and the built-in reverse', () => {
    const config = structuredClone(defaults().static);
    config.parameters.target = 'Turtwig'; config.parameters.starter_automation = true;
    expect(deriveFeature('escape', config).state).toBe('unavailable');
    expect(deriveFeature('reverse', config).state).toBe('builtin');
  });
  it('blocks saving a dynamic sync without a nature and lists missing scripts offline', () => {
    const config = structuredClone(defaults().static);
    config.features.sync.added = true; config.parameters.sync_mode = 2;
    expect(deriveFeature('sync', config)).toMatchObject({ state: 'missing', blocking: true });
    const items = deriveStaticReadiness({ config, video: { status: 'idle' }, controller: { status: 'idle' }, blink: { name: '默认', eye: '', roi: null, sourceWidth: 0, sourceHeight: 0 }, blinkMissing: false, profileValid: true, targetVersionOk: true, dirty: false });
    expect(items.find(item => item.id === 'scripts')?.detail).toBe('缺少测种脚本、过帧脚本、撞帧脚本');
    expect(items.find(item => item.id === 'feature-sync')?.tone).toBe('error');
    expect(items.filter(item => item.tone === 'error').map(item => item.id)).toEqual(['video', 'controller', 'blink', 'scripts', 'feature-sync']);
  });
});
