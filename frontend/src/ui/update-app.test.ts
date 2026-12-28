import { act, createElement, StrictMode } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import type { BackendEvent } from '../contract/types';
import { mountSurface } from '../desktop/tests/surface';
import { getState, setState } from '../store';

const host = vi.hoisted(() => ({ emit: undefined as ((event: BackendEvent) => void) | undefined, ready: [] as unknown[] }));

vi.mock('../desktop/backend', () => ({
  isTauri: true,
  createDesktopBackend: () => ({
    subscribe: (listener: (event: BackendEvent) => void) => {
      host.emit = listener;
      return () => { host.emit = undefined; };
    },
    request: async (command: string, payload: unknown) => {
      switch (command) {
        case 'app.rendererReady': host.ready.push(payload); return;
        case 'prefs.get': case 'capture.state': return {};
        case 'window.state': return { maximized: false };
        case 'controller.getKeyboard': return { enabled: false, available: false };
        case 'preview.prefs.get': return { alwaysOnTop: false, showOverlay: false };
        default: throw new Error(`用例不提供 ${command}`);
      }
    },
  }),
}));

describe('整个窗口里的自动检查', () => {
  const initial = getState();
  let close = async () => {};
  afterEach(() => close());

  async function open(hash = '') {
    host.ready.length = 0;
    const surface = mountSurface(hash);
    vi.stubGlobal('fetch', () => new Promise(() => {}));
    await act(async () => surface.root.render(createElement(StrictMode, null, createElement(App))));
    close = async () => {
      await act(async () => surface.root.unmount());
      setState(() => initial);
      vi.unstubAllGlobals();
      close = async () => {};
    };
    const attached = (n: Node | null): boolean => !!n && (n === surface.container || attached(n.parentNode));
    return {
      send: (event: BackendEvent) => act(async () => host.emit!(event)),
      find: (match: (n: HTMLElement) => boolean) => surface.nodes.filter((n) => attached(n) && match(n)),
      click: (n: HTMLElement) => act(async () => surface.dispatch(n, 'click')),
    };
  }
  const hello: BackendEvent = { type: 'hello', sample: false, version: '0.0.1' };

  it('主窗连上宿主后报告一次可用，宿主据此开始自动检查', async () => {
    const page = await open();
    expect(host.ready).toEqual([]);
    await page.send(hello);
    await page.send(hello);
    expect(host.ready).toEqual([{ version: '0.0.1' }]);
  });

  it('独立预览不报告可用', async () => {
    const page = await open('#/preview');
    await page.send(hello);
    expect(host.ready).toEqual([]);
  });

  it('提示不接收鼠标，菜单里写出新版本号', async () => {
    const page = await open();
    await page.send(hello);
    await page.send({ type: 'app.updateAvailable', result: { current: '0.0.1', latest: '0.0.2', hasUpdate: true, notes: '', site: 'github' }, announce: true });
    const toasts = page.find((n) => /^toast /.test(n.getAttribute('class') ?? ''));
    expect(toasts.map((n) => n.getAttribute('class'))).toEqual(['toast info passive']);
    await page.click(page.find((n) => n.getAttribute('aria-label') === '帮助、日志与更新')[0]);
    expect(page.find((n) => n.tagName === 'SMALL').map((n) => n.textContent)).toContain('新版本 0.0.2');
  });
});
