// 用 Playwright 操作配置和运行页。先启动 npm.cmd --prefix frontend run dev。
import assert from 'node:assert/strict';
import { chromium } from 'playwright-core';

const browser = await chromium.launch(process.env.EDGE ? { executablePath: process.env.EDGE } : { channel: 'msedge' });
const base = process.argv[2] ?? 'http://127.0.0.1:5173/';
const open = async () => {
  const page = await browser.newPage({ viewport: { width: 1150, height: 900 } });
  await page.goto(`${base}?scene=setup&page=hunt`);
  await page.getByTestId('target-name').waitFor();
  return page;
};
const button = (page, name) => page.getByRole('button', { name, exact: true });
const saveButton = (page) => page.getByTestId('save-config');
const toggle = (page) => page.getByTestId('starter-toggle').getByRole('checkbox');
const dialog = (page) => page.getByRole('dialog').filter({ visible: true });
const value = (page, id) => page.locator(id).inputValue();
const threshold = (page) => page.getByTestId('shiny-num');
const show = async (page, topic) => {
  const item = page.locator(`[data-testid=stage-list] [data-topic=${topic}]`);
  if (await item.getAttribute('aria-expanded') !== 'true') await item.click();
  await page.getByTestId(`stage-${topic}`).waitFor();
};
const setNeed = async (page, seconds) => {
  await show(page, 'timing');
  await threshold(page).fill(String(seconds));
  await threshold(page).press('Enter');
};
const need = async (page, seconds) => {
  await show(page, 'timing');
  await page.waitForFunction((text) => document.querySelector('[data-testid=shiny-num]').value === text, seconds.toFixed(2));
};
/** 有改动时才有「保存」，存好以后它自己消失。 */
const save = async (page) => {
  await saveButton(page).click();
  await saveButton(page).waitFor({ state: 'detached' });
};
const species = async (page, id) => {
  await page.getByTestId('change-target').click();
  await page.getByTestId('species-search').fill(String(id));
  await page.getByTestId('species-search').press('Enter');
  await page.getByTestId('stage-done').click();
};
const openDelay = async (page, frames) => {
  await show(page, 'timing');
  await page.waitForFunction((text) => document.querySelector('[data-testid=delay-num]').value === text, String(frames));
  await page.getByTestId('delay-btn').click();
  assert.equal(await value(page, '#hunt-base-delay'), String(frames));
};
const resetPage = async (page) => {
  await page.locator('[data-nav=static]').click();
  await page.locator('[data-nav=hunt]').click();
  await page.getByTestId('target-name').waitFor();
};

try {
  const page = await open();
  await species(page, 387);
  await toggle(page).check();
  await openDelay(page, 66);
  await page.locator('#hunt-base-delay').fill('74');
  await button(dialog(page), '确定').click();
  await save(page);
  await species(page, 390);
  await openDelay(page, 66);
  await button(dialog(page), '取消').click();
  await save(page);
  await resetPage(page);
  await openDelay(page, 66);
  await button(dialog(page), '取消').click();
  await species(page, 387);
  await openDelay(page, 74);
  await button(dialog(page), '取消').click();
  await page.close();

  const initialized = await open();
  await species(initialized, 387);
  await toggle(initialized).check();
  await save(initialized);
  await initialized.evaluate(() => {
    window.__backend.delaySamples.push({ species: 387, starter: true, round: Date.now(), value: 65 });
  });
  await toggle(initialized).uncheck();
  await save(initialized);
  await toggle(initialized).check();
  await openDelay(initialized, 66);
  await dialog(initialized).getByRole('cell', { name: '65', exact: true }).waitFor();
  await initialized.close();

  const run = await open();
  await run.evaluate(() => {
    const backend = window.__backend;
    // SPEC-9C：当前配置分别保存普通和托管阈值，不能指望退役的单阈值迁移替测试补字段。
    backend.hunt = { ...backend.hunt, target: { ...backend.hunt.target, species: 387 }, starterAuto: true,
      start: 'capture', loop: { kind: 'count', count: 2 }, shinyThresholdSec: 4, starterShinyThresholdSec: 6.5 };
  });
  await resetPage(run);
  await need(run, 6.5);
  await toggle(run).uncheck();
  await need(run, 4);
  await setNeed(run, 0);
  await toggle(run).check();
  await save(run);
  await need(run, 6.5);
  const saved = await run.evaluate(() => window.__backend.request('hunt.getConfig', {}));
  assert.deepEqual([saved.target.species, saved.starterAuto, saved.shinyThresholdSec, saved.starterShinyThresholdSec], [387, true, 0, 6.5]);
  await run.getByTestId('start').click();
  const frozen = run.getByTestId('frozen').locator('b');
  await frozen.nth(0).getByText('66', { exact: false }).waitFor();
  await button(run, '调整 delay').click();
  await run.locator('#hunt-base-delay').fill('72');
  await button(dialog(run), '保存').click();
  await dialog(run).waitFor({ state: 'hidden' });
  assert.match(await frozen.nth(0).innerText(), /^66\b/);
  assert.match(await frozen.nth(1).innerText(), /^72\b/);
  await run.getByTestId('stop').click();
  await button(run, '返回配置').click();
  await openDelay(run, 72);
  await button(dialog(run), '取消').click();
  await toggle(run).uncheck();
  await need(run, 0);
  await save(run);
  await toggle(run).check();
  await openDelay(run, 72);
  await run.close();
  // 键盘：回车点开一项后接着按 Tab 就能改，收起后焦点回到原来那一行。原反例：收起后焦点掉回页面开头，要从头按 Tab。
  const keys = await open();
  const focused = () => keys.evaluate(() => { const at = document.activeElement; return at.closest('.hs-body') ? '台面' : at.dataset.topic ?? at.dataset.testid ?? at.tagName; });
  for (const topic of ['eye', 'scripts', 'timing', 'more']) {
    for (const how of ['Escape', 'done']) {
      await keys.locator(`[data-topic=${topic}]`).focus();
      await keys.keyboard.press('Enter');
      await keys.getByTestId(`stage-${topic}`).waitFor();
      assert.equal(await focused(), '台面', `${topic} 打开后焦点跟着上台`);
      if (how === 'Escape') await keys.keyboard.press('Escape');
      else { await keys.getByTestId('stage-done').focus(); await keys.keyboard.press('Enter'); }
      await keys.getByTestId(`stage-${topic}`).waitFor({ state: 'detached' });
      assert.equal(await focused(), topic, `${topic} 用${how === 'done' ? '「完成」' : ' Esc '}收起后焦点回到清单`);
    }
  }
  await keys.getByTestId('change-target').focus();
  await keys.keyboard.press('Enter');
  await keys.getByTestId('stage-target').waitFor();
  assert.equal(await focused(), '台面', '换精灵时焦点在搜索框');
  await keys.keyboard.press('Escape');
  await keys.getByTestId('stage-target').waitFor({ state: 'detached' });
  assert.equal(await focused(), 'change-target', '收起后焦点回到精灵名');
  await keys.getByTestId('target-group').first().click();
  await keys.locator('#hunt-sync-mode').selectOption('noSync');
  await keys.getByTestId('stage-done').click();
  await keys.getByRole('button', { name: '队首为普通特性，双表查询' }).focus();
  await keys.keyboard.press('Enter');
  await keys.getByTestId('stage-target').waitFor();
  assert.equal(await focused(), '台面', '从队首打开时焦点也跟着上台');
  await keys.close();
  // 排版：每一项都要在窗口里放得下，超出的部分只能在自己的滚动区里滚，开始按钮始终看得见、字不被截断。
  // 原反例为 1411 宽（实机 150% 缩放）时开始按钮被挤到下一行、选「指定次数」后启动检查挤成省略号。
  await Promise.all([[854, 480], [1000, 720], [1150, 900], [1411, 900], [2000, 900], [2600, 900]].map(async ([width, height]) => {
    const view = await browser.newPage({ viewport: { width, height } });
    await view.goto(`${base}?scene=setup&page=hunt`);
    await view.getByTestId('target-name').waitFor();
    await view.getByTestId('loop-btn').click();
    await view.locator('[data-loop=count]').click();
    assert.equal(await view.locator('#hunt-loop-count').evaluate((input) => input === document.activeElement), true, '选「指定次数」后直接输入轮数');
    await view.locator('#hunt-loop-count').press('Enter');
    await view.locator('.ab-loop-pop').waitFor({ state: 'detached' });
    await view.getByTestId('change-target').click();
    for (const topic of ['target', 'eye', 'scripts', 'timing', 'more']) {
      if (topic !== 'target') await show(view, topic);
      await view.waitForTimeout(700);
      const layout = await view.evaluate(() => {
        const box = (el) => el.getBoundingClientRect(), shown = (el) => box(el).width > 0 && box(el).height > 0;
        const scroller = (el) => { for (let at = el.parentElement; at; at = at.parentElement) if (/auto|scroll/.test(getComputedStyle(at).overflowY)) return true; return false; };
        const outside = (el) => { const r = box(el); return r.left < -1 || r.right > innerWidth + 1 || ((r.top < -1 || r.bottom > innerHeight + 1) && !scroller(el)); };
        const cut = [...document.querySelectorAll('.hs-go b, .hs-go small, .hs-list .v > span, .ab-opts button')].filter((el) => shown(el) && el.scrollWidth > el.clientWidth + 1).map((el) => el.textContent);
        return {
          wide: document.documentElement.scrollWidth - innerWidth,
          outside: [...document.querySelectorAll('.hs button, .hs input, .hs select, .hs-list button, .hs-go button')].filter((el) => shown(el) && !el.closest('[hidden]') && outside(el)).map((el) => el.dataset.testid ?? el.textContent.slice(0, 12)),
          start: shown(document.querySelector('[data-testid=start]')), cut,
        };
      });
      assert.deepEqual(layout, { wide: layout.wide > 1 ? '不应横向滚动' : layout.wide, outside: [], start: true, cut: [] }, `${width}×${height} ${topic}`);
    }
    await view.close();
  }));
  // 平时的台面：名字和条件在上，精灵站在下面的台子正中。窗口再大精灵也不超过上限，再小、条件再多也不压到别的东西。
  // 原反例为 1787×977 和 2560×1400：精灵随窗口放大到 722 和 1145 像素，占掉大半个软件。
  await Promise.all([[854, 480], [1000, 720], [1150, 900], [1411, 900], [1787, 977], [2560, 1400], [2600, 560], [3840, 2100]].map(async ([width, height]) => {
    const view = await browser.newPage({ viewport: { width, height } });
    await view.goto(`${base}?scene=setup&page=hunt`);
    await view.getByTestId('target-name').waitFor();
    const rest = async (what) => {
      await view.waitForTimeout(700);
      const at = await view.evaluate(() => {
        const box = (q) => { const r = document.querySelector(q)?.getBoundingClientRect(); return r?.width ? { l: r.left, r: r.right, t: r.top, b: r.bottom, w: r.width } : null; };
        const conds = document.querySelector('.hs-conds');
        return { stage: box('.hs'), tile: box('.hs-hero .hs-tile'), who: box('.hs-who'), name: box('.hs-name'), say: box('.tg-say'), text: box('.hs-name svg'), acts: box('.hs-acts'), foot: box('.hs-foot'), wide: conds.scrollWidth - conds.clientWidth };
      });
      const { stage, tile, who, name, say, acts, foot } = at, hit = (a, b) => !!a && !!b && a.l < b.r - 1 && b.l < a.r - 1 && a.t < b.b - 1 && b.t < a.b - 1;
      const bad = [
        tile.w > 441 && '精灵超过上限', tile.w < 100 && '精灵太小', !say && '没有写落点', say && say.b > foot.t + 1 && '落点压到底下的选项',
        tile.t < who.b - tile.w * 0.12 && '精灵压到条件', Math.abs((tile.l - stage.l) - (stage.r - tile.r)) > 12 && '精灵没有居中',
        (who.t < stage.t || Math.max(tile.b, who.b) > foot.t || at.text.r > stage.r || who.r > stage.r) && '超出台面',
        (hit(acts, tile) || hit(acts, name)) && '压到保存按钮', at.wide > 0 && '条件被横向截断', foot.l - stage.l > 1 && '底下的选项没有靠左',
      ].filter(Boolean);
      assert.deepEqual(bad, [], `${width}×${height} ${what}：${JSON.stringify(at)}`);
    };
    await rest('两组条件');
    await view.getByTestId('change-target').click();
    await view.getByTestId('species-search').fill('488');
    await view.getByTestId('species-search').press('Enter');
    await view.getByTestId('target-group').first().click();
    for (const id of ['iv', 'stat']) await view.locator(`[data-filter=${id}]`).click();
    for (const label of ['攻击 IV最小', '速度 IV最小']) await view.getByLabel(label).fill('31');
    await view.getByLabel('速度 能力值最小').fill('200');
    for (let i = 0; i < 6; i += 1) await view.getByTestId('add-group').click();
    await view.getByTestId('stage-done').click();
    assert.equal(await view.getByTestId('target-group').count(), 8);
    await rest('五个字的名字、八组条件、没保存');
    if (process.env.SCREENSHOT_DIR) await view.screenshot({ path: `${process.env.SCREENSHOT_DIR}/rest-${width}.png` });
    await view.close();
  }));
  console.log('Hunt UI checks passed.');
} finally {
  await browser.close();
}
