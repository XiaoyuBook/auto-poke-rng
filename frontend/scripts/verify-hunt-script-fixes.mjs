// 启动开发预览后运行 node frontend/scripts/verify-hunt-script-fixes.mjs [预览地址]。
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { chromium } from 'playwright-core';

const base = process.argv[2] ?? 'http://127.0.0.1:5173/';
const preflight = JSON.parse(readFileSync(new URL('../../crates/core_scenarios/tests/fixtures/sample-preflight.json', import.meta.url), 'utf8'));
const browser = await chromium.launch(process.env.EDGE ? { executablePath: process.env.EDGE } : { channel: 'msedge' });
try {
  for (const [slot, path] of [['transition', '达克莱伊过场.txt'], ['escape', '我的/逃跑.txt']]) {
    const page = await browser.newPage({ viewport: { width: 1150, height: 900 } });
    page.setDefaultTimeout(10000);
    await page.goto(`${base}?scene=setup&page=static`);
    await page.waitForFunction(() => window.__store?.getState().connected);
    // SPEC-03/19：失效路径回放网关缺项，选择有效脚本后恢复样例回执。取消和保存仍由页面处理。
    await page.evaluate(({ slot, path, issue }) => {
      const backend = window.__backend;
      backend.hunt.escapeContinue = slot === 'escape';
      backend.hunt.scripts.shiny = '达克莱伊.txt';
      backend.hunt.scripts[slot] = '已移走.txt';
      const request = backend.request.bind(backend);
      backend.request = async (command, payload) => {
        const result = await request(command, payload);
        if (command === 'hunt.preflight' && payload.config.scripts[slot] !== path) {
          result.items = [...result.items.filter((item) => item.id !== slot), issue];
        }
        return result;
      };
    }, { slot, path, issue: preflight[slot] });
    await page.locator('[data-nav=hunt]').click();
    const stage = page.locator('.hs'), current = page.locator('.hs-slots [aria-current=true]'), row = page.locator(`[data-fix=${slot}]`);
    const opened = async () => {
      await page.getByTestId('stage-scripts').waitFor();
      assert.equal(await current.getAttribute('data-slot'), slot, '「补齐」要停在缺的那个脚本上');
      assert.equal(await current.getByText('已移走').isVisible(), true);
    };
    const pick = () => (slot === 'transition' ? page.getByTestId('pick-transition').click().then(() => page.getByRole('option').filter({ hasText: '达克莱伊过场' }).click())
      : page.locator('.hs-file').filter({ hasText: '我的/逃跑' }).click());
    // 补齐按钮在启动检查浮层里，点之前先悬停按钮让浮层出现。
    const openChecks = () => page.getByTestId('launch-check').hover();
    // 停机建议也会在配置页挂载前发起补齐，须等到舞台挂载后再消费。
    await row.waitFor({ state: 'attached' });
    await page.evaluate((slot) => {
      const report = { runId: 'repair', round: 1, phase: 'idle', code: 'scriptError', title: '脚本执行出错', detail: '脚本文件不存在：已移走.txt',
        evidence: [], candidateIds: [], suggestions: [{ label: '重选脚本', action: { kind: 'pickScript', slot } }] };
      window.__store.setState(() => ({ task: { runId: report.runId, kind: 'hunt', round: 1, status: 'stopped', phase: 'idle',
        loop: { kind: 'once' }, timeline: [], history: [], report } }));
    }, slot);
    await page.getByRole('button', { name: '重选脚本' }).click();
    await opened();
    for (const entry of [row, page.getByTestId('blocker-fix')]) {
      await page.keyboard.press('Escape');
      await page.waitForFunction(() => document.querySelector('.hs')?.dataset.topic === 'rest');
      // 改一项别的设置会让配置区整体重绘，已经收起的补齐不能跟着重放。
      await page.locator('[data-topic=more]').first().click();
      await page.locator('#hunt-auto-record-on-shiny').click();
      assert.equal(await stage.getAttribute('data-topic'), 'more', '重绘不能重放已收起的补齐');
      await openChecks();
      await entry.click();
      await opened();
    }
    await pick();
    // 浮层收起后补齐按钮仍在文档里，要等预检回执把这一项移除。
    await row.waitFor({ state: 'detached' });
    await page.waitForFunction(() => !document.querySelector('[data-testid=start]').disabled);
    assert.equal(await page.evaluate((slot) => window.__backend.hunt.scripts[slot], slot), '已移走.txt');
    await page.getByTestId('save-config').click();
    await page.waitForFunction(([slot, path]) => window.__backend.hunt.scripts[slot] === path, [slot, path]);
    if (slot === 'transition') {
      // SPEC-03：配置 ID 失效时也要定位到选择框，不得误选脚本或自动选择唯一的配置。
      await page.locator('[data-nav=static]').click();
      await page.evaluate(() => { window.__backend.hunt.transitionConfigId = undefined; });
      await page.locator('[data-nav=hunt]').click();
      const select = page.getByTestId('transition-config');
      for (const entry of [page.locator('[data-fix=transitionConfig]'), page.getByTestId('blocker-fix')]) {
        await openChecks();
        await entry.click();
        assert.equal(await current.getAttribute('data-slot'), 'transition');
        await page.getByRole('option').first().waitFor();
        assert.deepEqual([await select.inputValue(), await select.getAttribute('placeholder')], ['', '请选择过场配置']);
        assert.equal(await page.evaluate(() => window.__backend.hunt.transitionConfigId), undefined);
        // 先收起选择框，第二个入口要重新展开它。
        await page.keyboard.press('Escape');
        await page.getByRole('option').first().waitFor({ state: 'hidden' });
      }
    }
    await page.close();
    console.log(`PASS ${slot} 重新补齐、收起及选择`);
  }
} finally {
  await browser.close();
}
