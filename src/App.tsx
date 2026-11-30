import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent, type ReactNode } from 'react';
import {
  Check, ChevronDown, CircleHelp, Crosshair, Dices, Eye, FileClock, Gamepad2, Home, IdCard, Keyboard, Maximize2,
  MonitorPlay, PanelLeftClose, PanelLeftOpen, PanelRightClose, PanelRightOpen, ScanText, Search, Settings, Table2, TerminalSquare, Tv,
} from 'lucide-react';
import { RunIndicator, type RunTask } from './components/RunIndicator';
import { frlgRunBusy, type FrlgRunState } from './frlgExecution';
import { CommandPalette, type CommandAction } from './components/CommandPalette';
import { LogsPanel } from './components/LogsPanel';
import { FloatingSidePanel, type PanelState, type PanelTool } from './components/FloatingSidePanel';
import { ScriptWorkspace } from './components/ScriptWorkspace';
import { ScriptLibrary } from './components/ScriptLibrary';
import { ToolsDialog } from './components/Tools';
import { VideoPreview, VideoLabelsButton } from './components/VideoPreview';
import { createLog, formatElapsed, games, isEasyConLog, type GameId, type LogEntry, type Modal, type Page } from './workspace';
import { usePanelWindows } from './usePanelWindows';
import { useScriptLibrary } from './useScriptLibrary';
import { parentFolder, scriptError } from './scriptLibrary';
import { GlobalTools, initialConnections, type DeviceConnections } from './components/GlobalTools';
import { GameEmblem } from './components/GameEmblem';
import { VirtualControllerWindow } from './components/VirtualControllerWindow';
import { ControllerOverlayApp } from './components/ControllerOverlayApp';
import { KeyMappingDialog } from './components/KeyMappingDialog';
import { OcrWorkspace } from './components/OcrWorkspace';
import { AutomationWorkspace } from './components/AutomationWorkspace';
import { FrlgAutomationWorkspace } from './components/FrlgAutomationWorkspace';
import { automationBusy, useAutomation, type AutomationKind } from './automation';
import { StaticDataWorkspace } from './components/StaticDataWorkspace';
import { BlinkWorkspace } from './components/BlinkWorkspace';
import { BlinkVideoOverlay } from './components/BlinkVideoOverlay';
import { AutomationVideoOverlay } from './components/AutomationVideoOverlay';
import { useBlink } from './blink';
import { BdspHomeWorkspace } from './components/BdspProfileCard';
import { FrlgHomeWorkspace } from './components/FrlgHomeWorkspace';
import { SwshHomeWorkspace } from './components/SwshHomeWorkspace';
import { useBdspProfile } from './bdspProfile';
import { useFrlgSaves } from './frlgProfile';
import type { FrlgTargetIntent } from './frlgDex';
import { loadControllerMapping, type MappingAction } from './controllerMapping';
import { useDevices } from './useDevices';
import { useDeviceConnections } from './useDeviceConnections';
import { ConnectionNotice } from './components/ConnectionNotice';
import type { ReconnectResult, ScriptProgress } from './devices';
import { useScriptValidation } from './useScriptValidation';
import { useQQState } from './notifications';

interface ScriptRun { folder: string; scriptName: string; path: string; text: string; started: number; progress?: ScriptProgress }

const videoWidthKey = 'auto-poke-rng:video-preview-width';
const videoMinWidth = 260;
function maxVideoWidth() { return Math.max(videoMinWidth, Math.min(640, Math.floor(window.innerWidth * 0.48))); }
function clampVideoWidth(width: number) { return Math.min(Math.max(videoMinWidth, Math.round(width)), maxVideoWidth()); }
function readVideoWidth() {
  try {
    const saved = Number(localStorage.getItem(videoWidthKey));
    if (Number.isFinite(saved) && saved > 0) return clampVideoWidth(saved);
  } catch { /* Use the responsive default when local storage is unavailable. */ }
  return clampVideoWidth(window.innerWidth * 0.30);
}
// Pages that work offline and need width default to a collapsed rail; the video
// element stays mounted so the stream and overlays keep running.
const railKey = (view: string) => 'auto-poke-rng:rail-collapsed:' + view;
function readRailCollapsed(view: string) {
  try {
    const saved = localStorage.getItem(railKey(view));
    if (saved !== null) return saved === 'true';
  } catch { /* Fall back to the page default. */ }
  return view === '定点数据' || view === '自动流程/candidates';
}

export default function App({ connections = initialConnections }: { connections?: DeviceConnections }) {
  if (new URLSearchParams(window.location.search).get('window') === 'controller-overlay') {
    return <div className="controller-overlay-root"><ControllerOverlayApp /></div>;
  }
  const devices = useDevices();
  const deviceConnections = useDeviceConnections();
  const automation = useAutomation();
  const actualConnections = window.desktop?.devices ? { video: devices.audio?.status === 'failed' ? 'failed' as const : devices.video.status, controller: devices.controller.status } : connections;
  const [connectionNotice, setConnectionNotice] = useState<ReconnectResult | null>(null);
  const [reconnectPending, setReconnectPending] = useState(false);
  const reconnectStarting = useRef(false);
  const lastConnectionResult = useRef(0);
  const reconnectBusy = reconnectPending || deviceConnections.state.busy;
  const closeConnectionNotice = useCallback(() => setConnectionNotice(null), []);
  useEffect(() => {
    const result = deviceConnections.state.result;
    if (!result || result.id === lastConnectionResult.current) return;
    lastConnectionResult.current = result.id;
    setConnectionNotice(result.failures.length || result.message ? result : null);
  }, [deviceConnections.state.result]);
  const [page, setPage] = useState<Page>('脚本编辑');
  const [visitedPages, setVisitedPages] = useState<Set<Page>>(() => new Set(['脚本编辑']));
  const [automationTab, setAutomationTab] = useState<AutomationKind>('static');
  const [visitedAutomationTabs, setVisitedAutomationTabs] = useState<Set<AutomationKind>>(() => new Set(['static']));
  const runningAutomationKind = automationBusy(automation.snapshot?.state) ? automation.snapshot?.state.kind : null;
  const [cursor, setCursor] = useState({ line: 1, column: 1 });
  const [game, setGame] = useState<GameId>('frlg');
  const [bdspProfile, setBdspProfile] = useBdspProfile();
  const frlgSaves = useFrlgSaves();
  const [frlgTargetIntent, setFrlgTargetIntent] = useState<FrlgTargetIntent | null>(null);
  const [staticSeedRequest, setStaticSeedRequest] = useState<{ id: number; pair: string[] } | null>(null);
  const [frlgRun, setFrlgRun] = useState<FrlgRunState | null>(null);
  useEffect(() => {
    const api = window.desktop?.frlgAutomation;
    if (!api) return;
    let alive = true;
    void api.getState().then(value => { if (alive) setFrlgRun(value); }).catch(() => {});
    const unsubscribe = api.onState(value => { if (alive) setFrlgRun(value); });
    return () => { alive = false; unsubscribe(); };
  }, []);
  const [gameMenuOpen, setGameMenuOpen] = useState(false);
  const [collapsed, setCollapsed] = useState(false);
  const [run, setRun] = useState<ScriptRun | null>(null);
  const currentRun = useRef<{ runId?: string; started: number } | null>(null);
  const startingRun = useRef<Promise<unknown> | null>(null);
  const [recording, setRecording] = useState(false);
  const reconnectDevices = () => {
    if (!deviceConnections.api || reconnectStarting.current || deviceConnections.state.busy) return;
    if (recording) { setConnectionNotice({ id: Date.now(), failures: [], message: '正在录制手柄输入，请结束录制后重连。' }); return; }
    reconnectStarting.current = true; setReconnectPending(true); setConnectionNotice(null);
    void deviceConnections.api.reconnect().catch(error => {
      setConnectionNotice({ id: Date.now(), failures: [], message: error instanceof Error ? error.message : String(error) });
    }).finally(() => { reconnectStarting.current = false; setReconnectPending(false); });
  };
  const [elapsed, setElapsed] = useState(0);
  const library = useScriptLibrary();
  const { save: saveScript } = library;
  const activeLabelFolder = parentFolder(library.active?.path || '');
  const panelQuery = new URLSearchParams(window.location.search).get('panel');
  const labelFolder = panelQuery ? localStorage.getItem('auto-poke-rng:label-folder') || '' : activeLabelFolder;
  useEffect(() => {
    if (!panelQuery) localStorage.setItem('auto-poke-rng:label-folder', activeLabelFolder);
  }, [activeLabelFolder, panelQuery]);
  const [logs, setLogs] = useState<LogEntry[]>(() => [createLog('工作区已就绪，等待运行脚本。')]);
  const easyConLogs = useMemo(() => logs.filter(isEasyConLog), [logs]);
  const [modal, setModal] = useState<Modal | null>(null);
  const [virtualControllerOpen, setVirtualControllerOpen] = useState(false);
  const mappingOpening = useRef(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [toolPanel, setToolPanel] = useState<PanelState | null>(null);
  const [detaching, setDetaching] = useState(false);
  const { state: panelWindows, setLogSource, setVideoLabelsOpen, error: panelError } = usePanelWindows();
  const nativePanels = window.desktop?.panels;
  const { state: notificationState, error: notificationError } = useQQState();
  const [version, setVersion] = useState('0.1.0');
  const [toast, setToast] = useState('');
  const [videoContextMenu, setVideoContextMenu] = useState<{ x: number; y: number } | null>(null);
  const [videoWidth, setVideoWidth] = useState(readVideoWidth);
  const [railCollapsedPages, setRailCollapsedPages] = useState<Record<string, boolean>>({});
  const [staticView, setStaticView] = useState<'prepare' | 'run' | 'candidates'>('prepare');
  const [labelReferenceHost, setLabelReferenceHost] = useState<HTMLDivElement | null>(null);
  const [ocrOverlayHost, setOcrOverlayHost] = useState<HTMLDivElement | null>(null);
  const [ocrPreviewHost, setOcrPreviewHost] = useState<HTMLDivElement | null>(null);
  const [logHeaderHost, setLogHeaderHost] = useState<HTMLDivElement | null>(null);
  const [floatingLogHeaderHost, setFloatingLogHeaderHost] = useState<HTMLDivElement | null>(null);
  const videoDetached = panelWindows.detached.includes('video');
  const inlineLabelsOpen = panelWindows.videoLabelsOpen && !videoDetached;
  const blink = useBlink(devices.video, game === 'bdsp' && !panelQuery, page === '眨眼捕获' && !inlineLabelsOpen);
  const blinkBusyInView = game === 'bdsp' && blink.busy;
  const bdspVideoOverlayActive = game === 'bdsp' && !inlineLabelsOpen && ['闪光反查区域', '眨眼捕获', '自动流程'].includes(page);
  const blinkLogRevision = useRef('');
  const automaticSeed = automation.snapshot?.state.seed?.seed.words.join(' ');
  useEffect(() => {
    if (automaticSeed) blink.setConfig(current => ({ ...current, seed: automaticSeed.split(' ') }));
  }, [automaticSeed, blink.setConfig]);
  const railView = page === '自动流程' && game === 'bdsp' && automationTab === 'static' ? '自动流程/' + staticView : page;
  const railCollapsed = railCollapsedPages[railView] ?? readRailCollapsed(railView);
  const toggleRail = () => {
    const next = !railCollapsed;
    setRailCollapsedPages(current => ({ ...current, [railView]: next }));
    try { localStorage.setItem(railKey(railView), String(next)); } catch { /* Keep the choice for this session. */ }
  };
  const switcher = useRef<HTMLDivElement>(null);
  const gameButton = useRef<HTMLButtonElement>(null);
  const settingsButton = useRef<HTMLButtonElement>(null);
  const videoRegion = useRef<HTMLElement>(null);
  const logRegion = useRef<HTMLElement>(null);
  const videoResize = useRef<{ startX: number; width: number } | null>(null);
  const logExpandButton = useRef<HTMLButtonElement>(null);
  const activeGame = games.find(item => item.id === game)!;
  const script = library.active?.body || '';
  const validation = useScriptValidation(library.active?.path || '', script);
  const saved = library.saved;
  const overlayApi = window.desktop?.overlay;
  const scriptRef = useRef(script);
  const recordingRef = useRef(false);
  const recordingClock = useRef(0);
  const recordedDirections = useRef({ LS: new Set<string>(), RS: new Set<string>(), hat: new Set<string>() });
  scriptRef.current = script;

  useEffect(() => {
    try { localStorage.setItem(videoWidthKey, String(videoWidth)); } catch { /* Keep the current size in memory. */ }
  }, [videoWidth]);

  useEffect(() => {
    const onResize = () => setVideoWidth(current => clampVideoWidth(current));
    window.addEventListener('resize', onResize);
    return () => window.removeEventListener('resize', onResize);
  }, []);

  useEffect(() => {
    if (!videoContextMenu) return;
    const close = () => setVideoContextMenu(null);
    const onKeyDown = (event: KeyboardEvent) => { if (event.key === 'Escape') close(); };
    window.addEventListener('pointerdown', close);
    window.addEventListener('keydown', onKeyDown);
    return () => { window.removeEventListener('pointerdown', close); window.removeEventListener('keydown', onKeyDown); };
  }, [videoContextMenu]);

  useEffect(() => {
    if (!overlayApi) return;
    let alive = true;
    void overlayApi.getState().then(value => { if (alive) setVirtualControllerOpen(value.visible); }).catch(() => {});
    const unsubscribe = overlayApi.onState(value => {
      if (!alive) return;
      setVirtualControllerOpen(value.visible);
      if (!value.active && recordingRef.current) {
        recordingRef.current = false;
        setRecording(false);
      }
    });
    void overlayApi.setMapping(loadControllerMapping()).catch(() => {});
    const savedScale = Number(localStorage.getItem('auto-poke-rng:controller-overlay-scale'));
    if (savedScale) void overlayApi.setScale(savedScale).catch(() => {});
    return () => { alive = false; unsubscribe(); };
  }, [overlayApi]);

  const addLog = useCallback((message: string, source: LogEntry['source'] = '系统', level: LogEntry['level'] = 'info') => {
    setLogs(entries => [...entries, createLog(message, source, level)].slice(-500));
    void window.desktop?.automation?.log({ message, source, level }).catch(() => {});
  }, []);

  useEffect(() => {
    const key = `${blink.state.runId}:${blink.state.status}`;
    if (key === blinkLogRevision.current || !blink.state.runId) return;
    blinkLogRevision.current = key;
    if (blink.state.status === 'completed' || blink.state.status === 'tracking') addLog('眨眼捕获完成 · Seed ' + blink.state.result?.pair.join(' / '), '系统', 'success');
    else if (blink.state.status === 'error') addLog('眨眼捕获：' + blink.state.message, '系统', 'warning');
    else if (['capturing', 'solving', 'stopped', 'countdown', 'timeline'].includes(blink.state.status)) addLog('眨眼捕获：' + blink.state.message);
  }, [blink.state, addLog]);
  useEffect(() => {
    if (page !== '眨眼捕获' || inlineLabelsOpen) blink.cancelSelection();
  }, [page, inlineLabelsOpen]);

  useEffect(() => window.desktop?.devices?.onEvent(event => {
    const activeRun = currentRun.current;
    if (!activeRun || (activeRun.runId && activeRun.runId !== event.runId)) return;
    activeRun.runId = event.runId;
    if (event.event === 'script.started') addLog('脚本已通过预检，开始执行。', '脚本', 'success');
    if (event.event === 'script.progress' && event.source && typeof event.line === 'number') {
      const progress: ScriptProgress = { source: event.source, line: event.line, column: event.column || 1, action: event.action || '', text: event.text || '', loops: event.loops, caller: event.caller };
      setRun(current => current ? { ...current, progress } : current);
    }
    if (event.event === 'script.log' && event.message) addLog(event.message, '脚本');
    if (event.event === 'script.done') {
      currentRun.current = null;
      setElapsed(Math.floor((Date.now() - activeRun.started) / 1000));
      setRun(null);
      addLog(event.status === 'completed' ? '脚本执行完成，伊机控保持连接。' : event.status === 'cancelled' ? '脚本已停止，按键已释放。' : '脚本执行失败：' + event.message, '脚本', event.status === 'failed' ? 'warning' : 'info');
    }
  }), [addLog]);

  const appendRecordedCommands = useCallback((commands: string[], timestamp: number) => {
    if (!commands.length || !library.active) return;
    const wait = recordingClock.current ? Math.max(0, Math.round(timestamp - recordingClock.current)) : 0;
    const lines = [...(wait > 0 ? [`WAIT ${wait}`] : []), ...commands];
    const current = scriptRef.current;
    const body = (current && !current.endsWith('\n') ? current + '\n' : current) + lines.join('\n') + '\n';
    scriptRef.current = body;
    library.update({ body });
    recordingClock.current = timestamp;
  }, [library]);

  useEffect(() => {
    if (!overlayApi) return;
    return overlayApi.onInput(value => {
      if (!recordingRef.current) return;
      const event = value as { action?: MappingAction; down?: boolean; timestamp?: number };
      const action = event.action;
      if (!action) return;
      const down = Boolean(event.down);
      const timestamp = Number(event.timestamp) || Date.now();
      if (action.kind === 'button') {
        appendRecordedCommands([`${action.key.replaceAll('_', '')} ${down ? 'DOWN' : 'UP'}`], timestamp);
        return;
      }
      const directions = recordedDirections.current[action.side];
      if (down) directions.add(action.direction); else directions.delete(action.direction);
      const up = directions.has('UP'), downDirection = directions.has('DOWN');
      const left = directions.has('LEFT'), right = directions.has('RIGHT');
      const vertical = up && !downDirection ? 'UP' : downDirection && !up ? 'DOWN' : '';
      const horizontal = left && !right ? 'LEFT' : right && !left ? 'RIGHT' : '';
      appendRecordedCommands([`${action.side} ${vertical}${horizontal || (vertical ? '' : 'RESET')}`], timestamp);
    });
  }, [appendRecordedCommands, overlayApi]);

  const openModal = (next: Modal) => {
    setGameMenuOpen(false);
    if (next === 'mapping' && overlayApi) {
      if (mappingOpening.current || modal === 'mapping') return;
      mappingOpening.current = true;
      void overlayApi.suspend().then(() => setModal(next))
        .catch(error => setToast('无法暂停键盘控制：' + error.message))
        .finally(() => { mappingOpening.current = false; });
      return;
    }
    setModal(next);
  };

  const closeModal = () => {
    if (modal === 'mapping' && overlayApi) {
      void overlayApi.resume().catch(error => setToast('无法恢复虚拟手柄：' + error.message));
    }
    setModal(null);
    if (modal === 'settings') requestAnimationFrame(() => settingsButton.current?.focus());
  };

  const toggleVirtualController = useCallback(async () => {
    if (devices.controller.status !== 'connected') {
      setToast('请先在左上角“伊机控”中连接单片机。');
      return;
    }
    if (overlayApi) await overlayApi.toggle();
    else setVirtualControllerOpen(value => !value);
  }, [devices.controller.status, overlayApi]);

  const showPanel = (tool: PanelTool) => {
    if (tool === 'video') { videoRegion.current?.focus(); return; }
    if (panelWindows.detached.includes(tool)) {
      void nativePanels?.open(tool).catch(() => setToast('无法打开独立窗口，请重试。'));
      return;
    }
    setToolPanel(current => ({ tool, minimized: false, expanded: current?.expanded ?? false }));
  };

  const closePanel = () => {
    logExpandButton.current?.focus();
    setToolPanel(null);
  };

  const minimizePanel = () => {
    logExpandButton.current?.focus();
    setToolPanel(current => current && { ...current, minimized: true });
  };

  const detachPanel = async () => {
    if (!toolPanel || !nativePanels || detaching) return;
    const tool = toolPanel.tool;
    setDetaching(true);
    try {
      await nativePanels.open(tool);
      setToolPanel(current => current?.tool === tool ? null : current);
    } catch { setToast('弹出窗口失败，面板仍保留在当前工作区。'); }
    finally { setDetaching(false); }
  };

  const openVideoWindow = async () => {
    setVideoContextMenu(null);
    if (!nativePanels || detaching) return;
    setDetaching(true);
    try { await nativePanels.open('video'); }
    catch { setToast('无法打开独立视频窗口，右上角预览仍可使用。'); }
    finally { setDetaching(false); }
  };

  const navigateToPage = (next: Page) => {
    if (next === '自动流程' && !['bdsp', 'frlg'].includes(game)) return;
    if (['定点数据', '闪光反查区域', '眨眼捕获'].includes(next) && game !== 'bdsp') return;
    setPage(next);
    setVisitedPages(current => new Set(current).add(next));
    if (inlineLabelsOpen) setVideoLabelsOpen(false);
  };
  const selectAutomationTab = (kind: AutomationKind) => {
    setAutomationTab(kind);
    setVisitedAutomationTabs(current => new Set(current).add(kind));
  };
  const navigateToAutomation = (kind: AutomationKind) => {
    selectAutomationTab(kind);
    navigateToPage('自动流程');
  };
  // Opens a running task even when another game is being viewed.
  const viewTask = (taskGame: GameId, nextPage: Page, kind?: AutomationKind) => {
    if (taskGame !== game) { setGame(taskGame); addLog('已切换查看：' + games.find(item => item.id === taskGame)!.label + '。'); }
    if (kind) selectAutomationTab(kind);
    setPage(nextPage);
    setVisitedPages(current => new Set(current).add(nextPage));
    if (inlineLabelsOpen) setVideoLabelsOpen(false);
  };
  const sendSeedToStatic = (pair: string[]) => {
    setStaticSeedRequest({ id: Date.now(), pair: [...pair] });
    navigateToPage('定点数据');
    addLog('已把眨眼捕获的 Seed 填入定点数据，点击“生成”查看候选。', '系统', 'success');
  };

  const toggleVideoLabels = () => {
    setVideoLabelsOpen(!panelWindows.videoLabelsOpen);
    if (videoDetached) void openVideoWindow();
  };

  const openVideoContextMenu = (event: ReactMouseEvent<HTMLElement>) => {
    event.preventDefault();
    if (blink.selection || blink.selecting || blink.suppressVideoContextMenu()) return;
    setVideoContextMenu({
      x: Math.min(event.clientX, Math.max(8, window.innerWidth - 180)),
      y: Math.min(event.clientY, Math.max(8, window.innerHeight - (game === 'bdsp' ? 128 : 54))),
    });
  };

  const startVideoResize = (event: ReactPointerEvent<HTMLButtonElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    videoResize.current = { startX: event.clientX, width: videoWidth };
    event.currentTarget.setPointerCapture(event.pointerId);
  };

  const resizeVideo = (event: ReactPointerEvent<HTMLButtonElement>) => {
    const start = videoResize.current;
    if (!start) return;
    setVideoWidth(clampVideoWidth(start.width + start.startX - event.clientX));
  };

  const finishVideoResize = (event: ReactPointerEvent<HTMLButtonElement>) => {
    videoResize.current = null;
    if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId);
  };

  const nudgeVideoSize = (event: ReactKeyboardEvent<HTMLButtonElement>) => {
    if (!['ArrowLeft', 'ArrowRight'].includes(event.key)) return;
    event.preventDefault();
    const step = event.shiftKey ? 32 : 16;
    setVideoWidth(current => clampVideoWidth(current + (event.key === 'ArrowLeft' ? step : -step)));
  };

  useEffect(() => nativePanels?.onAction(action => {
    if (action.type === 'clear-logs') setLogs([]);
    if (action.type === 'dock' && action.tool === 'logs') setToolPanel(current => ({ tool: 'logs', minimized: false, expanded: current?.expanded ?? false }));
  }), [nativePanels]);

  useEffect(() => {
    void nativePanels?.publishLogs(logs).catch(() => setToast('独立窗口的日志同步失败，请重新打开窗口。'));
  }, [logs, nativePanels]);

  const saveDraft = useCallback(async () => {
    try {
      if (await saveScript()) setToast('脚本已保存到文件');
    } catch (error) {
      setToast('保存失败：' + scriptError(error));
      addLog('脚本保存失败，编辑内容仍保留在当前窗口。', '脚本', 'warning');
    }
  }, [addLog, saveScript]);

  useEffect(() => {
    window.desktop?.getMetadata().then(data => setVersion(data.version)).catch(() => undefined);
  }, []);

  const runStarted = run?.started;
  useEffect(() => {
    if (runStarted === undefined) return;
    const timer = window.setInterval(() => setElapsed(Math.floor((Date.now() - runStarted) / 1000)), 250);
    return () => window.clearInterval(timer);
  }, [runStarted]);

  useEffect(() => {
    if (!toast) return;
    const timer = window.setTimeout(() => setToast(''), 2600);
    return () => window.clearTimeout(timer);
  }, [toast]);

  useEffect(() => {
    const keyDown = (event: KeyboardEvent) => {
      if (event.isComposing) return;
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k' && !modal) {
        event.preventDefault();
        setGameMenuOpen(false);
        setPaletteOpen(value => !value);
      }
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's' && page === '脚本编辑' && !modal && !paletteOpen) {
        event.preventDefault();
        saveDraft();
      }
      if (event.key === 'Escape' && gameMenuOpen) {
        setGameMenuOpen(false);
        gameButton.current?.focus();
      }
    };
    const outsideClick = (event: PointerEvent) => {
      if (!switcher.current?.contains(event.target as Node)) setGameMenuOpen(false);
    };
    window.addEventListener('keydown', keyDown);
    window.addEventListener('pointerdown', outsideClick);
    return () => {
      window.removeEventListener('keydown', keyDown);
      window.removeEventListener('pointerdown', outsideClick);
    };
  }, [gameMenuOpen, modal, page, paletteOpen, saveDraft]);

  useEffect(() => {
    if (gameMenuOpen) switcher.current?.querySelector<HTMLButtonElement>('[aria-checked="true"]')?.focus();
  }, [gameMenuOpen]);

  const toggleRunning = () => {
    const api = window.desktop?.devices?.execution;
    if (api) {
      if (run) {
        void Promise.resolve(startingRun.current).then(() => api.stop()).catch(error => { setToast(error.message); addLog(error.message, '脚本', 'warning'); });
      } else if (validation.state === 'invalid') {
        setToast(validation.diagnostic?.message || '请先修正脚本错误。');
      } else if (library.active && !startingRun.current) {
        const { path, name, body } = library.active;
        const folder = parentFolder(path) || 'scripts';
        const attempt = { started: Date.now(), runId: undefined as string | undefined };
        currentRun.current = attempt;
        setElapsed(0); setRun({ folder, scriptName: name, path, text: body, started: attempt.started });
        const start = async () => {
          if (overlayApi) await overlayApi.setActive(false);
          addLog(folder + ' · ' + name + '：准备执行。', '脚本');
          const { runId } = await api.start({ text: body, path });
          if (currentRun.current === attempt) attempt.runId = runId;
        };
        startingRun.current = start().catch(error => {
          if (currentRun.current === attempt) { currentRun.current = null; setRun(null); }
          setToast(scriptError(error)); addLog(scriptError(error), '脚本', 'warning');
        }).finally(() => { startingRun.current = null; });
      }
      return;
    }
    if (run) {
      setElapsed(Math.floor((Date.now() - run.started) / 1000));
      setRun(null);
      addLog('运行演示已停止。', '脚本');
    } else if (library.active) {
      setElapsed(0);
      const scriptName = library.active.name.trim() || '未命名脚本';
      const folder = parentFolder(library.active.path) || 'scripts';
      setRun({ folder, scriptName, path: library.active.path, text: script, started: Date.now() });
      addLog(folder + ' · ' + scriptName + '：开始运行演示，不向设备发送操作。', '脚本', 'success');
    }
  };

  const toggleRecording = () => {
    if (!recording) {
      const start = async () => {
        if (overlayApi && !(await overlayApi.getState()).active) {
          addLog('请先启用虚拟手柄，再开始录制。', '手柄', 'warning');
          return;
        }
        recordingRef.current = true;
        setRecording(true);
        recordingClock.current = 0;
        recordedDirections.current = { LS: new Set(), RS: new Set(), hat: new Set() };
        await window.desktop?.devices?.controller.reset().catch(() => {});
        addLog('开始录制，虚拟手柄输入会按时间写入当前脚本。', '手柄');
      };
      void start().catch(error => addLog(error instanceof Error ? error.message : String(error), '手柄', 'warning'));
      return;
    }
    recordingRef.current = false;
    setRecording(false);
    recordingClock.current = 0;
    recordedDirections.current = { LS: new Set(), RS: new Set(), hat: new Set() };
    void window.desktop?.devices?.controller.reset().catch(() => {});
    addLog('录制完成，输入已写入当前脚本。', '手柄');
  };

  const automationState = automation.snapshot?.state;
  const runTasks: RunTask[] = [
    ...(runningAutomationKind ? [{
      id: 'bdsp-automation', gameLabel: '珍钻复刻', title: runningAutomationKind === 'tid' ? '自动 TID' : '自动定点',
      detail: game === 'bdsp' ? [automationState?.progress?.loop_index ? `第 ${automationState.progress.loop_index} 轮` : '', automationState?.progress?.phase || automationState?.message || ''].filter(Boolean).join(' · ') : '',
      stopLabel: `停止珍钻复刻 · ${runningAutomationKind === 'tid' ? '自动 TID' : '自动定点'}`, stopping: automationState?.status === 'stopping',
      current: game === 'bdsp' && page === '自动流程', onStop: () => void Promise.resolve(automation.api?.stop()).catch(error => setToast(error instanceof Error ? error.message : String(error))),
      onView: () => viewTask('bdsp', '自动流程', runningAutomationKind),
    }] : []),
    ...(frlgRunBusy(frlgRun) ? [{
      id: 'frlg-automation', gameLabel: '火叶', title: '自动流程', detail: game === 'frlg' ? frlgRun?.message || '' : '',
      stopLabel: '停止火叶 · 自动流程', stopping: frlgRun?.status === 'stopping', current: game === 'frlg' && page === '自动流程',
      onStop: () => void Promise.resolve(window.desktop?.frlgAutomation?.stop()).then(value => value && setFrlgRun(value)).catch(error => setToast(error instanceof Error ? error.message : String(error))),
      onView: () => viewTask('frlg', '自动流程'),
    }] : []),
    ...(blink.busy && !automationBusy(automationState) ? [{
      id: 'bdsp-blink', gameLabel: '珍钻复刻', title: ['tracking', 'countdown', 'timeline'].includes(blink.state.status) ? '眨眼推进' : '眨眼捕获',
      detail: '', stopLabel: '停止珍钻复刻 · 眨眼捕获', stopping: blink.state.status === 'stopping', current: game === 'bdsp' && page === '眨眼捕获',
      onStop: () => void blink.stop(), onView: () => viewTask('bdsp', '眨眼捕获'),
    }] : []),
    ...(run ? [{
      id: 'script-run', gameLabel: '脚本', title: run.scriptName, detail: formatElapsed(elapsed),
      stopLabel: `停止脚本 · ${run.scriptName}`, current: page === '脚本编辑', onStop: toggleRunning, onView: () => navigateToPage('脚本编辑'),
    }] : []),
  ];

  const actions: CommandAction[] = [
    { label: '首页', keywords: 'home', icon: <Home size={16} />, run: () => navigateToPage('首页') },
    { label: '脚本编辑', keywords: 'script editor', icon: <TerminalSquare size={16} />, run: () => navigateToPage('脚本编辑') },
    ...(game === 'bdsp' ? [
      { label: '自动流程', keywords: 'automation', icon: <Crosshair size={16} />, run: () => navigateToPage('自动流程') },
      { label: '自动定点', keywords: 'automation static', icon: <Crosshair size={16} />, run: () => navigateToAutomation('static') },
      { label: '自动定点 · 逃跑续搜', keywords: 'escape continue 未出闪 逃跑 续搜', icon: <Crosshair size={16} />, run: () => { navigateToAutomation('static'); requestAnimationFrame(() => document.getElementById('static-feature-escape')?.scrollIntoView({ block: 'center' })); } },
      { label: '自动 TID', keywords: 'automation tid', icon: <IdCard size={16} />, run: () => navigateToAutomation('tid') },
      { label: '定点数据', keywords: 'static pokemon pokefinder encounter', icon: <Table2 size={16} />, run: () => navigateToPage('定点数据') },
      { label: '闪光反查区域', keywords: 'ocr recognition shiny roi', icon: <ScanText size={16} />, run: () => navigateToPage('闪光反查区域') },
      { label: '眨眼捕获', keywords: 'blink seed project xs', icon: <Eye size={16} />, run: () => navigateToPage('眨眼捕获') },
    ] : game === 'frlg' ? [
      { label: '自动流程', keywords: 'FRLG automation static stationary encounter', icon: <Crosshair size={16} />, run: () => navigateToPage('自动流程') },
    ] : []),
    { label: '视频预览', keywords: 'video preview', icon: <MonitorPlay size={16} />, run: () => showPanel('video') },
    { label: '日志中心', keywords: 'logs history', icon: <FileClock size={16} />, run: () => showPanel('logs') },
    { label: '视频源', keywords: 'tv source', icon: <Tv size={16} />, run: () => openModal('video') },
    { label: '虚拟手柄', keywords: 'controller gamepad', icon: <Gamepad2 size={16} />, run: () => void toggleVirtualController() },
    { label: '按键映射', keywords: 'keyboard mapping', icon: <Keyboard size={16} />, run: () => openModal('mapping') },
    { label: '脚本编辑帮助', keywords: 'help', icon: <CircleHelp size={16} />, run: () => openModal('help') },
    { label: '设置', keywords: 'settings preferences', icon: <Settings size={16} />, run: () => openModal('settings') },
  ];

  return (
    <div className="app-shell" data-collapsed={collapsed} data-desktop={Boolean(window.desktop)}>
      <aside className="sidebar" aria-label="功能导航">
        <div className="sidebar-top">
          <div className="workspace-switcher" ref={switcher}>
            <button ref={gameButton} className="workspace-button" title={activeGame.label + ' · ' + activeGame.detail} aria-label={'切换游戏：' + activeGame.label} aria-expanded={gameMenuOpen} aria-controls="game-menu" aria-haspopup="menu" onClick={() => setGameMenuOpen(value => !value)}>
              <GameEmblem game={activeGame.id} compact={!collapsed} />
              <strong>{activeGame.label}</strong><ChevronDown size={13} />
            </button>
            {gameMenuOpen && (
              <div className="game-menu" id="game-menu" role="menu" aria-label="选择游戏"
                onKeyDown={event => {
                  if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
                  event.preventDefault();
                  const buttons = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>('button'));
                  const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
                  const next = event.key === 'Home' ? 0 : event.key === 'End' ? buttons.length - 1 : (index + (event.key === 'ArrowDown' ? 1 : -1) + buttons.length) % buttons.length;
                  buttons[next]?.focus();
                }}>
                <div className="menu-label">游戏环境</div>
                {games.map(item => (
                  <button key={item.id} role="menuitemradio" aria-checked={item.id === game} className={'game-option ' + (item.id === game ? 'selected' : '')}
                    onClick={() => {
                      setGame(item.id); setGameMenuOpen(false); gameButton.current?.focus();
                      if (item.id === 'swsh' && ['定点数据', '闪光反查区域', '眨眼捕获', '自动流程'].includes(page)) setPage('首页');
                      if (item.id === 'frlg' && ['定点数据', '闪光反查区域', '眨眼捕获'].includes(page)) setPage('首页');
                      if (item.id !== game) addLog('已切换查看：' + item.label + '。');
                    }}>
                    <GameEmblem game={item.id} />
                    <span><strong>{item.label}</strong><small>{item.generation} · {item.detail}</small></span>
                    {item.id === game && <Check size={14} />}
                  </button>
                ))}
              </div>
            )}
          </div>
          <GlobalTools connections={actualConnections} notificationStatus={notificationError ? 'failed' : notificationState?.status || 'unconfigured'} open={openModal}
            reconnect={reconnectDevices} reconnectBusy={reconnectBusy} reconnectAvailable={Boolean(deviceConnections.api)}
            virtualControllerOpen={virtualControllerOpen} toggleVirtualController={() => void toggleVirtualController()}
            messages={{ video: devices.audio?.status === 'failed' ? (devices.video.status === 'connected' ? '视频已连接，游戏音频失败：' : '游戏音频失败：') + devices.audio.message : devices.video.status === 'failed' ? devices.video.message : undefined, controller: devices.controller.status === 'failed' ? devices.controller.message : undefined }} />
        </div>

        <nav className="sidebar-nav" aria-label="工作区">
          <NavItem label="首页" icon={<Home size={16} />} active={page === '首页'} onClick={() => navigateToPage('首页')} />
          {game === 'bdsp' && <>
            <div className="nav-group" aria-hidden="true">离线计算</div>
            <NavItem label="定点数据" icon={<Table2 size={16} />} active={page === '定点数据'} onClick={() => navigateToPage('定点数据')} />
          </>}
          {['bdsp', 'frlg'].includes(game) && <>
            <div className="nav-group" aria-hidden="true">{game === 'bdsp' ? '需要设备' : '自动化'}</div>
            {game === 'bdsp' && <NavItem label="眨眼捕获" icon={<Eye size={16} />} active={page === '眨眼捕获'} onClick={() => navigateToPage('眨眼捕获')} running={blink.busy} />}
            <NavItem label="自动流程" icon={<Crosshair size={16} />} active={page === '自动流程'} onClick={() => navigateToPage('自动流程')} running={game === 'bdsp' ? !!runningAutomationKind : frlgRunBusy(frlgRun)} />
            {game === 'bdsp' && <NavItem label="闪光反查区域" icon={<ScanText size={16} />} active={page === '闪光反查区域'} onClick={() => navigateToPage('闪光反查区域')} />}
          </>}
          <div className="nav-group" aria-hidden="true">工具</div>
          <NavItem label="脚本编辑" icon={<TerminalSquare size={16} />} active={page === '脚本编辑'} onClick={() => navigateToPage('脚本编辑')} running={!!run} />
        </nav>
        <footer className="sidebar-footer">
          <span className="brand-mark" aria-hidden="true" />
          <div className="sidebar-brand"><span>Auto Poke RNG</span><small>界面预览 · {version}</small></div>
          <button ref={settingsButton} className={'icon-button sidebar-settings ' + (modal === 'settings' ? 'active' : '')}
            type="button" title="设置" aria-label="设置" aria-haspopup="dialog" aria-expanded={modal === 'settings'}
            onClick={() => openModal('settings')}><Settings size={16} /></button>
        </footer>
      </aside>

      <main className="main-content">
        <header className="topbar">
          <IconButton label={collapsed ? '展开侧栏' : '收起侧栏'} onClick={() => setCollapsed(value => !value)}>
            {collapsed ? <PanelLeftOpen size={16} /> : <PanelLeftClose size={16} />}
          </IconButton>
          <h1>{page}</h1>
          <span className="topbar-game" title={'当前查看：' + activeGame.label}>{activeGame.label}</span>
          <div className="topbar-actions">
            <RunIndicator tasks={runTasks} />
            <button className="search-trigger" title="快速查找 (Ctrl+K)" aria-label="快速查找" onClick={() => setPaletteOpen(true)}><Search size={15} /><kbd>Ctrl K</kbd></button>
            {!automationBusy(automation.snapshot?.state) && <span className="run-state"><span className={'status-dot ' + (run || recording || blinkBusyInView ? 'success' : '')} />{run ? run.folder + (window.desktop?.devices ? ' · 运行中' : ' · 演示运行中') : recording ? '录制预览中' : blinkBusyInView ? ['tracking', 'countdown', 'timeline'].includes(blink.state.status) ? `当前帧数 ${(blink.state.tracking?.advances ?? blink.state.result?.baselineAdvances)?.toLocaleString() ?? '—'}` : blink.state.mode === 'preview' ? '眨眼识别预览' : '眨眼捕获中' : '待命'}</span>}
            <button className={'icon-button rail-toggle' + (railCollapsed ? ' active' : '')} type="button" aria-pressed={!railCollapsed} aria-label={railCollapsed ? '展开视频与日志栏' : '收起视频与日志栏'} title={railCollapsed ? '展开视频与日志栏（视频保持连接）' : '收起视频与日志栏，给当前页面更多宽度'} onClick={toggleRail}>
              {railCollapsed ? <PanelRightOpen size={16} /> : <PanelRightClose size={16} />}
            </button>
          </div>
        </header>

        <div className="workspace-content" data-page={page} data-rail-collapsed={railCollapsed || undefined} data-labels-open={inlineLabelsOpen || undefined} data-automation-workspace={page === '自动流程' || undefined} style={{ '--video-width': `${videoWidth}px` } as CSSProperties}>
          <div className="workspace-primary">
            <div className="workspace-page" hidden={inlineLabelsOpen}>
              {page === '脚本编辑' && <ScriptWorkspace scriptId={library.active?.path || ''} scriptName={library.active?.name || ''} script={script}
                onChange={body => library.update({ body })} onRename={name => library.update({ name })} onCursorChange={setCursor} saved={saved}
                busy={library.busy} statusLabel={!library.active ? '' : library.active.missing ? '文件已移除 · 编辑保留' : library.active.diskChanged ? '外部已修改 · 编辑保留' : saved ? '已保存' : '未保存'} onSave={saveDraft}
                library={<ScriptLibrary {...library} game={game} selectedPath={library.active?.path} />}
                logs={easyConLogs} clearLogs={() => setLogs(entries => entries.filter(log => !isEasyConLog(log)))} running={Boolean(run)} runningName={run?.scriptName}
                runningLine={run && run.path === library.active?.path && run.text === script && run.progress?.source === run.path ? run.progress.line : undefined}
                progress={run?.progress} validation={validation} recording={recording} elapsed={elapsed} toggleRunning={toggleRunning} toggleRecording={toggleRecording} openModal={openModal}
                virtualControllerOpen={virtualControllerOpen} toggleVirtualController={() => void toggleVirtualController()}
                labelButton={<VideoLabelsButton variant="tool" expanded={panelWindows.videoLabelsOpen} toggle={toggleVideoLabels} />} />}
              {visitedPages.has('自动流程') && <div className="automation-hub" hidden={page !== '自动流程'}>
                {game === 'bdsp' && runningAutomationKind && runningAutomationKind !== automationTab && <div className="automation-hub-running-notice" role="status">
                  <span>{runningAutomationKind === 'tid' ? '自动 TID' : '自动定点'}正在运行，此页暂不能启动。</span>
                  <button type="button" onClick={() => selectAutomationTab(runningAutomationKind)}>返回运行页</button>
                </div>}
                {game === 'bdsp' && <>
                  {visitedAutomationTabs.has('static') && <div className="automation-page automation-hub-panel" id="automation-panel-static" hidden={automationTab !== 'static'}><AutomationWorkspace kind="static" profile={bdspProfile} blinkConfig={blink.config} blinkConfigs={blink.configs} devices={devices} openLogs={() => showPanel('logs')} onSwitchKind={() => selectAutomationTab('tid')} onOpenBlink={() => navigateToPage('眨眼捕获')} onOpenScripts={() => navigateToPage('脚本编辑')} onViewChange={setStaticView} /></div>}
                  {visitedAutomationTabs.has('tid') && <div className="automation-page automation-hub-panel" id="automation-panel-tid" hidden={automationTab !== 'tid'}><AutomationWorkspace kind="tid" profile={bdspProfile} blinkConfig={blink.config} blinkConfigs={blink.configs} openLogs={() => showPanel('logs')} onSwitchKind={() => selectAutomationTab('static')} /></div>}
                </>}
                {game === 'frlg' && <FrlgAutomationWorkspace profile={frlgSaves.active} targetIntent={frlgTargetIntent} onTargetConsumed={() => setFrlgTargetIntent(null)} onOpenLogs={() => showPanel('logs')} />}
              </div>}
              {visitedPages.has('闪光反查区域') && <div hidden={game !== 'bdsp' || page !== '闪光反查区域'}><OcrWorkspace overlayTarget={bdspVideoOverlayActive && page === '闪光反查区域' ? ocrOverlayHost : null} previewTarget={game === 'bdsp' && page === '闪光反查区域' ? ocrPreviewHost : null} /></div>}
              {visitedPages.has('定点数据') && game === 'bdsp' && <div className="static-data-page" hidden={page !== '定点数据'}><StaticDataWorkspace profile={bdspProfile} seedRequest={staticSeedRequest} onLog={message => addLog(message, '系统', 'success')} /></div>}
              {game === 'bdsp' && page === '眨眼捕获' && <BlinkWorkspace blink={blink} video={devices.video} onSendSeed={sendSeedToStatic} />}
              {page === '首页' && (game === 'bdsp' ? <BdspHomeWorkspace profile={bdspProfile} onChange={setBdspProfile} onOpenScript={() => navigateToPage('脚本编辑')} /> : game === 'frlg' ? <FrlgHomeWorkspace saves={frlgSaves} onOpenAutomation={route => { setFrlgTargetIntent(route ? { profileId: frlgSaves.activeId, route } : null); navigateToPage('自动流程'); }} /> : <SwshHomeWorkspace onOpenScript={() => navigateToPage('脚本编辑')} />)}
            </div>
            <section className="workspace-labels" aria-label="标签工作区" hidden={!inlineLabelsOpen}>
              <VideoPreview labelsOnly labelsOpen={inlineLabelsOpen} labelFolder={labelFolder} referenceTarget={labelReferenceHost} onCloseLabels={() => setVideoLabelsOpen(false)} />
            </section>
            {toolPanel?.tool === 'logs' && <FloatingSidePanel contained state={toolPanel} title="日志中心" icon={<FileClock size={16} />}
              headerContent={window.desktop?.automation && <div className="log-header-slot" ref={setFloatingLogHeaderHost} />}
              detach={nativePanels ? detachPanel : undefined} detaching={detaching}
              minimize={minimizePanel} restore={() => showPanel('logs')} toggleExpanded={() => setToolPanel(current => current && { ...current, expanded: !current.expanded })} close={closePanel}>
              <LogsPanel logs={logs} source={panelWindows.logSource} setSource={setLogSource} clear={() => setLogs([])} headerTarget={floatingLogHeaderHost} />
            </FloatingSidePanel>}
          </div>
          <aside className="workspace-right-rail" aria-label="固定工作区侧栏">
            <section ref={videoRegion} className="persistent-video" aria-label="视频预览" tabIndex={-1} onContextMenu={openVideoContextMenu}>
              <VideoPreview previewOnly />
              <div ref={setOcrOverlayHost} className="video-roi-host" aria-hidden={!bdspVideoOverlayActive || undefined} hidden={!bdspVideoOverlayActive} />
              {bdspVideoOverlayActive && page === '眨眼捕获' && <BlinkVideoOverlay blink={blink} video={devices.video} target={ocrOverlayHost} />}
              {bdspVideoOverlayActive && page === '自动流程' && <AutomationVideoOverlay state={automation.snapshot?.state} video={devices.video} target={ocrOverlayHost} />}
              <button className="video-resize-handle" type="button" aria-label="调整视频预览大小" title="拖动调整视频大小，保持 16:9"
                onPointerDown={startVideoResize} onPointerMove={resizeVideo} onPointerUp={finishVideoResize} onPointerCancel={finishVideoResize}
                onLostPointerCapture={() => { videoResize.current = null; }} onKeyDown={nudgeVideoSize}><Maximize2 size={13} aria-hidden="true" /></button>
            </section>
            <div ref={setLabelReferenceHost} className="persistent-label-reference" aria-label="搜图标签与标注步骤" aria-hidden={!inlineLabelsOpen || undefined} hidden={!inlineLabelsOpen} />
            <div ref={setOcrPreviewHost} className="persistent-ocr-preview" aria-hidden={game !== 'bdsp' || page !== '闪光反查区域' || undefined} hidden={game !== 'bdsp' || page !== '闪光反查区域'} />
            <section ref={logRegion} className="persistent-logs" data-log-header={!!window.desktop?.automation} aria-labelledby="persistent-logs-title" aria-hidden={paletteOpen || inlineLabelsOpen || page === '闪光反查区域' || undefined} hidden={inlineLabelsOpen || page === '闪光反查区域'} tabIndex={-1}>
              <header className={'persistent-logs-header' + (window.desktop?.automation ? ' log-host-header' : '')}>
                <FileClock size={15} />
                <h2 id="persistent-logs-title">日志中心</h2>
                {window.desktop?.automation && <div className="log-header-slot" ref={setLogHeaderHost} />}
                <button ref={logExpandButton} className="text-button" onClick={() => showPanel('logs')}>展开</button>
              </header>
              <LogsPanel logs={logs} source={panelWindows.logSource} setSource={setLogSource} clear={() => setLogs([])} headerTarget={logHeaderHost} />
            </section>
          </aside>
        </div>
        <footer className="workspace-footer" aria-label="工作区状态">
          <div className="workspace-status">
            {page === '脚本编辑' ? <>
              <span>文本脚本</span>
              <span className="workspace-cursor">行 {cursor.line}，列 {cursor.column}</span>
              <span>UTF-8</span>
              <span>{script.split('\n').length} 行</span>
            </> : page === '闪光反查区域' ? <span>闪光反查区域</span> : page === '定点数据' ? <span>定点数据</span> : <span>{activeGame.label}</span>}
          </div>
        </footer>
      </main>

      {modal === 'mapping' && <KeyMappingDialog close={closeModal} onSaved={async mapping => { await overlayApi?.setMapping(mapping); }} />}
      {modal && modal !== 'mapping' && <ToolsDialog modal={modal} close={closeModal} onInput={key => { if (recording) addLog('输入预览：' + key, '手柄'); }} />}
      {!overlayApi && virtualControllerOpen && <VirtualControllerWindow close={() => setVirtualControllerOpen(false)} onInput={key => { if (recording) addLog('输入预览：' + key, '手柄'); }} />}
      {paletteOpen && <CommandPalette actions={actions} close={() => setPaletteOpen(false)} />}
      {videoContextMenu && <div className="video-context-menu" role="menu" style={{ left: videoContextMenu.x, top: videoContextMenu.y }} onPointerDown={event => event.stopPropagation()}>
        <button type="button" role="menuitem" aria-label="弹出视频窗口" onClick={() => void openVideoWindow()}>弹出视频窗口</button>
        {game === 'bdsp' && <>
          <button type="button" role="menuitem" disabled={blink.busy || blink.selecting || devices.video.status !== 'connected'} onClick={() => { setVideoContextMenu(null); navigateToPage('眨眼捕获'); void blink.beginSelection('eye'); }}>框选眨眼眼睛模板</button>
          <button type="button" role="menuitem" disabled={blink.busy || blink.selecting || devices.video.status !== 'connected'} onClick={() => { setVideoContextMenu(null); navigateToPage('眨眼捕获'); void blink.beginSelection('roi'); }}>框选眨眼 ROI</button>
        </>}
      </div>}
      {(toast || panelError) && <div className="toast" role="status"><Check size={15} />{toast || panelError}</div>}
      {connectionNotice && <ConnectionNotice notice={connectionNotice} close={closeConnectionNotice} retry={reconnectDevices} busy={reconnectBusy} />}
    </div>
  );
}

function IconButton({ label, onClick, children }: { label: string; onClick: () => void; children: ReactNode }) {
  return <button className="icon-button" type="button" title={label} aria-label={label} onClick={onClick}>{children}</button>;
}

function NavItem({ label, icon, active, onClick, running = false }: { label: string; icon: ReactNode; active: boolean; onClick: () => void; running?: boolean }) {
  return <button className={'nav-item ' + (active ? 'active' : '')} title={label} aria-current={active ? 'page' : undefined} onClick={onClick}>{icon}<span>{label}</span>{running && <i className="nav-running" aria-hidden="true" />}</button>;
}
