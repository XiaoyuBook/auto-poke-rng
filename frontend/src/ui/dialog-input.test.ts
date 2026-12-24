import { act, createElement } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { mountSurface } from '../desktop/tests/surface';
import type { FrlgPlanRequest } from '../contract/types';
import { sampleFrlgOptions } from '../sample/frlg';
import { getState, setState } from '../store';
import { FrlgTargetPanel, frlgKindPatch, frlgLocationPatch, frlgTargetOptions, isWild, targetValue } from '../pages/FrlgTarget';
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

/** 可重放的伪随机数。 */
function random(seed: number) {
  let s = seed;
  return (n: number) => { s = (Math.imul(s, 1103515245) + 12345) >>> 0; return Math.floor((s / 2 ** 32) * n); };
}
const mounted = (node: HTMLElement) => { let cur: ParentNode | null | undefined = node; while (cur?.parentNode) cur = cur.parentNode; return cur?.parentNode !== null; };

// 性质：写回请求会作废已经搜好的方案。所以点到原来的选项不回报，真正改动时只回报变了的那几项，照着写回后界面与请求一致。
it('火叶目标面板：任意点选下，只在真正改动时回报，且只回报变了的字段', async () => {
  let reported = 0, kept = 0;
  for (let seed = 1; seed <= 12; seed++) {
    const pick = random(seed), s = mountSurface(), ver = seed % 2 ? 'fr' as const : 'lg' as const;
    let value = request, at: 'species' | 'conds' = 'species';
    const patches: Partial<FrlgPlanRequest>[] = [];
    const render = () => act(async () => s.root.render(createElement(FrlgTargetPanel, {
      at, setAt: (next) => { at = next; }, value, options, ver, natureZh: {}, onChange: (patch) => patches.push(patch),
    })));
    await render();
    for (let step = 0; step < 40; step++) {
      const buttons = s.nodes.filter((n) => n.tagName === 'BUTTON' && mounted(n)), target = buttons[pick(buttons.length)];
      // 选中的精灵、方式和条件值再点一次不算改动；条件名是开关，点了就是打开或关掉。
      const chosen = !target.getAttribute('data-filter') && [target.getAttribute('aria-checked'), target.getAttribute('aria-pressed')].includes('true');
      await act(async () => s.dispatch(target, 'click'));
      expect(patches.length, `seed=${seed} step=${step}`).toBeLessThanOrEqual(1);
      const patch = patches.pop();
      if (chosen) { expect(patch, `seed=${seed} step=${step}`).toBeUndefined(); kept++; }
      if (patch) {
        reported++;
        expect(Object.keys(patch).length).toBeGreaterThan(0);
        for (const [key, next] of Object.entries(patch)) expect(next, `seed=${seed} step=${step} ${key}`).not.toEqual(value[key as keyof FrlgPlanRequest]);
        value = { ...value, ...patch };
      }
      await render();
      // 选中的精灵始终在候选里，换方式或地点后也不会指向不存在的目标。
      expect(frlgTargetOptions(options, ver, isWild(value.method), value.location).map((o) => o.value)).toContain(targetValue(value.category, value.pokemon));
    }
    await act(async () => s.root.unmount());
  }
  // 两种情况都确实发生过。
  expect(Math.min(reported, kept)).toBeGreaterThan(10);
});
