import { useEffect, useRef, useState } from 'react';
import type { Snapshot, VideoState } from './devices';

export type BlinkRect = { x: number; y: number; width: number; height: number };
export type BlinkMode = 'recover' | 'reidentify' | 'munchlax';
export type BlinkConfig = {
  name: string; mode: BlinkMode; eye: string; eyeRect: BlinkRect | null; roi: BlinkRect | null;
  sourceWidth: number; sourceHeight: number; threshold: number; npc: number; noisy: boolean;
  seed: string[]; searchMin: number; searchMax: number;
  timeDelay: number; advanceDelay: number; advanceDelay2: number; timelineNpc: number; pokemonNpc: number; menuClose: boolean;
};
export type BlinkResult = { words: string[]; pair: string[]; matchedAdvance: number | null; mode: BlinkMode; capturedAt: number; blinks: number[]; intervals: number[]; baselineAdvances?: number; rawWords?: string[] };
export type BlinkTracking = { words: string[]; pair: string[]; advances: number; phase: 'tracking' | 'munchlax' | 'countdown' | 'delay' | 'timeline'; countdown: number | null; nextIn: number };
export type BlinkState = {
  revision: number; runId?: string; mode?: BlinkMode | 'preview'; status: 'idle' | 'starting' | 'preview' | 'capturing' | 'solving' | 'tracking' | 'countdown' | 'timeline' | 'stopping' | 'stopped' | 'completed' | 'error';
  captured: number; target: number; message: string; score?: number | null; location?: BlinkRect; skipped?: number;
  blinks?: number[]; intervals?: number[]; result?: BlinkResult | null;
  tracking?: BlinkTracking | null;
};
export type BlinkObservation = { score?: number; location?: BlinkRect; error?: string };
export type BlinkRequest = Omit<BlinkConfig, 'mode'> & { mode: BlinkMode | 'preview' };
export interface BlinkApi {
  getState: () => Promise<BlinkState>;
  start: (config: BlinkRequest) => Promise<BlinkState>;
  stop: () => Promise<BlinkState>;
  timeline: () => Promise<BlinkState>;
  observe: (config: BlinkRequest | null) => Promise<void>;
  importConfig: () => Promise<Partial<BlinkConfig> | null>;
  onState: (listener: (state: BlinkState) => void) => () => void;
  onObservation: (listener: (observation: BlinkObservation) => void) => () => void;
}
export type BlinkSelection = { kind: 'eye' | 'roi'; frame: Snapshot };
export const blinkBusy = (state: BlinkState) => ['starting', 'preview', 'capturing', 'solving', 'tracking', 'countdown', 'timeline', 'stopping'].includes(state.status);
const fixedSearchRange = { searchMin: 0, searchMax: 1_000_000 };
export const newBlinkConfig = (): BlinkConfig => ({ name: '默认', mode: 'recover', eye: '', eyeRect: null, roi: null,
  sourceWidth: 0, sourceHeight: 0, threshold: 0.9, npc: 0, noisy: false, seed: ['', '', '', ''], ...fixedSearchRange,
  timeDelay: 0, advanceDelay: 0, advanceDelay2: 0, timelineNpc: 0, pokemonNpc: 0, menuClose: true });
const storageKey = 'auto-poke-rng:bdsp-blink-configs';
function loadConfigs(): BlinkConfig[] {
  try {
    const parsed = JSON.parse(localStorage.getItem(storageKey) || '[]');
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(value => value && typeof value.name === 'string' && typeof value.eye === 'string'
      && ['recover', 'reidentify', 'munchlax'].includes(value.mode) && Array.isArray(value.seed) && value.seed.length === 4)
      .slice(0, 20).map(value => ({ ...newBlinkConfig(), ...value, ...fixedSearchRange }));
  } catch { return []; }
}
const errorMessage = (error: unknown) => error instanceof Error ? error.message : String(error);

export function eyeTemplateSize(config: Pick<BlinkConfig, 'eye' | 'eyeRect'>) {
  if (!config.eye) return null;
  if (config.eyeRect) return { width: config.eyeRect.width, height: config.eyeRect.height };
  // Imported configurations have no eyeRect; PNG stores its dimensions in IHDR.
  if (!config.eye.startsWith('data:image/png;base64,')) return null;
  try {
    const header = atob(config.eye.slice('data:image/png;base64,'.length, 'data:image/png;base64,'.length + 32));
    const signature = [137, 80, 78, 71, 13, 10, 26, 10];
    if (header.length < 24 || !signature.every((byte, index) => header.charCodeAt(index) === byte)
        || header.slice(12, 16) !== 'IHDR') return null;
    const dimension = (offset: number) => ((header.charCodeAt(offset) * 0x1000000)
      + (header.charCodeAt(offset + 1) << 16) + (header.charCodeAt(offset + 2) << 8) + header.charCodeAt(offset + 3));
    const width = dimension(16), height = dimension(20);
    return width > 0 && height > 0 ? { width, height } : null;
  } catch { return null; }
}

export function roiFitsEye(config: Pick<BlinkConfig, 'eye' | 'eyeRect' | 'roi'>) {
  const size = eyeTemplateSize(config);
  return !config.roi || !size || (config.roi.width >= size.width && config.roi.height >= size.height);
}

export function containedPoint(clientX: number, clientY: number, bounds: { left: number; top: number; width: number; height: number }, width: number, height: number, clamp = false) {
  const scale = Math.min(bounds.width / width, bounds.height / height);
  if (!Number.isFinite(scale) || scale <= 0) return null;
  const x = (clientX - bounds.left - (bounds.width - width * scale) / 2) / scale;
  const y = (clientY - bounds.top - (bounds.height - height * scale) / 2) / scale;
  if (!clamp && (x < 0 || y < 0 || x > width || y > height)) return null;
  return { x: Math.max(0, Math.min(width, Math.round(x))), y: Math.max(0, Math.min(height, Math.round(y))) };
}

async function cropEye(frame: Snapshot, rect: BlinkRect) {
  if (rect.width > 512 || rect.height > 512) throw Error('眼睛模板请紧贴睁开的眼睛，宽高不超过 512 像素。');
  const image = new Image();
  await new Promise<void>((resolve, reject) => { image.onload = () => resolve(); image.onerror = () => reject(Error('截图读取失败。')); image.src = frame.url; });
  if (image.naturalWidth !== frame.width || image.naturalHeight !== frame.height) throw Error('截图尺寸不一致，请重试。');
  const canvas = document.createElement('canvas'); canvas.width = rect.width; canvas.height = rect.height;
  const context = canvas.getContext('2d');
  if (!context) throw Error('无法读取截图。');
  context.drawImage(image, rect.x, rect.y, rect.width, rect.height, 0, 0, rect.width, rect.height);
  return canvas.toDataURL('image/png');
}

export function useBlink(video: VideoState, enabled: boolean, viewActive = false) {
  const [configs, setConfigs] = useState(loadConfigs);
  const [config, setConfig] = useState<BlinkConfig>(() => configs[0] || newBlinkConfig());
  const [state, setState] = useState<BlinkState>({ revision: 0, status: 'idle', captured: 0, target: 40, message: '等待捕获' });
  const [observation, setObservation] = useState<BlinkObservation | null>(null);
  const [selection, setSelection] = useState<BlinkSelection | null>(null);
  const [selecting, setSelecting] = useState(false);
  const [notice, setNotice] = useState('');
  const launching = useRef(false);
  const selectionVersion = useRef(0);
  const suppressContextMenuUntil = useRef(0);
  const currentVideo = useRef(video); currentVideo.current = video;
  const active = useRef(enabled); active.current = enabled;
  const busy = blinkBusy(state);
  const matchingInJob = ['starting', 'preview', 'capturing', 'solving', 'stopping'].includes(state.status);
  const api = window.desktop?.blink;
  const lastResult = useRef<BlinkResult | null>(null);
  useEffect(() => {
    if (state.result && state.result !== lastResult.current) {
      // A running snapshot carries the same result by value over IPC. Use the
      // capture identity so live clock updates do not reset manually edited seeds.
      if (state.result.capturedAt !== lastResult.current?.capturedAt || state.result.pair.join() !== lastResult.current?.pair.join()) {
        setConfig(current => ({ ...current, seed: [...state.result!.words] }));
      }
      lastResult.current = state.result;
    }
  }, [state.result]);
  useEffect(() => {
    if (!api) return;
    let alive = true;
    const update = (value: BlinkState) => { if (alive) setState(previous => value.revision >= previous.revision ? value : previous); };
    const unsubscribe = api.onState(update);
    void api.getState().then(update).catch(() => {});
    return () => { alive = false; unsubscribe(); };
  }, [api]);
  useEffect(() => api?.onObservation(value => setObservation(value)), [api]);
  useEffect(() => {
    if (!api || !viewActive || !enabled || matchingInJob || selection || selecting || video.status !== 'connected'
        || !config.eye || !config.roi || !roiFitsEye(config) || config.sourceWidth !== video.width || config.sourceHeight !== video.height) {
      setObservation(null);
      return;
    }
    setObservation(null);
    let active = true;
    void api.observe({ ...config, mode: 'preview' }).catch(error => { if (active) setObservation({ error: errorMessage(error) }); });
    return () => { active = false; void api.observe(null).catch(() => {}); };
  }, [api, viewActive, enabled, matchingInJob, selection, selecting, video.status, video.session, video.width, video.height,
    config.eye, config.eyeRect, config.roi, config.sourceWidth, config.sourceHeight, config.threshold]);
  useEffect(() => {
    // Game visibility controls previews and selections, not the running task.
    ++selectionVersion.current; setSelection(null); setSelecting(false);
  }, [enabled, video.session, video.status]);
  const cancelSelection = () => { ++selectionVersion.current; setSelection(null); setSelecting(false); };
  const beginSelection = async (kind: BlinkSelection['kind']) => {
    if (busy || !enabled) return;
    const version = ++selectionVersion.current;
    setSelecting(true); setNotice('');
    try {
      const capture = window.desktop?.devices?.video;
      if (!capture || video.status !== 'connected') throw Error('请先连接视频源。');
      const frame = await capture.snapshot();
      if (version !== selectionVersion.current || !active.current) return;
      if (frame.session !== currentVideo.current.session) throw Error('视频源已切换，请重新框选。');
      setSelection({ kind, frame });
    } catch (error) { if (version === selectionVersion.current) setNotice(errorMessage(error)); }
    finally { if (version === selectionVersion.current) setSelecting(false); }
  };
  const finishSelection = async (rect: BlinkRect) => {
    if (!selection) return;
    suppressContextMenuUntil.current = performance.now() + 500;
    const version = selectionVersion.current;
    const { frame, kind } = selection;
    if (rect.width < 2 || rect.height < 2) { setNotice('请选择至少 2 × 2 像素的区域。'); return; }
    const sameSource = config.sourceWidth === frame.width && config.sourceHeight === frame.height;
    if (sameSource && kind === 'roi') {
      const eye = eyeTemplateSize(config);
      if (eye && (rect.width < eye.width || rect.height < eye.height)) {
        setNotice(`ROI 至少需要 ${eye.width} × ${eye.height} 像素，请框选更大的范围或重新截取更小的眼睛。`);
        return;
      }
    }
    if (sameSource && kind === 'eye' && config.roi && (rect.width > config.roi.width || rect.height > config.roi.height)) {
      setNotice(`眼睛模板不能大于当前 ROI（${config.roi.width} × ${config.roi.height}），请缩小眼睛框或先扩大 ROI。`);
      return;
    }
    try {
      const eye = kind === 'eye' ? await cropEye(frame, rect) : null;
      if (version !== selectionVersion.current || frame.session !== currentVideo.current.session) return;
      setConfig(previous => {
        const resized = previous.sourceWidth !== frame.width || previous.sourceHeight !== frame.height;
        return { ...previous, sourceWidth: frame.width, sourceHeight: frame.height,
          ...(resized ? { eye: '', eyeRect: null, roi: null } : {}),
          ...(eye !== null ? { eye, eyeRect: rect } : { roi: rect }) };
      });
      setSelection(null);
      setNotice(kind === 'eye' ? '已截取睁眼模板' : '已设置识别 ROI');
    } catch (error) { setNotice(errorMessage(error)); }
  };
  const run = async (mode: BlinkMode = config.mode) => {
    if (!api || launching.current || selection || selecting || (busy && state.status !== 'tracking')) return;
    if (!roiFitsEye(config)) { setNotice('ROI 小于眼睛模板，请重新框选更大的 ROI 或截取更小的眼睛。'); return; }
    launching.current = true;
    setNotice('');
    const parameters = { ...config, mode, ...fixedSearchRange, ...(mode === 'reidentify' && config.noisy ? { pokemonNpc: 1 } : {}) };
    try {
      if (state.status === 'tracking') await api.stop();
      setConfig(current => ({ ...current, ...parameters, mode }));
      await api.start(parameters);
    }
    catch (error) { setNotice(errorMessage(error)); }
    finally { launching.current = false; }
  };
  const stop = async () => { try { await api?.stop(); } catch (error) { setNotice(errorMessage(error)); } };
  const timeline = async () => { setNotice(''); try { await api?.timeline(); } catch (error) { setNotice(errorMessage(error)); } };
  const importConfig = async () => {
    if (!api || busy) return;
    const version = selectionVersion.current;
    try {
      const imported = await api.importConfig();
      if (!imported || version !== selectionVersion.current || !active.current) return;
      setConfig({ ...newBlinkConfig(), ...imported, ...fixedSearchRange });
      setNotice(imported.eye && imported.roi ? '已导入原版配置，请在右上角视频核对实时识别结果后保存。' : '参数已导入，请在当前视频重新框选模板与 ROI 后保存。');
    } catch (error) { setNotice(errorMessage(error)); }
  };
  const save = () => {
    const name = config.name.trim();
    if (!name) { setNotice('请输入配置名称。'); return; }
    const saved = { ...config, name, ...fixedSearchRange };
    const next = [saved, ...configs.filter(item => item.name !== name)].slice(0, 20);
    try { localStorage.setItem(storageKey, JSON.stringify(next)); setConfigs(next); setConfig(saved); setNotice('配置已保存'); }
    catch { setNotice('配置保存失败，本地存储空间不足。'); }
  };
  const persist = (next: BlinkConfig[], done: string) => {
    try { localStorage.setItem(storageKey, JSON.stringify(next)); setConfigs(next); setNotice(done); return true; }
    catch { setNotice('配置保存失败，本地存储空间不足。'); return false; }
  };
  // Explicit preset management: the editing draft no longer doubles as the preset list.
  const saveAs = (rawName: string) => {
    const name = rawName.trim();
    if (!name) { setNotice('请输入预设名称。'); return false; }
    if (configs.some(item => item.name === name)) { setNotice(`已有名为“${name}”的预设，请换一个名称或直接保存覆盖。`); return false; }
    if (configs.length >= 20) { setNotice('最多保存 20 个预设，请先删除不用的预设。'); return false; }
    const saved = { ...config, name, ...fixedSearchRange };
    if (persist([saved, ...configs], `已另存为“${name}”`)) { setConfig(saved); return true; }
    return false;
  };
  const rename = (from: string, rawName: string) => {
    const name = rawName.trim();
    if (!name) { setNotice('请输入预设名称。'); return false; }
    if (name !== from && configs.some(item => item.name === name)) { setNotice(`已有名为“${name}”的预设。`); return false; }
    if (persist(configs.map(item => item.name === from ? { ...item, name } : item), `已重命名为“${name}”`)) {
      if (config.name === from) setConfig(current => ({ ...current, name }));
      return true;
    }
    return false;
  };
  const remove = (name: string) => {
    if (persist(configs.filter(item => item.name !== name), `已删除预设“${name}”，当前编辑内容保留为未保存草稿`)) {
      if (config.name === name) setConfig(current => ({ ...current, name: '' }));
    }
  };
  const select = (name: string) => { const found = configs.find(item => item.name === name); if (found) { setConfig({ ...found }); setNotice(''); } };
  const savedMatch = configs.find(item => item.name === config.name.trim());
  // Captured seeds update the draft continuously; they are not preset edits.
  const dirty = !savedMatch || JSON.stringify({ ...savedMatch, seed: [] }) !== JSON.stringify({ ...config, name: config.name.trim(), seed: [] });
  return { configs, config, setConfig, state, observation, busy, selection, selecting, notice, setNotice, beginSelection, cancelSelection, finishSelection,
    saveAs, rename, remove, select, dirty, savedName: savedMatch?.name ?? null,
    suppressVideoContextMenu: () => performance.now() < suppressContextMenuUntil.current, run, stop, save, timeline, importConfig };
}
export type BlinkController = ReturnType<typeof useBlink>;
