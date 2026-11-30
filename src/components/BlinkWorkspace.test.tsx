// @vitest-environment jsdom
import { useState } from 'react';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { BlinkWorkspace } from './BlinkWorkspace';
import { BlinkVideoOverlay } from './BlinkVideoOverlay';
import { containedPoint, newBlinkConfig, useBlink, type BlinkObservation, type BlinkState } from '../blink';
import type { DesktopApi } from '../desktop';
import type { VideoState } from '../devices';

// jsdom has no native dialog API; Electron provides it.
HTMLDialogElement.prototype.showModal ||= function (this: HTMLDialogElement) { this.open = true; };
HTMLDialogElement.prototype.close ||= function (this: HTMLDialogElement) { this.open = false; };
afterEach(() => { cleanup(); delete window.desktop; localStorage.clear(); vi.restoreAllMocks(); });
const video: VideoState = { status: 'connected', session: 'one', width: 1920, height: 1080 };
function setup() {
  let listener: (state: BlinkState) => void = () => {};
  let observationListener: (value: BlinkObservation) => void = () => {};
  let currentBlink: ReturnType<typeof useBlink>;
  const start = vi.fn(async () => ({ revision: 1, status: 'starting', captured: 0, target: 40, message: '开始' } as BlinkState));
  const stop = vi.fn(async () => ({ revision: 2, status: 'stopped', captured: 0, target: 40, message: '停止' } as BlinkState));
  const getState = vi.fn(async () => ({ revision: 0, status: 'idle', captured: 0, target: 40, message: '待命' } as BlinkState));
  const timeline = vi.fn(async () => ({ revision: 5, status: 'countdown', captured: 40, target: 40, message: '倒计时' } as BlinkState));
  const importConfig = vi.fn(async () => null);
  const observe = vi.fn(async () => {});
  window.desktop = { devices: { video: { snapshot: vi.fn(async () => ({ url: 'data:image/png;base64,AAAA', session: 'one', sequence: '1', width: 1920, height: 1080 })) } }, blink: { start, stop, getState, timeline, importConfig, observe, onObservation: (callback: (value: BlinkObservation) => void) => { observationListener = callback; return () => {}; }, onState: (callback: (state: BlinkState) => void) => { listener = callback; return () => {}; } } } as unknown as DesktopApi;
  function Harness({ enabled = true, active = false, overlay = false }: { enabled?: boolean; active?: boolean; overlay?: boolean }) {
    const blink = useBlink(video, enabled, active);
    currentBlink = blink;
    const [target, setTarget] = useState<HTMLDivElement | null>(null);
    return <><button onClick={() => blink.setConfig({ ...newBlinkConfig(), eye: 'data:image/png;base64,AAAA', roi: { x: 0, y: 0, width: 50, height: 50 }, sourceWidth: 1920, sourceHeight: 1080 })}>准备配置</button><BlinkWorkspace blink={blink} video={video} />{overlay && <><div ref={setTarget} /><BlinkVideoOverlay blink={blink} video={video} target={target} /></>}</>;
  }
  return { Harness, start, stop, timeline, observe, getBlink: () => currentBlink, update: (state: BlinkState) => act(() => listener(state)), observeFrame: (value: BlinkObservation) => act(() => observationListener(value)) };
}

it('maps native pixels through letterboxing and resizing, rejecting selections in black bars', () => {
  const bounds = { left: 100, top: 20, width: 640, height: 360 };
  // 4:3 video centered in the 16:9 preview; 80-pixel black bars on either side.
  expect(containedPoint(150, 200, bounds, 640, 480)).toBeNull();
  expect(containedPoint(420, 200, bounds, 640, 480)).toEqual({ x: 320, y: 240 });
  expect(containedPoint(900, -20, bounds, 640, 480, true)).toEqual({ x: 640, y: 0 });
  expect(containedPoint(260, 110, { ...bounds, width: 320, height: 180 }, 1920, 1080)).toEqual({ x: 960, y: 540 });
});
it('keeps selection open when the new ROI or eye is larger than its counterpart', async () => {
  const api = setup(); render(<api.Harness />); await act(async () => {});
  act(() => api.getBlink().setConfig({ ...newBlinkConfig(), eye: 'data:image/png;base64,AAAA', eyeRect: { x: 0, y: 0, width: 80, height: 40 }, roi: { x: 0, y: 0, width: 120, height: 60 }, sourceWidth: 1920, sourceHeight: 1080 }));
  await act(async () => api.getBlink().beginSelection('roi'));
  await act(async () => api.getBlink().finishSelection({ x: 0, y: 0, width: 60, height: 50 }));
  expect(api.getBlink().selection?.kind).toBe('roi');
  expect(api.getBlink().config.roi?.width).toBe(120);
  expect(screen.getByRole('status').textContent).toContain('至少需要 80 × 40');
  act(() => api.getBlink().cancelSelection());
  await act(async () => api.getBlink().beginSelection('eye'));
  await act(async () => api.getBlink().finishSelection({ x: 0, y: 0, width: 130, height: 40 }));
  expect(api.getBlink().selection?.kind).toBe('eye');
  expect(api.getBlink().config.eyeRect?.width).toBe(80);
  expect(screen.getByRole('status').textContent).toContain('眼睛模板不能大于当前 ROI');
});
it('blocks a saved oversized PNG template before preview or capture', async () => {
  const bytes = [137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 80, 0, 0, 0, 40];
  const eye = `data:image/png;base64,${btoa(String.fromCharCode(...bytes))}`;
  const api = setup(); render(<api.Harness active overlay />); await act(async () => {});
  act(() => api.getBlink().setConfig({ ...newBlinkConfig(), eye, roi: { x: 0, y: 0, width: 60, height: 50 }, sourceWidth: 1920, sourceHeight: 1080 }));
  expect((screen.getByRole('button', { name: '捕捉 Seed' }) as HTMLButtonElement).disabled).toBe(true);
  expect(screen.getByRole('alert').textContent).toContain('ROI 小于眼睛模板');
  expect(api.observe).not.toHaveBeenCalledWith(expect.objectContaining({ eye }));
});
it('starts live matching on the blink page without occupying capture', async () => {
  const api = setup(); render(<api.Harness active />);
  fireEvent.click(screen.getByRole('button', { name: '准备配置' }));
  await waitFor(() => expect(api.observe).toHaveBeenCalledWith(expect.objectContaining({ mode: 'preview', sourceWidth: 1920 })));
  expect(screen.queryByText(/睁眼模板/)).toBeNull();
  expect(screen.queryByRole('button', { name: '识别预览' })).toBeNull();
  expect(screen.queryByText('1920 × 1080')).toBeNull();
  expect(document.querySelector('.blink-footer')).toBeNull();
  expect((screen.getByRole('button', { name: '捕捉 Seed' }) as HTMLButtonElement).disabled).toBe(false);
});
it('requires real template/ROI, sends chosen mode and persists saved configuration', async () => {
  const api = setup(); render(<api.Harness />);
  expect((screen.getByRole('button', { name: '捕捉 Seed' }) as HTMLButtonElement).disabled).toBe(true);
  const actions = screen.getByRole('button', { name: '捕捉 Seed' }).closest('.blink-capture-actions')!;
  expect([...actions.querySelectorAll('button')].map(button => button.textContent)).toEqual(['捕捉 Seed', 'TID/SID 测种', '校正', 'Timeline']);
  expect([...actions.querySelectorAll('button')].slice(0, 2).every(button => button.classList.contains('primary'))).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: '准备配置' }));
  fireEvent.click(screen.getByRole('button', { name: '校正' }));
  expect(screen.getByRole('status').textContent).toContain('请先捕捉 Seed');
  fireEvent.click(screen.getByRole('button', { name: 'TID/SID 测种' }));
  await waitFor(() => expect(api.start).toHaveBeenCalledWith(expect.objectContaining({ mode: 'munchlax', sourceWidth: 1920, threshold: .9 })));
  fireEvent.click(screen.getByRole('button', { name: '另存为预设' }));
  fireEvent.change(screen.getByLabelText('预设名称'), { target: { value: '洞窟' } });
  fireEvent.click(screen.getByRole('button', { name: '确认保存' }));
  expect(JSON.parse(localStorage.getItem('auto-poke-rng:bdsp-blink-configs')!)[0].name).toBe('洞窟');
  expect(screen.getByRole('status').textContent).toContain('已另存为“洞窟”');
});
// Regression: presets were managed through a name box that doubled as picker and
// rename field, with no delete, no dirty state and silent overwrites.
it('manages named presets explicitly: save as, dirty state, select, rename and delete', async () => {
  const api = setup(); render(<api.Harness />);
  await act(async () => {});
  expect(screen.queryByText('校正范围与初始 Seed')).toBeNull();
  expect(screen.queryByLabelText('眨眼搜索起点')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: '准备配置' }));
  fireEvent.click(screen.getByRole('button', { name: '另存为预设' }));
  fireEvent.change(screen.getByLabelText('预设名称'), { target: { value: '洞窟眨眼' } });
  fireEvent.click(screen.getByRole('button', { name: '确认保存' }));
  expect(screen.getByLabelText('预设状态：已保存')).toBeTruthy();
  expect((screen.getByRole('button', { name: '保存预设' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.change(screen.getByLabelText('眨眼NPC数'), { target: { value: '2' } });
  expect(screen.getByLabelText('预设状态：有未保存修改')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: '保存预设' }));
  expect(JSON.parse(localStorage.getItem('auto-poke-rng:bdsp-blink-configs')!)[0]).toMatchObject({ name: '洞窟眨眼', npc: 2 });
  fireEvent.click(screen.getByRole('button', { name: '新建空白预设' }));
  expect(screen.getByLabelText('预设状态：草稿 · 未保存')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: '另存为预设' }));
  fireEvent.change(screen.getByLabelText('预设名称'), { target: { value: '洞窟眨眼' } });
  fireEvent.click(screen.getByRole('button', { name: '确认保存' }));
  expect(screen.getByRole('alert').textContent).toContain('已有名为“洞窟眨眼”的预设');
  fireEvent.change(screen.getByLabelText('预设名称'), { target: { value: '新配置' } });
  fireEvent.click(screen.getByRole('button', { name: '确认保存' }));
  fireEvent.change(screen.getByLabelText('选择测种预设'), { target: { value: '洞窟眨眼' } });
  expect((screen.getByLabelText('眨眼NPC数') as HTMLInputElement).value).toBe('2');
  expect((screen.getByRole('button', { name: '捕捉 Seed' }) as HTMLButtonElement).disabled).toBe(false);
  fireEvent.click(screen.getByRole('button', { name: '重命名预设' }));
  fireEvent.change(screen.getByLabelText('预设名称'), { target: { value: '洞窟入口' } });
  fireEvent.click(screen.getByRole('button', { name: '保存名称' }));
  expect(JSON.parse(localStorage.getItem('auto-poke-rng:bdsp-blink-configs')!).map((item: { name: string }) => item.name)).toEqual(['新配置', '洞窟入口']);
  fireEvent.click(screen.getByRole('button', { name: '删除预设' }));
  fireEvent.click(within(screen.getByRole('dialog', { name: '删除预设' })).getByRole('button', { name: '删除预设' }));
  expect(JSON.parse(localStorage.getItem('auto-poke-rng:bdsp-blink-configs')!).map((item: { name: string }) => item.name)).toEqual(['新配置']);
  expect(screen.getByLabelText('预设状态：草稿 · 未保存')).toBeTruthy();
  expect((screen.getByLabelText('眨眼NPC数') as HTMLInputElement).value).toBe('2');
});
it('uses the fixed million-step calibration range for legacy configurations', async () => {
  const legacy = { ...newBlinkConfig(), name: '旧配置', eye: 'data:image/png;base64,AAAA', roi: { x: 0, y: 0, width: 50, height: 50 }, sourceWidth: 1920, sourceHeight: 1080, seed: ['12345678', '87654321', '87654321', '12345678'], searchMin: 25, searchMax: 500 };
  localStorage.setItem('auto-poke-rng:bdsp-blink-configs', JSON.stringify([legacy]));
  const api = setup(); render(<api.Harness />);
  await act(async () => {});
  fireEvent.click(screen.getByRole('button', { name: '校正' }));
  await waitFor(() => expect(api.start).toHaveBeenCalledWith(expect.objectContaining({ mode: 'reidentify', searchMin: 0, searchMax: 1_000_000 })));
  expect(api.getBlink().configs[0]).toMatchObject({ searchMin: 0, searchMax: 1_000_000 });
});
it('shows capture progress under the video threshold for the selected mode', async () => {
  const api = setup(); render(<api.Harness overlay />);
  await act(async () => {});
  fireEvent.click(screen.getByRole('button', { name: '准备配置' }));
  fireEvent.click(screen.getByRole('button', { name: 'TID/SID 测种' }));
  api.update({ revision: 3, mode: 'munchlax', status: 'capturing', captured: 2, target: 64, blinks: [0,0], intervals: [1.23,4.56], message: '捕获中' });
  expect(screen.getByRole('status', { name: '眨眼捕捉进度' }).textContent).toContain('2 / 64');
  expect((screen.getByRole('button', { name: '停止TID/SID 测种' }) as HTMLButtonElement).disabled).toBe(false);
  expect((screen.getByRole('button', { name: '捕捉 Seed' }) as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole('button', { name: '校正' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: '停止TID/SID 测种' }));
  expect(api.stop).toHaveBeenCalledOnce();
  api.update({ revision: 4, mode: 'munchlax', status: 'stopped', captured: 2, target: 64, message: '已停止', result: { words: ['12345678', '87654321', '87654321', '12345678'], pair: ['1234567887654321', '8765432112345678'], mode: 'munchlax', matchedAdvance: null, capturedAt: 1, blinks: [], intervals: [] } });
  expect(screen.queryByRole('status', { name: '眨眼捕捉进度' })).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: '校正' }));
  api.update({ revision: 5, mode: 'reidentify', status: 'capturing', captured: 0, target: 7, message: '捕获中' });
  expect(screen.getByRole('status', { name: '眨眼捕捉进度' }).textContent).toContain('0 / 7');
  expect(screen.getByRole('button', { name: '停止校正' }).textContent).toContain('停止');
  api.update({ revision: 6, mode: 'reidentify', status: 'stopped', captured: 0, target: 7, message: '已停止' });
  fireEvent.click(screen.getByLabelText('1 PK NPC 校正'));
  fireEvent.click(screen.getByRole('button', { name: '校正' }));
  api.update({ revision: 7, mode: 'reidentify', status: 'capturing', captured: 0, target: 20, message: '捕获中' });
  expect(screen.getByRole('status', { name: '眨眼捕捉进度' }).textContent).toContain('0 / 20');
  api.update({ revision: 8, mode: 'reidentify', status: 'tracking', captured: 20, target: 20, message: '校正完成，正在推进', tracking: { advances: 31, phase: 'tracking', nextIn: .5, countdown: null, words: ['12345678', '87654321', '87654321', '12345678'], pair: ['1234567887654321', '8765432112345678'] } });
  expect(screen.getByRole('button', { name: '校正' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: '停止校正' })).toBeNull();
});

it('persists every original timing parameter and sends them to capture and Timeline', async () => {
  const api = setup(); render(<api.Harness overlay />); await act(async () => {});
  fireEvent.click(screen.getByRole('button', { name: '准备配置' }));
  expect(screen.getByRole('group', { name: '高级时序' }).querySelector('h3')?.textContent).toContain('Timeline 时序');
  expect(screen.getByLabelText('眨眼NPC数').closest('details')).toBeNull();
  fireEvent.click(screen.getByText('Timeline 时序'));
  expect([...screen.getByRole('group', { name: '高级时序' }).querySelectorAll('.blink-form-fields > label')].slice(-3).map(label => label.textContent?.trim())).toEqual(['宝可梦 NPC 数', '1 PK NPC 校正', '关闭菜单 +1']);
  for (const [label, value] of [['眨眼NPC数', '3'], ['眨眼时间延迟', '.8'], ['眨眼帧数延迟', '13'], ['眨眼帧数延迟2', '27'], ['Timeline NPC 数', '-1'], ['宝可梦 NPC 数', '2']]) {
    fireEvent.change(screen.getByLabelText(label), { target: { value } });
  }
  fireEvent.click(screen.getByLabelText('关闭菜单 +1'));
  // A named draft saves directly under its own name.
  fireEvent.click(screen.getByRole('button', { name: '保存预设' }));
  const timing = { npc: 3, timeDelay: .8, advanceDelay: 13, advanceDelay2: 27, timelineNpc: -1, pokemonNpc: 2, menuClose: false };
  expect(JSON.parse(localStorage.getItem('auto-poke-rng:bdsp-blink-configs')!)[0]).toMatchObject(timing);
  fireEvent.click(screen.getByRole('button', { name: '捕捉 Seed' }));
  await waitFor(() => expect(api.start).toHaveBeenCalledWith(expect.objectContaining(timing)));
  api.update({ revision: 3, mode: 'recover', status: 'tracking', captured: 40, target: 40, message: '正在推进', tracking: { advances: 25, phase: 'tracking', nextIn: .5, countdown: null, words: ['1','2','3','4'], pair: [] } });
  expect(screen.getByLabelText('当前帧数').textContent).toBe('25');
  expect((screen.getByRole('button', { name: '捕捉 Seed' }) as HTMLButtonElement).disabled).toBe(false);
  expect((screen.getByRole('button', { name: 'TID/SID 测种' }) as HTMLButtonElement).disabled).toBe(false);
  expect(screen.queryByRole('button', { name: '停止推进' })).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Timeline' }));
  expect(api.timeline).toHaveBeenCalledOnce();
  api.update({ revision: 4, mode: 'munchlax', status: 'tracking', captured: 64, target: 64, message: '正在推进' });
  expect((screen.getByRole('button', { name: 'Timeline' }) as HTMLButtonElement).disabled).toBe(true);
  expect(api.stop).not.toHaveBeenCalled();
});
it('restores capture buttons after recovery and stops old tracking before calibration', async () => {
  const api = setup(); render(<api.Harness overlay />); await act(async () => {});
  fireEvent.click(screen.getByRole('button', { name: '准备配置' }));
  fireEvent.click(screen.getByRole('button', { name: '捕捉 Seed' }));
  api.update({ revision: 3, mode: 'recover', status: 'tracking', captured: 40, target: 40, message: '正在推进',
    result: { words: ['12345678', '87654321', '87654321', '12345678'], pair: ['1234567887654321', '8765432112345678'], mode: 'recover', matchedAdvance: null, capturedAt: 1, blinks: [], intervals: [] },
    tracking: { advances: 25, phase: 'tracking', nextIn: .5, countdown: null, words: ['12345678', '87654321', '87654321', '12345678'], pair: ['1234567887654321', '8765432112345678'] } });
  await act(async () => {});
  expect(screen.queryByRole('status', { name: '眨眼捕捉进度' })).toBeNull();
  expect(screen.queryByRole('status', { name: '眨眼推进状态' })).toBeNull();
  expect(screen.getByRole('button', { name: '捕捉 Seed' })).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: '校正' }));
  await waitFor(() => expect(api.start).toHaveBeenCalledWith(expect.objectContaining({ mode: 'reidentify' })));
  expect(api.stop).toHaveBeenCalledOnce();
  expect(api.stop.mock.invocationCallOrder[0]).toBeLessThan(api.start.mock.invocationCallOrder[1]);
});
it.each(['recover', 'reidentify', 'munchlax'] as const)('keeps %s capture progressing across game switches until explicitly stopped', async mode => {
  const api = setup(); const app = render(<api.Harness overlay />);
  await act(async () => {});
  fireEvent.click(screen.getByRole('button', { name: '准备配置' }));
  const target = mode === 'munchlax' ? 64 : mode === 'reidentify' ? 7 : 40;
  const state: BlinkState = { revision: 3, runId: 'one', mode, status: 'capturing', captured: 2, target, blinks: [0,1], intervals: [3,5], message: '捕获中' };
  api.update(state);
  expect(screen.getByRole('status', { name: '眨眼捕捉进度' }).textContent).toContain(`2 / ${target}`);
  expect((screen.getByRole('button', { name: '保存预设' }) as HTMLButtonElement).disabled).toBe(true);
  app.rerender(<api.Harness enabled={false} overlay />);
  expect(api.stop).not.toHaveBeenCalled();
  api.update({ ...state, revision: 4, captured: 3 });
  expect(api.getBlink().state).toMatchObject({ runId: 'one', status: 'capturing', captured: 3 });
  app.rerender(<api.Harness overlay />);
  expect(screen.getByRole('status', { name: '眨眼捕捉进度' }).textContent).toContain(`3 / ${target}`);
  expect(api.start).not.toHaveBeenCalled();
  expect(api.stop).not.toHaveBeenCalled();
  const label = { recover: '捕捉 Seed', reidentify: '校正', munchlax: 'TID/SID 测种' }[mode];
  fireEvent.click(screen.getByRole('button', { name: `停止${label}` }));
  expect(api.stop).toHaveBeenCalledOnce();
});

it.each(['starting', 'capturing', 'solving', 'tracking', 'countdown', 'timeline'] as const)('keeps late %s updates alive after leaving BDSP', async status => {
  const api = setup(); render(<api.Harness enabled={false} />);
  await act(async () => {});
  api.update({ revision: 3, runId: 'one', status, captured: 0, target: 40, message: '运行中' });
  expect(api.getBlink().state).toMatchObject({ runId: 'one', status });
  expect(api.getBlink().busy).toBe(true);
  expect(api.stop).not.toHaveBeenCalled();
});
