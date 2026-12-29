/**
 * 样例后端：实现 Backend 接口，用本地样例数据与事件回放驱动前端。
 * 只用于开发与验收；所有数据带「样例数据」标记，不代表真实计算结果。
 */
import type {
  Backend, Commands, Level, RoundSummary, SeedConfig, StopReport, SeedPreview, TemplateDraft, ImageLabel,
  FrlgPlanRequest, FrlgSaves,
} from '../contract/types';
import { BASE_STATS } from '../data/game';
import { SCRIPT_FILES, scriptText } from './scripts';
import { sampleIvs } from './rng';
import { frlgSavesError, normalizeFrlgSaves } from '../lib/frlg-saves';
import {
  SAMPLE_FRLG_RUNS, SAMPLE_JAPANESE_ONLY, SAMPLE_SOUND_DEVICES, sampleNeeds, sampleSoundLevel,
  sampleFrlgOptions, sampleFrlgPlan, sampleFrlgRun,
} from './frlg';
import { copyText, downloadText, tid6 } from '../lib/format';
import { applyHuntDelayUpdates, huntDelay } from '../lib/hunt';
import { normalizeSaves, savesError } from '../lib/saves';
import { labelProblems, methodInfo, OCR_METHOD } from '../lib/labels';
import { validSeedTimeDelay } from '../lib/seedConfig';
import {
  displayDelay, isObject, PREVIEW_PREFERENCES_KEY, UPDATE_SETTINGS_KEY,
  SAMPLE_WORKSPACE_PREFERENCES_KEY, SAMPLE_UPDATE, SAMPLE_DIALOG, SAMPLE_FRAME, rid,
} from './presets';
import { SampleReplay } from './replay';

export { blinkWait, SAMPLE_FRAME, type SceneId } from './presets';

export class SampleBackend extends SampleReplay implements Backend {
  // ───────────── 请求 ─────────────
  async request<K extends keyof Commands>(cmd: K, payload: Commands[K]['req']): Promise<Commands[K]['res']> {
    // SPEC-9C：与宿主一样在请求分发前拒绝位置数组，避免误写样例配置或删除历史。
    if (!isObject(payload)) throw new Error('请求参数必须是对象。');
    const p = payload as never as Record<string, any>;
    const r = (v: unknown) => v as Commands[K]['res'];
    // SPEC-15/30：新建和更新分别保护同名原件及编辑目标，保存方式不明时不能跳过这两项检查。
    if ((cmd === 'config.saveSeed' || cmd === 'labels.save') && p.mode !== 'create' && p.mode !== 'update') {
      throw new Error('保存方式无效，原配置未修改。');
    }
    // SPEC-15/22/27：画布直接读取矩形，TID 页直接枚举目标池并访问脚本和轮次。缺少这些对象时保护样例内存。
    if (((cmd === 'config.captureTemplate' || cmd === 'labels.captureTemplate' || cmd === 'ocr.setRegion') && !isObject(p.rect))
      || (cmd === 'config.previewRoi' && !p.clear && !isObject(p.roi))
      || (cmd === 'config.saveSeed' && !isObject(p.config?.roi))
      || ((cmd === 'tid.saveConfig' || cmd === 'tid.preflight' || cmd === 'tid.start')
        && (!Array.isArray(p.config?.targets) || !isObject(p.config.scripts) || !isObject(p.config.loop)))) {
      throw new Error('缺少画布或任务数据，原配置未修改。');
    }
    switch (cmd) {
      case 'devices.list':
        return r(structuredClone(this.devices));
      case 'devices.captureSnapshot':
        this.checkFrame(p);
        this.snapshot = { frameId: 1, sourceId: this.devices.video.sourceId, ts: Date.now(), ...SAMPLE_FRAME };
        return r(this.snapshot);
      case 'devices.releaseSnapshot':
        // SPEC-15：样例重连后静帧号相同，旧回执只能释放原来源的单槽。
        if (this.snapshot && this.snapshot.sourceId === p.sourceId && String(this.snapshot.frameId) === String(p.frameId)) {
          this.snapshot = undefined;
        }
        return r(undefined);
      case 'devices.connectVideo':
      case 'devices.reconnectVideo': {
        this.snapshot = undefined;
        const device = p.device ?? this.devices.video.device ?? this.devices.cameras[0];
        const api = p.api ?? this.devices.video.api ?? 'auto';
        this.devices.video = { status: 'connecting', device, api };
        this.emit({ type: 'devices', devices: this.devices });
        this.after(900, () => {
          this.devices.video = { status: 'connected', device, api, sourceId: `sample-${++this.sourceSequence}`, sourceWidth: 1920, sourceHeight: 1080, fps: 30 };
          this.emit({ type: 'devices', devices: { ...this.devices } });
          this.emitFrame();
          this.pushOverlay();
          this.log('capture', `视频源已连接：${device}，1920×1080`);
        });
        return r(undefined);
      }
      case 'devices.disconnectVideo':
        this.snapshot = undefined;
        this.devices.video = { status: 'disconnected' };
        this.emit({ type: 'devices', devices: { ...this.devices } });
        this.pushOverlay();
        this.log('capture', '视频源已断开');
        return r(undefined);
      case 'devices.connectEasyCon':
      case 'devices.reconnectEasyCon': {
        const port = p.port ?? this.devices.easycon.port ?? this.devices.ports[0];
        this.devices.easycon = { status: 'connecting', port };
        this.emit({ type: 'devices', devices: { ...this.devices } });
        this.after(700, () => {
          this.devices.easycon = { status: 'connected', port, busyBy: null };
          this.emit({ type: 'devices', devices: { ...this.devices } });
          this.log('easycon', `伊机控已连接：${port}，115200`);
          this.refreshPreflight();
        });
        return r(undefined);
      }
      case 'devices.disconnectEasyCon':
        this.setKeyboard(false);
        if (this.script.recording !== 'off') this.record('stop');
        this.devices.easycon = { status: 'disconnected' };
        this.emit({ type: 'devices', devices: { ...this.devices } });
        this.log('easycon', '伊机控已断开');
        this.refreshPreflight();
        return r(undefined);

      case 'prefs.get': return r({ ...this.preferences });
      case 'prefs.save':
        this.preferences = { ...this.preferences, ...p };
        globalThis.localStorage?.setItem(SAMPLE_WORKSPACE_PREFERENCES_KEY, JSON.stringify({ monitorWidth: this.preferences.monitorWidth }));
        this.emit({ type: 'prefs.changed', preferences: { ...this.preferences } });
        return r({ ...this.preferences });
      case 'preview.prefs.get': return r({ ...this.previewPreferences });
      case 'preview.prefs.set': {
        if (Object.entries(p).some(([key, value]) => !['alwaysOnTop', 'showOverlay'].includes(key) || typeof value !== 'boolean')) {
          throw new Error('预览设置无效。');
        }
        const next = { ...this.previewPreferences, ...p };
        globalThis.localStorage?.setItem(PREVIEW_PREFERENCES_KEY, JSON.stringify(next));
        this.previewPreferences = next;
        return r({ ...next });
      }
      case 'controller.getKeyboard': return r({ ...this.keyboard });
      case 'controller.setKeyboard':
      case 'controller.toggleKeyboard': {
        const enabled = cmd === 'controller.toggleKeyboard' ? !this.keyboard.enabled : p.enabled;
        if (typeof enabled !== 'boolean') throw new Error('键盘控制设置无效。');
        if (enabled && (this.devices.easycon.status !== 'connected' || this.devices.easycon.busyBy || this.run || this.preparing
          || ['running', 'paused', 'pausing', 'stopping'].includes(this.script.status))) {
          throw new Error('无法启用虚拟手柄，请确认伊机控已连接，且未被任务占用。');
        }
        if (!enabled && this.keyboard.enabled && this.script.recording !== 'off') this.record('stop');
        return r(this.setKeyboard(enabled));
      }
      case 'controller.openGamepad':
        return r({ open: true });
      case 'pad.move':
      case 'pad.resetPosition':
        return r(undefined);
      case 'controller.standby':
      case 'controller.closeGamepad':
        this.setKeyboard(false);
        if (this.script.recording !== 'off') this.record('stop');
        if (cmd === 'controller.closeGamepad') this.emit({ type: 'controller.gamepadClosed' });
        return r(undefined);
      case 'controller.key':
      case 'controller.stick':
      case 'controller.release':
        return r(undefined);

      case 'config.listSeed':
        await this.matcher.ready;
        return r(structuredClone(this.seedConfigs));
      case 'config.saveSeed': {
        const c = p.config as SeedConfig;
        const mode = p.mode as 'create' | 'update';
        const id = c.id.trim();
        const i = this.seedConfigs.findIndex((x) => x.id === id);
        if (mode === 'create' && i >= 0) throw new Error('同名配置已存在。');
        if (mode === 'update' && i < 0) throw new Error('待更新的配置不存在。');
        const prev = this.seedConfigs[i];
        let next: SeedConfig;
        if (prev?.locked?.length) {
          // SPEC-15: 御三家 NPC 与流程时序由文件锁定，模板、ROI 和阈值按编辑结果更新。
          next = { ...prev, roi: c.roi, threshold: c.threshold };
        } else {
          // SPEC-03/15: 预览与桌面保存共用非负有限秒数契约，避免预览接受实机无法使用的参数。
          if (!validSeedTimeDelay(c.advanced.timeDelay)) throw new Error('时间延迟须为不小于 0 的秒数。');
          next = { ...c, id, locked: undefined, lockedReason: undefined, usedBy: prev?.usedBy ?? [] };
          if (mode === 'create' && p.copyTemplateFrom) {
            const src = this.templates.get(p.copyTemplateFrom);
            if (src) this.templates.set(id, src);
          }
        }
        if (!prev?.locked?.includes('template')) {
          const d = p.templateDraftId ? this.drafts.get(p.templateDraftId) : undefined;
          if (d) {
            this.templates.set(id, d);
            this.drafts.delete(p.templateDraftId);
          }
          const t = this.templates.get(id);
          if (t) this.attachTemplate(next, t);
          else if (!prev?.locked?.length) Object.assign(next, { hasTemplate: false, templateUrl: undefined, templateSize: undefined });
        }
        if (i >= 0) this.seedConfigs[i] = next;
        else this.seedConfigs.push(next);
        this.preview = null;
        this.pushOverlay();
        this.log('capture', `测种配置「${id.replace(/\.json$/, '')}」已${mode === 'create' ? '新建' : '保存'}，眼睛范围 ${next.roi.x}, ${next.roi.y}, ${next.roi.w}×${next.roi.h}，匹配阈值 ${next.threshold.toFixed(2)}${p.templateDraftId ? '，眼睛模板已更新' : ''}`);
        this.refreshPreflight();
        return r(structuredClone(next));
      }
      case 'config.captureTemplate':
      case 'labels.captureTemplate': {
        // SPEC-15/30：等待样例画面就绪后核对帧身份，眼睛和标签的草稿分别沿用各自的编号前缀。
        await this.matcher.ready;
        this.checkFrame(p);
        const t = this.matcher.makeTemplate(p.rect);
        if (!t) throw new Error('当前画面不可用。');
        const draftId = (cmd === 'config.captureTemplate' ? 'T' : 'L') + this.draftSeq++;
        this.drafts.set(draftId, t);
        const draft: TemplateDraft = { draftId, frameId: p.frameId, sourceId: p.sourceId, rect: t.rect, url: t.url };
        return r(draft);
      }
      case 'config.previewRoi': {
        const q = p as SeedPreview;
        this.preview = 'clear' in q ? null : { configId: q.configId, roi: q.roi, threshold: q.threshold, templateDraftId: q.templateDraftId };
        await this.matcher.ready;
        this.pushOverlay();
        return r(undefined);
      }

      case 'scripts.list':
        return r(structuredClone([...SCRIPT_FILES, ...[...this.savedScripts.keys()].filter((path) => !SCRIPT_FILES.some((file) => file.path === path)).map((path) => ({ path, name: path.split('/').at(-1), category: 'misc', params: {} }))]));
      case 'scripts.read':
        return r({ text: this.savedScripts.get(p.path) ?? scriptText(p.path) });
      case 'scripts.save':
        this.savedScripts.set(p.path, p.text);
        this.log('script', `已保存「${p.path}」`);
        return r(undefined);
      case 'scripts.run':
        this.runScript(p.path, p.text);
        return r(undefined);
      case 'scripts.pause':
        if (this.script.status !== 'running') throw new Error('没有正在运行的脚本。');
        this.setScript({ status: 'pausing' });
        this.after(300, () => {
          if (this.script.status === 'pausing') this.setScript({ status: 'paused' });
        });
        return r(undefined);
      case 'scripts.resume': {
        if (this.script.status !== 'paused') return r({ ok: false, reason: '脚本尚未暂停。' });
        const lines = (p.text as string).split('\n');
        const upto = this.script.line ?? 0;
        for (let i = 0; i < upto; i++) {
          if ((lines[i] ?? '') !== (this.scriptLines[i] ?? ''))
            return r({ ok: false, reason: `第 ${i + 1} 行已执行或正在等待，不可更改，请自第 ${upto + 1} 行起编辑。` });
        }
        // SPEC-LOCK: 暂停后仅展示已执行行不可修改的反馈，语法及执行由 Rust 负责。
        this.scriptLines = lines;
        this.setScript({ status: 'running' });
        return r({ ok: true });
      }
      case 'scripts.stop':
        this.frlgReplay++;
        if (this.script.status === 'idle') return r(undefined);
        this.setScript({ status: 'stopping' });
        this.after(400, () => {
          // 火叶流程停下时桌面端不另写日志，页面自己说明是手动停止的。
          if (this.script.canPause) this.log('script', '脚本已停止，按键均已松开');
          this.releaseScript();
        });
        return r(undefined);
      case 'scripts.record':
        this.record(p.action);
        return r(undefined);

      case 'hunt.delaySamples': {
        const cfg = { ...this.hunt, target: { ...this.hunt.target, species: p.species } };
        const delay = displayDelay(p.delay ?? huntDelay(cfg, p.starter, undefined, p.species));
        const samples = this.delaySamples.filter((row) => row.species === p.species && row.starter === !!p.starter)
          .sort((a, b) => b.round - a.round);
        // 与后端相同：由新到旧数满统计窗口，更早的有效样本不再计入。「上次实际」只计最近一轮。
        let left = delay.strategy === 'last' ? 1 : delay.window;
        const rows = samples.map(({ round, at = round, value, excluded = false }) => ({
          round, observedAt: new Date(at).toISOString(), candidates: [value], excluded,
          status: excluded ? 'excluded' : delay.strategy === 'fixed' ? 'fixed_strategy' : left-- > 0 ? 'used' : 'outside_window',
        })).slice(p.offset, p.offset + p.limit);
        return r({ rows, total: samples.length, delay });
      }
      case 'hunt.setDelaySampleExcluded': {
        // SPEC-09：旧调用没有模式，只有一条时直接选中。重号时才按已保存的物种与模式判断。
        const matches = this.delaySamples.filter((row) => row.species === p.species && row.round === p.round);
        const starter = p.starter ?? (matches.length === 1 ? matches[0].starter : this.hunt.target.species === p.species && this.hunt.starterAuto);
        const sample = matches.find((row) => row.starter === starter);
        if (!sample) throw new Error('此轮样本已清除，或属于只读的旧版数据');
        sample.excluded = p.excluded;
        return r({ ok: true });
      }
      case 'hunt.clearDelaySamples':
        this.delaySamples = this.delaySamples.filter((row) => row.species !== p.species);
        return r({ ok: true });
      case 'hunt.getConfig':
        return r(this.normHunt(this.hunt));
      case 'hunt.saveConfig': {
        const request = payload as Commands['hunt.saveConfig']['req'];
        if ('calibrationThresholdSec' in request) {
          // SPEC-26/9C：与桌面事务一致，在写入时选择模式，不广播无关的 Delay 更新。
          const key = this.hunt.starterAuto ? 'starterShinyThresholdSec' : 'shinyThresholdSec';
          this.hunt = { ...this.hunt, [key]: request.calibrationThresholdSec };
          return r(structuredClone(this.hunt));
        }
        if ('delayUpdate' in request) {
          // SPEC-08/09：运行页只编辑一个物种和模式。普通策略同时回显在旧版的 delay 字段。
          const { species, starter } = request.delayUpdate;
          const delay = displayDelay(request.delayUpdate.delay);
          const config = starter ? this.hunt : { ...this.hunt, delay, delaySpecies: species };
          this.hunt = applyHuntDelayUpdates(config, [{ species, starter, delay }]);
        } else {
          this.hunt = this.mergeHuntConfig(request.config, request.starterDelayUpdates, request.delayUpdates);
        }
        // SPEC-08/09: 样例只回显当前模式的夹具值，动态估算由真实后端负责。
        const { target: { species }, starterAuto: starter } = this.hunt;
        const { nextEstimate } = displayDelay(huntDelay(this.hunt, starter));
        this.emit({ type: 'delay.estimate', species, starter, nextEstimate, reason: 'strategy' });
        this.log('hunt', '定点任务配置已保存');
        this.pushOverlay();
        return r(structuredClone(this.hunt));
      }
      case 'hunt.preflight':
      case 'tid.preflight': {
        // SPEC-LOCK：两种任务的回执与事件都带上发起检查的草稿和设备版本，供页面识别迟到结果。
        const task = cmd === 'hunt.preflight' ? 'hunt' : 'tid';
        const items = task === 'hunt'
          ? this.huntPreflight(this.mergeHuntConfig(p.config, undefined, p.delayUpdates))
          : this.tidPreflight(p.config);
        const meta = { requestId: p.requestId, configRevision: p.configRevision, deviceGeneration: p.deviceGeneration };
        this.emit({ type: 'preflight', task, items, ...meta });
        return r(p.requestId ? { items, ...meta } : items);
      }
      case 'hunt.start': {
        const config = this.mergeHuntConfig(p.config, undefined, p.delayUpdates);
        const items = this.huntPreflight(config);
        if (items.some((i) => i.required && i.status === 'missing')) throw new Error('启动条件尚未齐备');
        // SPEC-9C/32: 仅在启动被接收后回显已保存配置，拒绝重复启动时保留原档案。
        const runId = rid();
        this.prepareRun(runId, config.starterAuto ? 'starter' : 'hunt', config, () => this.startHuntRun(runId));
        this.hunt = config;
        return r({ runId, config: structuredClone(config) });
      }
      case 'tid.getConfig':
        return r(structuredClone(this.tid));
      case 'tid.saveConfig':
        this.tid = structuredClone(p.config);
        return r(undefined);
      case 'tid.start': {
        // SPEC-22/LOCK：显式保存允许空池，启动须先通过预检和独占准入。拒绝的草稿不参与后续回放。
        const config = structuredClone(p.config);
        if (this.tidPreflight(config).some((i) => i.required && i.status === 'missing')) throw new Error('启动条件尚未齐备');
        const runId = rid();
        this.prepareRun(runId, 'tid', config, () => this.startTidRun(runId, config));
        this.tid = config;
        return r({ runId });
      }
      case 'tid.table.generate': return r(this.generateTidTable(p as Commands['tid.table.generate']['req']));
      case 'tid.table.cancelGeneration': return r(undefined);
      case 'tid.table.cancelTransfer': return r({ cancelled: false });
      case 'tid.rows': return r(this.pageTidTable(p as Commands['tid.rows']['req']));
      case 'tid.table.copy':
      case 'tid.table.export': {
        const request = p as Commands['tid.table.copy']['req'];
        const rows = this.pageTidTable({ ...request, offset: 0, limit: Number.MAX_SAFE_INTEGER }).rows.filter((row) => request.adv === undefined || row.adv === request.adv);
        if (!rows.length && !request.tableId) return r({ rows: 0 });
        const text = ['帧数,TID,SID,TSV,Display TID,累计用时 (ms),预计到达时间', ...rows.map((row) => [row.adv, row.tid, row.sid, row.tsv, tid6(row.display), row.elapsedMs ?? '', row.arrivalAt ? new Date(row.arrivalAt).toLocaleString() : ''].join(','))].join('\n');
        if (cmd === 'tid.table.copy') await copyText(text); else downloadText('ID 表.csv', text);
        return r({ rows: rows.length });
      }
      case 'task.stop':
        if (this.preparing === p.runId) {
          this.preparing = undefined;
          const report: StopReport = { runId: p.runId, round: 0, phase: 'idle', code: 'user', title: '运行已停止',
            detail: '运行已取消', inputsStopped: true, controllerNeutral: { status: 'notNeeded' },
            evidence: [], candidateIds: [], suggestions: [] };
          this.announceActivity();
          this.emit({ type: 'run.stopped', report });
        } else if (this.run?.runId === p.runId) this.stopRun('user');
        return r(undefined);

      case 'records.rounds':
        return r(structuredClone(this.rounds.filter((x) => !p.runId || x.runId === p.runId)));
      case 'records.snapshots': return r(this.recordSnapshots(p.runId, p.round));
      case 'records.reverseEvidence': {
        // SPEC-19：样例只有保护停机现场包含一次唯一反查，按完整快照号定位，清空后不可重现旧行。
        const evidenceId = `${p.snapshotId}:reverse`;
        const key = this.rounds.find((item) => `${item.runId}:${item.round}:sample` === p.snapshotId);
        if (!key || (p.evidenceId && p.evidenceId !== evidenceId)) return r([]);
        const rows = this.candidates.get(`${key.runId}:${key.round}`)?.filter((row) => row.source === 'reverse');
        return r(rows?.length ? [{ snapshotId: p.snapshotId, evidenceId, matchKind: 'unique', rows }] : []);
      }
      case 'records.candidates': {
        if (!this.rounds.some((round) => round.runId === p.runId && round.round === p.round)) return r({ total: 0, rows: [] });
        const snapshot = this.recordSnapshots(p.runId, p.round)[0];
        if (p.snapshotId && snapshot?.snapshotId !== p.snapshotId) return r({ total: 0, rows: [] });
        const all = (this.candidates.get(`${p.runId}:${p.round}`) ?? []).map((row) => ({ ...row,
          snapshotId: snapshot?.snapshotId, rowId: row.rowId ?? row.id }));
        const rowId = p.rowId ?? p.candidateId;
        if (rowId) {
          const foundIndex = all.findIndex((candidate) => candidate.rowId === rowId || candidate.id === rowId);
          return r(foundIndex < 0 ? { total: all.length, rows: [] } : { total: all.length, rows: [all[foundIndex]], foundIndex });
        }
        const query = String(p.q ?? '').trim().toLowerCase();
        const rows = all.filter((row) => !query || [row.adv, row.pid, row.nature].some((value) => String(value).toLowerCase().includes(query)));
        return r({ total: rows.length, rows: rows.slice(p.offset, p.offset + p.limit) });
      }
      case 'records.clear': {
        // SPEC-LOOP/24：错误范围不能扩大成整次运行或整会话清理。仅精确命中时广播单轮事件。
        if (Object.keys(p).some((key) => key !== 'runId' && key !== 'round')
          || ('runId' in p && typeof p.runId !== 'string')
          || ('round' in p && (typeof p.runId !== 'string' || !Number.isInteger(p.round) || p.round < 0 || p.round > 0xffffffff))) {
          throw new Error('轮次记录清理范围无效');
        }
        const before = this.rounds.length;
        const active = this.run;
        // SPEC-LOOP：按真实账本的删除范围同步摘要、时间轴、候选和行表。活跃轮仍要用于反查与停机保护。
        const runId = p.runId ?? active?.runId ?? this.lastStopReport?.runId;
        const keep = (item: Pick<RoundSummary, 'runId' | 'round'>) =>
          (p.runId !== undefined && p.runId !== item.runId) || (p.round !== undefined && p.round !== item.round)
          || (active?.runId === item.runId && active.round === item.round);
        let throughRound: number | undefined;
        for (const summary of this.rounds) {
          if (keep(summary)) continue;
          const key = `${summary.runId}:${summary.round}`;
          this.candidates.delete(key);
          this.tidTables.delete(key);
          if (summary.runId === runId) throughRound = Math.max(throughRound ?? 0, summary.round);
        }
        this.rounds = this.rounds.filter(keep);
        this.timeline = this.timeline.filter(keep);
        const cleared = before - this.rounds.length;
        if (cleared) this.emit(p.round === undefined
          ? { type: 'records.cleared', runId, throughRound }
          : { type: 'records.cleared', runId: p.runId, round: p.round });
        return r({ cleared });
      }
      case 'records.copy':
      case 'records.export': {
        const lines: string[] = [];
        for (const round of this.rounds) {
          if ((p.runId && round.runId !== p.runId) || (p.round !== undefined && p.round !== round.round)) continue;
          if (p.snapshotId && p.snapshotId !== this.recordSnapshots(round.runId, round.round)[0]?.snapshotId) continue;
          const rowId = p.rowId ?? p.candidateId;
          const candidates = (this.candidates.get(`${round.runId}:${round.round}`) ?? []).filter((row) => !rowId || row.rowId === rowId || row.id === rowId);
          for (const row of candidates) lines.push([round.runId, round.round, row.adv, row.nature, row.pid, row.tags?.join(' ')].join(','));
          if (!candidates.length && !rowId) lines.push(`${round.runId},${round.round},,,,`);
        }
        // SPEC-19：已过期的所选行不能用空摘要覆盖剪贴板或触发下载。
        if (!lines.length) return r({ rows: 0 });
        const text = ['会话,轮次,Adv,性格,PID,标记', ...lines].join('\n');
        if (cmd === 'records.copy') await copyText(text); else downloadText('候选记录.csv', text);
        return r({ rows: lines.length });
      }
      case 'records.stopReport':
        return r(this.rounds.some((round) => round.runId === p.runId && round.round === p.round)
          && this.lastStopReport?.runId === p.runId && this.lastStopReport?.round === p.round ? this.lastStopReport : null);
      case 'records.timeline':
        return r(this.rounds.some((round) => round.runId === p.runId && round.round === p.round)
          ? this.timeline.filter((t) => t.runId === p.runId && t.round === p.round) : []);
      case 'logs.settings': return r({ ...this.logSettings });
      case 'logs.saveSettings':
        this.logSettings.autoSave = p.autoSave;
        this.emit({ type: 'logs.settings', settings: { ...this.logSettings } });
        return r({ ...this.logSettings });
      case 'logs.openFolder': return r({ path: this.logSettings.logDirectory });
      case 'logs.query':
      case 'logs.export': {
        const levels: Level[] = ['debug', 'info', 'warn', 'error'];
        const query = String(p.q ?? '').toLowerCase();
        const rows = this.logs.filter((row) =>
          (!p.runId || row.runId === p.runId) && (p.round === undefined || row.round === p.round) && row.id > (p.afterId ?? 0) &&
          (!p.sources?.length || p.sources.includes(row.source)) && (!p.level || row.level === p.level) &&
          (!p.minLevel || levels.indexOf(row.level) >= levels.indexOf(p.minLevel)) && (!query || row.text.toLowerCase().includes(query)),
        ).slice(-(p.limit ?? 10_000));
        if (cmd === 'logs.query') return r(rows);
        const path = '样例日志.txt';
        downloadText(path, rows.map((row) => `${new Date(row.ts).toISOString()} [${row.level}] [${row.source}] ${row.text}`).join('\n'), 'text/plain;charset=utf-8');
        return r({ path, rows: rows.length });
      }
      case 'saves.get': return r(structuredClone(this.saves));
      case 'saves.save': {
        // 与桌面一致：整份列表校验通过才替换，失败时原存档不变。
        const next = (payload as Partial<Commands['saves.save']['req']>).saves;
        const error = isObject(next) && Array.isArray(next.saves) && typeof next.active === 'string'
          && next.saves.every((save) => isObject(save) && typeof save.id === 'string' && typeof save.name === 'string')
          ? savesError(next) : '存档格式无效。';
        if (error) throw new Error(`玩家存档未能保存，原有内容未作改动。${error}`);
        this.saves = normalizeSaves(structuredClone(next!));
        return r(structuredClone(this.saves));
      }
      case 'static.presets': return r(structuredClone(this.presets));
      case 'static.savePreset': {
        // SPEC-21/9C：桌面按去除首尾空白的名称原位替换，不得在样例中追加同名方案。
        const entry = structuredClone(payload as Commands['static.savePreset']['req']);
        entry.name = entry.name.trim();
        const index = this.presets.findIndex((preset) => preset.name === entry.name);
        if (index < 0) this.presets.push(entry);
        else this.presets[index] = entry;
        return r(structuredClone(this.presets));
      }
      case 'static.deletePreset':
        this.presets = this.presets.filter((preset) => preset.name !== p.name);
        return r(structuredClone(this.presets));
      case 'static.copy': {
        const job = this.staticJobs.get(p.jobId);
        if (!job) throw new Error('候选已失效，请重新生成。');
        const rows = job.rows.filter((row) => p.adv === undefined || p.adv === row.adv);
        await copyText(rows.map((row) => [row.adv, row.shiny, row.nature, ...row.ivs, ...(row.stats ?? [])].join('\t')).join('\n'));
        return r({ rows: rows.length });
      }
      case 'static.generate':
        return r({ jobId: this.staticGenerate(p.query) });
      case 'static.cancel': {
        const j = this.staticJobs.get(p.jobId);
        const timer = this.staticTimers.get(p.jobId);
        if (timer !== undefined) {
          globalThis.clearTimeout(timer);
          this.staticTimers.delete(p.jobId);
        }
        if (j && !j.done) {
          j.cancelled = true;
          j.done = true;
          this.emit({
            type: 'static.progress',
            jobId: p.jobId,
            scanned: j.scanned,
            range: j.range,
            matched: j.rows.length,
            done: true,
            cancelled: true,
            appliedProfile: j.appliedProfile,
          });
        }
        return r(undefined);
      }
      case 'static.page':
        return r(this.staticPage(p.jobId, p.offset, p.limit, p.sort, p.findPrefix));
      case 'static.export':
        return r(this.staticExport(p.jobId, p.format));

      case 'capture.start':
        this.manualCapture(p.mode, !!p.test);
        return r(undefined);
      case 'capture.correct':
        this.manualCapture('correction', !!p.test, [p.seed0, p.seed1], p.npcMode === 'onePkNpc');
        return r(undefined);
      case 'capture.state': return r({ accepted: this.accepted, lastSuccessfulSeed: this.lastSuccessfulSeed, live: this.manualLive });
      case 'capture.liveStart': this.toggleManualLive(true); return r(undefined);
      case 'capture.liveStop': this.toggleManualLive(false); return r(undefined);
      case 'capture.stop':
        // SPEC-15/18：只停止发起页面所属的捕获。兼容旧调用不传来源。
        if (this.manualRunning && (p.test === undefined || p.test === this.manualRunning.test)) {
          const { id, mode, test } = this.manualRunning;
          clearInterval(id);
          this.manualRunning = null;
          this.emit({ type: 'capture.result', mode, test, ok: false, message: '测种已停止，仍保留上次求得的 Seed。' });
        }
        return r(undefined);

      case 'ocr.regions':
        return r(structuredClone(this.ocrRegions));
      case 'ocr.setRegion': {
        this.checkFrame(p);
        const reg = this.ocrRegions.find((x) => x.id === p.id);
        if (reg) {
          reg.rect = p.rect;
          reg.isDefault = false;
        }
        this.log('ocr', `OCR 区域「${reg?.label}」已更新：${p.rect.x}, ${p.rect.y}, ${p.rect.w}×${p.rect.h}`);
        return r(undefined);
      }
      case 'ocr.resetRegion': {
        const original = this.defaultOcrRegions.find((region) => region.id === p.id);
        if (original) this.ocrRegions = this.ocrRegions.map((region) => region.id === p.id ? structuredClone(original) : region);
        return r(undefined);
      }
      case 'ocr.cancel': return r(undefined);
      case 'ocr.calibrateShiny': {
        this.checkFrame(p);
        // SPEC-26: 两份固定回执只用于确认弹窗的秒和毫秒显示，校准计算归 Rust。
        return r(p.starter ? { intervalMs: 5400, suggestedThresholdSec: 6.48, mode: 'starter' }
          : { intervalMs: 1200, suggestedThresholdSec: 1.44, mode: 'normal' });
      }
      case 'ocr.test':
      case 'ocr.testAll': {
        this.checkFrame(p);
        // SPEC-27：测试全部只回放已保存的宝可梦区域，按钮的可用状态由 OCR 页面控制。
        const saved = this.ocrRegions.filter(({ group, isDefault, rect }) => group === 'pokemon' && !isDefault && rect.w > 0 && rect.h > 0);
        const sample: Record<string, string> = {
          nature: '固执', characteristic: '喜欢胡闹', hp: '173', atk: '161', def: '130', spa: '129', spd: '135', spe: '146',
          shinyDialog: SAMPLE_DIALOG, starterBattle: '战斗',
        };
        const result = (id: string) => ({ text: sample[id] ?? '', ok: id in sample });
        return r(cmd === 'ocr.testAll' ? { results: Object.fromEntries(saved.map(({ id }) => [id, result(id)])) } : result(p.id));
      }
      case 'labels.list':
        await this.matcher.ready;
        return r(structuredClone([...this.labels].sort((a, b) => a.name.localeCompare(b.name, 'zh-CN'))));
      case 'labels.test': {
        await this.matcher.ready;
        this.checkFrame(p);
        const label = p.label as ImageLabel;
        // SPEC-30：文字识别用固定读数演示结果，只有画布中的图像模板需要即时匹配反馈。
        if (label.method === OCR_METHOD) return r({ text: SAMPLE_DIALOG, score: 96 });
        if (methodInfo(label.method)?.supported === false) return r({ score: 0, reason: '此方法在兼容模式下得分恒为 0' });
        const started = performance.now();
        const tpl = p.templateDraftId ? this.drafts.get(p.templateDraftId) : this.labelTemplates.get(label.name);
        const m = this.matcher.match(label.range, tpl);
        return r({ score: m.score === undefined ? undefined : Math.round(m.score * 1000) / 10, at: m.at,
          reason: tpl ? m.reason?.replace('眼睛', '目标') : '尚未截取模板', elapsedMs: Math.round(performance.now() - started) });
      }
      case 'labels.save': {
        const label = structuredClone(p.label as ImageLabel);
        const previous = (p.previousName as string | undefined) ?? label.name;
        const exists = (name: string) => this.labels.some((item) => item.name === name);
        if (p.mode === 'create' && exists(label.name)) throw new Error(`标签「${label.name}」已存在。`);
        if (p.mode === 'update' && !exists(previous)) throw new Error(`找不到标签「${previous}」。`);
        if (p.mode === 'update' && previous !== label.name && exists(label.name)) throw new Error(`标签「${label.name}」已存在。`);
        const draft = p.templateDraftId ? this.drafts.get(p.templateDraftId) : undefined;
        if (p.templateDraftId && !draft) throw new Error('所截模板已失效，请重新截取。');
        const template = draft ?? this.labelTemplates.get(previous);
        const problems = labelProblems(label, { hasTemplate: !!template });
        if (problems.length) throw new Error(problems[0]);
        const old = this.labels.find((item) => item.name === previous);
        delete label.templateUrl;
        delete label.templateSize;
        label.usedBy = old?.usedBy ?? [];
        this.labels = [...this.labels.filter((item) => item.name !== previous), label];
        this.labelTemplates.delete(previous);
        if (label.method !== OCR_METHOD && template) this.attachLabelTemplate(label, template);
        if (p.templateDraftId) this.drafts.delete(p.templateDraftId);
        this.log('script', `搜图标签「${label.name}」已${p.mode === 'create' ? '新建' : '保存'}`);
        return r(structuredClone(label));
      }
      case 'labels.delete': {
        if (!this.labels.some((item) => item.name === p.name)) throw new Error(`找不到标签「${p.name}」。`);
        this.labels = this.labels.filter((item) => item.name !== p.name);
        this.labelTemplates.delete(p.name);
        this.log('script', `搜图标签「${p.name}」已删除`);
        return r(undefined);
      }

      case 'iv.species': return r(await this.sampleIvSpecies());
      case 'iv.calc': return r(sampleIvs((await this.sampleIvCatalog())[p.species - 1]?.slice(1) as number[] ?? BASE_STATS[p.species], p as Commands['iv.calc']['req']));
      case 'app.activity': {
        const id = this.preparing ?? this.run?.runId;
        return r({ busy: Boolean(id), mode: 'normal', blockers: id ? [{ id, label: this.preparing ? '自动任务准备' : '自动任务',
          kind: this.preparing ? 'prepare' : 'run', stage: this.preparing ? 'preparing' : 'running', cancellable: true }] : [] });
      }
      // 火红叶绿：样例只给演示数据，运行沿用脚本槽的静态回放。
      case 'frlg.options': return r(sampleFrlgOptions());
      case 'frlg.settings': return r(structuredClone(this.frlgSettings));
      case 'frlg.saveSettings': {
        // 与桌面一致：存档列表整体校验通过才替换，失败时整次不写。
        const saves = p.settings.saves;
        if (saves !== undefined) {
          const error = isObject(saves) && Array.isArray(saves.saves) && typeof saves.active === 'string'
            && saves.saves.every((save) => isObject(save) && typeof save.id === 'string' && typeof save.name === 'string' && typeof save.game === 'string')
            ? frlgSavesError(saves as unknown as FrlgSaves, sampleFrlgOptions().games) : '存档格式无效。';
          if (error) throw new Error(`设置无效：saves：${error}`);
        }
        this.frlgSettings = { ...this.frlgSettings, ...p.settings, options: { ...this.frlgSettings.options, ...p.settings.options }, ...(saves && { saves: normalizeFrlgSaves(saves) }) };
        return r(null);
      }
      case 'frlg.plan':
        await new Promise((resolve) => setTimeout(resolve, 450));
        if (p.request.game.includes('_jpn_') && p.request.category !== 'Starter') throw Object.assign(new Error(SAMPLE_JAPANESE_ONLY), { code: 'INVALID_REQUEST' });
        return r(sampleFrlgPlan(p.request, ++this.frlgPlanId));
      case 'frlg.cancelPlan': return r(null);
      case 'frlg.exportDiagnostics': throw Object.assign(new Error('暂无原生校准失败记录'), { code: 'DIAGNOSTICS_FAILED' });
      case 'frlg.soundDevices': return r(SAMPLE_SOUND_DEVICES);
      case 'frlg.soundLevel': return r(sampleSoundLevel(p.device, Date.now()));
      case 'frlg.runs': return r(SAMPLE_FRLG_RUNS);
      case 'frlg.exportScript': {
        const run = SAMPLE_FRLG_RUNS.at(-1)!;
        return r({ run: run.run, round: run.rounds.at(-1)!.round, path: `火叶复现-${p.run ?? run.run}-第${p.round ?? run.rounds.at(-1)!.round}轮.ecs`, ...p });
      }
      case 'frlg.targets': {
        // 能不能选与下面的资格检查同一结论，逐个目标问一遍。
        const all = sampleFrlgOptions(), ver = p.game.startsWith('lg') ? 'lg' as const : 'fr' as const, japanese = p.game.includes('_jpn_');
        const rows = [
          ...Object.entries(all.statics[ver]).flatMap(([category, names]) => names.map((name) => ({ method: 'Static 1', category, location: '', name }))),
          ...all.wild[ver].flatMap((row) => row.species.map((id) => ({ method: 'All Wild Methods', category: row.category, location: row.location, name: all.species[id] }))),
        ];
        return r(await Promise.all(rows.map(async ({ method, category, location, name }) => {
          const request = { game: p.game, method, category, location, pokemon: name } as FrlgPlanRequest;
          const searchable = !japanese || category === 'Starter', verdict = await this.request('frlg.eligibility', { request });
          const reason = !searchable ? SAMPLE_JAPANESE_ONLY : japanese ? '日版目前只支持搜索方案，自动运行暂未接入' : verdict.reason;
          return { category, location, pokemon: [name], needs: reason ? [] : sampleNeeds(request), reason, searchable, ...(verdict.unverified && searchable && !japanese && { unverified: true }) };
        })));
      }
      case 'frlg.eligibility': {
        // 与桌面一致：四个英文版本的普通草丛、冲浪、三种钓竿和全部定点都在路线表里，凤王和叶绿的代欧奇希斯缺精灵图。
        // 开启过神秘礼物的存档只有洛奇亚和代欧奇希斯能用。#104：只有火红 Switch 2 的华蓝洞窟 1F 草丛有实机记录，其余未经实机验证。
        const { game, category, location, pokemon } = p.request, wild = /^(?:Grass|Surfing|.*Rod)$/.test(category);
        const listed = ['fr_nx2', 'lg_nx2', 'fr_nx', 'lg_nx'].includes(game) && (wild ? category !== 'Surfing' || !location?.startsWith('Safari Zone')
          : ['Stationary', 'Legend', 'Event', 'Fossil', 'Gift', 'GameCorner', 'Roaming', 'Starter'].includes(category));
        // 狩猎地带没有冲浪，北区和西区的草丛要上水，可能在判闪之前误投球。
        const surfs = category === 'Grass' && /^Safari Zone (?:North|West)$/.test(location ?? '');
        const reason = pokemon === 'Ho-Oh' ? "物种 Ho-Oh (250) 暂不支持：缺少字符 '-' 的内置识图标签和精灵图，须在战斗画面截取"
          : !listed ? '原生校准的路线表里没有这个目标'
          : pokemon === 'Deoxys' && game.startsWith('lg') ? '缺少代欧奇希斯防御形态的普通和闪光精灵图，须在叶绿的战斗画面截取'
          : surfs ? '上水途中遇到野生宝可梦时，可能在判闪之前误投一球，须先实机量出抓捕菜单出现的时间'
          : p.options?.mysteryGiftEnabled && category !== 'Event' ? '存档开启过神秘礼物，继续菜单多出一行，缺少这种继续菜单的实录画面' : null;
        const verified = game === 'fr_nx2' && category === 'Grass' && location === 'Cerulean Cave 1F';
        return r({ canRun: !reason, reason, ...(!reason && !verified && { unverified: true }) });
      }
      case 'frlg.run': {
        if (this.devices.easycon.status !== 'connected' || this.devices.video.status !== 'connected') throw new Error('请先连接视频源与伊机控');
        if (this.script.status !== 'idle' && this.script.status !== 'error') throw new Error('已有脚本正在运行');
        const id = ++this.frlgReplay, { unverified } = await this.request('frlg.eligibility', { request: p.request, options: p.options });
        await new Promise((resolve) => setTimeout(resolve, 600));
        // 与桌面一致：准备期间点了停止就不再启动。
        if (id !== this.frlgReplay) throw Object.assign(new Error('已停止，本次运行未启动。'), { code: 'STOPPED' });
        this.claimScript('火红叶绿', '', false, unverified);
        this.replayFrlg(sampleFrlgRun(p.continuousCalibration ? 'continuous' : p.verifyCalibration ? 'verify' : 'single', sampleFrlgOptions().species.indexOf(p.request.pokemon), p.request.pokemon, !!p.options?.soundDevice?.trim()), id, p.request, unverified);
        return r({ runId: `F${id}`, project: 'frlg/native-runs/样例', plan: null, seedMode: 2, ...(unverified && { unverified }) });
      }
      case 'app.rendererReady': {
        // 制作视频时不提示，避免入镜。
        if (this.startupCheckDue && !this.filming) setTimeout(() => this.emit({ type: 'app.updateAvailable', result: { ...SAMPLE_UPDATE }, announce: true }), 0);
        this.startupCheckDue = false;
        return r(undefined);
      }
      case 'transfer.cancel':
      case 'records.cancelTransfer':
      case 'logs.cancelTransfer': return r({ cancelled: false });
      case 'app.getUpdateSettings': return r({ ...this.updateSettings });
      case 'app.saveUpdateSettings':
        this.updateSettings.autoCheck = p.autoCheck;
        try { globalThis.localStorage?.setItem(UPDATE_SETTINGS_KEY, JSON.stringify(this.updateSettings)); } catch { /* 无法持久化时只在本页有效。 */ }
        return r({ ...this.updateSettings });
      case 'app.openRelease': return r({ ok: true });
      case 'app.checkUpdate':
        return r({ ...SAMPLE_UPDATE });
      case 'notify.getSettings': return r({ ...this.systemNotify });
      case 'notify.saveSettings':
        this.systemNotify = { enabled: p.enabled };
        return r({ ...this.systemNotify });
      case 'notify.getQqSettings': return r({ ...this.qqNotify });
      case 'notify.saveQqSettings': {
        const { secret, ...settings } = p as Commands['notify.saveQqSettings']['req'];
        const hasSecret = !!secret || (settings.appId === this.qqNotify.appId && this.qqNotify.hasSecret);
        const sameApp = settings.appId === this.qqNotify.appId;
        this.qqNotify = { ...this.qqNotify, ...settings, hasSecret,
          ...(!sameApp ? { userBound: false, groupBound: false, userEnabled: false, groupEnabled: false } : {}) };
        return r({ ...this.qqNotify });
      }
      case 'notify.verifyQq': return r({ ok: false, error: '样例不连接 QQ，请在桌面版中验证凭据。' });
      case 'notify.startQqBinding':
        // SPEC-16: 浏览器样例没有官方网关会话，不能签发验证码或假装绑定成功。
        this.qqBinding = { ok: false, kind: p.kind, status: 'failed', remainingSeconds: 0, generation: 0, error: '样例不连接 QQ，请在桌面版中绑定。' };
        return r({ ...this.qqBinding });
      case 'notify.getQqBinding': return r({ ...this.qqBinding });
      case 'notify.cancelQqBinding':
        this.qqBinding = { ok: true, status: 'cancelled', remainingSeconds: 0, generation: 0 };
        return r({ ...this.qqBinding });
      case 'notify.testQq': return r({ ok: false, error: '样例不连接 QQ，请在桌面版中测试。' });
      case 'notify.test':
        return r({ ok: true });
    }
    throw new Error('样例后端未实现：' + String(cmd));
  }
}
