// Against the Vite development preview: node frontend/scripts/verify-device-tools.mjs http://127.0.0.1:5185/
import assert from 'node:assert/strict';
import { chromium } from 'playwright-core';

const origin = process.argv[2] ?? 'http://127.0.0.1:5173/';
const executablePath = process.env.EDGE ?? 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const browser = await chromium.launch({ executablePath });
try {
  for (const viewport of [{ width: 1_150, height: 900 }, { width: 854, height: 480 }]) {
    const context = await browser.newContext({ viewport });
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await page.goto(`${origin}?page=capture`);
    const edit = page.getByTestId('capture-config-edit');
    await edit.click();
    await page.getByTestId('zoom-sel').click();
    await page.getByTestId('seed-test').click();
    await page.getByTestId('seed-test-result').waitFor();
    assert.equal(await page.evaluate(() => window.__store.getState().acceptedCapture), null);
    await page.getByTestId('seed-cancel').click();
    await page.getByRole('tab', { name: 'TID 测种', exact: true }).click();
    await page.getByTestId('capture-seed').click();
    const live = page.getByTestId('capture-live-values');
    await live.waitFor();
    // SPEC-14/25：预览只回放事件，首拍必须从 64 眨交接的 Adv 0 推进，不能改写测种锚点。
    const accepted = await page.evaluate(() => {
      const backend = window.__backend;
      const request = backend.request.bind(backend);
      window.liveCommands = [];
      backend.request = (cmd, payload) => {
        if (cmd.startsWith('capture.live')) window.liveCommands.push(cmd);
        return request(cmd, payload);
      };
      const anchor = window.__store.getState().acceptedCapture;
      backend.emit({ type: 'capture.live', ...anchor, active: true, adv: anchor.adv + 1 });
      return anchor;
    });
    assert.deepEqual([accepted.mode, accepted.adv], ['tid', 0]);
    await page.getByTestId('capture-stage').getByTestId('count').filter({ hasText: /^1/ }).waitFor();
    assert.equal(await page.evaluate(() => window.__store.getState().captureLive.adv), 1);
    await page.getByRole('button', { name: '停止推进' }).click();
    await page.waitForFunction(() => window.__store.getState().captureLive.active === false);
    await page.getByRole('button', { name: '恢复推进' }).click();
    await page.waitForFunction(() => window.__store.getState().captureLive.active === true);
    assert.deepEqual(await page.evaluate(() => window.liveCommands), ['capture.liveStop', 'capture.liveStart']);
    assert.deepEqual(await page.evaluate(() => window.__store.getState().acceptedCapture), accepted);
    await page.getByRole('button', { name: '打开 ID 表' }).click();
    await page.getByTestId('tid-id-table').waitFor();
    await page.getByText(/^Adv 0 测于 \d{4}\./).waitFor();
    await page.goto(`${origin}?page=ocr`);
    // SPEC-27：默认框不能参与批量识别。真实移动并保存两框，其余六框应跳过。
    const all = page.getByRole('button', { name: '测试全部' }), list = page.getByRole('list', { name: '识别区域' });
    await page.getByRole('button', { name: '重置性格' }).waitFor();
    assert.equal(await all.isDisabled(), true);
    for (const name of ['性格', '速度']) {
      await list.getByRole('button', { name }).click();
      await page.getByLabel('OCR 框选画面').press('ArrowRight');
      await page.getByRole('button', { name: `重置${name}`, disabled: false }).waitFor();
    }
    await all.click();
    await list.getByText('「固执」', { exact: true }).waitFor();
    await list.getByText('「146」', { exact: true }).waitFor();
    assert.equal(await list.getByText(/^「.*」$/).count(), 2);
    // SPEC-24/26：自动 TID 的 OCR 已退役。校准仍支持取消，下一次可以重新发起。
    assert.equal(await page.getByRole('tab', { name: 'TID', exact: true }).count(), 0);
    await page.getByRole('tab', { name: '判闪计时' }).click();
    const calibrate = page.getByRole('button', { name: '校准闪光间隔' });
    const reading = page.locator('[data-tour=ocr-calibration]').filter({ hasText: '实测闪光间隔 1.200 秒' }).filter({ hasText: '建议判闪阈值 1.440 秒' });
    await calibrate.click();
    await reading.waitFor();
    await page.evaluate(() => {
      const backend = window.__backend;
      const request = backend.request.bind(backend);
      let cancel;
      backend.request = async (cmd, payload) => {
        if (cmd === 'ocr.calibrateShiny' && !cancel) return new Promise((_, reject) => { cancel = reject; });
        const response = await request(cmd, payload);
        if (cmd === 'ocr.cancel') cancel(new Error('识别已取消。'));
        return response;
      };
    });
    await calibrate.click();
    await page.getByRole('button', { name: '取消识别' }).click();
    await page.getByRole('alert').filter({ hasText: '识别已取消。' }).waitFor();
    assert.equal(await reading.isVisible(), false);
    await calibrate.click();
    await reading.waitFor();
    assert.equal(await page.getByRole('alert').count(), 0);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
    assert.deepEqual(errors, []);
    await context.close();
    console.log(`PASS ${viewport.width}×${viewport.height} 测种配置试测、实时推进、TID 测种与 OCR`);
  }

  const page = await browser.newPage();
  await page.goto(`${origin}?page=script`);
  const editor = page.getByTestId('script-editor');
  await editor.fill('# TesserDetect\nWAIT 4000\nPRINT finished');
  await page.getByTestId('script-run').click();
  await page.getByRole('button', { name: '暂停', exact: true }).click();
  await page.getByRole('button', { name: '继续运行' }).waitFor();
  await editor.fill('# TesserDetect\nWAIT 4000\nPRINT edited');
  await page.getByRole('button', { name: '继续运行' }).click();
  await page.getByRole('button', { name: '停止', exact: true }).click();
  await page.getByRole('button', { name: '帮助、日志与更新' }).click();
  await page.getByRole('button', { name: '检查更新…' }).click();
  await page.getByLabel('启动时自动检查更新').uncheck();
  await page.getByRole('button', { name: '检查更新', exact: true }).click();
  // 有新版时只能打开发行页，请求里只有站点名。
  await page.getByRole('heading', { name: '新版本 4.0.1' }).waitFor();
  await page.evaluate(() => {
    const backend = window.__backend;
    const request = backend.request.bind(backend);
    window.updateRequests = [];
    backend.request = (cmd, payload) => {
      if (cmd.startsWith('app.')) window.updateRequests.push([cmd, payload]);
      if (cmd !== 'app.checkUpdate' || !window.updateReply) return request(cmd, payload);
      return Promise.resolve(window.updateReply);
    };
  });
  const dialog = page.getByRole('dialog').filter({ hasText: '程序更新' });
  const openGitHub = dialog.getByRole('button', { name: 'GitHub 发行页' }), openGitee = dialog.getByRole('button', { name: 'Gitee 发行页' });
  await openGitHub.click();
  assert.equal(await openGitee.count(), 0);
  assert.equal(await dialog.getByRole('button', { name: /下载|安装/ }).count(), 0);
  // 其余三种结果：已是最新、GitHub 不通而镜像可用、两边都不通。
  const checkWith = async (reply, text) => {
    await page.evaluate((value) => { window.updateReply = value; }, reply);
    await dialog.getByRole('button', { name: '检查更新', exact: true }).click();
    await dialog.getByText(text).waitFor();
    return [await openGitHub.count(), await openGitee.count()];
  };
  const current = '4.0.0';
  assert.deepEqual(await checkWith({ current, latest: current, hasUpdate: false, notes: '', site: 'github' }, '已是最新版本'), [0, 0]);
  assert.deepEqual(await checkWith({ current, latest: '4.1.0', hasUpdate: true, notes: '', site: 'gitee' }, '以上结果来自 Gitee 镜像'), [1, 1]);
  await openGitee.click();
  assert.deepEqual(await checkWith({ current, hasUpdate: false, notes: '', error: '未能检查更新。样例。' }, '未能检查更新。样例。'), [1, 1]);
  assert.equal(await dialog.getByText('已是最新版本').count(), 0);
  const opened = await page.evaluate(() => window.updateRequests.filter(([cmd]) => cmd === 'app.openRelease'));
  assert.deepEqual(opened, [['app.openRelease', { site: 'github' }], ['app.openRelease', { site: 'gitee' }]]);
  console.log('PASS 脚本暂停、修改与继续，更新偏好、四种检查结果与打开发行页');

  // 启动时的自动检查：独立的浏览器上下文从默认打开的开关开始，每次刷新相当于重新启动。
  const context = await browser.newContext();
  const start = await context.newPage();
  const external = [];
  start.on('request', (request) => { if (/^https?:/.test(request.url()) && new URL(request.url()).origin !== new URL(origin).origin) external.push(request.url()); });
  const dot = start.getByTestId('update-dot'), hint = start.getByText('发现新版本 4.0.1');
  await start.goto(origin);
  await hint.waitFor();
  await dot.waitFor();
  assert.equal(await start.getByRole('dialog').count(), 0);
  // 提示不挡点击：它中心点下的元素不是提示本身。
  assert.equal(await hint.evaluate((el) => { const box = el.getBoundingClientRect(); return el.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2)); }), false);
  assert.equal(await start.evaluate(() => document.activeElement === document.body), true);
  await start.getByRole('button', { name: '帮助、日志与更新' }).click();
  await start.getByRole('button', { name: '检查更新… 新版本 4.0.1' }).click();
  // 弹窗已带着这次的结果，不用再点一次检查。
  await start.getByRole('heading', { name: '新版本 4.0.1' }).waitFor();
  await start.getByLabel('启动时自动检查更新').uncheck();
  await start.reload();
  await start.waitForFunction(() => window.__store?.getState().preferences && window.__store.getState().connected);
  // 等样例处理完首次可用报告之后排队的事件，再确认没有任何提示。
  await start.evaluate(async () => { await window.__backend.request('app.rendererReady', { version: '' }); await new Promise((done) => setTimeout(done, 0)); });
  assert.deepEqual([await dot.count(), await hint.count()], [0, 0]);
  assert.deepEqual(external, []);
  await context.close();
  console.log('PASS 启动时自动检查：提示不打断操作，弹窗带着结果，关闭后不再提示，全程不访问外网');
} finally {
  await browser.close();
}
