import { act, createElement, type ComponentType } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import type { Backend } from '../contract/types';
import { mountSurface } from '../desktop/tests/surface';
import { DEFAULT_SAVES } from '../lib/saves';
import { HuntPage } from '../pages/Hunt';
import { TidPage } from '../pages/Tid';
import { connectBackend, getState, refreshSaves, setState } from '../store';

const initial = getState();
afterEach(() => { setState(() => initial); vi.unstubAllGlobals(); });

/** 真实页面，配置请求由测试逐次答复。 */
async function open(page: ComponentType, command: string) {
  const { root, nodes, dispatch } = mountSurface(), waiting: { resolve: (value: unknown) => void; reject: (error: unknown) => void }[] = [];
  let asked = 0;
  const request = vi.fn((name: string): Promise<unknown> => {
    if (name === command) { asked += 1; return new Promise((resolve, reject) => waiting.push({ resolve, reject })); }
    return Promise.resolve(name === 'saves.get' ? DEFAULT_SAVES : {});
  });
  // 一段话里夹着变量时，文字是单独的节点。
  const loose: Text[] = [], make = document.createTextNode;
  document.createTextNode = (text) => { const node = make(text); loose.push(node); return node; };
  const disconnect = connectBackend({ request, subscribe: () => () => {} } as unknown as Backend);
  const attached = (node: Node) => { let cur: Node | null | undefined = node; while (cur?.parentNode) cur = cur.parentNode; return cur?.parentNode !== null; };
  setState(() => ({ connected: true }));
  await act(async () => root.render(createElement(page)));
  const shown = () => [...nodes.filter(attached).map((node) => node.textContent), ...loose.filter(attached).map((node) => node.nodeValue)].filter((t): t is string => !!t);
  return {
    asked: () => asked, shown,
    role: (role: string) => nodes.filter((node) => node.getAttribute('role') === role && attached(node)).length,
    fail: (why: string) => act(async () => waiting.pop()!.reject(new Error(why))),
    press: (label: string) => act(async () => dispatch(nodes.filter((node) => node.tagName === 'BUTTON' && node.textContent === label && attached(node)).at(-1)!, 'click', { detail: 1 })),
    async close() { await act(async () => root.render(null)); disconnect(); },
  };
}

// SPEC-9C：配置读不出来时，玩家要看得到原因，也要知道先备份原文件再重新配置；读取失败不能把人困在页面上。
it.each([
  ['定点乱数', HuntPage, 'hunt.getConfig', '定点配置'],
  ['TID 乱数', TidPage, 'tid.getConfig', ' TID 配置'],
] as const)('%s：读取中与读取失败各有说明，每次重新读取只发一次请求', async (title, page, command, what) => {
  const advice = '请先备份原配置文件，再重新配置。';
  const own = `配置文件已损坏，原文件保持不变。${advice}`;
  const desk = await open(page, command);
  try {
    for (const [i, why] of ['文件被占用', own, '磁盘不可用'].entries()) {
      const at = `第 ${i + 1} 次`;
      expect(desk.asked(), at).toBe(i + 1);
      expect(desk.shown().join('\n'), at).toContain(title);
      expect([desk.role('status') > 0, desk.role('alert')], at).toEqual([true, 0]);
      expect(desk.shown().join(''), at).toContain(`正在读取${what}…`);

      await desk.fail(why);
      const said = desk.shown().join('\n');
      expect(desk.role('alert'), at).toBe(1);
      expect(said, at).toContain(what.trim());
      expect(said, at).toContain(why);
      expect(said, at).not.toContain('正在读取');
      // 原因里已经写明的办法不重复；TID 的原因由后端写明，页面不另加。
      expect(said.split('再重新配置').length - 1, at).toBe(why === own || page === HuntPage ? 1 : 0);
      await desk.press('重新读取');
    }
  } finally { await desk.close(); }
});

it('定点乱数：存档读取失败时说明的是存档，重新读取后即恢复', async () => {
  const { root, nodes, dispatch } = mountSurface();
  let broken = true, asked = 0;
  const disconnect = connectBackend({ request: (name: string) => {
    if (name === 'saves.get') { asked += 1; return broken ? Promise.reject(new Error('存档文件无法识别')) : Promise.resolve(DEFAULT_SAVES); }
    return new Promise(() => {});
  }, subscribe: () => () => {} } as unknown as Backend);
  try {
    setState(() => ({ connected: true }));
    await act(async () => { root.render(createElement(HuntPage)); await refreshSaves().catch(() => undefined); });
    const shown = () => nodes.map((node) => node.textContent).filter(Boolean).join('\n');
    expect(shown()).toContain('存档文件无法识别');
    expect(shown()).not.toContain('请先备份原配置文件');
    const before = asked;
    broken = false;
    await act(async () => dispatch(nodes.filter((node) => node.tagName === 'BUTTON' && node.textContent === '重新读取').at(-1)!, 'click', { detail: 1 }));
    expect(asked).toBe(before + 1);
    expect(getState().saves).toEqual(DEFAULT_SAVES);
    expect(getState().savesError).toBe('');
  } finally { await act(async () => root.render(null)); disconnect(); }
});
