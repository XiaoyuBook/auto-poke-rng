import { act, createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Backend, BackendEvent, ReleaseSite, UpdateCheck } from '../contract/types';
import { mountSurface } from '../desktop/tests/surface';
import { connectBackend, getState, setState, setUi, useStore } from '../store';
import { SampleBackend } from '../sample/backend';
import { TopBar, UpdateModal, UpdateResult, releaseSites } from './Shell';

const text = (result: UpdateCheck) => renderToStaticMarkup(createElement(UpdateResult, { result })).replace(/<[^>]+>/g, '');

// 与后端 `update_check` 的返回结构一致。
const RESULTS: Record<string, { result: UpdateCheck; shows: string[]; hides: string[]; sites: ReleaseSite[] }> = {
  有新版: {
    result: { current: '4.0.0', latest: '4.0.1', hasUpdate: true, notes: '- 甲', site: 'github' },
    shows: ['新版本 4.0.1', '当前版本 4.0.0', '不会自动下载或安装', '- 甲'], hides: ['已是最新', 'Gitee'], sites: ['github'],
  },
  已是最新: {
    result: { current: '4.0.1', latest: '4.0.1', hasUpdate: false, notes: '', site: 'github' },
    shows: ['已是最新版本 4.0.1'], hides: ['当前版本', '发行页', 'Gitee'], sites: [],
  },
  '还没有 Tauri 正式版': {
    result: { current: '0.1.0', hasUpdate: false, notes: '', site: 'github' },
    shows: ['已是最新版本 0.1.0'], hides: ['undefined'], sites: [],
  },
  'GitHub 不通而镜像有新版': {
    result: { current: '4.0.0', latest: '4.1.0', hasUpdate: true, notes: '', site: 'gitee' },
    shows: ['新版本 4.1.0', '结果来自 Gitee 镜像'], hides: ['已是最新'], sites: ['gitee', 'github'],
  },
  'GitHub 不通而镜像没有新版': {
    result: { current: '4.1.0', latest: '4.1.0', hasUpdate: false, notes: '', site: 'gitee' },
    shows: ['已是最新版本 4.1.0', '结果来自 Gitee 镜像'], hides: [], sites: [],
  },
  两边都不通: {
    result: { current: '4.0.0', hasUpdate: false, notes: '', error: '未能检查更新。GitHub 连接超时；Gitee 镜像无法连接。' },
    shows: ['GitHub 连接超时；Gitee 镜像无法连接'], hides: ['已是最新', '新版本'], sites: ['github', 'gitee'],
  },
  返回内容格式不对: {
    result: { current: '4.0.0', hasUpdate: false, notes: '', error: '未能检查更新。GitHub 返回的内容无法识别；Gitee 镜像返回的内容无法识别。' },
    shows: ['返回的内容无法识别'], hides: ['已是最新', '新版本'], sites: ['github', 'gitee'],
  },
};

describe('检查更新的界面结果', () => {
  it.each(Object.entries(RESULTS))('%s', (_, { result, shows, hides, sites }) => {
    const shown = text(result);
    for (const part of shows) expect(shown).toContain(part);
    for (const part of hides) expect(shown).not.toContain(part);
    expect(releaseSites(result)).toEqual(sites);
  });

  it('更新说明按纯文本显示，不解析标签', () => {
    const html = renderToStaticMarkup(createElement(UpdateResult, { result: { ...RESULTS.有新版.result, notes: '<a href="https://evil.example/">甲</a>' } }));
    expect(html).not.toContain('<a');
  });
});

describe('程序更新弹窗', () => {
  const initial = getState();
  let close = async () => {};
  afterEach(() => close());

  async function open(check: () => Promise<UpdateCheck>) {
    const surface = mountSurface();
    const request = vi.fn(async (command: string, _payload: unknown) => {
      switch (command) {
        case 'app.getUpdateSettings': return { autoCheck: true };
        case 'app.checkUpdate': return check();
        case 'app.openRelease': return { ok: true };
        default: throw new Error(`意外请求 ${command}`);
      }
    });
    const stop = connectBackend({ request, subscribe: () => () => {} } as unknown as Backend);
    await act(async () => surface.root.render(createElement(UpdateModal)));
    close = async () => {
      await act(async () => surface.root.unmount());
      stop();
      setState(() => initial);
      vi.unstubAllGlobals();
      close = async () => {};
    };
    const button = (id: string) => [...surface.nodes].reverse().find((n) => n.getAttribute('data-testid') === id && n.parentNode);
    const click = (id: string) => act(async () => surface.dispatch(button(id)!, 'click'));
    // 弹窗内容区里当前显示的提示，文字由 React 直接写在节点上。
    const shown = (role: string) => surface.nodes.filter((n) => n.parentNode && n.getAttribute('role') === role).map((n) => n.textContent);
    return { request, button, click, shown };
  }

  it('打开弹窗不联网，点检查才请求；打开发行页只传站点名', async () => {
    const { request, button, click } = await open(async () => RESULTS['GitHub 不通而镜像有新版'].result);
    expect(request.mock.calls).toEqual([['app.getUpdateSettings', {}]]);
    expect(button('release-github')).toBeUndefined();
    await click('update-check');
    await click('release-gitee');
    await click('release-github');
    expect(request.mock.calls.slice(1)).toEqual([
      ['app.checkUpdate', {}], ['app.openRelease', { site: 'gitee' }], ['app.openRelease', { site: 'github' }],
    ]);
  });

  it('检查期间说明最长等待时间，结束后撤下', async () => {
    let finish!: (result: UpdateCheck) => void;
    const { button, click, shown } = await open(() => new Promise((resolve) => { finish = resolve; }));
    await click('update-check');
    expect(shown('status')).toEqual(['正在检查版本，网络不通时最长需要约 30 秒。']);
    await act(async () => finish(RESULTS.有新版.result));
    expect(shown('status')).toEqual([]);
    expect(button('release-github')).toBeDefined();
  });

  it('重新检查失败时撤下上一次的结果并显示原因', async () => {
    let fail = false;
    const { button, click, shown } = await open(async () => {
      if (fail) throw new Error('程序正在关闭，不再接受新的操作。');
      return RESULTS.有新版.result;
    });
    await click('update-check');
    expect(button('release-github')).toBeDefined();
    fail = true;
    await click('update-check');
    expect(button('release-github')).toBeUndefined();
    expect(shown('alert')).toEqual(['程序正在关闭，不再接受新的操作。']);
  });
});

describe('启动时自动检查的提示', () => {
  const initial = getState();
  let close = async () => {};
  afterEach(() => close());

  /** 顶栏和更新弹窗（可选）挂在同一个后端上，返回用例发事件和查看界面的入口。 */
  async function mount(check: () => Promise<UpdateCheck> = async () => { throw new Error('意外的检查'); }) {
    const surface = mountSurface();
    let emit!: (event: BackendEvent) => void;
    const request = vi.fn(async (command: string, _payload: unknown) => {
      switch (command) {
        case 'app.getUpdateSettings': return { autoCheck: true };
        case 'app.checkUpdate': return check();
        default: throw new Error(`意外请求 ${command}`);
      }
    });
    const stop = connectBackend({ request, subscribe: (l: typeof emit) => { emit = l; return () => {}; } } as unknown as Backend);
    const View = () => {
      const modal = useStore((s) => s.ui.modal);
      return createElement('div', null, createElement(TopBar, { onPreview() {}, monitorOpen: true, onToggleMonitor() {} }), modal === 'update' && createElement(UpdateModal));
    };
    const render = (key: string) => act(async () => surface.root.render(createElement(View, { key })));
    await render('首次');
    close = async () => {
      await act(async () => surface.root.unmount());
      stop();
      setState(() => initial);
      vi.unstubAllGlobals();
      close = async () => {};
    };
    const attached = (n: Node | null): boolean => !!n && (n === surface.container || attached(n.parentNode));
    const byId = (id: string) => surface.nodes.find((n) => n.getAttribute('data-testid') === id && attached(n));
    return {
      request, render, byId,
      send: (event: BackendEvent) => act(async () => emit(event)),
      openModal: () => act(async () => setUi({ modal: 'update' })),
      click: (id: string) => act(async () => surface.dispatch(byId(id)!, 'click')),
      toasts: () => getState().toasts.map((t) => t.text),
    };
  }
  const event = (announce: boolean, result = RESULTS.有新版.result): BackendEvent => ({ type: 'app.updateAvailable', result, announce });

  it('有新版时显示标记和一条提示，不打开弹窗；重新挂载不重复提示', async () => {
    const ui = await mount();
    expect(ui.byId('update-dot')).toBeUndefined();
    await ui.send(event(true));
    expect(ui.byId('update-dot')?.getAttribute('aria-label')).toBe('有新版本 4.0.1');
    expect(ui.toasts()).toEqual([expect.stringContaining('发现新版本 4.0.1')]);
    expect(getState().toasts[0].passive).toBe(true);
    expect(getState().ui).toMatchObject({ modal: null, popover: null });
    await ui.render('重新挂载');
    expect(ui.byId('update-dot')).toBeDefined();
    expect(ui.toasts()).toHaveLength(1);
    expect(ui.request).not.toHaveBeenCalled();
  });

  it('点开弹窗直接显示这次的结果，不用再检查', async () => {
    const ui = await mount();
    await ui.send(event(true));
    await ui.openModal();
    expect(ui.byId('release-github')).toBeDefined();
    expect(ui.request.mock.calls).toEqual([['app.getUpdateSettings', {}]]);
  });

  it('窗口重载后快照只恢复标记，不再提示', async () => {
    const ui = await mount();
    await ui.send(event(false));
    expect(ui.byId('update-dot')).toBeDefined();
    expect(ui.toasts()).toEqual([]);
  });

  it('没有收到事件时没有标记和提示，弹窗也没有结果', async () => {
    // 没有新版、失败和超时时宿主都不发事件。
    const ui = await mount();
    await ui.send({ type: 'hello', sample: false, version: '4.0.0' });
    await ui.openModal();
    expect(ui.byId('update-dot')).toBeUndefined();
    expect(ui.byId('release-github')).toBeUndefined();
    expect(ui.toasts()).toEqual([]);
  });

  it('等结果时弹窗已打开：结果直接出现，不再叠一条提示', async () => {
    let finish!: (result: UpdateCheck) => void;
    const ui = await mount(() => new Promise((resolve) => { finish = resolve; }));
    await ui.openModal();
    await ui.click('update-check');
    // 宿主让两次检查共用一次结果，事件与应答先后到达。
    await ui.send(event(true));
    expect(ui.byId('release-github')).toBeUndefined();
    await act(async () => finish(RESULTS.有新版.result));
    expect(ui.byId('release-github')).toBeDefined();
    expect(ui.byId('update-dot')).toBeDefined();
    expect(ui.toasts()).toEqual([]);
  });

  it.each<[string, Partial<UpdateCheck>, string | undefined]>([
    ['没有新版', { latest: '4.0.0', hasUpdate: false, site: 'github' }, undefined],
    ['查不到', { hasUpdate: false, error: '未能检查更新。' }, '有新版本 4.0.1'],
    ['又有更新的版本', { latest: '4.1.0', hasUpdate: true, site: 'github' }, '有新版本 4.1.0'],
  ])('手动检查「%s」后同步标记', async (_, result, label) => {
    const ui = await mount(async () => ({ current: '4.0.0', hasUpdate: false, notes: '', ...result }));
    await ui.send(event(false));
    await ui.openModal();
    await ui.click('update-check');
    expect(ui.byId('update-dot')?.getAttribute('aria-label')).toBe(label);
  });
});

describe('网页样例的自动检查', () => {
  afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

  /** 打开一次页面并报告两次可用，返回样例发出的更新事件。`during` 在首次报告前执行。 */
  async function visit(during?: (backend: SampleBackend) => Promise<unknown>) {
    const backend = new SampleBackend();
    const events: BackendEvent[] = [];
    backend.subscribe((e) => { if (e.type === 'app.updateAvailable') events.push(e); });
    const settle = async <T,>(work: Promise<T>) => { await vi.runAllTimersAsync(); return work; };
    if (during) await settle(during(backend));
    for (let i = 0; i < 2; i++) await settle(backend.request('app.rendererReady', { version: '4.0.0-ui-preview' }));
    const manual = await settle(backend.request('app.checkUpdate', {}));
    backend.dispose();
    return { events, manual };
  }

  it('与桌面版一致：每次启动一次，取启动时的开关，不访问外网', async () => {
    vi.useFakeTimers();
    const saved = new Map<string, string>();
    vi.stubGlobal('localStorage', { getItem: (k: string) => saved.get(k) ?? null, setItem: (k: string, v: string) => { saved.set(k, v); } });
    const fetch = vi.fn(async (url: unknown) => { throw new Error(`样例请求了 ${String(url)}`); });
    vi.stubGlobal('fetch', fetch);
    // 样例的画面匹配器会加载本地图片，用例不需要它。
    vi.stubGlobal('Image', class {});
    const off = (b: SampleBackend) => b.request('app.saveUpdateSettings', { autoCheck: false });
    const on = (b: SampleBackend) => b.request('app.saveUpdateSettings', { autoCheck: true });
    const first = await visit(off);
    expect(first.events).toEqual([{ type: 'app.updateAvailable', result: first.manual, announce: true }]);
    expect((await visit(on)).events).toEqual([]);
    expect((await visit()).events).toHaveLength(1);
    expect(fetch.mock.calls.filter(([url]) => /^https?:/.test(String(url)))).toEqual([]);
  });
});
