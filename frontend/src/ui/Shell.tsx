import { memo, useEffect, useMemo, useRef, useState } from 'react';
import { recentLogs } from '../lib/logs';
import type { Commands, ControllerStick, LinkStatus, LogEntry, LogSource, VideoState } from '../contract/types';
import { switchGame, api, closeVirtualPad, frlgPreparing, frlgRunning, controllerOccupied, etaNow, gameSwitchLocked, handleVirtualPadShortcut, isBlinkPhase, navigate, openLog, refreshDevices, savePreferences, setUi, syncControllerKeyboard, taskStopping, shallow, toast, toggleVirtualPad, useStore, getState, setState, type AppState, pastTrigger, targetEtaNow } from '../store';
import { BaseColorPanel } from './BaseColor';
import { I, Spinner } from './icons';
import { Popover, useNow, Modal, Seg } from './common';
import { applyHintMode, saveHintMode, type HintMode } from '../lib/hints';
import { QqNotifyPanel } from './QqNotifyPanel';
import { setSideSlot } from './handoff';
import { LivePicture } from './LivePicture';
import { JoyConPad } from './JoyConPad';
import { usePadGestures } from '../lib/pad-gestures';
import controllerDiagram from '../assets/vpad/controller_bg.png';
import { fmtClock, fmtDuration, tid6 } from '../lib/format';
import { spName } from '../data/game';
import { GAMES, findNavMeta, gameById } from '../data/games';
import { isTauri } from '../desktop/backend';
import { windowDragStart } from '../desktop/window-chrome';
import { errorText } from '../lib/frames';
import { stepZoomFactor, ZOOM_MAX, ZOOM_MIN, type ZoomShortcutKey } from '../lib/workspace-layout';
import { FrlgSavesDock, SavesDock } from './Saves';
import { probeEasyCon, probeFailureText, quickConnect, quickConnectSummary } from '../lib/device-connect';

const SRC_LABEL: Record<LogSource, string> = { app: '应用', hunt: '定点', tid: 'TID', capture: '捕捉', ocr: 'OCR', video: '视频', easycon: '伊机控', script: '脚本', frlg: '火叶' };
/** 后端内部模块日志（如 Delay 基线迁移）不在筛选枚举内，但实时日志行需显示可读中文来源。 */
const EXTRA_SRC_LABEL: Record<string, string> = { delay: '校准' };

// ───────────────────────── 左侧导航 ─────────────────────────
/** 侧栏顶部的游戏切换器。规划中的游戏只展示、按钮原生禁用；制作视频（?mode=record）时不显示规划中的游戏，避免成片预告未上线内容。 */
function GameSwitcher() {
  const open = useStore((s) => s.ui.popover === 'game');
  const record = useStore((s) => s.ui.record);
  const currentGame = gameById(useStore((s) => s.ui.game));
  // 任务、脚本（含暂停、停止中）或火红叶绿准备期间不切换游戏，避免离开唯一的停止入口。
  const busy = useStore(gameSwitchLocked);
  const ref = useRef<HTMLButtonElement>(null);
  const close = () => setUi({ popover: null });
  return (
    <div className="rail-brand" onMouseDown={windowDragStart}>
      <button
        ref={ref}
        type="button"
        className={'game-switch' + (open ? ' open' : '')}
        onClick={() => setUi({ popover: open ? null : 'game' })}
        aria-label={`切换游戏，当前：${currentGame.name}`}
        aria-haspopup="dialog"
        aria-expanded={open}
        title={`切换游戏，当前：${currentGame.name}`}
        data-testid="game-switcher"
        data-tour="shell-game-switcher"
      >
        <img src="./icon.png" alt="" />
        <span className="t">{currentGame.name}</span>
        <svg className="game-switch-chev" width="9" height="12" viewBox="0 0 9 12" aria-hidden="true"><path d="m1 4.5 3.5-3.5L8 4.5M1 7.5 4.5 11 8 7.5" stroke="currentColor" strokeWidth="1.4" fill="none" /></svg>
      </button>
      <Popover open={open} onClose={close} anchorRef={ref} className="game-pop">
        <div className="menu game-menu" role="dialog" aria-label="切换游戏" data-testid="game-menu">
          {busy && <div className="game-lock" role="status" data-testid="game-locked">任务运行或准备期间不可切换游戏</div>}
          {GAMES.filter((game) => !record || game.available).map((game) => {
            const current = game.id === currentGame.id;
            const pick = () => {
              if (current || busy) return close();
              switchGame(game.id, game.nav[0].items[0].p);
            };
            return (
              <button key={game.id} type="button" className={current ? 'on' : ''} disabled={!game.available || (busy && !current)} aria-current={current ? 'true' : undefined} onClick={pick} title={!current && busy && game.available ? '任务运行或准备期间不可切换游戏' : undefined} data-game={game.id}>
                <span className="game-l"><b>{game.name}</b><small>{game.sub}</small></span>
                {current ? <I.check s={17} className="sig" /> : !game.available && <span className="game-soon">规划中</span>}
              </button>
            );
          })}
        </div>
      </Popover>
    </div>
  );
}

export function Rail({ onScene, onPreview }: { onScene?: (id: string) => void; onPreview: () => void }) {
  const { page, sample, version, devices, popover, record } = useStore(
    (s) => ({ page: s.nav.page, sample: s.sample, version: s.version, devices: s.devices, popover: s.ui.popover, record: s.ui.record }),
    shallow,
  );
  const task = useStore((s) => (s.task ? { kind: s.task.kind, status: s.task.status, code: s.task.report?.code } : null), (a, b) => JSON.stringify(a) === JSON.stringify(b));
  const scriptBusy = useStore((s) => s.script.status === 'running' || s.script.status === 'paused');
  const frlgBusy = useStore((s) => frlgRunning(s) || frlgPreparing(s));
  const vRef = useRef<HTMLButtonElement>(null);
  const eRef = useRef<HTMLButtonElement>(null);
  const sRef = useRef<HTMLButtonElement>(null);
  const close = () => setUi({ popover: null });
  const v = devices.video;
  const e = devices.easycon;
  const game = gameById(useStore((s) => s.ui.game));
  const meta = findNavMeta(page, game);
  const warnDisconnected = !meta.offline;
  const dotCls = (st: LinkStatus) => (
    st === 'connected' ? 'ok'
      : st === 'connecting' ? 'busy'
        : st === 'error' ? 'bad'
          : warnDisconnected ? 'warn' : ''
  );
  const statusTone = (st: LinkStatus) => (
    st === 'connected' ? 'connected'
      : st === 'error' ? 'bad'
        : st === 'disconnected' && warnDisconnected ? 'warn'
          : 'muted'
  );
  return (
    <aside className="rail" aria-label="主导航">
      <GameSwitcher />
      <nav className="rail-nav" aria-label="功能导航">
        {game.nav.map((g) => (
          <div key={g.g} style={{ display: 'contents' }}>
            <h6>{g.g}</h6>
            {g.items.map((it) => {
              const Ic = I[it.ic];
              const live = task && ((it.p === 'hunt' && task.kind !== 'tid') || (it.p === 'tid' && task.kind === 'tid'));
              return (
                <button key={it.p} className={'nav ' + (page === it.p ? 'on' : '')} onClick={() => navigate(it.p)} title={it.l} data-nav={it.p} data-tour={`nav-${it.p}`}>
                  <Ic s={16} />
                  <span className="lbl-t">{it.l}</span>
                  {live && <i className={'live ' + (task!.status === 'stopped' ? (task!.code === 'user' || task!.code === 'completed' ? 'stopped' : 'bad') : '')} />}
                  {((it.p === 'script' && scriptBusy && !frlgBusy) || (it.p === 'frlg' && frlgBusy)) && <i className="live" />}
                </button>
              );
            })}
          </div>
        ))}
      </nav>
      <div className="rail-dock" data-tour="device-dock">
        {/* 玩家存档按游戏分开：珍钻复刻（BD/SP 与脚本布局）与火红叶绿（版本、语言、机型）各有一份。 */}
        {game.id === 'bdsp' && <SavesDock />}
        {game.id === 'frlg' && <FrlgSavesDock />}
        <button
          ref={vRef}
          className={'dock-row ' + (popover === 'video' ? 'open ' : '') + statusTone(v.status)}
          onClick={() => setUi({ popover: popover === 'video' ? null : 'video' })}
          data-testid="chip-video"
          aria-label="视频源"
          aria-expanded={popover === 'video'}
          title={v.error || `视频源：${v.status === 'connected' ? (v.sourceHeight ? `${v.sourceHeight}p` : '已连接') : LINK_LABEL[v.status]}`}
        >
          <I.tv s={20} className={'dock-ic ' + dotCls(v.status)} />
          <b className="dock-s">{v.status === 'connected' ? (v.sourceHeight ? `${v.sourceHeight}p` : '已连接') : LINK_LABEL[v.status]}</b>
        </button>
        <button
          ref={eRef}
          className={'dock-row ' + (popover === 'easycon' ? 'open ' : '') + statusTone(e.status)}
          onClick={() => setUi({ popover: popover === 'easycon' ? null : 'easycon' })}
          data-testid="chip-easycon"
          aria-label="伊机控"
          aria-expanded={popover === 'easycon'}
          title={e.error || `伊机控：${e.status === 'connected' && e.port ? e.port : LINK_LABEL[e.status]}`}
        >
          <I.gamepad s={20} className={'dock-ic ' + dotCls(e.status)} />
          <b className="dock-s">{e.status === 'connected' && e.port ? e.port : LINK_LABEL[e.status]}</b>
        </button>
        <Popover open={popover === 'video'} onClose={close} anchorRef={vRef} className="dock-pop" style={{ width: 'min(340px, calc(100vw - 24px))' }}>
          <VideoPanel onPreview={onPreview} />
        </Popover>
        <Popover open={popover === 'easycon'} onClose={close} anchorRef={eRef} className="dock-pop" style={{ width: 'min(320px, calc(100vw - 24px))' }}>
          <EasyConPanel />
        </Popover>
      </div>
      <div className="rail-foot">
        {import.meta.env.DEV && sample && onScene && !record && (
          <div className="rail-sample">
            <button ref={sRef} className="sample-badge" onClick={() => setUi({ popover: popover === 'sample' ? null : 'sample' })} title="开发预览：所有数据取自本地样例" data-testid="sample-badge">
              样例数据
            </button>
            <Popover open={popover === 'sample'} onClose={close} anchorRef={sRef} className="sample-pop">
              <div className="pop-h">场景回放</div>
              <div className="pop-b"><p>数据取自本地样例，仅见于开发预览，桌面版不显示此菜单。</p></div>
              <div className="menu">
                {[
                  ['setup', '定点：尚缺撞闪脚本'],
                  ['capture', '定点：测种'],
                  ['waiting', '定点：第 4 轮，等待触发帧'],
                  ['shiny', '定点：撞闪脚本运行中'],
                  ['ocr', '定点：OCR 判闪'],
                  ['guard', '定点：反查保护停机'],
                  ['starter', '御三家：推进对话'],
                  ['starterUnknown', '御三家：未判定停机'],
                  ['tid', 'TID：等待触发帧'],
                  ['tidDone', 'TID：取名脚本已执行'],
                  ['fresh', '首次使用：设备未连接'],
                ].map(([id, l]) => (
                  <button key={id} onClick={() => { close(); onScene(id); }} data-scene={id}>{l}</button>
                ))}
              </div>
            </Popover>
          </div>
        )}
        <QuickConnect />
        {version && <span className="rail-ver">v{version.split('-')[0]}</span>}
      </div>
    </aside>
  );
}

// ───────────────────────── 顶部 ─────────────────────────
export function TopBar({ onPreview, monitorOpen, onToggleMonitor }: { onPreview: () => void; monitorOpen: boolean; onToggleMonitor: () => void }) {
  const { task, onRunPage, popover, unseenWarn, notify } = useStore(
    (s) => ({ task: s.task, onRunPage: s.ui.runPage, popover: s.ui.popover, unseenWarn: s.unseenWarn, notify: s.notify }),
    shallow,
  );
  const nRef = useRef<HTMLButtonElement>(null);
  const bRef = useRef<HTMLButtonElement>(null);
  const hRef = useRef<HTMLButtonElement>(null);
  const close = () => setUi({ popover: null });
  return (
    <header className="top" onMouseDown={windowDragStart}>
      <div className="top-center">
        {/* 信标只在离开运行页后出现：运行页自己就是这些信息的全尺寸版本。 */}
        {task && !onRunPage ? (
          <RunBeacon />
        ) : (
          <button
            className="cmd-trigger"
            onClick={() => setUi({ modal: 'command', popover: null })}
            title="跳转至页面、设备或操作（Ctrl+K）"
            data-testid="cmd-trigger"
          >
            <span className="cmd-l">
              <I.search s={13} />
              <span className="ellipsis">搜索页面与操作</span>
            </span>
            <kbd>Ctrl K</kbd>
          </button>
        )}
      </div>

      <div className="top-tools">
        {isTauri && (
          <button className="btn ghost icon top-ic" title="独立预览" aria-label="独立预览" onClick={onPreview} data-testid="btn-preview">
            <I.ext s={15} />
          </button>
        )}
        <button className={'btn icon top-ic ' + (monitorOpen ? 'on' : 'ghost')} title="视频与日志" aria-label="视频与日志" onClick={onToggleMonitor} data-testid="toggle-monitor">
          <I.layout s={15} />
        </button>
        <button ref={bRef} className="btn ghost icon top-ic" title="底色" aria-label="底色" aria-expanded={popover === 'base'} onClick={() => setUi({ popover: popover === 'base' ? null : 'base' })} data-testid="btn-base">
          <I.palette s={15} />
        </button>
        <button ref={nRef} className="btn ghost icon top-ic" title="通知" aria-label="通知" aria-expanded={popover === 'notify'} onClick={() => setUi({ popover: popover === 'notify' ? null : 'notify' })} style={{ position: 'relative' }}>
          <I.bell s={15} />{(notify.enabled || notify.qqEnabled) && <i className="top-dot" />}
        </button>
        <button ref={hRef} className="btn ghost icon top-ic" title="帮助、日志与更新" aria-label="帮助、日志与更新" onClick={() => setUi({ popover: popover === 'help' ? null : 'help' })} style={{ position: 'relative' }}>
          <I.help s={15} />{unseenWarn > 0 && <b className="top-n num">{unseenWarn > 99 ? '99+' : unseenWarn}</b>}
        </button>
        {isTauri && <span className="top-sep" aria-hidden="true" />}
        {isTauri && <WindowControls />}
        <Popover open={popover === 'notify'} onClose={close} anchorRef={nRef} className="top-pop scroll" style={{ width: 'min(420px, calc(100vw - 24px))' }}>
          <DesktopNotifyPanel />
          <QqNotifyPanel desktop={isTauri} />
        </Popover>
        <Popover open={popover === 'base'} onClose={close} anchorRef={bRef} className="top-pop scroll" style={{ width: 'min(400px, calc(100vw - 24px))' }}>
          <BaseColorPanel />
        </Popover>
        <Popover open={popover === 'help'} onClose={close} anchorRef={hRef} className="top-pop" style={{ width: 300 }}>
          <HelpMenu />
        </Popover>
      </div>
    </header>
  );
}

/** 顶部运行信标：任意页面都能看到本轮在等什么、还剩多久 */
function RunBeacon() {
  const task = useStore((s) => s.task);
  // SPEC-03/14：信标在捕获阶段就已挂载，不能用上次定时刷新时刻计算新进度。
  useNow(200, !!task?.progress);
  if (!task) return null;
  const p = task.progress;
  // 过了触发帧改为倒数到目标 Adv；进度条表示等待触发，此时保持已满。
  const past = pastTrigger(task);
  const eta = past ? targetEtaNow(p) : etaNow(p);
  const pageOfTask = task.kind === 'tid' ? 'tid' : 'hunt';
  const total = p ? Math.max(1, p.triggerAdv - p.waitStartAdv) : 1;
  const done = past ? 1 : p ? Math.min(1, Math.max(0, (p.currentAdv - p.waitStartAdv) / total)) : 0;
  const cls = taskStopping(task) ? 'stopping' : task.status === 'stopped' ? 'stopped' : '';
  const label = taskStopping(task) ? '正在停止…' : task.status === 'preparing' ? '正在准备…' : task.status === 'stopped' ? task.report?.title ?? '已停止' : `第 ${task.round} 轮，${task.phaseLabel}`;
  return (
    <button className={'beacon ' + cls} onClick={() => navigate(pageOfTask)} title="返回任务页" data-testid="beacon" data-tour="shell-beacon">
      {task.status === 'running' ? <span className="dot sig" style={{ animation: 'blink calc(1.4s * var(--motion-scale)) infinite' }} /> : taskStopping(task) || task.status === 'preparing' ? <Spinner s={12} /> : <I.warn s={14} className="gold" />}
      <span className="ph-t"><b>{task.kind === 'tid' ? 'TID' : task.kind === 'starter' ? '御三家' : '定点'}</b>{label}</span>
      {p && task.status === 'running' && <span className="cd num">{fmtDuration(eta)}</span>}
      {task.status === 'running' && task.capture && isBlinkPhase(task.phase) && <span className="cd num">{task.capture.done}/{task.capture.total}</span>}
      <I.chevron s={14} className="dim" />
      {p && <span className="bfill" style={{ width: `${done * 100}%` }} />}
    </button>
  );
}

const LINK_LABEL: Record<LinkStatus, string> = { disconnected: '未连接', connecting: '连接中', connected: '已连接', error: '连接异常' };

/**
 * 无边框主窗的最小化 / 最大化 / 关闭。只在 Tauri 宿主渲染。
 * 最大化状态以宿主返回值为准，窗口尺寸变化后重新查询（覆盖 Win+方向键和双击标题栏）。
 * 关闭按钮与系统关闭一致，由宿主拦截后进入排空流程。
 */
function WindowControls() {
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    let active = true;
    let timer: number | undefined;
    const sync = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        api().request('window.state', {}).then((state) => { if (active) setMaximized(state.maximized); }).catch(() => {});
      }, 80);
    };
    sync();
    window.addEventListener('resize', sync);
    return () => { active = false; window.clearTimeout(timer); window.removeEventListener('resize', sync); };
  }, []);
  const run = (command: 'window.minimize' | 'window.toggleMaximize' | 'window.close') => {
    api().request(command, {}).then((state) => setMaximized(state.maximized)).catch((err: unknown) => toast(errorText(err), 'error'));
  };
  return (
    <div className="win-ctl" data-testid="window-controls">
      <button type="button" className="win-btn" title="最小化" aria-label="最小化" onClick={() => run('window.minimize')}>
        <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M0 5.5h10" stroke="currentColor" /></svg>
      </button>
      <button type="button" className="win-btn" title={maximized ? '还原' : '最大化'} aria-label={maximized ? '还原' : '最大化'} onClick={() => run('window.toggleMaximize')}>
        {maximized
          ? <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true" fill="none" stroke="currentColor"><path d="M2.5 2.5V.5h7v7h-2" /><rect x=".5" y="2.5" width="7" height="7" /></svg>
          : <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true" fill="none" stroke="currentColor"><rect x=".5" y=".5" width="9" height="9" /></svg>}
      </button>
      <button type="button" className="win-btn close" title="关闭" aria-label="关闭" onClick={() => run('window.close')}>
        <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M.5.5l9 9M9.5.5l-9 9" stroke="currentColor" /></svg>
      </button>
    </div>
  );
}

async function runQuickConnect() {
  const result = await quickConnect(api(), getState().devices, () => refreshDevices());
  const summary = quickConnectSummary(result);
  if (summary.text) toast(summary.text, summary.ok ? 'good' : 'error', summary.ok ? 3600 : 6000);
}

/** 一键连接上次使用的视频源和伊机控；伊机控上次端口连不上时自动逐个串口查找。 */
function QuickConnect() {
  const { video, easycon } = useStore((s) => ({ video: s.devices.video.status, easycon: s.devices.easycon.status }), shallow);
  const { pending, act } = useDeviceAction();
  const busy = pending || video === 'connecting' || easycon === 'connecting', all = video === 'connected' && easycon === 'connected';
  return (
    <button type="button" className={'dock-link' + (all ? ' all' : '')} disabled={busy || all} data-testid="dock-quick-connect"
      title={all ? '视频源与伊机控均已连接' : '连接上次使用的视频源与伊机控；原串口无应答时，自动查找伊机控'} aria-label={all ? '设备均已连接' : '连接上次设备'} onClick={() => act(runQuickConnect)}>
      {busy ? <Spinner s={14} /> : all ? <I.check s={14} /> : <I.plug s={14} />}<span>{busy ? '连接中' : all ? '均已连接' : '快速连接'}</span>
    </button>
  );
}

function useDeviceAction() {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  const working = useRef(false);
  const act = async (action: () => Promise<unknown>) => {
    if (working.current) return;
    working.current = true;
    setPending(true);
    setError('');
    try {
      await action();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      working.current = false;
      setPending(false);
    }
  };
  return { pending, error, act };
}

/** 面板标题右侧的连接状态。 */
function LinkState({ status }: { status: LinkStatus }) {
  return <small><i className={'dot ' + (status === 'connected' ? 'ok' : status === 'error' ? 'bad' : status === 'connecting' ? 'busy' : '')} />{LINK_LABEL[status]}</small>;
}

function VideoPanel({ onPreview }: { onPreview: () => void }) {
  const { video, cameras, videoPreference } = useStore((s) => s.devices);
  const [selected, setSelected] = useState('');
  const [apiSel, setApi] = useState<NonNullable<VideoState['api']>>(video.api ?? videoPreference?.api ?? 'auto');
  const { pending, error, act } = useDeviceAction();
  useEffect(() => { if (isTauri) act(() => refreshDevices(apiSel)); }, []);
  const device = [selected, video.device, videoPreference?.device].find((value) => value && cameras.includes(value)) ?? cameras[0] ?? '';
  const connected = video.status === 'connected';
  const busy = pending || video.status === 'connecting';
  const changed = device !== video.device || apiSel !== video.api;
  const message = error || video.error;
  return (
    <>
      <div className="pop-h" data-tour="video-panel">视频源<LinkState status={video.status} /></div>
      <div className="pop-b col">
        {connected && <p className="num">{[
          changed && video.device ? `当前使用 ${video.device}` : '',
          video.sourceWidth && video.sourceHeight ? `画面 ${video.sourceWidth}×${video.sourceHeight}` : '',
          video.fps ? `每秒 ${video.fps} 帧` : '',
        ].filter(Boolean).join('，')}</p>}
        {message && <div className="callout warn" role="alert">{message}</div>}
        <div className="field"><label htmlFor="video-device">采集设备</label>
          <div className="row"><select id="video-device" className="sel grow" value={device} disabled={busy || !cameras.length} onChange={(e) => setSelected(e.target.value)}>
            {!cameras.length && <option value="">{apiSel === 'obs' ? '未发现 OBS 投影窗口' : '未发现视频设备'}</option>}
            {cameras.map((camera) => <option key={camera} value={camera}>{camera}</option>)}
          </select><button className="btn icon" title="刷新设备列表" aria-label="刷新设备列表" disabled={pending} onClick={() => act(() => refreshDevices(apiSel))}><I.refresh s={16} /></button></div>
        </div>
        <div className="field"><label>采集方式</label>
          <Seg label="采集方式" value={apiSel} onChange={(next) => { setApi(next); act(() => refreshDevices(next)); }} options={[
            { v: 'mf', l: 'MF', title: 'Media Foundation' }, { v: 'dshow', l: 'DirectShow' }, { v: 'auto', l: '自动' }, { v: 'obs', l: 'OBS 投影', title: '以 Windows 图形捕获（WGC）读取 OBS 投影窗口' },
          ]} />
        </div>
        <div className="row wrap pop-acts">
          {connected ? <button className="btn danger" disabled={pending} onClick={() => act(() => api().request('devices.disconnectVideo', {}))}>断开</button>
            : <button className="btn primary" disabled={busy || !device} onClick={() => act(() => api().request('devices.connectVideo', { device, api: apiSel }))}>{busy && <Spinner />}连接</button>}
          {(connected || video.device || video.status === 'error') && <button className="btn" disabled={busy || (!device && !video.device)} onClick={() => act(() => api().request('devices.reconnectVideo', device && changed ? { device, api: apiSel } : {}))}>{connected && changed && device ? '切换视频源' : '重新连接'}</button>}
          <span className="sp" />
          <button className="btn ghost" onClick={() => { setUi({ popover: null }); onPreview(); }}>独立预览<I.ext s={15} /></button>
        </div>
      </div>
    </>
  );
}

function EasyConPanel() {
  const { easycon, ports } = useStore((s) => s.devices);
  const pad = useStore((s) => s.ui.pad);
  const occupied = useStore(controllerOccupied);
  const recording = useStore((s) => s.script.recording ?? 'off');
  const [selected, setSelected] = useState('');
  const { pending, error, act } = useDeviceAction();
  useEffect(() => { if (isTauri && !ports.length) act(() => refreshDevices()); }, []);
  const port = ports.includes(selected) ? selected : ports.includes(easycon.port ?? '') ? easycon.port! : ports[0] ?? '';
  const connected = easycon.status === 'connected';
  const busy = pending || easycon.status === 'connecting';
  const changed = port !== easycon.port;
  const message = error || easycon.error;
  return (
    <>
      <div className="pop-h" data-tour="easycon-panel">伊机控<LinkState status={easycon.status} /></div>
      <div className="pop-b col">
        {message && <div className="callout warn" role="alert">{message}</div>}
        <div className="field"><label htmlFor="easycon-port">串口</label>
          <div className="row">
            <select id="easycon-port" className="sel grow" value={port} disabled={busy || !ports.length} onChange={(ev) => setSelected(ev.target.value)}>
              {!ports.length && <option value="">未发现串口</option>}
              {ports.map((p) => <option key={p} value={p}>{p}</option>)}
            </select>
            <button className="btn icon" title="刷新串口列表" aria-label="刷新串口列表" disabled={pending} onClick={() => act(() => refreshDevices())}><I.refresh s={16} /></button>
          </div>
        </div>
        <div className="row wrap pop-acts">
          {connected ? <button className="btn danger" disabled={pending} onClick={() => act(() => api().request('devices.disconnectEasyCon', {}))}>断开</button>
            : <button className="btn primary" disabled={busy || !port} onClick={() => act(() => api().request('devices.connectEasyCon', { port }))}>{busy && <Spinner />}连接</button>}
          {(connected || easycon.port || easycon.status === 'error') && <button className="btn" disabled={busy || (!port && !easycon.port)} onClick={() => act(() => api().request('devices.reconnectEasyCon', port && changed ? { port } : {}))}>{connected && changed && port ? '切换串口' : '重新连接'}</button>}
          {!connected && (
            <button className="btn" disabled={busy || !ports.length} title="不确定伊机控位于哪个串口时使用：逐一尝试，连接首个应答的串口" onClick={() => act(async () => {
              const latest = await refreshDevices();
              const result = await probeEasyCon(api(), latest.ports, latest.easycon.port);
              if (!result.port) throw new Error(probeFailureText(result));
              toast(`已自动连接伊机控：${result.port}`, 'good');
            })}>自动查找</button>
          )}
        </div>
        {easycon.busyBy && <div className="callout" role="status">{easycon.busyBy === 'editor' ? '脚本页的脚本正在运行' : easycon.busyBy === 'hunt' ? '定点任务的脚本正在运行' : '任务脚本正在运行'}</div>}
        {isTauri && connected && <p>{occupied
          ? '现在打开的虚拟手柄只显示正在发出的按键，不接管键盘。按 Esc 只关闭浮窗，不会停止运行。'
          : '启用虚拟手柄后，在其他软件中按下映射键亦会操控手柄。单击浮窗可转入待机，按 Esc 则关闭。'}</p>}
      </div>
      <div className="menu">
        <button disabled={!connected} onClick={() => { setUi({ popover: null }); toggleVirtualPad(); }}><I.pad s={18} />{pad ? '关闭虚拟手柄' : '打开虚拟手柄'}{!isTauri && <small>Esc 切换</small>}</button>
        <button onClick={() => setUi({ modal: 'keymap', popover: null })}><I.sliders s={18} />按键映射</button>
        {recording !== 'off' && <button disabled={pending} onClick={() => act(() => api().request('scripts.record', { action: 'stop' }))}><I.rec s={15} className="bad-t" />停止录制</button>}
        <button onClick={() => navigate('script')}><I.code s={18} />前往脚本页</button>
      </div>
    </>
  );
}

function DesktopNotifyPanel() {
  const enabled = useStore((s) => s.notify.enabled);
  const { act, error, pending } = useDeviceAction();
  useEffect(() => {
    act(async () => {
      const settings = await api().request('notify.getSettings', {});
      setState((state) => ({ notify: { ...state.notify, enabled: settings.enabled } }));
    });
  }, []);
  return <>
    <div className="pop-h" data-tour="notify-panel">系统通知</div>
    <div className="pop-b col">
      {error && <div className="callout warn" role="alert">{error}</div>}
      <label className="pop-sw"><span>任务结束时发送系统通知</span><input type="checkbox" className="switch" checked={enabled} disabled={pending} onChange={(event) => {
        const next = event.target.checked;
        act(async () => {
          const settings = await api().request('notify.saveSettings', { enabled: next });
          setState((state) => ({ notify: { ...state.notify, enabled: settings.enabled } }));
        });
      }} /></label>
      <div className="row"><button className="btn" disabled={pending} onClick={() => act(async () => {
        const result = await api().request('notify.test', {});
        if (!result.ok) throw new Error(result.error ?? '无法发送系统通知');
        toast('测试通知已发送', 'good');
      })}>发送测试通知</button></div>
    </div>
  </>;
}

function HelpMenu() {
  const unseen = useStore((s) => s.unseenWarn);
  const hints = useStore((s) => s.ui.hints);
  const setHints = (mode: HintMode) => {
    applyHintMode(mode);
    saveHintMode(mode);
    setUi({ hints: mode });
  };
  return (
    <div className="menu" data-tour="help-menu">
      <button onClick={() => openLog()}><I.log s={18} />完整日志{unseen > 0 && <small className="warn-t">{unseen} 条警告</small>}</button>
      <button onClick={() => {
        if (isTauri) api().request('app.openLogs', {}).catch((err: unknown) => toast(errorText(err), 'error'));
        else toast('样例：将打开 logs/ 目录');
        setUi({ popover: null });
      }}><I.folder s={18} />打开日志目录</button>
      <hr />
      <button onClick={() => setUi({ modal: 'update', popover: null })}><I.update s={18} />检查更新…</button>
      <button onClick={() => setUi({ modal: 'scale', popover: null })}><I.fit s={18} />界面缩放</button>
      <div className="menu-row" data-testid="hint-mode">
        <I.info s={18} />说明文字
        <Seg label="说明文字" value={hints} onChange={setHints} options={[{ v: 'concise', l: '简洁', title: '说明收于标签旁的图标，悬停可见' }, { v: 'detailed', l: '详细', title: '说明直接列于各项之下' }]} />
      </div>
      <hr />
      <button onClick={() => {
        if (isTauri) api().request('app.openGuide', {}).catch((err: unknown) => toast(errorText(err), 'error'));
        else window.open('https://github.com/XiaoyuBook/auto-bdsp-rng/blob/main/docs/USAGE.md', '_blank');
      }}><I.help s={18} />使用指南<small><I.ext s={14} /></small></button>
      {!isTauri && <button onClick={() => setUi({ modal: 'guide', popover: null })}><I.bell s={18} />QQ 通知教程</button>}
    </div>
  );
}

// ───────────────────────── 监视栏：视频 + 日志 ─────────────────────────
export function Monitor({ sideOnly, onCollapse, onPreview, cfg, hideVideo }: { cfg?: boolean; hideVideo?: boolean; /** 画面已在主区展开（OCR、搜图标签），这里整栏留给设置。 */ sideOnly?: boolean; onCollapse?: () => void; onPreview: () => void }) {
  const collapse = onCollapse && (
    <button className="btn ghost xs mon-collapse-btn" title="收起监看栏（右侧边缘可再展开）" aria-label="收起监看栏" onClick={onCollapse} data-testid="mon-collapse">
      <I.chevron s={13} />
    </button>
  );
  const { devices, stoppedPreserved } = useStore((s) => ({ devices: s.devices, stoppedPreserved: s.task?.status === 'stopped' && s.task.report?.framePreserved }), shallow);
  const video = devices.video;
  const connected = video.status === 'connected';
  if (sideOnly) return <aside className="mon side-only" aria-label="设置" data-testid="mon-side-only"><div className="mon-side" ref={setSideSlot} /></aside>;
  return (
    <aside className="mon" aria-label="视频与日志" data-testid="monitor">
      {!(cfg && hideVideo) && <div className="mon-video" style={{ aspectRatio: '16 / 9' }} data-tour="monitor-video">
        <LivePicture />
      </div>}
      {!(cfg && hideVideo) && <div className="mon-h mon-bar">
        {connected ? <span className="dim num">{devices.video.sourceWidth}×{devices.video.sourceHeight}</span> : <span className="dim">画面</span>}
        {stoppedPreserved && <span className="tag gold">已保存停机帧</span>}
        <span className="sp" />
        <button className="btn ghost xs" title="独立预览窗口" aria-label="独立预览窗口" onClick={onPreview}><I.ext s={13} /></button>
        {collapse}
      </div>}
      {cfg ? <div className="mon-side" ref={setSideSlot} /> : <LiveLog />}
    </aside>
  );
}

export function LiveLog() {
  const logs = useStore((s) => s.logs);
  const task = useStore((s) => (s.task ? { runId: s.task.runId, round: s.task.round } : null), (a, b) => a?.runId === b?.runId && a?.round === b?.round);
  const [src, setSrc] = useState<'all' | LogSource>('all');
  const [follow, setFollow] = useState(true);
  const list = useRef<HTMLDivElement>(null);
  const shown = useMemo(() => recentLogs(logs, src), [logs, src]);
  useEffect(() => {
    if (follow && list.current) list.current.scrollTop = list.current.scrollHeight;
  }, [shown, follow]);
  // 列表高度可能在首次提交后才由容器布局确定，或随窗口改变；跟随时保持停在最新一条。
  useEffect(() => {
    const el = list.current;
    if (!follow || !el || typeof ResizeObserver !== 'function') return;
    const observer = new ResizeObserver(() => { el.scrollTop = el.scrollHeight; });
    observer.observe(el);
    return () => observer.disconnect();
  }, [follow]);
  return (
    <div className="mon-log" data-tour="monitor-log">
      <div className="mon-h mon-log-h">
        <b>实时日志</b>
        <select className="sel sm mon-log-sel" aria-label="日志来源" value={src} onChange={(e) => setSrc(e.target.value as any)}>
          <option value="all">全部来源</option>
          {Object.entries(SRC_LABEL).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
        </select>
        <div className="mon-h-end">
          <label className="chk"><input type="checkbox" checked={follow} onChange={(e) => setFollow(e.target.checked)} />跟随</label>
          <button className="btn ghost xs" onClick={() => openLog(task ? { runId: task.runId, round: task.round } : src !== 'all' ? { source: src } : undefined)} title={task ? '查看本轮的完整日志' : '查看完整日志'}>完整<I.ext s={13} /></button>
        </div>
      </div>
      <div className="log-list" ref={list} onScroll={(e) => {
        const el = e.currentTarget;
        const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 12;
        if (!atBottom && follow) setFollow(false);
      }}>
        {shown.map((l) => <LiveLogLine key={l.id} l={l} offsetMinutes={new Date(l.ts).getTimezoneOffset()} />)}
        {!shown.length && <div className="empty">{src === 'all' ? '尚无日志' : `尚无${SRC_LABEL[src]}日志`}</div>}
      </div>
    </div>
  );
}

// 本地时间取决于日志发生时的时区偏移。时区或夏令时规则改变、同 id 换新对象时都需重绘。
const LiveLogLine = memo<{ l: LogEntry; offsetMinutes: number }>(LogLine);

export function LogLine({ l, withRound }: { l: LogEntry; withRound?: boolean }) {
  const srcText = SRC_LABEL[l.source] ?? EXTRA_SRC_LABEL[l.source] ?? l.source;
  return (
    <div className={'log-li ' + l.level}>
      <time>{fmtClock(l.ts)}</time>
      <span className="src">{srcText}{withRound && l.round ? ` #${l.round}` : ''}</span>
      <span className="txt">{l.text}</span>
    </div>
  );
}

// ───────────────────────── 弹窗 ─────────────────────────
const UPDATE_LABELS = {
  idle: '', checking: '正在检查版本', downloading: '正在下载', verifying: '正在校验',
  staged: '校验通过，重启后安装', installing: '正在重启并替换程序', trialChecking: '正在验证新版运行环境', updated: '新版已成功启动', rolledBack: '已回退至旧版', error: '更新失败',
};

export function UpdateModal() {
  const status = useStore((s) => s.updateStatus);
  const activity = useStore((s) => s.activity);
  const [result, setResult] = useState<Commands['app.checkUpdate']['res'] | null>(null);
  const [autoCheck, setAutoCheck] = useState<boolean | null>(null);
  const [error, setError] = useState('');
  const [pending, setPending] = useState('');
  const busy = !!pending || ['checking', 'downloading', 'verifying', 'installing', 'trialChecking'].includes(status.phase);
  const act = async (operation: string, run: () => Promise<void>) => {
    setPending(operation);
    setError('');
    try { await run(); } catch (err) { setError(errorText(err)); }
    finally { setPending(''); }
  };
  const check = () => act('check', async () => setResult(await api().request('app.checkUpdate', {})));
  useEffect(() => {
    let active = true;
    const initial = getState().updateStatus;
    api().request('app.getUpdateStatus', {}).then((updateStatus) => {
      if (active) setState((state) => state.updateStatus === initial ? { updateStatus } : {});
    }).catch((err: unknown) => { if (active) setError(errorText(err)); });
    api().request('app.getUpdateSettings', {}).then(({ autoCheck }) => {
      if (active) setAutoCheck(autoCheck);
    }).catch((err: unknown) => { if (active) setError(errorText(err)); });
    return () => { active = false; };
  }, []);
  const stage = (mode: 'auto' | 'full') => act('download', async () => { await api().request('app.stageUpdate', { mode }); });
  const mayDownload = result?.hasUpdate && result.canInstall;
  return (
    <Modal title="程序更新" onClose={() => setUi({ modal: null })} width={500}
      footer={<>
        {result?.hasUpdate && <button className="btn ghost" style={{ marginRight: 'auto' }} onClick={() => act('release', async () => { await api().request('app.openRelease', {}); })}>查看发布页<I.ext s={15} /></button>}
        <button className="btn" disabled={busy} onClick={check}>{pending === 'check' && <Spinner />}检查更新</button>
        {mayDownload && (status.phase !== 'staged' || status.mode !== 'full') && <button className="btn" disabled={busy} onClick={() => stage('full')}>下载完整 ZIP</button>}
        {mayDownload && status.phase !== 'staged' && <button className="btn primary" disabled={busy} onClick={() => stage('auto')}>下载更新</button>}
        {status.phase === 'staged' && <button className="btn primary" disabled={busy || activity.busy} onClick={() => act('install', async () => {
          const response = await api().request('app.installUpdate', {});
          if (response.cancelled) toast('已取消重启，可稍后再行安装');
          else if (!response.ok) setError('未能开始安装更新。');
        })}>重启并安装</button>}
      </>}>
      <div className="col upd" data-tour="update">
        {result && !result.error && <>
          <h3>{result.hasUpdate ? <>新版本 <b className="num">{result.latest}</b></> : <>已是最新版本 <b className="num">{result.current}</b></>}</h3>
          {result.hasUpdate && <p className="dim">当前版本 {result.current}{!result.canInstall && '。新版本未附可自动安装的更新包，请前往发布页下载。'}</p>}
          {result.notes && <pre>{result.notes}</pre>}
        </>}
        {status.phase !== 'idle' && <div className={'callout ' + (status.phase === 'error' || status.phase === 'rolledBack' ? 'warn' : '')} role="status">
          {busy && <Spinner />}<div className="col"><b>{UPDATE_LABELS[status.phase]}{status.latest && ` ${status.latest}`}{status.mode && `（${status.mode === 'full' ? '完整 ZIP' : '增量更新'}）`}</b>
          {status.progress !== undefined && <progress max={1} value={status.progress} aria-label="下载进度" />}
          {status.message && <span>{status.message}</span>}</div>
        </div>}
        {activity.blockers.length > 0 && <div className="callout" role="status">
          <div className="col"><b>安装前须待以下操作结束</b>{activity.blockers.map((item) => <span key={item.id}>
            {item.label}，{item.stage === 'saving' ? '正在保存' : item.stage === 'preparing' ? '正在准备' : '正在运行'}{item.cancellable ? '，可取消' : ''}
          </span>)}</div>
        </div>}
        {(error || (pending === '' && result?.error)) && <div className="callout warn" role="alert">{error || result?.error}</div>}
        <label className="pop-sw"><span>启动时自动检查更新</span><input type="checkbox" className="switch" checked={autoCheck ?? false} disabled={autoCheck === null || !!pending} onChange={(event) => {
          const enabled = event.currentTarget.checked;
          void act('settings', async () => setAutoCheck((await api().request('app.saveUpdateSettings', { autoCheck: enabled })).autoCheck));
        }} /></label>
      </div>
    </Modal>
  );
}

/** 界面缩放：在系统显示缩放之上再调整。没有保存过比例时宿主按 100% 显示。 */
export function ScaleModal() {
  const value = useStore((s) => s.preferences?.zoomFactor ?? 1);
  const [saving, setSaving] = useState(false);
  const scale = async (key: ZoomShortcutKey) => {
    setSaving(true);
    try { await savePreferences({ zoomFactor: stepZoomFactor(value, key) }); } finally { setSaving(false); }
  };
  return (
    <Modal title="界面缩放" onClose={() => setUi({ modal: null })} width={420}
      footer={<button className="btn" disabled={saving || value === 1} onClick={() => scale('0')}>恢复 100%</button>}>
      <div className="zoom" role="group" aria-label="界面缩放比例" data-tour="scale">
        <button className="btn icon" aria-label="缩小" title="缩小 5%" disabled={saving || value <= ZOOM_MIN} onClick={() => scale('-')}><I.minus s={20} /></button>
        <output className="num" aria-live="polite" data-testid="scale-value">{Math.round(value * 100)}<small>%</small></output>
        <button className="btn icon" aria-label="放大" title="放大 5%" disabled={saving || value >= ZOOM_MAX} onClick={() => scale('+')}><I.plus s={20} /></button>
      </div>
      <p className="zoom-k">在系统显示缩放之上另行调整，可取 {ZOOM_MIN * 100}% 至 {ZOOM_MAX * 100}%。<br /><kbd>Ctrl</kbd> 加 <kbd>+</kbd> 或 <kbd>−</kbd> 逐级调整，加 <kbd>0</kbd> 复原。</p>
    </Modal>
  );
}

/** 与原生 EasyCon KeyMappingConfig 对齐，使用独立的小键盘加减键。 */
export const DEFAULT_KEYMAP: Record<string, string> = {
  l: 'A', k: 'B', i: 'X', j: 'Y',
  g: 'L', t: 'R', f: 'ZL', r: 'ZR',
  q: 'LCLICK', e: 'RCLICK',
  numpadadd: 'PLUS', numpadsubtract: 'MINUS',
  z: 'CAPTURE', c: 'HOME',
  w: 'LS_UP', s: 'LS_DOWN', a: 'LS_LEFT', d: 'LS_RIGHT',
  arrowup: 'RS_UP', arrowdown: 'RS_DOWN', arrowleft: 'RS_LEFT', arrowright: 'RS_RIGHT',
};

// 图与热点坐标沿用 PySide6 KeyMappingDialog 的 999×610 可见区域。
const KEYMAP_HOTSPOTS = [
  ['ZL', 'ZL', 280, 134], ['L', 'L', 280, 185],
  ['ZR', 'ZR', 643, 134], ['R', 'R', 643, 185],
  ['MINUS', '−', 365, 241], ['CAPTURE', '截图', 417, 292],
  ['HOME', 'HOME', 522, 292], ['PLUS', '+', 571, 239],
  ['LS_UP', '左摇杆 ↑', 218, 239], ['LS_DOWN', '左摇杆 ↓', 218, 340],
  ['LS_LEFT', '左摇杆 ←', 146, 292], ['LS_RIGHT', '左摇杆 →', 290, 292],
  ['LCLICK', '左摇杆按下', 218, 292],
  ['UP', '十字 ↑', 352, 358, 49], ['DOWN', '十字 ↓', 352, 439, 49],
  ['LEFT', '十字 ←', 303, 395, 49], ['RIGHT', '十字 →', 402, 395, 49],
  ['UP_LEFT', '十字 ↖', 303, 358, 49], ['UP_RIGHT', '十字 ↗', 402, 358, 49],
  ['DOWN_LEFT', '十字 ↙', 303, 439, 49], ['DOWN_RIGHT', '十字 ↘', 402, 439, 49],
  ['RS_UP', '右摇杆 ↑', 571, 357], ['RS_DOWN', '右摇杆 ↓', 571, 459],
  ['RS_LEFT', '右摇杆 ←', 499, 409], ['RS_RIGHT', '右摇杆 →', 643, 409],
  ['RCLICK', '右摇杆按下', 571, 409],
  ['X', 'X', 691, 250], ['Y', 'Y', 633, 292], ['A', 'A', 758, 292], ['B', 'B', 691, 340],
] as const;

// WebView 的 key 将主键盘和小键盘的加减号混为一谈，Tauri 按物理键分别保存。
export function padBindingName(event: Pick<KeyboardEvent, 'key' | 'code'>): string {
  switch (event.code) {
    case 'NumpadAdd': return 'numpadadd';
    case 'NumpadSubtract': return 'numpadsubtract';
    case 'Equal': return 'oemplus';
    case 'Minus': return 'oemminus';
    default: return event.key.toLowerCase();
  }
}

function formatKeyName(key: string): string {
  switch (key) {
    case 'numpadadd': return '小键盘 +';
    case 'numpadsubtract': return '小键盘 −';
    case 'oemplus': return '主键盘 = / +';
    case 'oemminus': return '主键盘 −';
    case 'arrowup': return '↑';
    case 'arrowdown': return '↓';
    case 'arrowleft': return '←';
    case 'arrowright': return '→';
    case ' ': return 'Space';
    default: return key.length === 1 ? key.toUpperCase() : key;
  }
}

export function KeymapModal() {
  const active = useStore(s => s.controllerKeyboard?.enabled === true);
  if (isTauri && active) {
    return <Modal title="按键映射" onClose={() => setUi({ modal: null })} width={500}>
      <p>虚拟手柄正在占用键盘，转入待机后方可修改映射。</p>
      <button className="btn primary" style={{ marginTop: 16 }} aria-label="转入待机" onClick={() => syncControllerKeyboard(false).catch((err: unknown) => toast(errorText(err), 'error'))}>转入待机</button>
    </Modal>;
  }
  return isTauri ? <DesktopKeymapModal /> : <SampleKeymapModal />;
}

function DesktopKeymapModal() {
  const [mapping, setMapping] = useState<Record<string, string> | null>(null);
  const [error, setError] = useState('');
  const [saving, setSaving] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);
  useEffect(() => {
    let active = true;
    api().request('controller.getKeymap', {}).then(({ mapping: current }) => {
      if (!active) return;
      setMapping(current);
      setState(() => ({ keymap: current }));
    }).catch((err: unknown) => { if (active) setError(errorText(err)); });
    return () => { active = false; };
  }, []);
  const save = async () => {
    if (!mapping) return;
    setSaving(true);
    try {
      const result = await api().request('controller.saveKeymap', { mapping });
      setState(() => ({ keymap: result.mapping }));
      setUi({ modal: null });
    } catch (err) { setError(errorText(err)); }
    finally { setSaving(false); }
  };
  const update = (action: string, key?: string) => {
    setMapping((current) => {
      if (!current) return current;
      const next = Object.fromEntries(Object.entries(current).filter(([, mapped]) => mapped !== action));
      if (key !== undefined) return { ...next, [key]: action };
      return next;
    });
    setError('');
    setSelected(null);
  };
  return <Modal title="按键映射" onClose={() => { if (!saving) setUi({ modal: null }); }} width={865}
    footer={<>
      <button className="btn ghost" disabled={!selected || !mapping || saving || !Object.values(mapping).includes(selected)}
        onClick={() => { if (selected) update(selected); }}>清除映射</button>
      <button className="btn ghost" disabled={!mapping || saving} onClick={() => {
        setError('');
        setSelected(null);
        setMapping({ ...DEFAULT_KEYMAP });
      }}>恢复默认</button>
      <button className="btn primary" disabled={!mapping || saving} onClick={save}>保存映射</button>
    </>}>
    <p className="keymap-tip">先选定手柄上的按键，再按下要绑定的键盘按键；按 Esc 清除所选映射。</p>
    {error && <div className="callout warn" role="alert">{error}</div>}
    {mapping && <div className="keymap-diagram" role="group" aria-label="手柄按键位置" onKeyDownCapture={(event) => {
      if (!selected || saving || event.ctrlKey || event.altKey || event.metaKey) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat && !event.nativeEvent.isComposing) update(selected);
        return;
      }
      if (event.repeat || event.nativeEvent.isComposing || ['Control', 'Shift', 'Alt', 'Meta', 'Tab'].includes(event.key)) return;
      event.preventDefault();
      event.stopPropagation();
      update(selected, padBindingName(event));
    }}>
      <img src={controllerDiagram} alt="" draggable={false} />
      {KEYMAP_HOTSPOTS.map(([action, label, x, y, width = 62]) => {
        const assigned = Object.entries(mapping).filter(([, mapped]) => mapped === action).map(([key]) => formatKeyName(key));
        const description = `${label}：${assigned.join(' / ') || '未绑定'}`;
        return <button key={action} type="button" className="btn keymap-hotspot" data-action={action}
          style={{ left: `${x / 999 * 100}%`, top: `${y / 610 * 100}%`, width: `${width / 999 * 100}%` }}
          disabled={saving} title={description} aria-label={description} aria-pressed={selected === action}
          onClick={(event) => { event.currentTarget.focus(); setSelected(action); }}>
          {selected === action ? '按键…' : assigned.join('/') || label}
        </button>;
      })}
    </div>}
  </Modal>;
}

function SampleKeymapModal() {
  const keys: Array<[string, string]> = [
    ['A', 'L'], ['B', 'K'], ['X', 'I'], ['Y', 'J'],
    ['L', 'G'], ['R', 'T'], ['ZL', 'F'], ['ZR', 'R'],
    ['左摇杆按下', 'Q'], ['右摇杆按下', 'E'],
    ['左摇杆', 'W A S D'], ['右摇杆', '↑ ↓ ← →'],
    ['+', '小键盘+'], ['−', '小键盘−'], ['截图', 'Z'], ['HOME', 'C'],
    ['十字键', ''],
  ];
  return (
    <Modal title="按键映射" onClose={() => setUi({ modal: null })} width={560}>
      <dl className="keys">
        {keys.map(([a, b]) => <div key={a}><dt>{a}</dt><dd>{b === '' ? <span className="dim">尚未绑定</span> : b.split(' ').map((k) => <kbd key={k}>{k.replace('小键盘', '小键盘 ')}</kbd>)}</dd></div>)}
      </dl>
      <p className="keymap-tip"><kbd>Esc</kbd> 切换控制与待机，<kbd>Ctrl</kbd> 与 <kbd>Esc</kbd> 关闭虚拟手柄</p>
    </Modal>
  );
}

export function GuideModal() {
  return (
    <Modal title="QQ 通知：注册与绑定" onClose={() => setUi({ modal: null })} width={560}>
      <ol className="guide">
        <li>于 QQ 开放平台注册机器人，取得 AppID 与 AppSecret。</li>
        <li>在通知面板保存并验证凭据，再选择绑定私聊或群聊。</li>
        <li>依提示向机器人发送绑定码，绑定后回到通知面板发送测试。</li>
      </ol>
      <p className="dim">桌面版在此打开完整的图文教程。</p>
    </Modal>
  );
}

const PAD_KEYS: Record<string, string> = DEFAULT_KEYMAP;

export function resolveSampleSticks(held: Iterable<string>): Record<'LS' | 'RS', ControllerStick> {
  const set = new Set(held);
  const axis = (neg: string, pos: string) => (set.has(neg) && !set.has(pos) ? 0 : set.has(pos) && !set.has(neg) ? 255 : 128);
  return {
    LS: { x: axis('LS_LEFT', 'LS_RIGHT'), y: axis('LS_UP', 'LS_DOWN') },
    RS: { x: axis('RS_LEFT', 'RS_RIGHT'), y: axis('RS_UP', 'RS_DOWN') },
  };
}

/** Tauri 的输入由全局钩子处理。Electron 主窗转发前台按键，浏览器样例在页内渲染同款手柄。 */
export function VirtualPad() {
  const on = useStore((s) => s.ui.pad);
  const connected = useStore((s) => s.connected);
  const savedKeymap = useStore((s) => s.keymap);
  const output = useStore((s) => isTauri ? null : s.controllerOutput);
  const occupied = useStore(controllerOccupied);
  const deviceConnected = useStore((s) => s.devices.easycon.status === 'connected');
  const keyboard = useStore((s) => s.controllerKeyboard);
  useEffect(() => {
    if (!connected) return;
    void syncControllerKeyboard().catch((err: unknown) => toast(errorText(err), 'error'));
  }, [connected]);
  useEffect(() => {
    if (!isTauri || !connected || !deviceConnected || savedKeymap) return;
    let active = true;
    api().request('controller.getKeymap', {}).then(({ mapping }) => {
      if (active) setState((s) => s.keymap ? {} : { keymap: mapping });
    }).catch((err: unknown) => { if (active) toast(errorText(err), 'error'); });
    return () => { active = false; };
  }, [connected, deviceConnected, savedKeymap]);
  const [demoPressed, setDemoPressed] = useState<string[]>([]);
  const [demoSticks, setDemoSticks] = useState<Record<'LS' | 'RS', ControllerStick>>({ LS: { x: 128, y: 128 }, RS: { x: 128, y: 128 } });
  const running = useStore((s) => s.script.status === 'running' || s.task?.status === 'running');
  const active = deviceConnected && keyboard?.enabled === true && !occupied;
  const viewing = deviceConnected && occupied;
  const [pos, setPos] = useState(() => ({ x: Math.max(12, window.innerWidth - 132), y: Math.max(12, window.innerHeight - 132) }));
  const origin = useRef({ id: '', ...pos });
  const pressed = useRef(new Map<string, string>());
  const canSend = (state: AppState) => state.devices.easycon.status === 'connected' && !controllerOccupied(state);
  const press = (input: string, key: string) => {
    const state = getState();
    const keyboardInput = input.startsWith('key-');
    if (!state.ui.pad || pressed.current.has(input) || !canSend(state)
      || (keyboardInput && (!state.controllerKeyboard?.enabled || !document.hasFocus()))) return;
    pressed.current.set(input, key);
    const values = [...pressed.current.values()];
    setDemoPressed(values.filter((v) => !v.startsWith('LS_') && !v.startsWith('RS_')));
    setDemoSticks(resolveSampleSticks(values));
  };
  const lift = (input: string) => {
    if (!pressed.current.delete(input)) return;
    const held = [...pressed.current.values()];
    setDemoPressed(held.filter((v) => !v.startsWith('LS_') && !v.startsWith('RS_')));
    setDemoSticks(resolveSampleSticks(held));
  };
  const releaseInputs = (kind?: 'key-') => {
    for (const input of pressed.current.keys()) if (!kind || input.startsWith(kind)) lift(input);
  };
  useEffect(() => {
    if (on) return;
    // Closing the pad already neutralizes hardware input in one backend operation.
    pressed.current.clear();
    setDemoPressed([]);
    setDemoSticks({ LS: { x: 128, y: 128 }, RS: { x: 128, y: 128 } });
  }, [on]);
  useEffect(() => {
    if (occupied || !deviceConnected) releaseInputs();
    if (!active) releaseInputs('key-');
  }, [active, occupied, deviceConnected]);
  useEffect(() => {
    // Tauri 的游戏键由 Windows 宿主分发，本地窗口脚本负责拦住映射键的默认输入。
    if (isTauri) return;
    const down = (event: KeyboardEvent) => {
      const state = getState();
      const { ui, framing } = state;
      if (handleVirtualPadShortcut(event)) return;
      if (!ui.pad || !state.controllerKeyboard?.enabled || !canSend(state) || ui.modal || ui.popover || framing
        || event.defaultPrevented || event.isComposing || event.repeat || event.altKey || event.ctrlKey || event.metaKey) return;
      const target = event.target instanceof Element ? event.target : null;
      if (target?.closest('input:not([type=checkbox]):not([type=radio]), textarea, select, [contenteditable]:not([contenteditable=false])')) return;
      if (target?.closest('button, input[type=checkbox], input[type=radio]') && (event.key === ' ' || event.key === 'Enter')) return;
      const key = PAD_KEYS[padBindingName(event)];
      if (!key) return;
      event.preventDefault();
      press(`key-${event.code}`, key);
    };
    const up = (event: KeyboardEvent) => lift(`key-${event.code}`);
    const release = () => releaseInputs();
    const visibility = () => { if (document.hidden) release(); };
    document.addEventListener('keydown', down);
    document.addEventListener('keyup', up);
    document.addEventListener('visibilitychange', visibility);
    window.addEventListener('blur', release);
    return () => {
      release();
      document.removeEventListener('keydown', down);
      document.removeEventListener('keyup', up);
      document.removeEventListener('visibilitychange', visibility);
      window.removeEventListener('blur', release);
    };
  }, []);
  const gestures = usePadGestures({
    point: (event) => ({ x: event.clientX, y: event.clientY }),
    move: (dx, dy, id) => {
      if (id !== origin.current.id) origin.current = { id, ...pos };
      setPos({
        x: Math.max(0, Math.min(window.innerWidth - 100, origin.current.x + dx)),
        y: Math.max(0, Math.min(window.innerHeight - 100, origin.current.y + dy)),
      });
    },
    reset: () => setPos({
      x: Math.max(12, Math.round(window.innerWidth / 2 - 50)),
      y: Math.max(12, Math.round(window.innerHeight / 2 - 50)),
    }),
    toggle: () => {
      if (deviceConnected && !occupied) void syncControllerKeyboard('toggle').catch((err: unknown) => toast(errorText(err), 'error'));
    },
    close: closeVirtualPad,
  }, on && !isTauri);
  if (!on || isTauri) return null;

  return (
    <div
      className={`vpad-floating ${viewing ? 'viewing' : active ? 'active' : 'standby'}`}
      style={{ left: pos.x, top: pos.y }}
      role="application"
      aria-label="虚拟手柄"
      title={viewing ? '只显示流程发出的按键；右键拖动，单击复位；中键或 Esc 关闭'
        : '左键或 Esc 切换控制与待机；右键拖动，单击复位；中键或 Ctrl+Esc 关闭'}
      {...gestures}
    >
      <JoyConPad output={output ?? { buttons: demoPressed, sticks: demoSticks }} running={deviceConnected && running} active={active} viewing={viewing} />
    </div>
  );
}

/** Ctrl+K 快速跳转 */
export function CommandPalette() {
  const open = useStore((s) => s.ui.modal === 'command');
  const game = gameById(useStore((s) => s.ui.game));
  const [q, setQ] = useState('');
  const [i, setI] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const close = () => setUi({ modal: null });
  useEffect(() => {
    if (open) { setQ(''); setI(0); }
  }, [open]);
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setUi({ modal: getState().ui.modal === 'command' ? null : 'command', popover: null });
      }
    };
    document.addEventListener('keydown', k);
    return () => document.removeEventListener('keydown', k);
  }, []);
  // 用方向键选到面板外的一项时跟着滚动。
  useEffect(() => { list.current?.querySelector('.act')?.scrollIntoView({ block: 'nearest' }); }, [i, q]);
  const items: Array<{ l: string; k: string; go: () => void }> = [
    ...game.nav.flatMap((g) => g.items.map((it) => ({ l: it.l, k: g.g, go: () => navigate(it.p) }))),
    { l: '视频源', k: '设备', go: () => setUi({ popover: 'video' }) },
    { l: '伊机控', k: '设备', go: () => setUi({ popover: 'easycon' }) },
    { l: '连接上次设备', k: '设备', go: () => { void runQuickConnect().catch((err: unknown) => toast(errorText(err), 'error')); } },
    { l: '虚拟手柄', k: '设备', go: toggleVirtualPad },
    { l: '完整日志', k: '帮助', go: () => openLog() },
    { l: '检查更新', k: '帮助', go: () => setUi({ modal: 'update' }) },
    { l: '通知设置', k: '帮助', go: () => setUi({ popover: 'notify' }) },
  ];
  const shown = items.filter((x) => !q || x.l.includes(q) || x.k.includes(q));
  if (!open) return null;
  return (
    <div className="modal-mask cmd-mask" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div className="modal cmd" role="dialog" aria-modal="true" aria-label="搜索页面与操作" data-tour="command">
        <label className="cmd-in"><I.search s={19} /><input autoFocus placeholder="搜索页面与操作" aria-label="搜索页面与操作" value={q}
          onChange={(e) => { setQ(e.target.value); setI(0); }}
          onKeyDown={(e) => {
            // 面板可能盖在弹窗上，标记已处理后同一次 Esc 不会再关下面的弹窗。
            if (e.key === 'Escape') { e.preventDefault(); close(); }
            if (e.key === 'ArrowDown') { e.preventDefault(); setI((n) => Math.min(shown.length - 1, n + 1)); }
            if (e.key === 'ArrowUp') { e.preventDefault(); setI((n) => Math.max(0, n - 1)); }
            if (e.key === 'Enter' && shown[i]) { close(); shown[i].go(); }
          }} /></label>
        <div className="menu" ref={list}>
          {shown.map((x, n) => (
            <button key={x.l} className={n === i ? 'act' : ''} onMouseEnter={() => setI(n)} onClick={() => { close(); x.go(); }}>{x.l}<small>{x.k}</small></button>
          ))}
          {!shown.length && <p className="cmd-none">没有名为「{q}」的页面或操作</p>}
        </div>
      </div>
    </div>
  );
}

export { SRC_LABEL, spName, tid6 };
