import { useEffect, useRef, useState } from 'react';
import type { CaptureMode, Commands, OcrRegion, PreviewFrame, Rect, ScriptFile } from '../contract/types';
import { isStarter } from '../data/game';
import { gameById } from '../data/games';
import { api, useEyePreview, clearEyeSeed, setEyeSeed, controllerOccupied, getState, navigate, openVirtualPad, setState, showRecordingPad, setUi, takeRecordedLines, toast, usePreviewFrame, useStore, shallow } from '../store';
import { I, Spinner } from '../ui/icons';
import { Modal, Seed, Seg, TargetTint } from '../ui/common';
import { CodeEditor } from '../ui/CodeEditor';
import { CanvasFrame, Desk, DeskSide, FindBox, GoStatus, Row, RowLink, SeedRows, type SeedPair } from '../ui/desk';
import { BeadCount } from '../ui/RunBeads';
import { LiveLog } from '../ui/Shell';
import { ViewTabs } from '../ui/stage';
import { VideoStage, type StageHandle } from '../ui/VideoStage';
import { useSeedConfigs } from '../ui/SeedConfigEditor';
import { SeedPick } from '../ui/SeedPick';
import { scoreView } from '../ui/MatchScore';
import { fileName, fmtInt, normSeed, rectText } from '../lib/format';
import { listScripts, SCRIPT_KINDS } from '../lib/scripts';
import { errorText, frameError, frameIdentity } from '../lib/frames';
import { holdFrame } from '../lib/frame-edit';
import { isTauri } from '../desktop/backend';
import { PALETTE } from '../ui/palette';
import './tools.css';

// ════════════════ 测种与校正 ════════════════
const CAPTURE_TABS: { v: CaptureMode; l: string; tip: string }[] = [
  { v: 'seed', l: '测种', tip: '记录 40 次眨眼，求解当前 Seed。' },
  { v: 'tid', l: 'TID 测种', tip: '记录小卡比兽 64 次眨眼，求解 TID 与 SID 所用的 Seed。' },
  { v: 'correction', l: '校正', tip: 'Seed 已知时，重新确定当前 Adv。' },
];
const RECENT_FROM = { probe: '配置试测', manual: '手动测种', hunt: '自动定点', starter: '御三家托管', tid: '自动 TID' } as const;
/** 平均多少秒眨一次：主角每 1.018 秒有八分之一的概率眨眼，小卡比兽的间隔均匀分布在 3.3 至 12.3 秒。 */
const BLINK_SEC = { seed: 8.1, tid: 7.8, correction: 8.1 } as const;
const minutes = (sec: number) => (sec < 45 ? '不足 1 分钟' : `约 ${Math.round(sec / 60)} 分钟`);
const HEX64 = /^(?:0x)?[0-9a-f]{1,16}$/i;

/** 一次眨眼一颗珠子，十颗一串（TID 十六颗一串）。`tone` 决定亮起的颜色。 */
function BlinkBeads({ done, total, tone, waiting }: { done: number; total: number; tone: 'sky' | 'mint' | 'coral'; waiting: boolean }) {
  const cols = total === 64 ? 16 : Math.min(10, total);
  return (
    <div className={`cap-beads ${tone}`} role="img" aria-label={`已记录 ${done} 次眨眼，共 ${total} 次`} style={{ ['--cols' as string]: cols, ['--rows' as string]: Math.ceil(total / cols) }} data-tour="capture-beads">
      {Array.from({ length: Math.ceil(total / cols) }, (_, row) => (
        <div key={row}>{Array.from({ length: Math.min(cols, total - row * cols) }, (_, col) => {
          const i = row * cols + col;
          return <b key={col} className={i < done ? 'on' : waiting && i === done ? 'next' : undefined} style={{ ['--i' as string]: i }} />;
        })}</div>
      ))}
    </div>
  );
}

/**
 * 手动测种与校正。台上是眨眼的计数，一次眨眼亮一颗珠子；测成之后换成 Seed 和实时推进的 Adv。
 * 配置、已知的 Seed 和主按钮都在右栏。
 */
export function CapturePage() {
  const { capture, result, accepted, recent, warning, live, devices, overlay } = useStore((s) => ({
    capture: s.capture, result: s.captureResult, accepted: s.acceptedCapture,
    recent: s.lastSuccessfulSeed, warning: s.captureWarning, live: s.captureLive, devices: s.devices, overlay: s.overlay,
  }), shallow);
  const task = useStore((s) => s.task);
  // 配置编辑器试测（test: true）在编辑器内自带进度条，不顶替台上的计数。
  const active = capture && !capture.test ? capture : null;
  const [picked, setMode] = useState<CaptureMode>(() => result?.mode ?? accepted?.mode ?? 'seed');
  // 途中离开再回来，页签须停在正在进行的那一种，结束后结果才会显示在台上。
  useEffect(() => { if (active?.mode) setMode(active.mode); }, [active?.mode]);
  const mode = active?.mode ?? picked;
  const cfgs = useSeedConfigs();
  const [seedCfg, setSeedCfg] = useState('config_cave.json');
  const [tidCfg, setTidCfg] = useState('');
  // TID 测种看的是小卡比兽，用自己的一份配置；另外两种共用一份。
  const tidId = tidCfg || cfgs.find((c) => c.kind === 'tid')?.id || '';
  const cfgId = mode === 'tid' ? tidId : seedCfg;
  const cfg = cfgs.find((c) => c.id === cfgId);
  useEffect(() => { setEyeSeed('capture.seed', cfgId); return () => clearEyeSeed('capture.seed'); }, [cfgId]);
  // 「匹配度」跟着选中的配置走，不留上一份的分数。
  useEffect(() => { setUi({ eyeShow: 'score' }); return () => setUi({ eyeShow: false }); }, []);
  useEyePreview(true);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  const act = async (run: () => Promise<void>) => {
    setPending(true);
    setError('');
    try { await run(); } catch (err) { setError(errorText(err)); } finally { setPending(false); }
  };
  const [known, setKnown] = useState<SeedPair>({ seed0: '', seed1: '' });
  const [npc, setNpc] = useState<'normal' | 'onePkNpc'>('normal');
  const correctWith = (pair: SeedPair) => { setKnown({ seed0: pair.seed0, seed1: pair.seed1 }); setMode('correction'); setError(''); };
  useEffect(() => {
    if (cfgs.length && !cfgs.some((c) => c.id === seedCfg)) setSeedCfg(cfgs.find((c) => c.kind === 'normal')?.id ?? cfgs[0].id);
  }, [seedCfg, cfgs]);
  // 校正场景默认跟随配置中的「1 PK NPC 校正」
  useEffect(() => {
    if (cfg) setNpc(cfg.onePkNpc ? 'onePkNpc' : 'normal');
  }, [cfg?.id, cfg?.onePkNpc]);
  const busyTask = !!task && task.status !== 'stopped';
  const noVideo = devices.video.status !== 'connected';
  const disabled = busyTask || noVideo || pending;
  const seedsReady = [known.seed0, known.seed1].every((seed) => HEX64.test(seed.trim()));
  const canStart = !disabled && !capture && !!cfg?.hasTemplate && (mode !== 'correction' || seedsReady);
  const start = () => act(() => mode === 'correction'
    ? api().request('capture.correct', { configId: cfgId, seed0: normSeed(known.seed0), seed1: normSeed(known.seed1), npcMode: npc })
    : api().request('capture.start', { configId: cfgId, mode }));

  const stale = overlay.matchConfigId !== cfgId;
  const score = stale ? scoreView(undefined, undefined, undefined) : scoreView(overlay.matchScore, overlay.threshold, overlay.matchReason);
  const total = active?.total ?? (mode === 'tid' ? 64 : mode === 'seed' ? 40 : npc === 'onePkNpc' ? 20 : 7);
  const mine = !active && result?.mode === mode ? result : null, solved = !!mine?.ok && accepted?.mode === mode;
  const words = accepted ? [accepted.seed0, accepted.seed1].flatMap((seed) => { const hex = normSeed(seed); return [hex.slice(0, 8), hex.slice(8)]; }) : [];
  const ticking = !!live?.active, adv = live?.adv ?? accepted?.adv ?? 0, left = active ? active.total - active.done : 0;
  const status = error ? { tone: 'bad', text: error } as const
    : active ? { tone: 'busy', text: warning && !warning.test ? warning.message : '正在记录眨眼，请勿操作游戏' } as const
      : capture ? { tone: 'busy', text: '测种配置正在试测' } as const
        : busyTask ? { tone: 'warn', text: '自动任务运行期间暂不可用' } as const
          : noVideo ? { tone: 'warn', text: '视频源未连接' } as const
            : !cfg ? { tone: 'warn', text: mode === 'tid' ? '尚无 TID 测种配置' : '尚未选定测种配置' } as const
              : !cfg.hasTemplate ? { tone: 'warn', text: '此配置尚缺眼睛模板' } as const
                : mode === 'correction' && !seedsReady ? { tone: 'warn', text: known.seed0 && known.seed1 ? 'Seed 不可用' : '尚缺已知的 Seed' } as const
                  : mine && !mine.ok ? { tone: 'bad', text: mine.message } as const : { tone: 'ok', text: '条件已齐备' } as const;
  return (
    <Desk title="测种与校正" className="cap" testId="capture" tabs={<ViewTabs label="测种方式" value={mode} options={CAPTURE_TABS} onChange={(next) => { if (!active) { setMode(next); setError(''); } }} />}
      lead={mode === 'tid' ? '游戏停在小卡比兽眨眼的画面，记录 64 次眨眼后求解 Seed' : mode === 'seed' ? '主角双眼可见、静立不动，记录 40 次眨眼后求解 Seed'
        : `已知 Seed 时，记录 ${total} 次眨眼即可确定当前 Adv`}>
      <TargetTint />
      <div className="cap-stage" data-mode={mode} data-testid="capture-stage" data-state={active ? 'run' : solved ? 'done' : mine ? 'fail' : 'idle'}>
        {solved ? <BeadCount value={fmtInt(adv)} unit="Adv" roll title={mode === 'correction' ? '校正完成' : 'Seed 已求得'}><p>{ticking ? '正随游戏实时推进' : '推进已停止'}</p></BeadCount>
          : <BeadCount value={String(active?.done ?? 0)} unit={`/ ${total}`} roll title={active ? '正在记录眨眼' : mine ? '本次未能完成' : '尚未开始'}>
            <p>{active ? left ? `尚余 ${left} 次，${minutes(left * BLINK_SEC[mode])}` : '眨眼已记录完毕，正在求解' : mine ? mine.message : `平均 ${Math.round(BLINK_SEC[mode])} 秒眨眼一次，全程${minutes(total * BLINK_SEC[mode])}`}</p>
          </BeadCount>}
        <BlinkBeads done={solved ? total : active?.done ?? 0} total={total} tone={solved ? 'mint' : 'sky'} waiting={!!active} />
        {accepted && !active && <section className="cap-seed" data-tour="capture-result" data-testid="capture-live-values">
          <dl>
            <div><dt>Seed0</dt><dd><Seed v={accepted.seed0} label="Seed0" /></dd></div>
            <div><dt>Seed1</dt><dd><Seed v={accepted.seed1} label="Seed1" /></dd></div>
          </dl>
          <p className="num">{!solved && <span>Adv {fmtInt(adv)}，{ticking ? '实时推进中' : '推进已停止'}</span>}
            <span title="同一对 Seed 的四段写法，供只接受 Seed[0-3] 的工具使用">Seed[0-3] <Seed v={words.join(' ')} parts={words} label="Seed[0-3]" /></span>
            {live && live.adv > 0 && <span title="推进到当前 Adv 时的随机数状态，亦可作为新的起始 Seed">当前状态 <Seed v={live.seed0} label="当前状态的前半" /> <Seed v={live.seed1} label="当前状态的后半" /></span>}</p>
          <div className="row wrap">
            <button className="btn" disabled={pending || !!capture || (!ticking && disabled)} onClick={() => act(() => api().request(ticking ? 'capture.liveStop' : 'capture.liveStart', {}))}>{ticking ? '停止推进' : '恢复推进'}</button>
            {accepted.mode === 'tid' ? <button className="btn" onClick={() => navigate('tid', { view: 'id-table', seed0: accepted.seed0, seed1: accepted.seed1, adv: accepted.adv, measuredAt: accepted.measuredAt })}>打开 ID 表</button>
              : <button className="btn" onClick={() => navigate('static', { seed0: accepted.seed0, seed1: accepted.seed1 })}>推算候选</button>}
            {mode !== 'correction' && <button className="btn" onClick={() => correctWith(accepted)}>用于校正</button>}
          </div>
        </section>}
      </div>
      <DeskSide go={<>
        <GoStatus tone={status.tone} testId="capture-status" action={noVideo && !busyTask ? <button className="btn" onClick={() => setUi({ popover: 'video' })}>连接视频源</button>
          : mode === 'correction' && !seedsReady && recent && !active ? <button className="btn" onClick={() => correctWith(recent)}>填入最近 Seed</button> : undefined}>{status.text}</GoStatus>
        {/* SPEC-15：手动停止在 IPC 排队期间即使切到配置试测，也只允许停止手动捕获。 */}
        {active ? <button className="btn lg go-stop" disabled={pending} onClick={() => act(() => api().request('capture.stop', { test: false }))} data-testid="capture-stop" data-tour="capture-go"><I.stop s={14} />停止</button>
          /* SPEC-25: 手动校正固定搜索 0～1,000,000，范围由网关决定。 */
          : <button className="btn primary lg" disabled={!canStart} onClick={start} data-testid={mode === 'correction' ? 'capture-correct' : 'capture-seed'} data-tour="capture-go"><I.play s={15} />{mode === 'correction' ? '开始校正' : mode === 'tid' ? '开始 TID 测种' : '开始测种'}</button>}
      </>}>
        <Row label="测种配置" tour="capture-config"><SeedPick key={mode === 'tid' ? 'tid' : 'seed'} id={cfgId} kinds={mode === 'tid' ? ['tid'] : undefined} list={cfgs} scope="capture.seed" testId="capture-config" label="测种配置" onPick={mode === 'tid' ? setTidCfg : setSeedCfg} /></Row>
        <Row label="匹配度" tour="capture-score"><b className={'num ' + score.cls} title={score.title} data-testid="capture-score">{score.text}</b><span className="dim">阈值 {!stale && overlay.threshold !== undefined ? overlay.threshold.toFixed(2) : '—'}</span></Row>
        {mode === 'correction' && <>
          <SeedRows value={known} valid={(word) => HEX64.test(word)} onChange={setKnown} ids={['capture-seed0', 'capture-seed1']} tour="capture-known" disabled={!!active} />
          <Row label="场景" tour="capture-npc"><Seg value={npc} label="校正场景" onChange={setNpc} disabled={!!active} options={[{ v: 'normal', l: '普通', title: '场景内没有走动的宝可梦，记录 7 次眨眼。' }, { v: 'onePkNpc', l: '1 PK NPC', title: '场景内有 1 只走动的宝可梦，记录 20 次眨眼。' }]} /></Row>
        </>}
        {/* SPEC-15: 各入口测得的 Seed 共用一份，可填作校正的起点；台上的 Adv 仍以手动测得的为准。 */}
        {recent && <RowLink label="最近 Seed" tour="capture-recent" onClick={() => { if (!active) correctWith(recent); }} title={`Seed0 ${recent.seed0}\nSeed1 ${recent.seed1}\n点按填入校正`}>取自{RECENT_FROM[recent.source]}，填入校正</RowLink>}
      </DeskSide>
    </Desk>
  );
}

// ════════════════ 脚本 ════════════════
export function ScriptPage() {
  const st = useStore((s) => s.script);
  const recSeq = useStore((s) => s.recordedSeq);
  const easycon = useStore((s) => s.devices.easycon);
  // 搜图标签页只在导航里有它的游戏（珍钻复刻）提供入口，火红叶绿不跳到别的游戏的页面。
  const hasLabels = useStore((s) => gameById(s.ui.game).nav.some((group) => group.items.some((item) => item.p === 'label')));
  // SPEC-LOCK/29：准备和收尾可能只有活动广播，倒计时也可能没有动作租约。
  // 占用期间禁用开始和继续录制，保留暂停、停止入口以结算已有按键。
  const recordBlocked = useStore((s) => controllerOccupied(s) || s.devices.easycon.status !== 'connected'
    || s.activity.blockers.some((b) => b.kind === 'prepare' || b.kind === 'run'));
  const connected = useStore((s) => s.connected);
  const [files, setFiles] = useState<ScriptFile[]>([]);
  const [path, setPath] = useState(isTauri ? '' : '我的/按住A连点.txt');
  const [text, setText] = useState('');
  const [saved, setSaved] = useState('');
  const [newPath, setNewPath] = useState<string | null>(null);
  const [createPath, setCreatePath] = useState<string | null>(null);
  const [createError, setCreateError] = useState('');
  const [loaded, setLoaded] = useState(false);
  const [pending, setPending] = useState('');
  const [error, setError] = useState('');
  const operation = useRef(false);
  const [resumeError, setResumeError] = useState('');
  const onPage = useStore((s) => s.nav.page === 'script');
  /** 台上是全部脚本，还是代码。 */
  const [choosing, setChoosing] = useState(false);
  /** 重新读取的次数。变一次就把清单和当前脚本都重读一遍。 */
  const [attempt, setAttempt] = useState(0);
  /** 有未保存的修改时，确认之后才做的事。 */
  const [leaving, setLeaving] = useState<(() => void) | null>(null);

  useEffect(() => {
    if (!connected) return;
    let active = true;
    listScripts(true).then((list) => {
      if (!active) return;
      setFiles(list);
      setPath((current) => current || st.file || list[0]?.path || '我的/新脚本.txt');
    }).catch((err: unknown) => { if (active) setError(errorText(err)); });
    return () => { active = false; };
  }, [connected, attempt]);
  useEffect(() => {
    if (!connected || !path) return;
    let active = true;
    setError('');
    setText('');
    setSaved('');
    if (newPath === path) {
      setLoaded(true);
      return;
    }
    setLoaded(false);
    api().request('scripts.read', { path }).then((result) => {
      if (!active) return;
      const source = result.text.replace(/\r\n/g, '\n');
      setText(source);
      setSaved(source);
      setLoaded(true);
    }).catch((err: unknown) => { if (active) setError(errorText(err)); });
    return () => { active = false; };
  }, [connected, path, newPath, attempt]);
  useEffect(() => {
    if (!loaded) return;
    const lines = takeRecordedLines();
    if (lines.length) setText((current) => `${current ? current.replace(/\n*$/, '\n') : ''}${lines.join('\n')}\n`);
  }, [loaded, recSeq]);

  const dirty = text !== saved || (newPath === path && !files.some((file) => file.path === path));
  const running = st.status === 'running' || st.status === 'pausing';
  const paused = st.status === 'paused';
  const stopping = st.status === 'stopping';
  const executing = running || paused || stopping;
  const recording = st.recording ?? 'off';
  const busy = executing || recording !== 'off' || !!pending;
  const sourceInEditor = !st.source || st.source === path;
  const execLine = st.file === path && executing ? (sourceInEditor ? st.line : st.caller?.source === path ? st.caller.line : undefined) : undefined;
  // 正在执行的代码可能在被调用的另一份脚本里，那时连文件名一起写出来。
  const location = st.line !== undefined ? `${st.source && st.source !== path ? `「${fileName(st.source)}」` : ''}第 ${st.line} 行` : st.source;
  const callerLocation = st.caller ? `由${st.caller.source || st.file ? `「${fileName(st.caller.source ?? st.file)}」` : ''}第 ${st.caller.line} 行调用` : undefined;
  const waitTime = st.waitLeftMs !== undefined ? `尚需等待 ${(st.waitLeftMs / 1000).toFixed(3).replace(/\.?0+$/, '')} 秒` : undefined;

  const act = async (action: string, run: () => Promise<void>) => {
    if (operation.current) return;
    operation.current = true;
    setPending(action);
    setError('');
    try { await run(); }
    catch (err) { setError(errorText(err)); }
    finally { operation.current = false; setPending(''); }
  };
  const save = () => act('save', async () => {
    await api().request('scripts.save', { path, text });
    setSaved(text);
    toast(`已保存「${fileName(path)}」`, 'good');
    listScripts(true).then(setFiles).catch((err: unknown) => setError(errorText(err)));
  });
  /** 离开当前这份之前，有修改就先问一句。 */
  const leave = (go: () => void) => { if (busy) return; if (dirty) setLeaving(() => go); else go(); };
  const selectFile = (next: string) => {
    if (next === path) { setChoosing(false); return; }
    leave(() => { setLoaded(false); setNewPath(null); setPath(next); setChoosing(false); });
  };
  const createFile = () => {
    if (busy) return;
    const next = (createPath ?? '').trim().replace(/\\/g, '/');
    if (files.some((file) => file.path.toLowerCase() === next.toLowerCase())) {
      setCreateError('同名脚本已存在，请另取名称。');
      return;
    }
    if (!/\.(txt|rng|ecs|il)$/i.test(next) || next.split('/').some((part) => !part || part === '.' || part === '..' || /[<>:"|?*]/.test(part))) {
      setCreateError('路径无效，请填写脚本目录下的相对路径，并保留扩展名。');
      return;
    }
    setLoaded(false);
    setNewPath(next);
    setPath(next);
    setCreatePath(null);
    setChoosing(false);
  };
  const record = (action: 'start' | 'stop' | 'pause' | 'resume') => act('record', async () => {
    if (action === 'start' && isTauri) await showRecordingPad();
    await api().request('scripts.record', { action });
  });
  const canSave = loaded && dirty && !!path && !pending && !running && !stopping && recording === 'off';
  const canRun = loaded && !!path && !!text.trim() && !busy && easycon.status === 'connected';
  const problem = error || (paused && resumeError) || (st.error && `「${fileName(st.error.file)}」${st.error.line ? `第 ${st.error.line} 行：` : ''}${st.error.message}`);
  const count = text.replace(/\n+$/, '').split('\n').length;
  // 清单或当前脚本没能读出来，原因写在上方的提示条里。
  const unread = !loaded && !!error;
  const lead = !loaded ? unread ? '尚未读出内容' : path ? '正在读取…' : '请选定一份脚本'
    : recording === 'on' ? '正在录制，手柄操作将逐行写入末尾' : recording === 'paused' ? '录制已暂停，可继续录制或就此停止'
      : paused ? '尚未执行的部分可以修改，继续时以当前内容为准；游戏内的 RNG 仍在推进'
        : executing ? '运行期间不可编辑' : `共 ${count} 行，${dirty ? '尚未保存' : '已保存'}`;
  const status = recording !== 'off' ? { tone: recording === 'on' ? 'bad' : 'warn', text: recording === 'on' ? '正在录制' : '录制已暂停' } as const
    : executing ? { tone: paused ? 'warn' : 'busy', text: [stopping ? '正在停止' : st.status === 'pausing' ? '正在暂停' : paused ? `已暂停${location ? `于${location}` : ''}` : location ? `正在执行${location}` : '正在运行', st.action, st.loop && `第 ${st.loop.i} 次循环${st.loop.n ? `，共 ${st.loop.n} 次` : ''}`, waitTime, callerLocation].filter(Boolean).join('，') } as const
      : unread ? { tone: 'bad', text: path ? '脚本读取失败' : '脚本清单读取失败' } as const
        : easycon.status !== 'connected' ? { tone: 'warn', text: '伊机控未连接' } as const
          : !loaded ? { tone: '', text: path ? '正在读取脚本…' : '尚未选定脚本' } as const
            : !text.trim() ? { tone: 'warn', text: '脚本尚无内容' } as const
              : { tone: 'ok', text: st.action === '完成' ? '上次运行已完成' : '可以运行' } as const;
  return (
    <div style={{ height: '100%' }} onKeyDown={(e) => { if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') { e.preventDefault(); if (canSave) save(); } }}>
      <Desk className="sc" testId="script"
        title={<button type="button" className="sc-name" aria-expanded={choosing} title={choosing ? '返回代码' : `更换脚本（当前为 ${path}）`} onClick={() => setChoosing((was) => !was)} data-testid="script-name" data-tour="script-name"><span className="ellipsis">{fileName(path.split('/').at(-1)) || '脚本'}</span><I.chevron s={24} /></button>}
        acts={hasLabels && <button className="btn" data-testid="script-labels" onClick={() => navigate('label')} title="管理脚本中以 @名称 引用的搜图标签（.IL）"><I.label s={15} />搜图标签</button>}
        lead={choosing ? undefined : <>
          <span className="t">{lead}</span>
          <span className="row" data-tour="script-edit">
            {recording === 'off' ? <button className="btn" disabled={busy || !loaded || recordBlocked} onClick={() => record('start')}><I.rec s={12} className="bad-t" />开始录制</button>
              : isTauri && <button className="btn" onClick={openVirtualPad}>打开虚拟手柄</button>}
            <button className="btn" onClick={save} disabled={!canSave} title="Ctrl+S"><I.save s={14} />保存</button>
          </span>
        </>}>
        {problem && <div className="callout warn" role="alert"><I.warn s={15} /><span>{problem}</span></div>}
        {choosing && <ScriptShelf files={files} value={path} disabled={busy} onPick={selectFile} onNew={() => leave(() => { setCreateError(''); setCreatePath('我的/新脚本.txt'); })} />}
        {/* 展开清单时编辑器只是收起：回来时撤销记录、光标和滚动位置都还在。 */}
        <CodeEditor hidden={choosing} value={text} onChange={setText} readOnly={!loaded || running || stopping || !!pending} exec={execLine} locked={paused ? execLine : undefined}
          error={st.error?.file === path ? st.error.line : undefined} label="脚本编辑器" testId="script-editor" />
        {/* 本页离开后仍保留在后台，只在显示时占用右栏。 */}
        {onPage && <DeskSide go={<>
          <GoStatus tone={status.tone} testId="script-status" action={unread && !busy ? <button className="btn" onClick={() => { setError(''); setAttempt((n) => n + 1); }}>重新读取</button>
            : easycon.status !== 'connected' && !executing ? <button className="btn" onClick={() => setUi({ popover: 'easycon' })}>连接伊机控</button>
            : recording !== 'off' ? <button className="btn" disabled={!!pending || (recording === 'paused' && recordBlocked)} onClick={() => record(recording === 'on' ? 'pause' : 'resume')}>{recording === 'on' ? '暂停录制' : '继续录制'}</button>
              : running && st.canPause === true ? <button className="btn" disabled={!!pending || st.status === 'pausing'} onClick={() => act('pause', () => api().request('scripts.pause', {}))}>{st.status === 'pausing' ? '正在暂停…' : '暂停'}</button>
                : paused ? <button className="btn" disabled={!!pending || stopping} onClick={() => act('stop', () => api().request('scripts.stop', {}))}>停止</button> : undefined}>
            {status.text}{running && st.canPause === false && <small>此脚本由完整执行器运行，不支持暂停，可随时停止</small>}
          </GoStatus>
          {recording !== 'off' ? <button className="btn lg go-stop" disabled={!!pending} onClick={() => record('stop')} data-tour="script-go"><I.stop s={14} />停止录制</button>
            : paused ? <button className="btn primary lg" disabled={!!pending || st.file !== path} onClick={() => act('resume', async () => {
              setResumeError('');
              const result = await api().request('scripts.resume', { text });
              if (!result.ok) setResumeError(result.reason ?? '无法继续运行');
            })} data-tour="script-go"><I.play s={15} />继续运行</button>
              : executing ? <button className="btn lg go-stop" disabled={!!pending || stopping} onClick={() => act('stop', () => api().request('scripts.stop', {}))} data-tour="script-go"><I.stop s={14} />{stopping ? '正在停止…' : '停止'}</button>
                : <button className="btn primary lg" disabled={!canRun} onClick={() => act('run', () => api().request('scripts.run', { path, text }))} data-testid="script-run" data-tour="script-go"><I.play s={15} />运行</button>}
        </>}><LiveLog /></DeskSide>}
        {createPath !== null && <Modal title="新建脚本" width={440} onClose={() => setCreatePath(null)} footer={<button className="btn primary" onClick={createFile}>创建</button>}>
          <div className="field">
            <label htmlFor="new-script-path">脚本目录下的路径，扩展名可为 .txt、.rng、.ecs 或 .IL</label>
            <input id="new-script-path" className="inp" autoFocus value={createPath} onChange={(event) => setCreatePath(event.target.value)} onKeyDown={(event) => { if (event.key === 'Enter') createFile(); }} />
            {createError && <span className="warn-t" role="alert">{createError}</span>}
          </div>
        </Modal>}
        {leaving && <Modal title="放弃未保存的修改？" width={420} onClose={() => setLeaving(null)} footer={<>
          <button className="btn" onClick={() => setLeaving(null)}>继续编辑</button>
          <button className="btn danger" onClick={() => { setLeaving(null); leaving(); }}>放弃修改</button>
        </>}><p style={{ margin: 0 }}>「{fileName(path)}」的修改尚未保存，离开后将不予保留。</p></Modal>}
      </Desk>
    </div>
  );
}

/** 全部脚本，按用途分类，自建的排在最前。 */
function ScriptShelf({ files, value, disabled, onPick, onNew }: { files: ScriptFile[]; value: string; disabled: boolean; onPick: (path: string) => void; onNew: () => void }) {
  const [query, setQuery] = useState('');
  const key = query.trim().toLowerCase(), found = files.filter((file) => file.path.toLowerCase().includes(key));
  const groups = [{ label: '自建', items: found.filter((file) => !file.builtin) }, ...Object.entries(SCRIPT_KINDS).map(([kind, label]) => ({ label, items: found.filter((file) => file.builtin && file.category === kind) }))].filter((group) => group.items.length);
  return (
    <section className="sc-shelf" aria-label="全部脚本">
      <div className="sc-bar">
        <FindBox value={query} onChange={setQuery} onFind={() => { const first = groups[0]?.items[0]; if (first && !disabled) onPick(first.path); }} placeholder="按名称查找" label="查找脚本" />
        <button className="btn" disabled={disabled} onClick={onNew}><I.plus s={14} />新建脚本</button>
      </div>
      <div className="sc-files">
        {groups.map(({ label, items }) => (
          <div key={label} role="group" aria-label={label}><h2>{label}</h2><ul>
            {items.map((file) => <li key={file.path}><button type="button" className={file.path === value ? 'on' : undefined} aria-current={file.path === value} disabled={disabled} title={file.path} onClick={() => onPick(file.path)}>{fileName(file.path.split('/').at(-1))}</button></li>)}
          </ul></div>
        ))}
        {!groups.length && <p>{key ? `没有名称含「${query.trim()}」的脚本` : '脚本目录为空'}</p>}
      </div>
    </section>
  );
}

// ════════════════ OCR ════════════════
export function OcrPage() {
  const frame = usePreviewFrame();
  const connected = useStore((s) => s.connected);
  const video = useStore((s) => s.devices.video);
  const videoConnected = video.status === 'connected';
  const controller = useStore((s) => s.devices.easycon.status);
  const [starterShiny, setStarterShiny] = useState<boolean | null>(null);
  const [calibration, setCalibration] = useState<Commands['ocr.calibrateShiny']['res'] | null>(null);
  const nav = useStore((s) => s.nav);
  const [regions, setRegions] = useState<OcrRegion[]>([]);
  const [sel, setSel] = useState('nature');
  const [group, setGroup] = useState<'pokemon' | 'shiny'>('pokemon');
  const [draft, setDraft] = useState<{ id: string; rect: Rect } | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState('');
  const [failed, setFailed] = useState<string[]>([]);
  const stage = useRef<StageHandle>(null);
  const operation = useRef(false);

  useEffect(() => {
    if (!connected) return;
    let active = true;
    api().request('ocr.regions', {}).then((list) => { if (active) setRegions(list); })
      .catch((err: unknown) => { if (active) setError(errorText(err)); });
    return () => { active = false; };
  }, [connected, videoConnected, video.sourceId, video.sourceWidth, video.sourceHeight]);
  useEffect(() => {
    const region = regions.find((item) => item.id === nav.params?.region);
    if (region?.group === 'pokemon' || region?.group === 'shiny') {
      setSel(region.id);
      setGroup(region.group);
    }
  }, [nav.seq, regions.length]);
  useEffect(() => {
    if (!connected || group !== 'shiny') return;
    let active = true;
    setStarterShiny(null);
    setCalibration(null);
    // SPEC-26: 打开校准时按已保存物种判断默认模式，迟到的配置不能覆盖手动选择。
    api().request('hunt.getConfig', {}).then(({ target }) => {
      if (active) setStarterShiny((current) => current ?? isStarter(target.species));
    }).catch((err: unknown) => {
      if (active) {
        setStarterShiny((current) => current ?? false);
        setError(errorText(err));
      }
    });
    return () => { active = false; };
  }, [connected, group]);

  const cur = regions.find((r) => r.id === sel);
  const list = regions.filter((r) => r.group === group);
  const hasArea = (r: Rect) => r.w > 0 && r.h > 0;
  const act = async (id: string, retry: string, run: () => Promise<void>, origin?: PreviewFrame) => {
    if (operation.current) return;
    // SPEC-26/27：首帧取实际画面，业务立即发出；取消和翻页仍由原 OCR 流程处理。
    const release = holdFrame(origin);
    operation.current = true;
    setBusy(id);
    setError('');
    try { await run(); }
    catch (err) { setError(frameError(err, retry)); }
    finally { release?.(); operation.current = false; setBusy(null); }
  };
  const commit = (id: string, rect: Rect, origin: PreviewFrame) => {
    setDraft(null);
    return act(id, '请在当前画面重新框选。', async () => {
      await api().request('ocr.setRegion', { id, rect, ...frameIdentity(origin) });
      setRegions((rs) => rs.map((x) => x.id === id ? { ...x, rect, isDefault: false, lastResult: undefined } : x));
      setFailed((ids) => ids.filter((failedId) => failedId !== id));
    }, origin);
  };
  const applyResults = (results: Record<string, { text: string; ok: boolean }>) => {
    setRegions((previous) => previous.map((region) => results[region.id] ? { ...region, lastResult: results[region.id].text } : region));
    setFailed((previous) => [...previous.filter((id) => !(id in results)), ...Object.keys(results).filter((id) => !results[id].ok)]);
  };
  const test = (id: string) => {
    const origin = stage.current?.displayedFrame();
    if (!origin) { setError('画面尚未显示，请待画面出现后再测试。'); return; }
    return act(id, '请以当前画面重新测试。', async () => {
      if (id === '*') {
        const { results } = await api().request('ocr.testAll', frameIdentity(origin));
        applyResults(results);
      } else {
        applyResults({ [id]: await api().request('ocr.test', { id, ...frameIdentity(origin) }) });
      }
    }, origin);
  };
  const reset = (id: string) => act(id, '请刷新后重试。', async () => {
    await api().request('ocr.resetRegion', { id });
    setRegions(await api().request('ocr.regions', {}));
    setFailed((previous) => previous.filter((item) => item !== id));
  });
  const calibrate = () => {
    const origin = stage.current?.displayedFrame();
    if (!origin) { setError('画面尚未显示，请待画面出现后再校准。'); return; }
    if (starterShiny === null) return;
    return act('shiny-interval', '请重新校准。', async () => {
      setCalibration(null);
      setCalibration(await api().request('ocr.calibrateShiny', { ...frameIdentity(origin), starter: starterShiny }));
    }, origin);
  };
  const applyCalibration = () => {
    if (!calibration) return;
    return act('shiny-apply', '请重新应用建议阈值。', async () => {
      // SPEC-26: 自定义御三家脚本读取普通阈值。按应用时的托管开关保存原精度秒数，校准关键词只用于识别。
      const draft = getState().huntDraft;
      // SPEC-26/9C：应用时只发送建议秒数，由网关在写入锁内选择字段，不能覆盖同时保存的配置。
      const saved = await api().request('hunt.saveConfig', { calibrationThresholdSec: calibration.suggestedThresholdSec });
      const key = saved.starterAuto ? 'starterShinyThresholdSec' : 'shinyThresholdSec';
      // SPEC-26/9C：再次应用同一数值也明确取代较早的阈值草稿。只更新应用时那份草稿，失败或迟到不能覆盖后续编辑。
      if (draft && getState().huntDraft === draft) {
        setState(() => ({ huntDraft: { ...draft, cfg: { ...draft.cfg, [key]: saved[key] } } }));
      }
      setCalibration(null);
      toast(saved.starterAuto ? '已更新御三家托管判闪阈值' : '已更新普通定点判闪阈值', 'good');
    });
  };
  const cancel = () => api().request('ocr.cancel', {}).catch((err: unknown) => setError(errorText(err)));
  const rects = list.filter((r) => r.id === sel || hasArea(r.rect)).map((r) => ({
    id: r.id, rect: draft?.id === r.id ? draft.rect : r.rect,
    color: r.id === sel ? PALETTE.sig : PALETTE.linkSoft,
    label: (hasArea(r.rect) || draft?.id === r.id) ? r.label : undefined, labelSide: 'left' as const,
    editable: r.id === sel && !busy, dashed: r.id !== sel,
  }));
  // SPEC-27: 默认框仅供参考。单独识别笔记不需要伊机控，只有已保存的能力框需要翻页。
  const savedRegions = list.filter((region) => !region.isDefault && hasArea(region.rect));
  const needsTurn = savedRegions.some(({ id }) => id !== 'nature' && id !== 'characteristic');
  const canTestAll = savedRegions.length > 0 && (!needsTurn || controller === 'connected');
  const testAllHint = !savedRegions.length ? '尚未框选任何一项' : needsTurn
    ? controller === 'connected' ? '自笔记页开始，随后翻至能力页' : '能力页须由伊机控翻页，请先连接' : '仅识别笔记页上已框选的项目';
  const reading = busy === '*' || busy === 'shiny-interval', state = (r: OcrRegion) => !hasArea(r.rect) ? { t: '尚未设置', c: 'no' }
    : r.lastResult === undefined ? { t: r.isDefault ? '默认位置' : '已设定', c: '' } : r.lastResult ? { t: `「${r.lastResult}」`, c: failed.includes(r.id) ? 'no' : 'yes' } : { t: '未识别到内容', c: 'no' };
  const status = error ? { tone: 'bad', text: error } as const
    : !videoConnected ? { tone: 'warn', text: '视频源未连接' } as const
      : !frame ? { tone: 'busy', text: '正在等待画面…' } as const
        : busy === '*' ? { tone: 'busy', text: '正在逐项识别…' } as const
          : busy === 'shiny-interval' ? { tone: 'busy', text: '正在等待两段出场文字…' } as const
            : group === 'shiny' ? { tone: 'ok', text: '将由两段出场文字的间隔推得阈值' } as const
              : { tone: canTestAll ? 'ok' : 'warn', text: testAllHint } as const;
  return (
    <Desk title="OCR 区域" className="cv" testId="ocr" lead={group === 'pokemon' ? '选定一项，在画面上框出文字所在之处，松开后自动保存' : '框出判闪所用的文字，再实测两段文字的间隔以校准阈值'}
      tabs={<ViewTabs<'pokemon' | 'shiny'> label="区域分组" value={group} onChange={(next) => { setGroup(next); setSel(regions.find((r) => r.group === next)?.id ?? ''); setDraft(null); }} options={[{ v: 'pokemon', l: '宝可梦信息' }, { v: 'shiny', l: '判闪计时' }]} />}>
      <TargetTint />
      <CanvasFrame frame={!!frame} connected={videoConnected} w={video.sourceWidth} h={video.sourceHeight} hint={<>拖动框选，滚轮缩放，方向键微调<i>（每次 1 像素，按住 Shift 为 10 像素）</i></>}
        tools={<><button className="btn" onClick={() => stage.current?.fit()}><I.fit s={15} />全图</button><button className="btn" disabled={!cur || !hasArea(cur.rect)} onClick={() => cur && stage.current?.zoomTo(cur.rect, 0.4)}><I.target s={15} />放大选区</button></>}>
        <VideoStage ref={stage} frame={frame} sourceWidth={video.sourceWidth} sourceHeight={video.sourceHeight} rects={rects} drawable
          onRectCancel={(sourceLost) => {
            setDraft(null);
            if (sourceLost) setError('原始帧已过期，请在当前画面重新框选。');
          }}
          onRectChange={(id, rect, final, origin) => {
            if (final) return commit(id, rect, origin);
            else if (!busy) setDraft({ id, rect });
          }} ariaLabel="OCR 框选画面" />
      </CanvasFrame>
      {cur && cur.group === group && <section className="cv-now" data-tour="ocr-now" data-testid="ocr-now">
        <div><h2>{cur.label}</h2><p className="num">{hasArea(cur.rect) ? rectText(draft?.id === cur.id ? draft.rect : cur.rect) : '尚未设置'}{cur.isDefault && hasArea(cur.rect) && '，仅供参考'}</p></div>
        <b className={'cv-read ' + state(cur).c}>{cur.lastResult === undefined ? '' : state(cur).t}</b>
        <span className="row">
          <button className="btn" disabled={!!busy || cur.isDefault} aria-label={`重置${cur.label}`} onClick={() => reset(cur.id)}>重置</button>
          <button className="btn" disabled={!frame || !!busy || !hasArea(cur.rect)} onClick={() => test(cur.id)}>{busy === cur.id ? <Spinner s={14} /> : '识别'}</button>
        </span>
      </section>}
      {group === 'shiny' && calibration && <section className="cv-cal" role="status" data-tour="ocr-calibration">
        <p>实测闪光间隔 <b className="num">{(calibration.intervalMs / 1000).toFixed(3)}</b> 秒</p>
        <p>建议判闪阈值 <b className="num">{calibration.suggestedThresholdSec.toFixed(3)}</b> 秒</p>
        <button className="btn" disabled={!!busy} onClick={applyCalibration}>应用建议阈值</button>
        <small>写入普通定点还是御三家，取决于定点页已保存的托管开关；右侧的选项只改变识别所用的关键词。</small>
      </section>}
      <DeskSide go={<>
        <GoStatus tone={status.tone} testId="ocr-status" alert={!!error} action={reading ? <button className="btn" onClick={cancel}>取消识别</button> : undefined}>{status.text}</GoStatus>
        {group === 'pokemon' ? <button className="btn primary lg" disabled={!frame || !!busy || !canTestAll} title={testAllHint} onClick={() => test('*')} data-tour="ocr-go">{busy === '*' ? <Spinner /> : <I.play s={15} />}测试全部</button>
          : <button className="btn primary lg" disabled={!frame || !!busy || starterShiny === null} onClick={calibrate} data-tour="ocr-go">{busy === 'shiny-interval' ? <Spinner /> : <I.play s={15} />}校准闪光间隔</button>}
      </>}>
        <ul className="cv-list" data-tour="ocr-regions" aria-label="识别区域">
          {list.map((r) => <li key={r.id}><button type="button" className={r.id === sel ? 'on' : undefined} aria-pressed={r.id === sel} onClick={() => { if (!busy) setSel(r.id); }} data-region={r.id}>
            <span>{r.label}</span><span className={'num ' + state(r).c}>{busy === r.id ? <Spinner s={13} /> : state(r).t}</span></button></li>)}
        </ul>
        {group === 'shiny' && <Row as="label" label="御三家" tour="ocr-starter"><input type="checkbox" className="switch" checked={starterShiny === true} disabled={!!busy} aria-label="校准御三家闪光间隔" onChange={(event) => { setStarterShiny(event.target.checked); setCalibration(null); }} /><span>{starterShiny ? '采用御三家的关键词' : '采用普通定点的关键词'}</span></Row>}
      </DeskSide>
    </Desk>
  );
}
