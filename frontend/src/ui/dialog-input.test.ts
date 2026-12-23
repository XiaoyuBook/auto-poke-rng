import { act, createElement } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { mountSurface } from '../desktop/tests/surface';
import type { FrlgPlanRequest } from '../contract/types';
import { sampleFrlgOptions } from '../sample/frlg';
import { getState, setState } from '../store';
import { FrlgTargetEditor, frlgKindPatch, frlgLocationPatch, frlgTargetOptions, isWild, targetValue } from '../pages/FrlgTarget';
import { Modal, Popover } from './common';
import { CommandPalette } from './Shell';
import { SpeciesPicker } from './SpeciesPicker';

const initial = getState();
afterEach(() => { setState(() => initial); vi.unstubAllGlobals(); });

const byId = (nodes: HTMLElement[], id: string) => [...nodes].reverse().find((n) => n.getAttribute('data-testid') === id)!;
const escape = () => act(async () => { document.dispatchEvent(Object.assign(new Event('keydown', { cancelable: true }), { key: 'Escape' })); });

// 性质：任意叠放顺序下，一次 Esc 只关最上面一层。监听器的注册顺序会随重绘改变，两种先后都要成立。
it.each([1, 2, 3])('%i 层弹窗叠放时每按一次 Esc 只关最上面一层', async (depth) => {
  const s = mountSurface();
  let open = Array.from({ length: depth }, (_, i) => i);
  const render = () => act(async () => s.root.render(createElement('div', {},
    open.map((i) => createElement(Modal, { key: i, title: `${i}`, children: null, onClose: () => { open = open.filter((x) => x !== i); } })))));
  open = [0];
  for (let i = 1; i <= depth; i++) { await render(); if (i < depth) open = [...open, i]; }
  for (let left = depth - 1; left >= 0; left--) {
    await escape();
    expect(open).toEqual(Array.from({ length: left }, (_, i) => i));
    await render();
  }
  await act(async () => s.root.unmount());
});

it.each(['同时挂载', '弹窗先挂载'])('浮层盖在弹窗上时 Esc 不关弹窗（%s）', async (order) => {
  const s = mountSurface();
  const closed: string[] = [];
  const modal = createElement(Modal, { key: 'modal', title: '', children: null, onClose: () => closed.push('modal') });
  const pop = createElement(Popover, { key: 'pop', open: true, children: null, onClose: () => closed.push('pop') });
  // 浮层总是在弹窗打开之后出现；后一种情形让弹窗的监听先触发。
  const first = order === '同时挂载' ? [] : [modal];
  await act(async () => s.root.render(createElement('div', {}, first)));
  await act(async () => s.root.render(createElement('div', {}, [modal, pop])));
  await escape();
  expect(closed).toEqual(['pop']);
  await act(async () => s.root.unmount());
});

it('命令面板里的 Esc 标记为已处理，下面的弹窗不会一起关掉', async () => {
  const s = mountSurface();
  setState((v) => ({ ui: { ...v.ui, modal: 'command' } }));
  await act(async () => s.root.render(createElement(CommandPalette)));
  const input = s.nodes.find((n) => n.getAttribute('placeholder') === '跳转到…')!;
  const preventDefault = vi.fn();
  await act(async () => s.dispatch(input, 'keydown', { key: 'Escape', preventDefault }));
  expect(getState().ui.modal).toBeNull();
  expect(preventDefault).toHaveBeenCalled();
  await act(async () => s.root.unmount());
});

// 性质：没有输入搜索词时，回车不改变任何已选精灵。
it('搜索框为空时按回车保持原来的选择', async () => {
  const options = [387, 390, 491, 493].map((value) => ({ value, label: `${value}` }));
  for (const value of options.map((o) => o.value)) {
    const s = mountSurface();
    const onChange = vi.fn();
    await act(async () => s.root.render(createElement(SpeciesPicker<number>, { value, options, onChange, label: '目标', testId: 'pick' })));
    await act(async () => s.dispatch(byId(s.nodes, 'pick'), 'keydown', { key: 'Enter', preventDefault() {} }));
    expect(onChange).not.toHaveBeenCalled();
    await act(async () => s.root.unmount());
  }
});

const options = sampleFrlgOptions();
const request = {
  method: 'Static 1', category: 'Legend', location: '', pokemon: options.statics.fr.Legend[0], shiny: 'Star/Square', nature: 'Any', gender: 'Any', ability: 'Any',
  hiddenType: 'Any', ivMin: [0, 0, 0, 0, 0, 0], ivMax: [31, 31, 31, 31, 31, 31], dunsparceThreeSegment: false,
} as unknown as FrlgPlanRequest;

it('火叶切换遭遇方式或地点后，选中的精灵总在候选里，特性与三节形态恢复不限', () => {
  for (const ver of ['fr', 'lg'] as const) {
    const patches = [frlgKindPatch(options, ver, 'static'), frlgKindPatch(options, ver, 'wild'),
      ...new Set(options.wild[ver].map((row) => row.location))].map((p) => typeof p === 'string' ? { method: 'All Wild Methods', ...frlgLocationPatch(options, ver, p) } : p);
    for (const patch of patches) {
      const values = frlgTargetOptions(options, ver, isWild(patch.method), patch.location).map((o) => o.value);
      expect(values, JSON.stringify(patch)).toContain(targetValue(patch.category, patch.pokemon));
      expect(patch).toMatchObject({ ability: 'Any', dunsparceThreeSegment: false });
    }
  }
});

// 写回请求会作废已经搜好的方案，只有真正改过并确定才允许。
it.each(['直接确定', '改后取消', '改后确定'] as const)('火叶目标弹窗：%s', async (how) => {
  const s = mountSurface();
  const onChange = vi.fn();
  const other = options.statics.fr.Legend[1];
  await act(async () => s.root.render(createElement(FrlgTargetEditor, { options, request, ver: 'fr', natureZh: {}, onChange })));
  await act(async () => s.dispatch(byId(s.nodes, 'frlg-change-target'), 'click'));
  if (how !== '直接确定') {
    await act(async () => s.dispatch([...s.nodes].reverse().find((n) => n.getAttribute('data-value') === targetValue('Legend', other))!, 'click'));
  }
  expect(onChange).not.toHaveBeenCalled();
  if (how === '改后取消') await escape();
  else await act(async () => s.dispatch(byId(s.nodes, 'frlg-target-ok'), 'click'));
  if (how === '改后确定') {
    expect(onChange).toHaveBeenCalledOnce();
    expect(onChange.mock.calls[0][0]).toMatchObject({ pokemon: other, category: 'Legend', shiny: 'Star/Square' });
  } else expect(onChange).not.toHaveBeenCalled();
  await act(async () => s.root.unmount());
});
