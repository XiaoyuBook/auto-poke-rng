import { afterEach, describe, expect, it } from 'vitest';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import type { ActivityBlocker, LogEntry, StopCode, StopReport, TaskKind, TidOutcome } from '../contract/types';
import { controllerOccupied, frlgPreparing, gameSwitchLocked, getState, setState, type AppState, type TaskView } from '../store';
import { LogLine, Monitor, Rail } from './Shell';
import { LogModal } from './FullLogModal';
import { reportTone, type ReportTone } from './run';

const initial = getState();
afterEach(() => setState(() => initial));

const rail = () => renderToStaticMarkup(createElement(Rail, { onPreview: () => {} }));
const gameButton = (html: string, id: string) => html.match(new RegExp(`<button[^>]*data-game="${id}"[^>]*>`))?.[0] ?? '';
const frlgBlocker: ActivityBlocker = { id: 'interactive', kind: 'script', label: '火红叶绿准备中', stage: 'preparing', cancellable: true };
const scriptBlocker: ActivityBlocker = { ...frlgBlocker, label: '脚本运行', stage: 'running' };

/** 让切换器锁住的各种状态（FR-34）：任务、脚本的每个非空闲阶段、控制器被占、火红叶绿准备期与本窗口刚发出的启动。 */
const LOCKS: Array<[string, (s: AppState) => Partial<AppState>]> = [
  ['任务准备中', () => ({ task: { status: 'preparing' } as AppState['task'] })],
  ['脚本运行', (s) => ({ script: { ...s.script, status: 'running' } })],
  ['脚本暂停', (s) => ({ script: { ...s.script, status: 'paused' } })],
  ['脚本暂停中', (s) => ({ script: { ...s.script, status: 'pausing' } })],
  ['脚本停止中', (s) => ({ script: { ...s.script, status: 'stopping' } })],
  ['控制器被编辑器占用', (s) => ({ devices: { ...s.devices, easycon: { ...s.devices.easycon, busyBy: 'editor' } } })],
  ['火红叶绿准备期', (s) => ({ activity: { ...s.activity, busy: true, blockers: [frlgBlocker] } })],
  ['火红叶绿启动请求在途', () => ({ frlgStarting: true })],
];

describe('火红叶绿的侧栏与监视器（FR-34）', () => {
  it.each(LOCKS)('%s 时切换器禁用其他游戏并显示原因', (_, patch) => {
    setState((s) => ({ ...patch(s), ui: { ...s.ui, game: 'frlg', popover: 'game' } }));
    expect(gameSwitchLocked(getState())).toBe(true);
    const html = rail();
    expect(gameButton(html, 'bdsp')).toMatch(/\sdisabled=""/);
    expect(gameButton(html, 'frlg')).not.toMatch(/\sdisabled=""/);
    expect(html).toContain('data-testid="game-locked"');
  });

  it('空闲时可以切换，不显示锁定提示；普通脚本运行项不算火红叶绿准备期', () => {
    setState((s) => ({ ui: { ...s.ui, game: 'frlg', popover: 'game' } }));
    const html = rail();
    expect(gameButton(html, 'bdsp')).not.toMatch(/\sdisabled=""/);
    expect(html).not.toContain('game-locked');
    expect(frlgPreparing({ ...getState(), activity: { busy: true, mode: 'normal', blockers: [scriptBlocker] } })).toBe(false);
  });

  it('性质：锁定 = 控制器被占用 或 火红叶绿准备期，任意组合都成立', () => {
    for (let mask = 0; mask < 1 << LOCKS.length; mask += 1) {
      let state = { ...initial };
      LOCKS.forEach(([, patch], i) => { if (mask & (1 << i)) state = { ...state, ...patch(state) }; });
      expect(gameSwitchLocked(state), String(mask)).toBe(controllerOccupied(state) || frlgPreparing(state));
      expect(gameSwitchLocked(state), String(mask)).toBe(mask !== 0);
    }
  });

  it('两款游戏各自显示自己的存档坞，眼睛识别开关只在珍钻复刻显示', () => {
    for (const game of ['bdsp', 'frlg'] as const) {
      setState((s) => ({
        devices: { ...s.devices, video: { status: 'connected', sourceWidth: 1920, sourceHeight: 1080 } },
        saves: { active: 'b', saves: [{ id: 'b', name: '钻石档', version: 'BD', tid: 1, sid: 2, layout: {} }] },
        frlgSaves: { active: 'f', saves: [{ id: 'f', name: '叶绿档', game: 'lg_jpn_nx2', tid: 3, sid: 4 }] },
        ui: { ...s.ui, game, eyeInfo: true },
      }));
      const html = rail();
      expect(html.includes('data-testid="saves-dock"'), game).toBe(true);
      // 存档按游戏分开：珍钻复刻不显示火红叶绿的存档，反之亦然。
      expect(html.includes('钻石档'), game).toBe(game === 'bdsp');
      expect(html.includes('叶绿档'), game).toBe(game === 'frlg');
      if (game === 'frlg') expect(html).toContain('叶绿日文版，Switch 2');
      const monitor = renderToStaticMarkup(createElement(Monitor, { onPreview: () => {} }));
      expect(monitor.includes('data-testid="mon-eye-info"'), game).toBe(game === 'bdsp');
      expect(monitor.includes('data-testid="mon-score"'), game).toBe(game === 'bdsp');
    }
  });

  it('火叶日志来源在实时日志与完整日志筛选里都显示中文', () => {
    const entry: LogEntry = { id: 1, ts: 0, level: 'info', source: 'frlg', text: '阶段输出' };
    expect(renderToStaticMarkup(createElement(LogLine, { l: entry }))).toContain('火叶');
    expect(renderToStaticMarkup(createElement(LogModal))).toContain('<option value="frlg">火叶</option>');
  });
});

describe('脚本页的搜图标签入口（P3）', () => {
  it('只在导航里有搜图标签页的游戏显示', async () => {
    const { ScriptPage } = await import('../pages/Tools');
    for (const game of ['bdsp', 'frlg'] as const) {
      setState((s) => ({ ui: { ...s.ui, game } }));
      const html = renderToStaticMarkup(createElement(ScriptPage));
      expect(html.includes('data-testid="script-labels"'), game).toBe(game === 'bdsp');
    }
  });
});

const ALL_STOP_CODES: readonly StopCode[] = [
  'user', 'userStopped', 'completed',
  'shinyFound', 'starterShiny', 'reverseGuard',
  'noCandidate', 'named',
  'starterUnknown', 'deviceLost', 'scriptError', 'sameSeedNoCandidate', 'missedTrigger', 'captureExhausted',
];
const ALL_TID_OUTCOMES: readonly (TidOutcome | undefined)[] = [
  undefined, 'named', 'noCandidate', 'captureExhausted', 'missedTrigger', 'userStopped', 'deviceLost', 'scriptError',
];
// 独立期望表，不从生产 TONE 推导（R.3）。userStopped 与 user 同属中性主动停止，不套用出闪金星（warn）或异常红点（bad）。
const EXPECTED_STOP_TONE: Record<StopCode, ReportTone> = {
  completed: 'good',
  noCandidate: 'good',
  named: 'good',
  shinyFound: 'warn',
  starterShiny: 'warn',
  reverseGuard: 'warn',
  user: '',
  userStopped: '',
  starterUnknown: 'bad',
  deviceLost: 'bad',
  scriptError: 'bad',
  sameSeedNoCandidate: 'bad',
  missedTrigger: 'bad',
  captureExhausted: 'bad',
};

const navButton = (html: string, nav: string) =>
  html.match(new RegExp(`<button[^>]*data-nav="${nav}"[^>]*>[\\s\\S]*?</button>`))?.[0] ?? '';

const makeTask = (kind: TaskKind, status: TaskView['status'], report?: Pick<StopReport, 'code' | 'outcome'>): TaskView => ({
  runId: '1',
  kind,
  startPoint: 'script',
  loop: { kind: 'once' },
  startedAt: 1,
  status,
  round: 1,
  phase: 'idle',
  phaseLabel: '空闲',
  timeline: [],
  history: [],
  ...(report && {
    report: {
      runId: '1', round: 1, phase: 'idle', code: report.code, ...(report.outcome ? { outcome: report.outcome } : {}),
      title: '停机', detail: '', evidence: [], candidateIds: [], suggestions: [],
    },
  }),
});

describe('终态色调与侧栏红点真源统一（E-01 / #127）', () => {
  it('属性：全部 14×8 终态组合下 reportTone 与侧栏圆点唯一对齐，outcome 优先于 code', () => {
    let checked = 0;
    for (const code of ALL_STOP_CODES) {
      for (const outcome of ALL_TID_OUTCOMES) {
        const expected = EXPECTED_STOP_TONE[outcome ?? code];
        const report = { code, ...(outcome ? { outcome } : {}) };
        const label = `${code}/${outcome ?? 'none'}`;
        expect(reportTone(report), `tone:${label}`).toBe(expected);
        for (const kind of ['hunt', 'tid'] as const) {
          setState((s) => ({ ui: { ...s.ui, game: 'bdsp' }, task: makeTask(kind, 'stopped', report) }));
          const html = rail();
          const own = navButton(html, kind);
          const other = navButton(html, kind === 'tid' ? 'hunt' : 'tid');
          expect(own, `rail:${kind}:${label}`).toContain(expected === 'bad' ? 'class="live bad"' : 'class="live stopped"');
          expect(other, `other:${kind}:${label}`).not.toContain('class="live');
        }
        checked += 1;
      }
    }
    expect(checked).toBe(112);
  });

  it('反例回归：同 code 仅换 outcome 切换侧栏红点；非终态、缺报告与御三家映射均不误报红点', () => {
    // 最小反例：noCandidate 缺 outcome 仍为 good；userStopped 为中性停止而非金星或红点。
    expect(reportTone({ code: 'noCandidate' })).toBe('good');
    expect(reportTone({ code: 'named' })).toBe('good');
    expect(reportTone({ code: 'userStopped' })).toBe('');

    // 同为 completed，仅 outcome 变化即切换侧栏圆点。
    setState((s) => ({ ui: { ...s.ui, game: 'bdsp' }, task: makeTask('tid', 'stopped', { code: 'completed', outcome: 'captureExhausted' }) }));
    expect(navButton(rail(), 'tid')).toContain('class="live bad"');
    setState((s) => ({ ui: { ...s.ui, game: 'bdsp' }, task: makeTask('tid', 'stopped', { code: 'completed', outcome: 'named' }) }));
    expect(navButton(rail(), 'tid')).toContain('class="live stopped"');

    // 御三家任务映射到 hunt 导航；缺 report 的已停止态与运行中各阶段均不亮红点。
    setState((s) => ({ ui: { ...s.ui, game: 'bdsp' }, task: makeTask('starter', 'stopped', { code: 'starterShiny' }) }));
    expect(navButton(rail(), 'hunt')).toContain('class="live stopped"');
    setState((s) => ({ ui: { ...s.ui, game: 'bdsp' }, task: makeTask('hunt', 'stopped') }));
    expect(navButton(rail(), 'hunt')).toContain('class="live stopped"');
    for (const status of ['preparing', 'running', 'cancelling', 'releasing'] as const) {
      setState((s) => ({ ui: { ...s.ui, game: 'bdsp' }, task: makeTask('hunt', status, { code: 'deviceLost' }) }));
      const own = navButton(rail(), 'hunt');
      expect(own, status).toContain('class="live "');
      expect(own, status).not.toContain('live bad');
      expect(own, status).not.toContain('live stopped');
    }
  });
});
