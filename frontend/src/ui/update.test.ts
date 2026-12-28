import { act, createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Backend, ReleaseSite, UpdateCheck } from '../contract/types';
import { mountSurface } from '../desktop/tests/surface';
import { connectBackend, getState, setState } from '../store';
import { UpdateModal, UpdateResult, releaseSites } from './Shell';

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
    result: { current: '0.0.1', hasUpdate: false, notes: '', site: 'github' },
    shows: ['已是最新版本 0.0.1'], hides: ['undefined'], sites: [],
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
