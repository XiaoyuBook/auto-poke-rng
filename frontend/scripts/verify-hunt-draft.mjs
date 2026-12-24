// 启动开发预览后运行 node frontend/scripts/verify-hunt-draft.mjs [预览地址]，只修改当前标签页的样例。
import assert from 'node:assert/strict';
import { chromium } from 'playwright-core';

const base = process.argv[2] ?? 'http://127.0.0.1:5173/';
const browser = await chromium.launch(process.env.EDGE ? { executablePath: process.env.EDGE } : { channel: 'msedge' });
try {
  const page = await browser.newPage({ viewport: { width: 1150, height: 900 } });
  page.setDefaultTimeout(10000);
  const nav = (id) => page.locator(`[data-nav=${id}]`).click();
  const button = (name) => page.getByRole('button', { name, exact: true });
  // 每一项都在自己的台面上改。切页回来舞台会回到精灵，读数前先把那一项请上台。
  const show = async (topic) => {
    const item = page.locator(`[data-testid=stage-list] [data-topic=${topic}]`);
    if (await item.getAttribute('aria-expanded') !== 'true') await item.click();
    await page.getByTestId(`stage-${topic}`).waitFor();
  };
  const threshold = page.getByTestId('shiny-num');
  const setThreshold = async (seconds) => { await show('timing'); await threshold.fill(String(seconds)); await threshold.press('Enter'); };
  const readThreshold = async () => { await show('timing'); return threshold.inputValue(); };
  const readRange = async () => { await show('more'); return page.locator('#hunt-search-range').inputValue(); };
  // 有改动时才有「保存」和「放弃」。
  const dirty = page.getByTestId('save-config');
  const delay = async (frames) => {
    await show('timing');
    await page.getByTestId('delay-btn').click();
    await page.locator('#hunt-base-delay').fill(String(frames));
    await button('确定').click();
  };
  const back = async () => {
    const count = await page.evaluate(() => window.checks.length);
    await nav('hunt');
    await page.waitForFunction((n) => window.checks.length > n && document.querySelector('[data-testid=start]')?.disabled === false, count);
    return page.evaluate(() => window.checks.at(-1));
  };
  const calibrate = async () => {
    await nav('ocr');
    await page.getByRole('tab', { name: '判闪计时' }).click();
    await button('校准闪光间隔').click();
    await button('应用建议阈值').click();
    await button('应用建议阈值').waitFor({ state: 'hidden' });
  };
  await page.goto(`${base}?scene=setup&page=static`);
  await page.waitForFunction(() => window.__store?.getState().connected);
  await page.evaluate(async () => {
    const backend = window.__backend;
    backend.hunt.scripts = { ...backend.hunt.scripts, shiny: '达克莱伊.txt', reverse: null };
    await backend.request('scripts.save', { path: 'reverse.txt', text: 'WAIT 100' });
    window.checks = [];
    const request = backend.request.bind(backend);
    backend.request = async (command, payload) => {
      const result = await request(command, payload);
      if (command !== 'hunt.preflight') return result;
      window.checks.push(structuredClone(payload));
      // SPEC-27：开发样例默认所有框都有效，按生产回执模拟首次缺少性格框，直至画布实际保存该区域。
      const missing = backend.ocrRegions.find((region) => region.id === 'nature').isDefault;
      if (payload.config.scripts.reverse && missing) {
        result.items = [...result.items.filter((item) => item.id !== 'reverseOcr'), { id: 'reverseOcr', group: 'ocr',
          label: '反查 OCR 区域', required: true, status: 'missing', detail: '请保存性格框', fix: { kind: 'openOcr', region: 'nature' } }];
      }
      return result;
    };
  });

  const setRange = async (value) => {
    await show('more');
    await page.locator('#hunt-search-range').fill(value);
    await page.locator('#hunt-search-range').press('Tab');
  };
  // SPEC-9C/27：真切页会卸载定点组件。透过预检请求与表单两侧验证，防止只还原文字或偷写配置。
  await nav('hunt');
  await setThreshold(7.5);
  await setRange('789000');
  await delay(71);
  await show('scripts');
  await page.locator('[data-slot=reverse]').click();
  await page.locator('.hs-file').filter({ hasText: /^reverse/ }).click();
  await page.getByTestId('launch-check').hover();
  await page.locator('[data-fix=reverseOcr]').click();
  const stage = page.getByLabel('OCR 框选画面');
  await page.getByRole('button', { name: '重置性格', exact: true }).waitFor();
  await stage.press('ArrowRight');
  await page.waitForFunction(() => !window.__backend.ocrRegions.find((region) => region.id === 'nature').isDefault);
  for (const from of ['ocr', 'static']) {
    if (from === 'static') await nav(from);
    const { config, delayUpdates } = await back();
    assert.equal(await readThreshold(), '7.50');
    assert.equal(await readRange(), '789000');
    await show('scripts');
    assert.match(await page.locator('[data-slot=reverse]').innerText(), /反查\s+reverse$/);
    assert.equal(await dirty.count(), 1);
    assert.equal(config.shinyThresholdSec, 7.5);
    assert.equal(config.scripts.reverse, 'reverse.txt');
    assert.deepEqual(delayUpdates.map(({ species, delay }) => [species, delay.base]), [[493, 71]]);
    assert.equal(await page.evaluate(() => window.__backend.hunt.scripts.reverse), null);
  }
  await dirty.click();
  await dirty.waitFor({ state: 'detached' });
  assert.equal(await page.evaluate(() => window.__backend.hunt.shinyThresholdSec), 7.5);

  // SPEC-26/9C：应用新校准及更新同物种策略后，保留未冲突的搜索上限草稿；取消只能回到最新保存值。
  await setThreshold(8.5);
  await setRange('987000');
  await delay(72);
  await calibrate();
  await page.evaluate(() => window.__backend.request('hunt.saveConfig', { delayUpdate: {
    species: 493, starter: false, delay: { ...window.__backend.hunt.delay, base: 74, nextEstimate: 74 },
  } }));
  const after = await back();
  assert.equal(await readThreshold(), '1.44');
  assert.equal(after.config.range, 987000);
  assert.deepEqual(after.delayUpdates, []);
  assert.equal(after.config.delaysBySpecies[493].base, 74);
  await button('放弃').click();
  await nav('static');
  const restored = await back();
  assert.equal(await dirty.count(), 0);
  assert.equal(restored.config.range, 789000);
  assert.equal(restored.config.shinyThresholdSec, 1.44);
  assert.equal(restored.config.delaysBySpecies[493].base, 74);
  // SPEC-26：重新应用 1.44 秒即使没有改变磁盘数值，也明确取代了较早的阈值草稿。
  await setThreshold(9.5);
  await calibrate();
  assert.equal((await back()).config.shinyThresholdSec, 1.44);
  assert.equal(await dirty.count(), 0);
  // SPEC-03/05/10：按实际焦点顺序修改原版允许的 0、11、6，取消不动草稿，确认后保存并重开。
  const openCorrection = async () => {
    await show('more');
    await page.getByRole('button', { name: /^上限 / }).click();
  };
  const dialog = page.getByRole('dialog').filter({ hasText: '校正与补救' });
  const fields = dialog.locator('input');
  for (const action of ['取消', '确定']) {
    await openCorrection();
    await dialog.getByRole('tab', { name: '重测 Seed，留在本轮' }).click();
    for (const [i, value] of ['0', '11', '6'].entries()) await fields.nth(i).fill(value);
    await dialog.getByRole('button', { name: action, exact: true }).click();
    assert.equal(await dirty.count(), action === '取消' ? 0 : 1);
  }
  await dirty.click();
  await dirty.waitFor({ state: 'detached' });
  await nav('static');
  assert.deepEqual((await back()).config.correction, { maxAdv: 0, attempts: 11, onFail: 'reseed', reseedAttempts: 6 });
  await openCorrection();
  for (const [i, value] of ['0', '11', '6'].entries()) assert.equal(await fields.nth(i).inputValue(), value);
  await dialog.getByRole('button', { name: '取消', exact: true }).click();
  console.log('PASS 定点草稿切页、OCR 框选与校准、保存、放弃、Delay 冲突、校正与补救及重预检');
} finally {
  await browser.close();
}
