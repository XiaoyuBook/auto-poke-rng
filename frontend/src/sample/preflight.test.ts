import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { BackendEvent, PreflightResult } from '../contract/types';
import * as format from '../lib/format';
import { OCR_METHOD } from '../lib/labels';
import { missingRequired } from '../store';
import { SampleBackend } from './backend';

beforeEach(() => {
  // 测试环境没有样例帧，走图片加载失败的就绪路径，配置和标签列表仍可正常读取。
  vi.stubGlobal('Image', class {
    onerror?: () => void;
    set src(_url: string) { this.onerror?.(); }
  });
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const rows = (result: PreflightResult) => Array.isArray(result) ? result : result.items;

it('SPEC-15：重连清理样例单槽，旧来源迟到释放不影响新抓拍和静帧重拍', async () => {
  const backend = new SampleBackend();
  const old = await backend.request('devices.captureSnapshot', { sourceId: 'sample-0' });
  await backend.request('devices.reconnectVideo', {});
  expect(backend['snapshot']).toBeUndefined();
  await vi.advanceTimersToNextTimerAsync();
  await expect(backend.request('devices.captureSnapshot', { sourceId: old.sourceId })).rejects.toThrow('FRAME_EXPIRED');
  const fresh = await backend.request('devices.captureSnapshot', {});
  expect(fresh.sourceId).not.toBe(old.sourceId);
  await backend.request('devices.releaseSnapshot', { sourceId: old.sourceId!, frameId: old.frameId });
  expect(backend['snapshot']).toEqual(fresh);
  await backend.request('devices.releaseSnapshot', { sourceId: fresh.sourceId!, frameId: String(fresh.frameId) });
  expect(backend['snapshot']).toBeUndefined();
  expect(await backend.request('devices.captureSnapshot', {})).toMatchObject({ sourceId: fresh.sourceId, frameId: fresh.frameId });
  await backend.request('devices.disconnectVideo', {});
  expect(backend['snapshot']).toBeUndefined();
  await expect(backend.request('devices.captureSnapshot', {})).rejects.toThrow('FRAME_EXPIRED');
});

// SPEC-02/05/09/19/32：版本、同步、过场等待与判闪准入交给桌面检查，样例仍能演示选择和补齐。
it('样例仅提示版本独占和同步限制，缺过场配置仍能补齐', async () => {
  const backend = new SampleBackend();
  const saved = await backend.request('hunt.getConfig', {});
  const config = { ...saved, target: { species: 483, groups: [{}, { natures: ['未知'] }] }, profile: { version: 'SP' as const, tid: 1, sid: 2 },
    syncMode: 'sync' as const, escapeContinue: true, shinyThresholdSec: 0, transitionReserve: 1,
    scripts: { ...saved.scripts, advance: null, shiny: '达克莱伊.txt', transition: '达克莱伊过场.txt' } };
  const items = rows(await backend.request('hunt.preflight', { config }));
  expect(missingRequired(items)).toEqual([]);
  expect(items).toContainEqual(expect.objectContaining({ status: 'warn', why: '样例仅演示操作，实际检查以桌面端为准' }));
  const missing = rows(await backend.request('hunt.preflight', { config: { ...config, transitionConfigId: undefined } }));
  expect(missingRequired(missing)).toMatchObject([{ id: 'transitionConfig', why: '尚无眼睛模板，或当前画面不可用' }]);
});

// SPEC-38：定点与过场没有眼睛模板时由程序自动寻找，只提醒。自动 TID 仍须先有模板。
it('没有眼睛模板时定点可以启动，自动 TID 仍要求补齐', async () => {
  const backend = new SampleBackend();
  backend.seedConfigs.forEach((config) => { config.hasTemplate = false; });
  const saved = await backend.request('hunt.getConfig', {});
  const config = { ...saved, transitionReserve: 1, transitionConfigId: 'config_transition.json',
    scripts: { ...saved.scripts, transition: '达克莱伊过场.txt' } };
  const items = rows(await backend.request('hunt.preflight', { config }));
  for (const id of ['seedConfig', 'transitionConfig'])
    expect(items).toContainEqual(expect.objectContaining({ id, required: false, status: 'warn', why: '尚无眼睛模板，测种前将自动放大画面寻找眼睛' }));
  const tid = rows(await backend.request('tid.preflight', { config: await backend.request('tid.getConfig', {}) }));
  expect(missingRequired(tid)).toContainEqual(expect.objectContaining({ id: 'seedConfig', status: 'missing' }));
});

// SPEC-08/09/26：样例只回显显式修改的 Delay，普通与托管的同物种策略、其他物种及校准阈值各自保存。
it('整份草稿、单项 Delay 和校准分别保存，重开保留未编辑的策略', async () => {
  const backend = new SampleBackend();
  const saved = await backend.request('hunt.getConfig', {});
  const config = { ...saved, starterAuto: true, target: { species: 387, groups: [{}] } };
  const delayUpdates = [
    { species: 387, starter: false, delay: { ...saved.delay, base: 57 } },
    { species: 387, starter: true, delay: { ...saved.delay, base: 74 } },
    { species: 390, starter: true, delay: { ...saved.delay, base: 78 } },
  ];
  const full = await backend.request('hunt.saveConfig', { config, delayUpdates });
  expect(full.delaysBySpecies?.[387]).toMatchObject({ base: 57, nextEstimate: 57 });
  expect(full.starterDelaysBySpecies?.[387]).toMatchObject({ base: 74, nextEstimate: 74 });
  expect(full.starterDelaysBySpecies?.[390]).toMatchObject({ base: 78, nextEstimate: 78 });
  const delay = { ...saved.delay, base: 71, nextEstimate: 71 };
  const next = await backend.request('hunt.saveConfig', { delayUpdate: { species: 387, starter: true, delay } });
  expect(next).toEqual({ ...full, starterDelaysBySpecies: { ...full.starterDelaysBySpecies, 387: delay } });
  const calibrated = await backend.request('hunt.saveConfig', { calibrationThresholdSec: 6.25 });
  expect(calibrated).toEqual({ ...next, starterShinyThresholdSec: 6.25 });
  expect(await backend.request('hunt.getConfig', {})).toEqual(calibrated);
});

// SPEC-30：文字标签只回放固定结果，换期望文字仍使用同一条读数。过期画面和失效草稿不可用于新操作。
it('文字标签的固定回执与期望文字无关，保留帧和模板草稿身份检查', async () => {
  const backend = new SampleBackend();
  const { frameId, sourceId } = await backend.request('devices.captureSnapshot', {});
  const rect = { x: 10, y: 10, w: 100, h: 50 };
  const label = { name: '对白', method: OCR_METHOD, text: '野生的阿尔宙斯出现了！', range: rect, target: rect };
  const test = (text: string) => backend.request('labels.test', { label: { ...label, text }, frameId, sourceId });
  const reading = await test(label.text);
  expect(reading).toMatchObject({ text: expect.any(String), score: expect.any(Number) });
  expect(await test('宝可梦')).toEqual(reading);
  await expect(backend.request('labels.test', { label, frameId, sourceId: '过期' })).rejects.toThrow('FRAME_EXPIRED');
  await expect(backend.request('labels.test', { label, frameId: 2, sourceId })).rejects.toThrow('FRAME_EXPIRED');
  const before = await backend.request('labels.list', {});
  await expect(backend.request('labels.save', { label, mode: 'create', templateDraftId: '过期' })).rejects.toThrow('所截模板已失效');
  expect(await backend.request('labels.list', {})).toEqual(before);
});

// SPEC-21：固定样例保留表格操作。按完整结果排序、跨页定位，复制单行后仍能导出整张表。
it('独立表按总和跨页定位，复制与导出使用同一份查询结果', async () => {
  const backend = new SampleBackend();
  const copy = vi.spyOn(format, 'copyText').mockResolvedValue(true);
  const download = vi.spyOn(format, 'downloadText').mockImplementation(() => {});
  const { jobId } = await backend.request('static.generate', { query: {
    species: 493, seed0: '1', seed1: '2', initialAdv: 0, extraAdv: 511, offset: 0, lead: 'none', filter: {},
  } });
  const query = { jobId, limit: 200, sort: { key: 'ivsum', dir: -1 } } as const;
  const last = await backend.request('static.page', { ...query, offset: 400 });
  expect(last.total).toBe(512);
  expect(last.rows).toHaveLength(112);
  const row = last.rows.at(-1)!;
  const first = await backend.request('static.page', { ...query, offset: 0, findPrefix: row.ec });
  // 相邻帧共用抽样序列，某一帧的 EC 也会是前面某帧的 PID，查找落在排序后最先符合的一行。
  const all = [first, await backend.request('static.page', { ...query, offset: 200 }), last].flatMap((page) => page.rows);
  expect(all).toHaveLength(last.total);
  expect(first.foundIndex).toBe(all.findIndex((item) => [String(item.adv), item.pid, item.ec].some((value) => value.startsWith(row.ec))));
  const sum = (values: number[]) => values.reduce((a, b) => a + b);
  expect(sum(first.rows[0].ivs)).toBeGreaterThan(sum(row.ivs));
  expect(await backend.request('static.copy', { jobId, adv: row.adv })).toEqual({ rows: 1 });
  expect(copy.mock.calls[0][0].split('\t')[0]).toBe(String(row.adv));
  await expect(backend.request('static.export', { jobId, format: 'csv' })).resolves.toMatchObject({ rows: last.total });
  const lines = download.mock.calls[0][1].split(/\r?\n/);
  expect(lines).toHaveLength(last.total + 1);
  expect(lines.some((line) => line.includes(row.ec))).toBe(true);
});

// 最小反例（P2 #2）：同一毫秒内连续或跨实例发起多次 static.generate / tid.table.generate，
// 编号必须严格唯一，且各自结果与 progress 互不覆盖。
it('同毫秒连续发起多次定点查询与 ID 表生成时编号严格唯一且互不覆盖', async () => {
  vi.setSystemTime(1_700_000_000_000);
  const a = new SampleBackend();
  const b = new SampleBackend();
  const events: BackendEvent[] = [];
  a.subscribe((event) => { if (event.type === 'static.progress') events.push(event); });

  const base = { seed0: '1', seed1: '2', initialAdv: 0, extraAdv: 15, offset: 0, lead: 'none' as const, filter: {} };
  const generated: Array<{ jobId: string; version: 'BD' | 'SP'; tid: number }> = [];
  for (let i = 0; i < 6; i += 1) {
    const version = i % 2 === 0 ? 'BD' as const : 'SP' as const;
    const tid = 1000 + i;
    const { jobId } = await a.request('static.generate', {
      query: { ...base, species: version === 'BD' ? 483 : 484, profile: { version, tid, sid: 2000 + i } },
    });
    generated.push({ jobId, version, tid });
  }
  const crossInstance = await b.request('static.generate', { query: { ...base, species: 493 } });
  const allStaticIds = [...generated.map((item) => item.jobId), crossInstance.jobId];
  expect(new Set(allStaticIds).size).toBe(allStaticIds.length);

  // 同毫秒连续生成多张 ID 表亦须编号严格唯一。
  const tableIds = await Promise.all(
    Array.from({ length: 4 }, (_, i) => a.request('tid.table.generate', { seed0: '1', seed1: '2', range: 10 + i, targets: [123] })),
  );
  expect(new Set(tableIds.map((item) => item.tableId)).size).toBe(tableIds.length);

  // 逐一读取每个 jobId 的分页结果，确认各自 appliedProfile 未被同毫秒的后续作业覆盖。
  for (const { jobId, version, tid } of generated) {
    const page = await a.request('static.page', { jobId, offset: 0, limit: 20 });
    expect(page.jobId).toBe(jobId);
    expect(page.appliedProfile).toMatchObject({ version, tid });
  }
  const progressIds = events.map((event) => (event as Extract<BackendEvent, { type: 'static.progress' }>).jobId);
  expect(new Set(progressIds).size).toBe(generated.length);
});

// SPEC-05/09/22/31：正文仅供编辑。各场景只回显本次选择和修订，预检不能保存草稿或启动任务。
it.each(['setup', 'fresh', 'capture', 'waiting', 'shiny', 'ocr', 'guard', 'starter', 'starterUnknown', 'tid', 'tidDone'] as const)(
  '%s 预检关联本次请求，脚本内容不改变回执', async (scene) => {
    const backend = new SampleBackend();
    backend.boot(scene);
    const hunt = await backend.request('hunt.getConfig', {});
    const tid = await backend.request('tid.getConfig', {});
    const path = '我的/编辑中.txt';
    const config = { ...hunt, scripts: { ...hunt.scripts, shiny: path, advance: path } };
    const delayUpdates = [{ species: hunt.target.species, starter: hunt.starterAuto, delay: { ...hunt.delay, base: 100 } }];
    const tidDraft = { ...tid, targets: [42], scripts: { seed: path, naming: path } };
    const events: BackendEvent[] = [];
    backend.subscribe((event) => events.push(event));
    let first: PreflightResult[] | undefined;
    for (const [configRevision, text] of ['', '_目标帧数 = ++1\n_闪帧 = 1 + 1', '_目标帧数 = 10\n_闪帧 = 60'].entries()) {
      await backend.request('scripts.save', { path, text });
      expect(await backend.request('scripts.read', { path })).toEqual({ text });
      expect(await backend.request('scripts.list', {})).toContainEqual(expect.objectContaining({ path }));
      events.length = 0;
      const meta = { configRevision, requestId: `${scene}-${configRevision}`, deviceGeneration: { video: 2, controller: 3 } };
      const checks = [
        await backend.request('hunt.preflight', { ...meta, config, delayUpdates }),
        await backend.request('tid.preflight', { ...meta, config: tidDraft }),
      ];
      for (const check of checks) {
        expect(check).toMatchObject(meta);
        expect(missingRequired(rows(check)).map((item) => item.id)).toEqual(scene === 'fresh' ? ['video', 'easycon'] : []);
        expect(rows(check)).toContainEqual(expect.objectContaining({
          required: false, status: 'warn', why: '样例仅演示操作，实际检查以桌面端为准',
        }));
        // 与网关的回执同构：已就绪的只写「已就绪」，当前取值由页面补上；未就绪的必有原因，可就地处理的才带补齐入口。
        for (const item of rows(check)) {
          expect(item, item.id).not.toHaveProperty('detail');
          if (item.status === 'ok') expect(item, item.id).toMatchObject({ why: '已就绪' });
          else expect(item.why, item.id).not.toMatch(/^$|已就绪$/);
          if (item.status === 'ok') expect(item, item.id).not.toHaveProperty('fix');
          expect(item.status, item.id).toBe(item.status === 'ok' ? 'ok' : item.required ? 'missing' : 'warn');
        }
      }
      expect(events).toEqual([
        { type: 'preflight', task: 'hunt', ...meta, items: rows(checks[0]) },
        { type: 'preflight', task: 'tid', ...meta, items: rows(checks[1]) },
      ]);
      first ??= checks;
      expect(checks.map(rows)).toEqual(first.map(rows));
      expect(await backend.request('hunt.getConfig', {})).toEqual(hunt);
      expect(await backend.request('tid.getConfig', {})).toEqual(tid);
    }
    backend.dispose();
  },
);

// 制作视频时画面与玩家的软件一致：不列样例说明，也没有样例自己写的开场日志，其余检查项不变。
it.each(['setup', 'waiting', 'tid'] as const)('%s 制作视频时不出现样例字样', async (scene) => {
  const [plain, filmed] = [new SampleBackend(), new SampleBackend()];
  filmed.filming = true;
  const read = async (backend: SampleBackend) => {
    const logs: string[] = [];
    backend.subscribe((event) => { if (event.type === 'log') logs.push(event.entry.text); });
    backend.boot(scene);
    const checks = [
      ...rows(await backend.request('hunt.preflight', { config: await backend.request('hunt.getConfig', {}) })),
      ...rows(await backend.request('tid.preflight', { config: await backend.request('tid.getConfig', {}) })),
    ];
    return { logs, checks };
  };
  const [a, b] = [await read(plain), await read(filmed)];
  expect(a.logs.some((text) => text.includes('样例'))).toBe(true);
  expect(b.logs.filter((text) => text.includes('样例'))).toEqual([]);
  expect(b.checks).toEqual(a.checks.filter((item) => item.id !== 'sample'));
  for (const backend of [plain, filmed]) backend.dispose();
});

// SPEC-03/05/22：场景刷新和编辑页请求提供相同的补齐动作。连接后只剩未选的撞闪脚本。
it.each(['setup', 'fresh'] as const)('%s 刷新与主动预检一致，缺项可就地补齐', async (scene) => {
  const backend = new SampleBackend();
  const events: BackendEvent[] = [];
  backend.subscribe((event) => events.push(event));
  backend.boot(scene);
  const refreshed = events.filter((e) => e.type === 'preflight');
  const hunt = await backend.request('hunt.getConfig', {});
  const tid = await backend.request('tid.getConfig', {});
  const checks = rows(await backend.request('hunt.preflight', { config: hunt }));
  const tidChecks = rows(await backend.request('tid.preflight', { config: tid }));
  expect(refreshed).toEqual([{ type: 'preflight', task: 'hunt', items: checks }, { type: 'preflight', task: 'tid', items: tidChecks }]);
  const devices = scene === 'fresh' ? [{ kind: 'connectVideo' }, { kind: 'connectEasyCon' }] : [];
  expect(missingRequired(checks).map((item) => item.fix)).toEqual([...devices, { kind: 'pickScript', slot: 'shiny' }]);
  expect(missingRequired(tidChecks).map((item) => item.fix)).toEqual(devices);
  if (scene === 'fresh') {
    const { cameras, ports } = await backend.request('devices.list', {});
    await backend.request('devices.connectVideo', { device: cameras[0], api: 'auto' });
    await backend.request('devices.connectEasyCon', { port: ports[0] });
    await vi.runAllTimersAsync();
  }
  const connected = rows(await backend.request('hunt.preflight', { config: hunt }));
  expect(missingRequired(connected).map((item) => item.id)).toEqual(['shiny']);
  const empty = rows(await backend.request('tid.preflight', { config: { ...tid, targets: [], scripts: { ...tid.scripts, naming: null } } }));
  expect(missingRequired(empty).map((item) => item.fix)).toEqual([{ kind: 'addTarget' }, { kind: 'pickScript', slot: 'tidNaming' }]);
});

// SPEC-9C/LOCK：缺项和任务占用都不能让定点草稿或 Delay 覆盖已保存的配置。
it.each(['hunt', 'starter', 'tid'] as const)('%s 补齐后可启动和停止，拒绝第二次启动后仍可编辑', async (kind) => {
  const backend = new SampleBackend();
  const saved = await backend.request('hunt.getConfig', {});
  const tid = await backend.request('tid.getConfig', {});
  const draft = { ...saved, range: 12345 };
  const delayUpdates = [{ species: saved.target.species, starter: false, delay: { ...saved.delay, base: 72 } }];
  await expect(backend.request('hunt.start', { config: draft, delayUpdates })).rejects.toThrow('启动条件尚未齐备');
  expect(await backend.request('hunt.getConfig', {})).toEqual(saved);
  const config = kind === 'starter'
    ? { ...saved, starterAuto: true, target: { species: 387, groups: [{}] } }
    : { ...saved, scripts: { ...saved.scripts, shiny: '达克莱伊.txt' } };
  const { runId } = kind === 'tid'
    ? await backend.request('tid.start', { config: tid })
    : await backend.request('hunt.start', { config });
  const accepted = await backend.request('hunt.getConfig', {});
  await expect(backend.request('hunt.start', { config: { ...config, range: draft.range }, delayUpdates })).rejects.toThrow('已有任务');
  expect(await backend.request('hunt.getConfig', {})).toEqual(accepted);
  await vi.runAllTimersAsync();
  const rounds = () => backend.request('records.rounds', { runId });
  expect(await rounds()).toMatchObject([{ kind, outcome: 'running', frozen: { scriptWaitFrames: kind === 'hunt' ? 36 : 0 } }]);
  await backend.request('task.stop', { runId });
  await vi.runAllTimersAsync();
  expect(await rounds()).toMatchObject([{ kind, outcome: 'stopped' }]);
  if (kind === 'tid') {
    await backend.request('tid.saveConfig', { config: { ...tid, targets: [42] } });
    expect((await backend.request('tid.getConfig', {})).targets).toEqual([42]);
  } else {
    await backend.request('hunt.saveConfig', { config: { ...config, range: draft.range } });
    expect((await backend.request('hunt.getConfig', {})).range).toBe(draft.range);
  }
});

// SPEC-9C/LOOP：无效的顶层请求不得改写配置、清理记录或触发事件。
it('顶层参数无效时保留样例状态', async () => {
  const backend = new SampleBackend();
  backend.boot('guard');
  const hunt = await backend.request('hunt.getConfig', {});
  const tid = await backend.request('tid.getConfig', {});
  const rounds = await backend.request('records.rounds', {});
  const events: BackendEvent[] = [];
  backend.subscribe((event) => events.push(event));
  for (const command of ['hunt.saveConfig', 'tid.saveConfig', 'static.savePreset', 'records.clear'] as const) {
    for (const payload of [null, [], '']) {
      await expect(backend.request(command, payload as never)).rejects.toThrow('请求参数必须是对象');
    }
  }
  expect(events).toEqual([]);
  expect(await backend.request('hunt.getConfig', {})).toEqual(hunt);
  expect(await backend.request('tid.getConfig', {})).toEqual(tid);
  expect(await backend.request('records.rounds', {})).toEqual(rounds);
  expect(await backend.request('static.presets', {})).toEqual([]);
});

// SPEC-05/31：选择器读取目录中的参数，脚本编辑器可以独立读写正文。
it('保留随包脚本和选择器参数，编辑不改变列表中的固定样例', async () => {
  const backend = new SampleBackend();
  const files = await backend.request('scripts.list', {});
  for (const path of ['bdsp过帧.txt', 'bdsp过帧(优化）.txt', '神奥图鉴过帧.txt']) {
    expect((await backend.request('scripts.read', { path })).text).toContain('_目标帧数 =');
  }
  const path = '达克莱伊.txt';
  expect(files.find((file) => file.path === path)?.params).toEqual({ _闪帧: 60 });
  await backend.request('scripts.save', { path, text: '_闪帧 = 1 + 1' });
  expect(await backend.request('scripts.read', { path })).toEqual({ text: '_闪帧 = 1 + 1' });
  expect(await backend.request('scripts.list', {})).toEqual(files);
});

// SPEC-21：样例保留旧译名和编号，编辑其他方案时仍应能重开原始条件。
it('定点与独立表原样回显旧名称和显式编号', async () => {
  const backend = new SampleBackend();
  const filter = { natures: [' 胆小 '], characteristics: [' 喜欢跑步 '] };
  const byId = { characteristicIds: [15], characteristics: ['旧客户端残留'] };
  const config = { ...backend.hunt, target: { species: 493, groups: [filter, byId] } };
  await backend.request('hunt.saveConfig', { config });
  expect((await backend.request('hunt.getConfig', {})).target).toEqual(config.target);
  const preset = { name: '合法', filter: { characteristics: filter.characteristics }, groups: [byId] };
  expect(await backend.request('static.savePreset', preset)).toEqual([preset]);
});

// SPEC-21/9C：保留方案顺序，同名覆盖和删除只作用于选中项。
it('独立表方案按名称原位更新，重开与删除保留其他项', async () => {
  const backend = new SampleBackend();
  const first = { name: '名'.repeat(80), filter: {}, groups: Array.from({ length: 32 }, () => ({})) };
  const second = { name: '第二项', filter: { natures: ['胆小'] } };
  await backend.request('static.savePreset', first);
  await backend.request('static.savePreset', second);
  const edited = { ...first, filter: { natures: ['固执'] } };
  expect(await backend.request('static.savePreset', { ...edited, name: ` ${first.name} ` })).toEqual([edited, second]);
  expect(await backend.request('static.presets', {})).toEqual([edited, second]);
  expect(await backend.request('static.deletePreset', { name: first.name })).toEqual([second]);
  expect(await backend.request('static.presets', {})).toEqual([second]);
});

// SPEC-21：旧档案的逐组目标回显为一张目标卡，已有新卡时优先读新卡，清空条件组仍提示补齐。
it.each(['legacy', 'mixed'] as const)('%s 目标列表可重开，空条件草稿不覆盖原目标', async (variant) => {
  const backend = new SampleBackend();
  const { target, ...other } = await backend.request('hunt.getConfig', {});
  const targets = target.groups.map((filter) => ({ species: target.species, filter }));
  const input = variant === 'legacy' ? { ...other, targets } : { ...other, target, targets: [{ species: 387, filter: {} }] };
  backend.hunt = input as typeof backend.hunt;
  const saved = await backend.request('hunt.getConfig', {});
  expect(saved.target).toEqual(target);
  expect(saved).not.toHaveProperty('targets');
  const config = { ...saved, target: { species: target.species, groups: [] }, scripts: { ...saved.scripts, shiny: '阿尔宙斯.txt' } };
  const checks = rows(await backend.request('hunt.preflight', { config }));
  expect(missingRequired(checks)).toMatchObject([{ id: 'target', fix: { kind: 'addTarget' } }]);
  await expect(backend.request('hunt.start', { config })).rejects.toThrow('启动条件尚未齐备');
  expect(await backend.request('hunt.getConfig', {})).toEqual(saved);
});

// SPEC-15/30：保存操作必须明确指定新建或更新，否则会绕过同名原件的保护。
it.each([undefined, { update: null }])('保存方式为 %j 时保留 Seed 配置和标签原件', async (mode) => {
  const backend = new SampleBackend();
  const seeds = await backend.request('config.listSeed', {});
  const labels = await backend.request('labels.list', {});
  const config = { ...seeds[0], threshold: 0.91 };
  const label = { ...labels[0], method: OCR_METHOD, text: '编辑中' };
  await expect(backend.request('config.saveSeed', { config, mode: mode as never })).rejects.toThrow('原配置未修改');
  await expect(backend.request('labels.save', { label, mode: mode as never })).rejects.toThrow('原配置未修改');
  expect(await backend.request('config.listSeed', {})).toEqual(seeds);
  expect(await backend.request('labels.list', {})).toEqual(labels);
});

// SPEC-15/22/27：页面直接读取的画布矩形、目标池和脚本等对象不能被残缺请求覆盖。
it('错误选框和残缺任务保留可重开的样例数据', async () => {
  const backend = new SampleBackend();
  const regions = await backend.request('ocr.regions', {});
  const tid = await backend.request('tid.getConfig', {});
  await expect(backend.request('ocr.setRegion', { id: 'hp', rect: [0, 0, 2, 2] as never })).rejects.toThrow('原配置未修改');
  for (const config of [{}, { ...tid, scripts: undefined }, { ...tid, loop: ['count', 2] }]) {
    await expect(backend.request('tid.saveConfig', { config: config as never })).rejects.toThrow('原配置未修改');
  }
  expect(await backend.request('ocr.regions', {})).toEqual(regions);
  expect(await backend.request('tid.getConfig', {})).toEqual(tid);
});

// 最小反例（P3-2）：大范围 static.generate 的分段定时器必须独立纳管，dispose() 与 static.cancel 后立即清空，
// 不得在后台继续空转或留下悬空定时器，也不与 clearRunTimers() 相互干扰。
it('大范围定点推算在 dispose 与 static.cancel 后立即停止并清理定时器，且不与运行定时器混清', async () => {
  const query = { species: 493, seed0: '1', seed1: '2', initialAdv: 0, extraAdv: 200_000, offset: 0, lead: 'none' as const, filter: {} };

  // 1. 发起大范围查询后立即 dispose()：定时器立刻归零，推进时钟不再扫描或增长行数。
  const disposedBackend = new SampleBackend();
  const disposedEvents: BackendEvent[] = [];
  disposedBackend.subscribe((event) => { if (event.type === 'static.progress') disposedEvents.push(event); });
  const { jobId: disposedJob } = await disposedBackend.request('static.generate', { query });
  expect(vi.getTimerCount()).toBeGreaterThan(0);
  const pageBeforeDispose = await disposedBackend.request('static.page', { jobId: disposedJob, offset: 0, limit: 1 });
  const eventsBeforeDispose = disposedEvents.length;
  disposedBackend.dispose();
  expect(vi.getTimerCount()).toBe(0);
  await vi.advanceTimersByTimeAsync(5_000);
  expect(vi.getTimerCount()).toBe(0);
  expect(disposedEvents).toHaveLength(eventsBeforeDispose);
  const pageAfterDispose = await disposedBackend.request('static.page', { jobId: disposedJob, offset: 0, limit: 1 });
  expect(pageAfterDispose.total).toBe(pageBeforeDispose.total);

  // 2. 发起两个并行大范围查询：取消其一立刻停表并上报取消终态；clearRunTimers 不误清另一查询；最终 dispose 全清。
  const backend = new SampleBackend();
  const events: Array<Extract<BackendEvent, { type: 'static.progress' }>> = [];
  backend.subscribe((event) => { if (event.type === 'static.progress') events.push(event); });
  const { jobId: cancelledJob } = await backend.request('static.generate', { query });
  const { jobId: runningJob } = await backend.request('static.generate', { query });
  expect(vi.getTimerCount()).toBe(2);

  await backend.request('static.cancel', { jobId: cancelledJob });
  expect(vi.getTimerCount()).toBe(1);
  expect(events.filter((e) => e.jobId === cancelledJob).at(-1)).toMatchObject({ done: true, cancelled: true });
  const cancelledEventsCount = events.filter((e) => e.jobId === cancelledJob).length;

  // 切换场景会调用 clearRunTimers()，不能误清定点推算定时器；另一作业继续推进直到 dispose。
  backend.boot('setup');
  await vi.advanceTimersByTimeAsync(20);
  expect(events.filter((e) => e.jobId === cancelledJob)).toHaveLength(cancelledEventsCount);
  expect(events.filter((e) => e.jobId === runningJob).length).toBeGreaterThan(1);

  backend.dispose();
  expect(vi.getTimerCount()).toBe(0);
  const runningEventsAtDispose = events.filter((e) => e.jobId === runningJob).length;
  await vi.advanceTimersByTimeAsync(5_000);
  expect(events.filter((e) => e.jobId === runningJob)).toHaveLength(runningEventsAtDispose);
});
