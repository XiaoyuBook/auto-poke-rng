import { act, createElement, useState, type ReactNode } from 'react';
import { expect, it, vi } from 'vitest';
import type { Backend, BackendEvent, PreviewFrame, SeedConfig } from '../contract/types';
import { mountSurface } from '../desktop/tests/surface';
import { beginSeedEdit, cancelSeedEdit, captureEyeTemplate, connectBackend, getState, hideSeedEditor, navigate, patchFraming, revertEyeTemplate, saveSeedEdit, setState, updateSeedEdit } from '../store';
import { FramingWorkspace } from './Framing';
import { eyeVerdict } from './SeedConfigEditor';
import { SeedPick } from './SeedPick';

const config: SeedConfig = {
  id: 'config_test.json', kind: 'normal', threshold: 0.8, roi: { x: 20, y: 20, w: 200, h: 100 },
  npc: 0, onePkNpc: false, hasTemplate: false, usedBy: [],
  advanced: { timeDelay: 0, advanceDelay: 0, advanceDelay2: 0, timelineNpc: -1, pokemonNpc: 0 },
};
const video = { status: 'connected' as const, sourceId: '7', sourceWidth: 1920, sourceHeight: 1080 };
const snap = (id: number, snapshotId?: string): PreviewFrame => ({
  ...video, frameId: String(id), ...(snapshotId === undefined ? { snapshotId: String(id) } : { snapshotId }), ts: id, url: `pinned:${id}`,
});

async function workspace(capture: () => Promise<PreviewFrame>, save = async () => config, view: () => ReactNode = () => createElement(FramingWorkspace)) {
  const initial = getState();
  const surface = mountSurface();
  let receive!: (event: BackendEvent) => void;
  const releases: unknown[] = [];
  let slot: { snapshotId?: string; frameId: string; sourceId: string } | undefined;
  let latestSuccessfulCapture = 0;
  let captureSerial = 0;
  const request = vi.fn(async (command: string, payload) => {
    switch (command) {
      case 'devices.captureSnapshot': {
        const serial = ++captureSerial;
        const result = await capture();
        if (serial >= latestSuccessfulCapture) {
          latestSuccessfulCapture = serial;
          slot = { snapshotId: result.snapshotId, frameId: String(result.frameId), sourceId: result.sourceId ?? '' };
        }
        return result;
      }
      case 'devices.releaseSnapshot':
        releases.push(payload);
        if (slot && payload.frameId === slot.frameId && payload.sourceId === slot.sourceId
          && (!payload.snapshotId || payload.snapshotId === slot.snapshotId)) {
          slot = undefined;
        }
        return;
      case 'config.saveSeed': return save();
      case 'config.previewRoi': case 'capture.start': return;
      case 'config.captureTemplate':
        if (!slot || String(payload.frameId) !== slot.frameId || payload.sourceId !== slot.sourceId) {
          throw new Error('FRAME_EXPIRED');
        }
        return { draftId: 'test', rect: payload.rect, url: 'png' };
      default: throw new Error(`意外请求 ${command}`);
    }
  });
  const stop = connectBackend({ request, subscribe: listener => { receive = listener; return () => {}; } } as Backend);
  setState(s => ({ nav: { page: 'hunt', seq: 0 }, connected: true, devices: { ...s.devices, video }, seedConfigs: [config], frame: { ...snap(99), url: 'live' } }));
  await beginSeedEdit('edit', config.id);
  await act(async () => surface.root.render(createElement(view)));
  const click = (action: string) => act(async () => {
    // 宿主替身记录了所有历史节点。重开画布时事件只派发到新挂载的按钮。
    const button = [...surface.nodes].reverse().find(n => n.getAttribute('data-testid') === action)!;
    surface.dispatch(button, 'click');
  });
  // 等同于松手：记下新的眼睛框并立即从定格原图截取。
  const frameEye = (rect = { x: 30, y: 30, w: 60, h: 30 }) => act(async () => {
    patchFraming({ tplRect: rect, tplDirty: true });
    await captureEyeTemplate();
  });
  const close = async () => {
    await act(async () => surface.root.unmount());
    stop();
    setState(() => initial);
    vi.unstubAllGlobals();
  };
  return { ...surface, receive, releases, request, stop, click, frameEye, close };
}

// X92：同一抓拍成功后穷举画布退出、草稿替换与设备失效。释放应携带本次原帧的身份。
it.each(['close', 'source', 'disconnect', 'save', 'replace', 'reset', 'seed', 'page', 'hide', 'unmount'])(
  'SPEC-15 眼睛快照在 %s 时恰好释放一次', async exit => {
    const w = await workspace(async () => snap(1));
    try {
      expect(w.images.some(i => i.src === 'pinned:1')).toBe(true);
      await act(async () => {
        switch (exit) {
          case 'close': w.stop(); break;
          case 'source': case 'disconnect':
            w.receive({ type: 'device.status', devices: { ...getState().devices,
              video: exit === 'source' ? { ...video, sourceId: '8' } : { status: 'disconnected' } } });
            break;
          case 'save': await saveSeedEdit(); break;
          case 'replace': await beginSeedEdit('edit', config.id); break;
          case 'reset': w.receive({ type: 'sync.reset' }); break;
          case 'seed': cancelSeedEdit(); break;
          case 'page': navigate('ocr'); break;
          case 'hide': hideSeedEditor(getState().seedEdit!); break;
          case 'unmount': w.root.render(null); break;
        }
      });
      expect(w.releases).toEqual([{ snapshotId: '1', frameId: '1', sourceId: '7' }]);
      if (exit === 'save') expect(getState().framing).toBeNull();
    } finally {
      await w.close();
    }
    // 换成新草稿时画布随即为它重新抓拍，关闭时再归还那一张。收起后画布组件仍在，同样会重开。
    expect(w.releases).toHaveLength(exit === 'replace' || exit === 'hide' ? 2 : 1);
  },
);

it.each(['cancel', 'replace', 'unmount', 'source'] as const)('抓拍回执晚于 %s，只释放自己的帧', async exit => {
  let resolve!: (frame: PreviewFrame) => void;
  const pending = new Promise<PreviewFrame>(done => { resolve = done; });
  const capture = vi.fn<() => Promise<PreviewFrame>>().mockReturnValueOnce(pending).mockResolvedValue(snap(2));
  const w = await workspace(capture);
  try {
    expect(capture).toHaveBeenCalledOnce();
    await act(async () => {
      if (exit === 'unmount') w.root.render(null);
      else if (exit === 'source') w.receive({ type: 'devices', devices: { ...getState().devices, video: { ...video, sourceId: '8' } } });
      else if (exit === 'replace') void beginSeedEdit('edit', config.id);
      else cancelSeedEdit();
    });
    if (exit === 'replace') {
      expect(w.images.some(i => i.src === 'pinned:2')).toBe(true);
    }
    await act(async () => resolve(snap(1)));
    expect(w.releases).toEqual([{ snapshotId: '1', frameId: '1', sourceId: '7' }]);
    if (exit === 'replace') {
      await w.frameEye();
      expect(w.request).toHaveBeenCalledWith('config.captureTemplate', expect.objectContaining({ frameId: '2', sourceId: '7' }));
      expect(getState().seedEdit?.template?.draftId).toBe('test');
      await act(async () => cancelSeedEdit());
      expect(w.releases).toEqual([
        { snapshotId: '1', frameId: '1', sourceId: '7' },
        { snapshotId: '2', frameId: '2', sourceId: '7' },
      ]);
    }
  } finally { await w.close(); }
});

it.each([false, true])('初次失败或重拍失败只允许已定格的原图，已有快照 %s', async previous => {
  const capture = vi.fn<() => Promise<PreviewFrame>>();
  if (previous) capture.mockResolvedValueOnce(snap(1));
  capture.mockRejectedValue(new Error('抓拍失败'));
  const w = await workspace(capture);
  try {
    if (previous) await w.click('framing-retake');
    expect(w.images.some(i => i.src === 'live')).toBe(false);
    expect(capture).toHaveBeenCalledTimes(previous ? 2 : 1);
    expect(w.releases).toEqual([]);
    await w.frameEye();
    if (previous) {
      expect(w.request).toHaveBeenCalledWith('config.captureTemplate', expect.objectContaining({ frameId: '1' }));
      expect(getState().framing).toMatchObject({ tplDirty: false, error: '' });
    } else {
      expect(w.request.mock.calls.some(([cmd]) => cmd === 'config.captureTemplate')).toBe(false);
      expect(getState().framing).toMatchObject({ tplDirty: true, error: expect.stringContaining('重拍一帧') });
    }
  } finally { await w.close(); }
});

it('重拍由后端替换旧槽，保存失败保留新快照和重试入口', async () => {
  let id = 0;
  const w = await workspace(async () => snap(++id), async () => { throw new Error('写盘失败'); });
  try {
    await w.click('framing-retake');
    await expect(saveSeedEdit()).rejects.toThrow('写盘失败');
    expect(getState().framing).not.toBeNull();
    expect(w.releases).toEqual([]);
    await w.frameEye();
    expect(w.request).toHaveBeenCalledWith('config.captureTemplate', expect.objectContaining({ frameId: '2' }));
    await act(async () => cancelSeedEdit());
    expect(w.releases).toEqual([{ snapshotId: '2', frameId: '2', sourceId: '7' }]);
  } finally { await w.close(); }
});

it('SPEC-15：同一静帧取消并重开，旧回执只释放自己的快照且不影响新画布', async () => {
  let resolveFirst!: (frame: PreviewFrame) => void;
  let resolveSecond!: (frame: PreviewFrame) => void;
  const capture = vi.fn<() => Promise<PreviewFrame>>()
    .mockReturnValueOnce(new Promise(done => { resolveFirst = done; }))
    .mockReturnValueOnce(new Promise(done => { resolveSecond = done; }));
  const w = await workspace(capture);
  try {
    await act(async () => { await beginSeedEdit('edit', config.id); });
    await act(async () => resolveFirst({ ...snap(42), snapshotId: '1' }));
    expect(w.releases).toEqual([{ snapshotId: '1', frameId: '42', sourceId: '7' }]);
    await act(async () => resolveSecond({ ...snap(42), snapshotId: '2' }));
    await w.frameEye();
    expect(w.request).toHaveBeenCalledWith('config.captureTemplate', expect.objectContaining({ frameId: '42', sourceId: '7' }));
    await act(async () => cancelSeedEdit());
    expect(w.releases).toEqual([
      { snapshotId: '1', frameId: '42', sourceId: '7' },
      { snapshotId: '2', frameId: '42', sourceId: '7' },
    ]);
  } finally { await w.close(); }
});

it('G5：重拍失败时仍释放先到的旧抓拍回执', async () => {
  let resolveFirst!: (frame: PreviewFrame) => void;
  let rejectSecond!: (error: Error) => void;
  const capture = vi.fn<() => Promise<PreviewFrame>>()
    .mockReturnValueOnce(new Promise(done => { resolveFirst = done; }))
    .mockReturnValueOnce(new Promise((_, reject) => { rejectSecond = reject; }));
  const w = await workspace(capture);
  try {
    await act(async () => { await beginSeedEdit('edit', config.id); });
    await act(async () => rejectSecond(new Error('重拍失败')));
    await act(async () => resolveFirst({ ...snap(42), snapshotId: '1' }));
    expect(w.releases).toEqual([{ snapshotId: '1', frameId: '42', sourceId: '7' }]);
  } finally { await w.close(); }
});

it('H4：迟到的错误快照释放不会清空当前单槽', async () => {
  let id = 0;
  const w = await workspace(async () => snap(++id));
  try {
    await w.click('framing-retake');
    await expect(w.request('config.captureTemplate', {
      rect: { x: 0, y: 0, w: 2, h: 2 }, frameId: '2', sourceId: '7',
    })).resolves.toEqual(expect.objectContaining({ draftId: 'test' }));
    await w.request('devices.releaseSnapshot', { snapshotId: 'stale', frameId: '2', sourceId: '7' });
    await expect(w.request('config.captureTemplate', {
      rect: { x: 0, y: 0, w: 2, h: 2 }, frameId: '2', sourceId: '7',
    })).resolves.toEqual(expect.objectContaining({ draftId: 'test' }));
  } finally {
    await w.close();
  }
});

it('SPEC-15：同代变尺寸不释放有效快照，模板仍按快照原图截取', async () => {
  const w = await workspace(async () => snap(1));
  try {
    for (const sourceWidth of [1280, 1920]) {
      await act(async () => w.receive({ type: 'device.status', devices: { ...getState().devices, video: { ...video, sourceWidth } } }));
    }
    expect(w.releases).toEqual([]);
    await w.frameEye();
    expect(w.request).toHaveBeenCalledWith('config.captureTemplate', expect.objectContaining({
      frameId: '1',
      sourceId: '7',
    }));
    expect(getState().framing?.tplDirty).toBe(false);
  } finally { await w.close(); }
});

it('SPEC-15：抓拍回执的来源与画布不符，释放自身并等待重拍', async () => {
  const invalid = { ...snap(1), sourceId: '8' };
  const w = await workspace(async () => invalid);
  try {
    expect(w.releases).toEqual([{ snapshotId: '1', frameId: '1', sourceId: '8' }]);
    expect(w.images).toHaveLength(0);
    await w.frameEye();
    expect(w.request.mock.calls.some(([cmd]) => cmd === 'config.captureTemplate')).toBe(false);
  } finally {
    await w.close();
  }
});

it('SPEC-15：同代尺寸变化早于设备状态通知时接受抓拍并按快照尺寸截取', async () => {
  const captured = { ...snap(1), sourceWidth: 1280, sourceHeight: 720 };
  const w = await workspace(async () => captured);
  try {
    expect(w.images.some(i => i.src === 'pinned:1')).toBe(true);
    await w.frameEye();
    expect(w.request).toHaveBeenCalledWith('config.captureTemplate', expect.objectContaining({
      frameId: '1',
      sourceId: '7',
      rect: expect.any(Object),
    }));
    expect(getState().framing?.tplDirty).toBe(false);
  } finally {
    await w.close();
  }
});

it('G5/F2：1280×720 静帧框选按静帧原图尺寸换算坐标', async () => {
  const captured = { ...snap(1), sourceWidth: 1280, sourceHeight: 720 };
  const w = await workspace(async () => captured);
  try {
    const image = w.images.find(i => i.src === 'pinned:1')!;
    await act(async () => { image.onload!(new Event('load')); });
    const fit = w.nodes.find(node => node.getAttribute('data-testid') === 'zoom-fit')!;
    await act(async () => w.dispatch(fit, 'click'));
    const stage = w.nodes.find(node => node.getAttribute('class')?.startsWith('stage '))!;
    await act(async () => w.dispatch(stage, 'pointerdown', { pointerId: 1, button: 0, clientX: 100, clientY: 100 }));
    await act(async () => w.dispatch(stage, 'pointerup', { pointerId: 1, button: 0, clientX: 300, clientY: 180 }));
    expect(w.request).toHaveBeenCalledWith('config.captureTemplate', expect.objectContaining({
      frameId: '1',
      sourceId: '7',
      rect: expect.any(Object),
    }));
    const rect = w.request.mock.calls.find(([command]) => command === 'config.captureTemplate')?.[1].rect;
    expect(rect).toEqual({ x: 333, y: 333, w: 667, h: 267 });
  } finally { await w.close(); }
});

it('H3：拖动超出静帧边界时夹紧到 1280×720', async () => {
  const captured = { ...snap(1), sourceWidth: 1280, sourceHeight: 720 };
  const w = await workspace(async () => captured);
  try {
    const image = w.images.find(i => i.src === 'pinned:1')!;
    await act(async () => { image.onload!(new Event('load')); });
    const fit = w.nodes.find(node => node.getAttribute('data-testid') === 'zoom-fit')!;
    await act(async () => w.dispatch(fit, 'click'));
    const stage = w.nodes.find(node => node.getAttribute('class')?.startsWith('stage '))!;
    await act(async () => w.dispatch(stage, 'pointerdown', { pointerId: 1, button: 0, clientX: 100, clientY: 100 }));
    await act(async () => w.dispatch(stage, 'pointerup', { pointerId: 1, button: 0, clientX: 500, clientY: 300 }));
    const rect = w.request.mock.calls.find(([command]) => command === 'config.captureTemplate')?.[1].rect;
    expect(rect.x + rect.w).toBeLessThanOrEqual(1280);
    expect(rect.y + rect.h).toBeLessThanOrEqual(720);
    expect(rect).toEqual({ x: 333, y: 333, w: 947, h: 387 });
  } finally { await w.close(); }
});

it.each([
  { name: '有 snapshotId', snapshotId: '1', expected: { snapshotId: '1', frameId: '1', sourceId: '7' } },
  { name: '无 snapshotId', snapshotId: undefined, expected: { frameId: '1', sourceId: '7' } },
  { name: '空 snapshotId', snapshotId: '', expected: { frameId: '1', sourceId: '7' } },
])('G4：释放快照兼容路径（$name）不伪造 snapshotId', async ({ snapshotId, expected }) => {
  const w = await workspace(async () => ({
    ...snap(1),
    ...(snapshotId === undefined ? { snapshotId: undefined } : { snapshotId }),
  }));
  try {
    await act(async () => cancelSeedEdit());
    expect(w.releases).toEqual([expected]);
  } finally {
    await w.close();
  }
});

it('SPEC-03/15：同名旧草稿保存晚到，保留新草稿的框选和快照', async () => {
  let resolve!: (saved: SeedConfig) => void;
  let id = 0;
  const w = await workspace(async () => snap(++id), () => new Promise(done => { resolve = done; }));
  try {
    const pending = saveSeedEdit();
    await act(async () => { await beginSeedEdit('edit', config.id); });
    const current = getState().framing;
    await act(async () => { resolve(config); await pending; });
    expect(getState().framing).toBe(current);
    expect(w.releases).toEqual([{ snapshotId: '1', frameId: '1', sourceId: '7' }]);
    await act(async () => cancelSeedEdit());
    expect(w.releases.at(-1)).toEqual({ snapshotId: '2', frameId: '2', sourceId: '7' });
  } finally { await w.close(); }
});

// 眼睛框与范围框同时可调：拖哪个框的边就只改哪个，空白处拖动画当前所选的框。
it('SPEC-15：框眼睛时可以直接拖范围框的边，画出范围外的眼睛框后范围跟着包住它', async () => {
  const w = await workspace(async () => ({ ...snap(1), sourceWidth: 384, sourceHeight: 216 }));
  try {
    await act(async () => { w.images.find(i => i.src === 'pinned:1')!.onload!(new Event('load')); });
    await act(async () => w.dispatch(w.nodes.find(node => node.getAttribute('data-testid') === 'zoom-fit')!, 'click'));
    const stage = w.nodes.find(node => node.getAttribute('class')?.startsWith('stage '))!;
    // 画布与源图同为 384×216，屏幕坐标即源像素。
    const drag = async (from: [number, number], to: [number, number]) => {
      await act(async () => w.dispatch(stage, 'pointerdown', { pointerId: 1, button: 0, clientX: from[0], clientY: from[1] }));
      await act(async () => w.dispatch(stage, 'pointermove', { pointerId: 1, clientX: to[0], clientY: to[1] }));
      await act(async () => w.dispatch(stage, 'pointerup', { pointerId: 1, button: 0, clientX: to[0], clientY: to[1] }));
    };
    const captures = () => w.request.mock.calls.filter(([command]) => command === 'config.captureTemplate').length;
    await drag([220, 70], [250, 70]);
    expect(getState().seedEdit!.cfg.roi).toEqual({ x: 20, y: 20, w: 230, h: 100 });
    expect(getState().framing!.tplRect).toBeNull();
    expect(captures()).toBe(0);
    await drag([60, 40], [120, 70]);
    expect(getState().framing!.tplRect).toEqual({ x: 60, y: 40, w: 60, h: 30 });
    expect(getState().seedEdit!.cfg.roi).toEqual({ x: 20, y: 20, w: 230, h: 100 });
    expect(captures()).toBe(1);
    await drag([300, 150], [340, 170]);
    expect(getState().seedEdit!.cfg.roi).toEqual({ x: 280, y: 140, w: 80, h: 40 });
    expect(getState().seedEdit!.template?.rect).toEqual({ x: 300, y: 150, w: 40, h: 20 });
    expect(captures()).toBe(2);
  } finally { await w.close(); }
});

it('SPEC-15：重拍后在新画面的同一位置重新截取，未动过的旧模板不受影响', async () => {
  let id = 0;
  const w = await workspace(async () => snap(++id));
  const captures = () => w.request.mock.calls.filter(([command]) => command === 'config.captureTemplate').map(([, payload]) => payload.frameId);
  try {
    await w.click('framing-retake');
    expect(captures()).toEqual([]);
    await w.frameEye();
    await w.click('framing-retake');
    expect(captures()).toEqual(['2', '3']);
    expect(getState().framing).toMatchObject({ tplDirty: false, tplRect: { x: 30, y: 30, w: 60, h: 30 } });
  } finally { await w.close(); }
});

it.each([['旧框晚到', 0], ['新框晚到', 1]] as const)('SPEC-15：连续调整时只采用最后一个框的截取结果（%s）', async (_, first) => {
  const w = await workspace(async () => snap(1));
  const replies: Array<() => void> = [];
  const request = w.request.getMockImplementation()!;
  w.request.mockImplementation(async (command, payload) => {
    if (command !== 'config.captureTemplate') return request(command, payload);
    await new Promise<void>(done => { replies.push(done); });
    return { draftId: `x${payload.rect.x}`, rect: payload.rect, url: 'png' };
  });
  try {
    const rects = [{ x: 30, y: 30, w: 40, h: 20 }, { x: 31, y: 30, w: 40, h: 20 }];
    const done = rects.map(rect => { patchFraming({ tplRect: rect, tplDirty: true }); return captureEyeTemplate(); });
    await act(async () => { replies[1 - first](); });
    await act(async () => { replies[first](); });
    expect(await Promise.all(done)).toEqual([false, true]);
    expect(getState().seedEdit!.template).toMatchObject({ draftId: 'x31', rect: rects[1] });
    expect(getState().framing!.tplDirty).toBe(false);
  } finally { await w.close(); }
});

// 弹窗的关闭与保存：误触不丢草稿，没截好的模板不会被当成已保存。
const pick = (id: string, onPick: (id: string) => void = () => {}) => createElement(SeedPick, { id, list: getState().seedConfigs, scope: 'hunt.seed', testId: 'seed-config', label: '测种配置', onPick });
const card = () => pick(config.id);
const escape = () => act(async () => { document.dispatchEvent(Object.assign(new Event('keydown', { cancelable: true }), { key: 'Escape' })); });
it('SPEC-03：按 Esc 时有改动先确认，没改动直接关闭并归还快照', async () => {
  const w = await workspace(async () => snap(1), undefined, card);
  try {
    await w.frameEye();
    await escape();
    expect(getState().seedEdit?.template?.draftId).toBe('test');
    expect(w.releases).toEqual([]);
    await w.click('seed-discard-ok');
    expect(getState().seedEdit).toBeNull();
    expect(w.releases).toHaveLength(1);
  } finally { await w.close(); }
  const clean = await workspace(async () => snap(1), undefined, card);
  try {
    await escape();
    expect(getState().seedEdit).toBeNull();
  } finally { await clean.close(); }
});

it.each([true, false])('SPEC-15：保存等眼睛模板截好再提交，截取失败时不写配置（截取成功=%s）', async ok => {
  const w = await workspace(async () => snap(1), undefined, card);
  const request = w.request.getMockImplementation()!;
  let reply!: () => void;
  w.request.mockImplementation(async (command, payload) => {
    if (command !== 'config.captureTemplate') return request(command, payload);
    await new Promise<void>(done => { reply = done; });
    if (!ok) throw new Error('画面太平');
    return { draftId: 'late', rect: payload.rect, url: 'png' };
  });
  try {
    await act(async () => { patchFraming({ tplRect: { x: 30, y: 30, w: 60, h: 30 }, tplDirty: true }); void captureEyeTemplate(); });
    await w.click('seed-save');
    const saves = () => w.request.mock.calls.filter(([command]) => command === 'config.saveSeed');
    expect(saves()).toHaveLength(0);
    await act(async () => reply());
    if (ok) {
      expect(saves()[0][1]).toMatchObject({ templateDraftId: 'late' });
      expect(getState().seedEdit).toBeNull();
    } else {
      expect(saves()).toHaveLength(0);
      expect(getState().framing?.error).toContain('画面太平');
    }
    expect(w.request.mock.calls.filter(([command]) => command === 'config.captureTemplate')).toHaveLength(1);
  } finally { await w.close(); }
});

it.each(['edit', 'create', '保存失败'] as const)('SPEC-15：保存并试测先落盘再采样，弹窗留在原处（%s）', async step => {
  const id = step === 'create' ? 'config_new.json' : config.id;
  let selected = config.id;
  const save = async () => {
    if (step === '保存失败') throw new Error('写盘失败');
    return { ...config, id, threshold: 0.7, hasTemplate: true };
  };
  // 新增后的选择要等保存回执才切换，用会随之更新的父组件还原这一段。
  function Page() {
    const [value, setValue] = useState(config.id);
    return pick(value, next => { selected = next; setValue(next); });
  }
  const w = await workspace(async () => snap(1), save, Page);
  try {
    if (step === 'create') await act(async () => { await beginSeedEdit('create', config.id); });
    await w.frameEye();
    const at = w.request.mock.calls.length;
    const released = w.releases.length;
    await w.click('seed-test');
    const sent = w.request.mock.calls.slice(at).filter(([command]) => command === 'config.saveSeed' || command.startsWith('capture.'));
    if (step === '保存失败') {
      expect(sent.map(([command]) => command)).toEqual(['config.saveSeed']);
      expect(getState().seedEdit?.template?.draftId).toBe('test');
      return;
    }
    expect(sent.map(([command]) => command)).toEqual(['config.saveSeed', 'capture.start']);
    expect(sent[1][1]).toMatchObject({ configId: id, test: true });
    expect(selected).toBe(id);
    expect(getState().seedEdit).toMatchObject({ mode: 'edit', baseId: id, template: null, cfg: { threshold: 0.7 } });
    expect(w.releases).toHaveLength(released);
    await act(async () => w.receive({ type: 'capture.result', mode: 'seed', ok: true, test: true, message: '试测成功', seed0: '1', seed1: '2', adv: 0, measuredAt: 1 } as BackendEvent));
    expect(w.nodes.some(node => node.getAttribute('data-testid') === 'seed-test-result')).toBe(true);
  } finally { await w.close(); }
});

const saves = (w: Awaited<ReturnType<typeof workspace>>) => w.request.mock.calls.filter(([command]) => command === 'config.saveSeed').map(([, payload]) => payload);
const commands = (w: Awaited<ReturnType<typeof workspace>>) => w.request.mock.calls.map(([command]) => command);
/** 截取请求停在途中，由测试决定何时回执。 */
function holdCapture(w: Awaited<ReturnType<typeof workspace>>) {
  const request = w.request.getMockImplementation()!;
  const replies: Array<() => void> = [];
  w.request.mockImplementation(async (command, payload) => {
    if (command === 'config.captureTemplate') await new Promise<void>(done => { replies.push(done); });
    return request(command, payload);
  });
  return replies;
}

// 性质：没有画出至少 2×2 的眼睛框时，方向键和误拖都不改范围，也不留下无法保存又没有说明的状态。
it.each(['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', '细条'])('SPEC-15：没有眼睛框时 %s 不改动草稿', async input => {
  const w = await workspace(async () => ({ ...snap(1), sourceWidth: 384, sourceHeight: 216 }));
  try {
    await act(async () => { w.images.find(i => i.src === 'pinned:1')!.onload!(new Event('load')); });
    await act(async () => w.dispatch(w.nodes.find(node => node.getAttribute('data-testid') === 'zoom-fit')!, 'click'));
    const stage = w.nodes.find(node => node.getAttribute('class')?.startsWith('stage '))!;
    if (input === '细条') {
      await act(async () => w.dispatch(stage, 'pointerdown', { pointerId: 1, button: 0, clientX: 300, clientY: 150 }));
      await act(async () => w.dispatch(stage, 'pointerup', { pointerId: 1, button: 0, clientX: 304, clientY: 150.4 }));
      expect(getState().framing?.error).toContain('选框过小');
    } else {
      for (const altKey of [false, true]) await act(async () => w.dispatch(stage, 'keydown', { key: input, altKey, preventDefault() {} }));
    }
    expect(getState().seedEdit!.cfg.roi).toEqual(config.roi);
    expect(getState().framing).toMatchObject({ tplRect: null, tplDirty: false });
    expect(commands(w)).not.toContain('config.captureTemplate');
  } finally { await w.close(); }
});

it.each(['create', 'edit'] as const)('SPEC-15：点「截取框内」后立刻保存，写进去的是新模板（%s）', async mode => {
  const w = await workspace(async () => snap(1), async () => ({ ...config, id: mode === 'create' ? 'config_new.json' : config.id, hasTemplate: true }), card);
  try {
    if (mode === 'create') await act(async () => { await beginSeedEdit('create', config.id); });
    const replies = holdCapture(w);
    await act(async () => patchFraming({ tplRect: { x: 30, y: 30, w: 60, h: 30 } }));
    await w.click('tpl-capture');
    await w.click('seed-save');
    expect(saves(w)).toEqual([]);
    await act(async () => replies[0]());
    expect(saves(w)).toEqual([expect.objectContaining({ templateDraftId: 'test' })]);
    expect(getState().seedEdit).toBeNull();
    expect(getState().seedSaved?.id).toBe(mode === 'create' ? 'config_new.json' : config.id);
  } finally { await w.close(); }
});

it('SPEC-15：重拍还没结束时不能保存，结束后保存的是新画面截出的模板', async () => {
  const shots: Array<(frame: PreviewFrame) => void> = [];
  const w = await workspace(() => new Promise(done => { shots.push(done); }), undefined, card);
  const request = w.request.getMockImplementation()!;
  w.request.mockImplementation(async (command, payload) => {
    const result = await request(command, payload);
    return command === 'config.captureTemplate' ? { ...result as { rect: SeedConfig['roi']; url: string }, draftId: `frame${payload.frameId}` } : result;
  });
  try {
    await act(async () => shots[0](snap(1)));
    await w.frameEye();
    await w.click('framing-retake');
    await w.click('seed-save');
    await w.click('seed-test');
    expect(saves(w)).toEqual([]);
    await act(async () => shots[1](snap(2)));
    await w.click('seed-save');
    expect(saves(w)).toEqual([expect.objectContaining({ templateDraftId: 'frame2' })]);
  } finally { await w.close(); }
});

// SPEC-15/18：保存与截取都是异步的。任何一步等待期间离开，后面都不能再启动没有停止入口的试测。
it.each(['截取', '保存'] as const)('SPEC-18：保存并试测在等%s时离开页面，不再启动试测', async waiting => {
  let written!: (value: SeedConfig) => void;
  const w = await workspace(async () => snap(1), () => new Promise(done => { written = done; }), card);
  try {
    const replies = holdCapture(w);
    await act(async () => { patchFraming({ tplRect: { x: 30, y: 30, w: 60, h: 30 }, tplDirty: true }); void captureEyeTemplate(); });
    await w.click('seed-test');
    if (waiting === '保存') await act(async () => replies[0]());
    await act(async () => { navigate('ocr'); w.root.render(null); });
    await act(async () => { if (waiting === '截取') replies[0](); else written({ ...config, hasTemplate: true }); });
    expect(saves(w)).toHaveLength(waiting === '保存' ? 1 : 0);
    expect(commands(w)).not.toContain('capture.start');
  } finally { await w.close(); }
});

it('SPEC-15：保存途中草稿对象被更新仍算同一次编辑，换成新草稿则不受影响', async () => {
  for (const change of ['update', 'reopen'] as const) {
    let written!: (value: SeedConfig) => void;
    const w = await workspace(async () => snap(1), () => new Promise(done => { written = done; }));
    try {
      const saving = saveSeedEdit();
      await act(async () => { if (change === 'update') updateSeedEdit({ npc: 2 }); else await beginSeedEdit('edit', config.id); });
      await act(async () => { written(config); await saving; });
      expect(getState().seedEdit === null).toBe(change === 'update');
    } finally { await w.close(); }
  }
});

// SPEC-15：匹配结果不带草稿标识，只有预览请求受理之后收到的才属于当前范围和模板。
it('SPEC-15：还原模板后不再采用被放弃模板的匹配位置，等新结果到了再放置眼睛框', async () => {
  const w = await workspace(async () => snap(1), undefined, card);
  const match = (x: number) => ({ matchPreview: true, matchScore: 0.95, matchAt: { x, y: 30, w: 40, h: 20 } });
  const show = (x: number) => act(async () => setState(() => ({ overlay: match(x) })));
  const settle = () => act(async () => { await new Promise(done => setTimeout(done, 120)); });
  try {
    await settle();
    await show(50);
    expect(getState().framing?.tplRect?.x).toBe(50);
    await w.frameEye();
    await settle();
    await show(70);
    await act(async () => revertEyeTemplate(config));
    expect(getState().framing?.tplRect).toBeNull();
    await settle();
    expect(getState().framing?.tplRect).toBeNull();
    await show(90);
    expect(getState().framing?.tplRect?.x).toBe(90);
  } finally { await w.close(); }
});

it('SPEC-15：试测采样的分数照常参与判断，等待新结果时不提示重新框选', () => {
  const roi = config.roi;
  const at = { x: 60, y: 40, w: 40, h: 20 };
  const base = { connected: true, roi, threshold: 0.8, samples: [] };
  expect(eyeVerdict({ ...base, waiting: false, overlay: { matchPreview: false, matchScore: 0.95, matchAt: at } }).tone).toBe('ok');
  expect(eyeVerdict({ ...base, waiting: true, overlay: {} }).tone).toBe('wait');
  expect(eyeVerdict({ ...base, connected: false, waiting: true, overlay: {} }).text).toContain('未连接');
});
