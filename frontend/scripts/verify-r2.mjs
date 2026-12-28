// 第二轮整改验收：在 1920×1080、1150×900、854×480 下实际操作并截图
import { chromium } from 'playwright-core';
import { mkdirSync } from 'node:fs';
import { roiFocused } from './framing-check.mjs';
const EDGE = process.env.EDGE ?? 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const BASE = process.argv[2] ?? process.env.BASE ?? 'http://127.0.0.1:5173/';
const OUT = `${process.env.SCREENSHOT_DIR ?? 'screenshots'}/r2`;
mkdirSync(OUT, { recursive: true });
const b = await chromium.launch({ executablePath: EDGE });
const results = [];
const errs = [];
const check = (name, ok, info = '') => {
  results.push({ name, ok: !!ok, info });
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${info ? '  ·  ' + info : ''}`);
};

async function open(w, h, q = '?scene=setup&page=hunt', clearLs = true) {
  const ctx = await b.newContext({ viewport: { width: w, height: h }, deviceScaleFactor: 1 });
  const p = await ctx.newPage();
  p.on('console', (m) => m.type() === 'error' && errs.push(`[${w}x${h}] ${m.text()}`));
  p.on('pageerror', (e) => errs.push(`[${w}x${h}] PAGEERROR ${e.message}`));
  await p.goto(BASE + q);
  if (clearLs) {
    await p.evaluate(() => localStorage.clear());
    await p.reload();
  }
  await p.waitForTimeout(1500);
  return { ctx, p };
}
const inView = async (p, sel) =>
  p.locator(sel).first().evaluate((el) => {
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0 && r.top >= 0 && r.left >= 0 && r.bottom <= innerHeight + 0.5 && r.right <= innerWidth + 0.5;
  });
const noHScroll = (p) => p.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1);
const shot = (p, name) => p.screenshot({ path: `${OUT}/${name}.png` });
const state = (p, f) => p.evaluate(f);
/** 清单在右侧栏里：把其中一项请上台。 */
const stage = async (p, topic) => {
  const item = p.locator(`[data-testid=stage-list] [data-topic=${topic}]`);
  if (await item.getAttribute('aria-expanded') !== 'true') await item.click();
  await p.locator(`[data-testid=stage-${topic}]`).waitFor();
};
const pickSeed = async (p, id, name) => {
  await p.locator(`[data-testid=${id}]`).click();
  await p.keyboard.type(name);
  await p.keyboard.press('Enter');
};

// ═══════════ 1. 1150×900：目标条件组、TID 对齐、搜索选择器 ═══════════
{
  const { ctx, p } = await open(1150, 900);
  const name = await p.locator('[data-testid=target-name]').innerText();
  check('目标横幅显示精灵名', name.trim() === '阿尔宙斯', name);
  check('两组条件均显示', (await p.locator('[data-testid=target-group]').count()) === 2);
  // 点第 1 组条件直接改它，加第 3 组再删掉，台上的摘要跟着变
  await p.locator('[data-testid=target-group]').first().click();
  const modal = p.locator('[data-testid=filter-modal]');
  // 个体值和能力值默认未启用，先打开这两项。
  await p.locator('[data-filter=iv]').click();
  await p.locator('[data-filter=stat]').click();
  check('条件编辑区分 IV 与能力值范围', (await modal.innerText()).includes('个体值 IV') && (await modal.innerText()).includes('各项 0 至 31') && (await modal.innerText()).includes('各项 1 至 999'));
  await p.getByLabel('速度 IV最小').fill('31');
  await p.getByLabel('速度 能力值最小').fill('300');
  await p.locator('[data-testid=nature-multi] input').fill('胆');
  await p.waitForTimeout(150);
  await shot(p, '01-target-stage');
  await p.locator('[data-testid=add-group]').click();
  check('添加后为 3 组', (await p.locator('[data-testid=group-tab]').count()) === 3);
  await p.locator('[data-testid=del-group]').click();
  check('删除后回到 2 组', (await p.locator('[data-testid=group-tab]').count()) === 2);
  check('不用确定就写进草稿', (await p.locator('[data-testid=target-group]').first().innerText()).includes('个体值') && (await p.locator('[data-testid=save-config]').count()) === 1);
  await p.locator('[data-testid=stage-done]').click();
  await p.waitForTimeout(200);
  const g1 = await p.locator('[data-testid=target-group]').first().innerText();
  check('第 1 组摘要包含 IV 与能力值', g1.includes('个体值 IV') && g1.includes('速 31') && g1.includes('能力值') && g1.includes('≥300'), g1.replace(/\n/g, ' '));
  check('台上仍为 2 组', (await p.locator('[data-testid=target-group]').count()) === 2);
  await p.waitForTimeout(500);
  const pre = await p.locator('[data-testid=preflight]').innerText();
  check('启动提示使用同一套摘要', pre.includes('阿尔宙斯，2 组条件'), pre.split('\n').slice(0, 3).join(' | '));
  await shot(p, '02-target-groups');

  // 换精灵：搜索「帕路」→ 回车 → 完成
  const pick = async (query, done = 'stage-done') => {
    await p.locator('[data-testid=change-target]').click();
    await p.keyboard.type(query);
    await p.waitForTimeout(100);
    await p.keyboard.press('Enter');
    if (done) await p.locator(`[data-testid=${done}]`).click();
    await p.waitForTimeout(150);
  };
  await pick('帕路');
  check('更换精灵（中文片段 + 回车）', (await p.locator('[data-testid=target-name]').innerText()).includes('帕路奇亚') && (await p.locator('[data-testid=target-group]').count()) === 2);
  // 换精灵立即生效，Esc 只收起这一项；「放弃」才回到已保存的目标。
  await pick('487', null);
  check('输入图鉴号后立即换上', (await p.locator('[data-testid=target-name]').innerText()).includes('骑拉帝纳'));
  await p.keyboard.press('Escape');
  await p.locator('.hs[data-topic=rest]').waitFor();
  check('Esc 只收起，改动还在', (await p.locator('[data-testid=target-name]').innerText()).includes('骑拉帝纳') && (await p.locator('[data-testid=save-config]').count()) === 1);
  await p.getByRole('button', { name: '放弃', exact: true }).click();
  await p.locator('[data-testid=save-config]').waitFor({ state: 'detached' });
  check('放弃后回到已保存的目标和条件', (await p.locator('[data-testid=target-name]').innerText()).includes('阿尔宙斯') && !(await p.locator('[data-testid=target-group]').first().innerText()).includes('个体值'));
  await p.locator('[data-testid=change-target]').click();
  await p.locator('.spk-i[data-value="484"]').click();
  await p.locator('[data-testid=stage-done]').click();
  check('点图标选中帕路奇亚', (await p.locator('[data-testid=target-name]').innerText()).includes('帕路奇亚'));

  // TID 对齐：号码逐行左缘对齐、球一样大；其他设置里各行控件右缘对齐
  await p.evaluate(() => window.__store.setState(() => ({ nav: { page: 'tid', seq: Date.now() } })));
  await p.waitForTimeout(700);
  const rows = await p.locator('[data-testid=tid-pool] .tid-row .nb').evaluateAll((els) => els.map((el) => { const r = el.getBoundingClientRect(); return { left: r.left, w: r.width, h: r.height }; }));
  check('TID 号码各行左缘与大小一致', rows.length >= 3 && rows.every((r) => ['left', 'w', 'h'].every((k) => Math.abs(r[k] - rows[0][k]) <= 1)), JSON.stringify(rows));
  await shot(p, '03-tid-align');
  await stage(p, 'more');
  const ends = await p.locator('#tid-range, #tid-wake').evaluateAll((els) => els.map((el) => el.getBoundingClientRect().right));
  check('TID 其他设置的控件右缘对齐', ends.length === 2 && Math.abs(ends[0] - ends[1]) <= 1, JSON.stringify(ends));
  await p.locator('[data-testid=stage-done]').click();
  // 号码再多、窗口再小，号码池都不横向溢出，从首行到录入行都看得到，移除按钮没有被裁掉
  for (const [width, height] of [[1000, 720], [854, 480]]) {
    await p.setViewportSize({ width, height });
    await p.waitForTimeout(200);
    for (const n of [6, 24]) {
      const entry = p.locator('[data-testid=tid-input]');
      for (let have = await p.locator('.tid-pool .tid-no').count(); have < n; have += 1) { await entry.fill(String(200000 + have * 7919)); await entry.press('Enter'); }
      // 新号码滑到位约需 0.4 秒，到位后再量
      await p.waitForTimeout(500);
      const seen = await p.locator('.tid-cfg .hs-in').evaluate((box) => {
        const r = box.getBoundingClientRect(), pool = box.querySelector('.tid-pool'), rowsOf = () => [...pool.children].map((el) => el.getBoundingClientRect());
        const right = Math.max(...[...pool.querySelectorAll('.tid-balls, .tid-x, .tid-hint')].map((el) => el.getBoundingClientRect().right));
        box.scrollTop = 0; const top = rowsOf()[0].top - r.top;
        box.scrollTop = box.scrollHeight; const bottom = r.bottom - rowsOf().at(-1).bottom;
        return { rows: pool.children.length - 1, over: box.scrollWidth - box.clientWidth, right: Math.round(r.right - right), top: Math.round(top), bottom: Math.round(bottom) };
      });
      check(`${width}×${height} 放 ${n} 个目标号码，号码池不横向溢出，首尾可达`, seen.rows === n && seen.over <= 0 && seen.right >= 0 && seen.top >= 0 && seen.bottom >= 0, JSON.stringify(seen));
    }
    await p.locator('[data-testid=tid-drop]').click();
  }
  await shot(p, '03-tid-pool-854');
  await p.setViewportSize({ width: 1150, height: 900 });

  // 个体值计算：性格搜索 + IME
  await p.evaluate(() => window.__store.setState(() => ({ nav: { page: 'iv', seq: Date.now() } })));
  await p.waitForTimeout(500);
  const nat = p.locator('[data-testid=iv-nature]');
  await nat.click();
  // 模拟输入法选字中的回车：keyCode 229 应被忽略
  await nat.evaluate((el) => el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', keyCode: 229, bubbles: true, isComposing: true })));
  await p.waitForTimeout(80);
  check('输入法选字时回车不确认', (await nat.getAttribute('aria-expanded')) === 'true');
  await p.keyboard.type('冷');
  await p.waitForTimeout(100);
  await shot(p, '04-iv-nature-search');
  await p.keyboard.press('Enter');
  await p.waitForTimeout(120);
  check('性格搜索「冷」→ 冷静', (await nat.inputValue()) === '冷静');
  await nat.click();
  await p.keyboard.type('无此性格');
  await p.waitForTimeout(80);
  const emptyShown = await p.locator('.ss-empty').count();
  await p.keyboard.press('Enter');
  await p.waitForTimeout(80);
  check('无匹配时保留原值', emptyShown === 1 && (await nat.inputValue()) === '冷静');
  await nat.click();
  await p.keyboard.press('Home');
  await p.keyboard.type('未知');
  await p.keyboard.press('Enter');
  await p.waitForTimeout(80);
  check('保留「未知」选项', (await nat.inputValue()) === '未知');
  const sp = p.locator('[data-testid=iv-species]');
  await sp.click();
  await p.keyboard.press('ArrowDown');
  await p.keyboard.press('ArrowDown');
  await p.keyboard.press('Enter');
  await p.waitForTimeout(80);
  check('宝可梦方向键移动 + 回车', (await sp.inputValue()) !== '阿尔宙斯', await sp.inputValue());

  // 定点数据：同步性格与筛选性格
  await p.evaluate(() => window.__store.setState(() => ({ nav: { page: 'static', seq: Date.now() } })));
  await p.waitForTimeout(500);
  await stage(p, 'filter');
  check('筛选性格默认「不限」', (await p.locator('[data-testid=static-nature]').inputValue()) === '不限');
  await stage(p, 'species');
  await p.locator('[data-testid=static-species]').click();
  await p.keyboard.type('骑拉');
  await p.keyboard.press('Enter');
  check('定点数据更换目标（中文片段 + 回车）', (await p.locator('[data-testid=stage-list] [data-topic=species]').innerText()).includes('骑拉帝纳'));
  await stage(p, 'lead');
  await p.locator('[data-lead=synchronize]').click();
  await p.locator('[data-testid=static-sync]').click();
  await p.keyboard.type('冷');
  await p.keyboard.press('Enter');
  check('同步性格使用搜索选择器', (await p.locator('[data-testid=stage-list] [data-topic=lead]').innerText()).includes('冷静'));
  await stage(p, 'range');
  const st = await p.locator('#st-from, #st-extra, #st-offset').evaluateAll((els) => els.map((el) => { const r = el.getBoundingClientRect(); return [r.left, r.right].map(Math.round).join(); }));
  check('定点数据的范围三项左右缘对齐', st.length === 3 && new Set(st).size === 1, JSON.stringify(st));
  await shot(p, '05-static-align');
  check('1150×900 无横向溢出', await noHScroll(p));
  await ctx.close();
}

// ═══════════ 2. 1920×1080：新增配置弹窗里框范围与眼睛 → 保存并试测 → 重选核对 ═══════════
{
  const { ctx, p } = await open(1920, 1080);
  const monW0 = await p.locator('.mon-wrap').evaluate((el) => el.getBoundingClientRect().width);
  check('宽屏监看栏按窗口给默认宽度', monW0 >= 320 && monW0 <= 720, `${Math.round(monW0)}px`);
  await stage(p, 'eye');
  const before = await state(p, () => window.__store.getState().seedConfigs.find((c) => c.id === 'config_cave.json'));
  await p.locator('[data-testid=seed-config-new]').click();
  await p.waitForTimeout(250);
  await p.locator('[data-testid=seed-name]').fill('config_lake.json');
  await p.waitForTimeout(100);
  await shot(p, '10-new-config');
  // 弹窗打开即定格，不用再进入别的画面
  await p.waitForFunction(() => (document.querySelector('[data-testid=framing] canvas')?.getBoundingClientRect().height ?? 0) > 100, undefined, { timeout: 5000 });
  await p.waitForFunction(() => Boolean(window.__framingStage?.current?.view?.()), undefined, { timeout: 30000 });
  await p.waitForFunction(roiFocused, undefined, { timeout: 5000 });
  check('框选在弹窗里进行，监看栏保持原样', (await p.locator('[role=dialog] [data-testid=framing]').count()) === 1 && (await p.locator('[data-testid=monitor]').count()) === 1);
  check('画布显示有效源像素区域', await p.evaluate(() => { const v = window.__framingStage.current.view(); const c = document.querySelector('[data-testid=framing] canvas').getBoundingClientRect(); return v.scale > 0 && c.width > 100 && c.height > 100; }));
  // 拖出新的 ROI
  await p.locator('[data-testid=mode-roi]').click();
  await p.locator('[data-testid=zoom-fit]').click();
  const fitted = await p.evaluate(() => {
    const view = window.__framingStage.current.view();
    const rect = document.querySelector('[data-testid=framing] canvas').getBoundingClientRect();
    return Math.abs(view.scale * 1920 - rect.width) < 4 || Math.abs(view.scale * 1080 - rect.height) < 4;
  });
  check('点击全图后 1920×1080 原画等比适配画布', fitted);
  const s = await p.evaluate(() => { const st = window.__framingStage.current; return [st.screenOf({ x: 800, y: 370 }), st.screenOf({ x: 1110, y: 540 })]; });
  if (!s[0] || !s[1]) throw new Error('画布尚未建立源像素坐标映射');
  await p.mouse.move(s[0].x, s[0].y);
  await p.mouse.down();
  await p.mouse.move(s[1].x, s[1].y, { steps: 6 });
  await p.mouse.up();
  await p.waitForTimeout(400);
  const roi = await state(p, () => window.__store.getState().seedEdit.cfg.roi);
  check('拖框得到的 ROI 与源像素一致（±3）', Math.abs(roi.x - 800) <= 3 && Math.abs(roi.y - 370) <= 3 && Math.abs(roi.w - 310) <= 4 && Math.abs(roi.h - 170) <= 4, JSON.stringify(roi));
  const sc = await p.locator('[data-testid=seed-score]').innerText();
  check('画布内按草稿出分（非 0.000 假绿）', /^\d\.\d{3}$/.test(sc) && sc !== '0.000', sc);
  await shot(p, '11-canvas-roi');
  // 切到眼睛框，在空白处重画：松手即截取，无需另按应用
  await p.locator('[data-testid=mode-template]').click();
  await p.locator('[data-testid=zoom-sel]').click();
  await p.waitForTimeout(300);
  const e = await p.evaluate(() => { const st = window.__framingStage.current; return [st.screenOf({ x: 876, y: 422 }), st.screenOf({ x: 1046, y: 498 })]; });
  await p.mouse.move(e[0].x, e[0].y);
  await p.mouse.down();
  await p.mouse.move(e[1].x, e[1].y, { steps: 6 });
  await p.mouse.up();
  await p.locator('[data-testid=tpl-draft]').waitFor();
  const fr = await state(p, () => window.__store.getState().framing.tplRect);
  const tplOk = await p.locator('[data-testid=seed-config-editor] .tpl-thumb').evaluate((img) => ({ w: img.naturalWidth, h: img.naturalHeight }));
  check('松手即截好模板，尺寸与选框的原始像素一致', tplOk.w === fr.w && tplOk.h === fr.h && Math.abs(fr.w - 170) <= 3, `${tplOk.w}×${tplOk.h} vs ${fr.w}×${fr.h}`);
  check('范围已包住眼睛框时保持不变', (await p.locator('[data-testid=seed-roi]').innerText()) === `${roi.w}×${roi.h}`);
  await shot(p, '12-canvas-template');
  // 改阈值 → 保存并试测
  await p.locator('[data-testid=seed-threshold]').fill('0.82');
  await p.locator('[data-testid=seed-threshold]').press('Enter');
  await p.waitForTimeout(400);
  const ls = await p.locator('[data-testid=seed-score]').innerText();
  check('弹窗内按草稿实时出分', /^\d\.\d{3}$/.test(ls), ls);
  const seedEditor = p.getByTestId('seed-config-editor');
  await p.locator('[data-testid=seed-test]').click();
  await p.locator('[data-testid=seed-test-result]').waitFor();
  check('保存并试测后弹窗仍在，草稿已落盘', (await seedEditor.count()) === 1 && await p.locator('[data-testid=seed-save]').isDisabled() && (await p.locator('[data-testid=tpl-draft]').count()) === 0);
  await shot(p, '13-config-draft-tested');
  await p.locator('[data-testid=seed-cancel]').click();
  await seedEditor.waitFor({ state: 'detached' });
  const sel = await p.locator('[data-testid=seed-config]').inputValue();
  check('保存后自动选中新配置', sel === 'config_lake', sel);
  const saved = await state(p, () => window.__store.getState().seedConfigs.find((c) => c.id === 'config_lake.json'));
  check('新配置持久化 ROI、阈值、模板', saved && saved.roi.w === roi.w && saved.threshold === 0.82 && saved.templateSize?.w === fr.w, JSON.stringify({ roi: saved?.roi, th: saved?.threshold, t: saved?.templateSize }));
  const after = await state(p, () => window.__store.getState().seedConfigs.find((c) => c.id === 'config_cave.json'));
  check('起点配置 config_cave.json 未被修改', JSON.stringify(before) === JSON.stringify(after));
  // 切走再选回
  await pickSeed(p, 'seed-config', 'cave');
  await p.waitForTimeout(200);
  const other = await p.locator('[data-testid=par-threshold]').inputValue();
  await pickSeed(p, 'seed-config', 'lake');
  await p.waitForTimeout(200);
  const sum = [other, await p.locator('[data-testid=par-threshold]').inputValue(), await p.locator('[data-testid=stage-list] [data-topic=eye]').innerText()];
  check('切走再选回，阈值跟着换', sum[0] === '0.8' && sum[1] === '0.82' && sum[2].includes('config_lake'), sum.join(' | ').replace(/\n/g, ' '));
  // 手动测种页看到同一份配置
  await p.evaluate(() => window.__store.setState(() => ({ nav: { page: 'capture', seq: Date.now() } })));
  await p.waitForTimeout(500);
  await p.locator('[data-testid=capture-config]').click();
  const opts = await p.getByRole('option').allInnerTexts();
  await p.keyboard.press('Escape');
  check('手动测种选择器可见新配置', opts.some((o) => o.includes('config_lake')), opts.join(' ').replace(/\n/g, ' '));
  await shot(p, '14-capture-shared');

  // 监看栏拖动 → 刷新后保持
  await p.evaluate(() => window.__store.setState(() => ({ nav: { page: 'hunt', seq: Date.now() } })));
  await p.waitForTimeout(400);
  const rz = await p.locator('[data-testid=mon-resizer]').boundingBox();
  await p.mouse.move(rz.x + 4, rz.y + 200);
  await p.mouse.down();
  await p.mouse.move(rz.x - 150, rz.y + 200, { steps: 8 });
  await p.mouse.up();
  await p.waitForFunction(() => (window.__store?.getState().preferences?.monitorWidth ?? 0) > 600, undefined, { timeout: 5000 });
  const w1 = await p.locator('.mon-wrap').evaluate((el) => el.getBoundingClientRect().width);
  check('拖动分隔线加宽监看栏', w1 > monW0 + 100, `${Math.round(monW0)} → ${Math.round(w1)}`);
  await p.reload();
  await p.waitForFunction((width) => Math.abs((window.__store?.getState().preferences?.monitorWidth ?? 0) - width) <= 1, w1, { timeout: 10000 });
  const w2 = await p.locator('.mon-wrap').evaluate((el) => el.getBoundingClientRect().width);
  check('刷新后记住宽度', Math.abs(w2 - w1) <= 1, `${Math.round(w2)}px`);
  // 重新打开弹窗，框选映射仍准确
  await stage(p, 'eye');
  await p.locator('[data-testid=seed-config-edit]').click();
  await p.waitForFunction(roiFocused, undefined, { timeout: 5000 });
  await p.locator('[data-testid=mode-roi]').click();
  await p.locator('[data-testid=zoom-fit]').click();
  const m2 = await p.evaluate(() => { const st = window.__framingStage.current; return [st.screenOf({ x: 700, y: 300 }), st.screenOf({ x: 1000, y: 500 })]; });
  await p.mouse.move(m2[0].x, m2[0].y);
  await p.mouse.down();
  await p.mouse.move(m2[1].x, m2[1].y, { steps: 5 });
  await p.mouse.up();
  await p.waitForTimeout(200);
  const r2 = await state(p, () => window.__store.getState().seedEdit.cfg.roi);
  check('重新打开后框选映射准确', Math.abs(r2.x - 700) <= 3 && Math.abs(r2.w - 300) <= 4, JSON.stringify(r2));
  await p.evaluate(() => window.__store.setState((v) => ({ ui: { ...v.ui, popover: 'video' } })));
  await p.locator('.dock-pop').waitFor();
  await p.keyboard.press('Escape');
  check('设备浮层盖在弹窗上时 Esc 只收起浮层', (await p.locator('.dock-pop').count()) === 0 && (await p.locator('.eyed').count()) === 1
    && (await p.locator('[data-testid=seed-discard]').count()) === 0);
  await p.keyboard.press('Escape');
  check('有改动时按 Esc 先确认', (await p.locator('[data-testid=seed-discard]').count()) === 1);
  await p.locator('[data-testid=seed-discard-ok]').click();
  await seedEditor.waitFor({ state: 'detached' });
  // 收起 → 展开。定点配置页的清单和开始按钮放在监看栏里，收起时只收画面。
  await p.locator('[data-testid=mon-collapse]').click();
  await p.waitForTimeout(250);
  const bare = [await p.locator('.mon-video').count(), await p.locator('[data-testid=stage-list]').isVisible(), await p.locator('[data-testid=start]').isVisible()];
  await p.locator('[data-testid=toggle-monitor]').click();
  await p.waitForTimeout(250);
  check('配置页收起画面后清单和开始按钮还在，再点一次画面回来', JSON.stringify(bare) === '[0,true,true]' && (await p.locator('.mon-video').count()) === 1, JSON.stringify(bare));
  // OCR 页：画面已在主区铺开，右侧整栏留给设置，不再放第二份画面；栏宽和分隔线与别的页一致。
  await p.evaluate(() => window.__store.setState(() => ({ nav: { page: 'ocr', seq: Date.now() } })));
  await p.locator('[data-testid=mon-side-only]').waitFor();
  await p.waitForTimeout(400);
  const wOcr = await p.locator('.mon-wrap').evaluate((el) => el.getBoundingClientRect().width);
  check('OCR 大画布时只有一份画面，右侧栏留给设置并可拖拽', (await p.locator('.mon-video').count()) === 0 && (await p.locator('.cv-frame canvas').count()) >= 1 && await p.locator('.mon-side [data-testid=ocr-status]').isVisible() && (await p.locator('[data-testid=mon-resizer]').count()) === 1);
  check('OCR 大画布切页保持监看栏宽度', Math.abs(wOcr - w1) <= 1, `width=${Math.round(wOcr)}px`);
  await shot(p, '16-ocr-side-only');
  check('1920×1080 无横向溢出', await noHScroll(p));
  // 运行页的右侧栏只有画面和日志，没有设置要留着，可以整栏收起。
  await p.goto(BASE + '?scene=waiting&page=hunt');
  await p.locator('[data-testid=mon-collapse]').click();
  await p.locator('[data-testid=mon-expand]').waitFor();
  check('运行页的监看栏可整栏收起', (await p.locator('.mon-wrap').count()) === 0);
  await shot(p, '15-mon-collapsed');
  await p.locator('[data-testid=mon-expand]').click();
  await p.waitForTimeout(700);
  const w3 = await p.locator('.mon-wrap').evaluate((el) => el.getBoundingClientRect().width);
  check('展开后恢复上次宽度', Math.abs(w3 - w1) <= 1, `${Math.round(w1)} → ${Math.round(w3)}`);
  const logTitleH = await p.locator('.mon-log-h b').evaluate((el) => el.getBoundingClientRect().height);
  check('日志标题不折行', logTitleH <= 24, `${Math.round(logTitleH)}px`);
  await ctx.close();
}

// ═══════════ 3. 取消与还原：模板、范围、阈值都不落盘；阈值显示 ═══════════
{
  const { ctx, p } = await open(1150, 900, '?scene=setup&page=capture');
  await p.waitForTimeout(400);
  const cs0 = await p.locator('[data-testid=capture-score]').innerText();
  const th0 = await state(p, () => window.__store.getState().overlay.threshold);
  check('手动测种实时区显示阈值为配置值', th0 === 0.8, String(th0));
  const { savedTpl0, savedUrl0 } = await p.evaluate(() => { const c = window.__store.getState().seedConfigs.find((x) => x.id === 'config_cave.json'); return { savedTpl0: JSON.stringify(c.templateSize), savedUrl0: c.templateUrl }; });
  await p.locator('[data-testid=capture-config-edit]').click();
  await p.waitForTimeout(250);
  // 先做一个草稿：阈值 0.77
  await p.locator('[data-testid=seed-threshold]').fill('0.77');
  await p.locator('[data-testid=seed-threshold]').press('Enter');
  await p.waitForTimeout(200);
  await p.waitForFunction(roiFocused, undefined, { timeout: 5000 });
  const wide = p.locator('[data-testid=framing] .rect-inputs input').nth(2);
  await p.waitForFunction(() => !!window.__store.getState().framing?.tplRect);
  const oldWidth = await wide.inputValue();
  await wide.fill('95');
  await wide.press('Enter');
  await p.locator('[data-testid=tpl-draft]').waitFor();
  check('输入宽度后按新框重新截取', oldWidth !== '95' && (await state(p, () => window.__store.getState().seedEdit.template.rect.w)) === 95);
  await p.locator('[data-testid=mode-roi]').click();
  const oldRoi = await state(p, () => JSON.stringify(window.__store.getState().seedEdit.cfg.roi));
  await wide.fill('240');
  await wide.press('Enter');
  await p.waitForFunction(() => window.__store.getState().seedEdit?.cfg.roi.w === 240);
  for (const b of await p.getByRole('button', { name: '还原', exact: true }).all()) await b.click({ timeout: 2000 }).catch(() => {});
  await p.getByRole('button', { name: '还原', exact: true }).first().click({ timeout: 1000 }).catch(() => {});
  const back = await state(p, () => { const e = window.__store.getState().seedEdit; return { tpl: e.template, size: JSON.stringify(e.cfg.templateSize), roi: JSON.stringify(e.cfg.roi), th: e.cfg.threshold }; });
  check('「还原」只撤销模板与范围，阈值草稿保留', back.tpl === null && back.size === savedTpl0 && back.roi === oldRoi && back.th === 0.77, JSON.stringify(back));
  const thd = await state(p, () => window.__store.getState().overlay.threshold);
  check('弹窗内实时区按草稿阈值 0.77', thd === 0.77, String(thd));
  // 取消整个编辑 → 恢复有效配置
  await p.locator('[data-testid=seed-cancel]').click();
  await p.waitForTimeout(400);
  const o = await state(p, () => window.__store.getState().overlay);
  // 手动测种页一直按选中的配置出分，取消后预览的应是这份已保存的配置，不再是弹窗里的草稿。
  const picked = await state(p, () => window.__store.getState().eyeSeed?.id);
  check('取消编辑后恢复有效配置阈值 0.80（不是 0.00）', o.threshold === 0.8 && !!picked && o.matchConfigId === picked, JSON.stringify({ th: o.threshold, id: o.matchConfigId, picked }));
  const saved = await state(p, () => window.__store.getState().seedConfigs.find((c) => c.id === 'config_cave.json'));
  check('取消后已保存模板与阈值未变', saved.threshold === 0.8 && JSON.stringify(saved.templateSize) === savedTpl0 && saved.templateUrl === savedUrl0, JSON.stringify(saved.templateSize));
  const cs1 = await p.locator('[data-testid=capture-score]').innerText();
  const cls = await p.locator('[data-testid=capture-score]').getAttribute('class');
  check('分数正常显示并按阈值着色', /^\d\.\d{3}$/.test(cs1) && /good-t|bad-t/.test(cls), `${cs0} → ${cs1} ${cls}`);
  // 无模板时「待匹配」
  await p.evaluate(() => window.__backend.request('config.previewRoi', { configId: 'config_cave.json', roi: { x: 900, y: 420, w: 40, h: 20 }, threshold: 0.8 }));
  await p.waitForTimeout(300);
  const pend = await p.locator('[data-testid=capture-score]').innerText();
  const pendCls = await p.locator('[data-testid=capture-score]').getAttribute('class');
  check('无有效分数时显示「待匹配」且不着绿', pend === '待匹配' && !pendCls.includes('good-t'), `${pend} ${pendCls}`);
  await p.evaluate(() => window.__backend.request('config.previewRoi', { clear: true }));
  await shot(p, '20-capture-after-cancel');
  await ctx.close();
}

// ═══════════ 4. 御三家：锁定字段显示实际值 ═══════════
{
  const { ctx, p } = await open(1150, 900, '?scene=setup&page=hunt');
  await p.locator('[data-testid=change-target]').click();
  await p.keyboard.type('草苗');
  await p.keyboard.press('Enter');
  await p.locator('[data-testid=stage-done]').click();
  await p.waitForTimeout(200);
  await p.locator('[data-testid=starter-toggle] input').check();
  await p.waitForTimeout(300);
  await stage(p, 'eye');
  await p.locator('[data-testid=seed-config-edit]').click();
  await p.waitForTimeout(300);
  const lv = await p.locator('[data-testid=seed-locked-values]').innerText();
  check('御三家锁定项显示实际数值', lv.includes('41') && lv.includes('48') && lv.includes('-1'), lv.replace(/\n/g, ' '));
  check('御三家时序固定，模板允许自行截取', await p.locator('[data-testid=mode-template]').isEnabled() && (await p.locator('[data-testid=seed-locked-note]').count()) === 1);
  check('御三家「新增配置」不可用', await p.locator('[data-testid=seed-config-new]').isDisabled());
  await shot(p, '21-starter-locked');
  await p.waitForFunction(roiFocused, undefined, { timeout: 5000 });
  const starterEye = await p.evaluate(() => { const st = window.__framingStage.current; const r = window.__store.getState().seedEdit.cfg.roi; return [st.screenOf({ x: r.x + 20, y: r.y + 15 }), st.screenOf({ x: r.x + r.w - 20, y: r.y + r.h - 15 })]; });
  await p.mouse.move(starterEye[0].x, starterEye[0].y);
  await p.mouse.down();
  await p.mouse.move(starterEye[1].x, starterEye[1].y, { steps: 5 });
  await p.mouse.up();
  await p.locator('[data-testid=tpl-draft]').waitFor();
  await p.locator('[data-testid=seed-save]').click();
  await p.locator('[data-testid=seed-config-editor]').waitFor({ state: 'detached' });
  check('保存御三家模板保留时序', await p.evaluate(() => {
    const cfg = window.__backend.seedConfigs.find((c) => c.kind === 'starter');
    return cfg.hasTemplate && cfg.advanced.advanceDelay === 41 && cfg.advanced.advanceDelay2 === 48 && cfg.advanced.timelineNpc === -1;
  }));
  // 兼容明确锁定模板的 IPC 回执，保留原有只读入口及画布两处断言。
  await p.evaluate(() => window.__store.setState((s) => ({ seedConfigs: s.seedConfigs.map((c) =>
    c.kind === 'starter' ? { ...c, locked: ['template', ...c.locked] } : c) })));
  await p.locator('[data-testid=seed-config-edit]').click();
  await p.locator('[data-testid=seed-locked-note]').waitFor();
  check('显式锁定模板时不提供截取入口', (await p.locator('[data-testid=tpl-capture]').count()) === 0);
  check('显式锁定模板时画布只能框范围', await p.locator('[data-testid=mode-template]').isDisabled() && (await p.locator('[data-testid=framing]').getAttribute('data-mode')) === 'roi');
  await p.keyboard.press('Escape');
  await ctx.close();
}

// ═══════════ 5. 854×480：改目标和框眼睛时按钮与画布直接可见 ═══════════
{
  const { ctx, p } = await open(854, 480, '?scene=setup&page=hunt');
  check('854×480 无横向溢出（配置页）', await noHScroll(p));
  await p.locator('[data-testid=change-target]').click();
  check('小窗：改目标时「完成」和「开始」在视口内', await inView(p, '[data-testid=stage-done]') && await inView(p, '[data-testid=start]'));
  await shot(p, '30-small-target');
  await stage(p, 'eye');
  await p.locator('[data-testid=seed-config-new]').click();
  await p.waitForFunction(roiFocused, undefined, { timeout: 5000 });
  for (const [label, id] of [['保存', 'seed-save'], ['取消', 'seed-cancel'], ['重拍一帧', 'framing-retake'], ['框选范围', 'mode-roi']]) check(`小窗：「${label}」在视口内`, await inView(p, `[data-testid=${id}]`));
  const small = await p.locator('[data-testid=framing] canvas').boundingBox();
  check('小窗：画布仍有可用尺寸', small.width > 400 && small.height > 220, `${Math.round(small.width)}×${Math.round(small.height)}`);
  check('854×480 无横向溢出（眼睛弹窗）', await noHScroll(p));
  await shot(p, '31-small-eye');
  await p.locator('[data-testid=seed-cancel]').click();
  await p.evaluate(() => window.__store.setState(() => ({ nav: { page: 'tid', seq: Date.now() } })));
  await p.waitForTimeout(500);
  check('854×480 TID 页无横向溢出，空位与「开始」在视口内', await noHScroll(p) && await inView(p, '[data-testid=tid-input]') && await inView(p, '[data-testid=tid-start]'));
  await shot(p, '33-small-tid');
  await ctx.close();
}

// ═══════════ 6. 运行摘要 ═══════════
{
  const { ctx, p } = await open(1150, 900, '?scene=waiting&page=hunt');
  await p.waitForTimeout(800);
  const rt = await p.locator('[data-testid=run-target]').innerText().catch(() => '');
  // 锁定后写明满足了哪一组；重搜清掉目标后，同一步改回列出全部条件组。
  const step = p.locator('[data-tour=run-locked]');
  const locked = await step.innerText().catch(() => '');
  await p.evaluate(() => { const b = window.__backend; b.emit({ type: 'target.cleared', runId: b.run.runId, round: b.run.summary.round }); });
  await step.getByText('第 1 组').waitFor({ timeout: 3000 }).catch(() => {});
  const groups = await step.innerText().catch(() => '');
  check('运行页显示同一套条件组摘要', rt.includes('2 组条件') && locked.includes('满足第 2 组条件') && groups.includes('第 1 组') && groups.includes('第 2 组'), `${rt}；${locked}；${groups}`.replace(/\s+/g, ' '));
  await shot(p, '40-run-target');
  await ctx.close();
}

// ═══════════ 6b. 精灵图标：条件只要异色时用闪光立绘，本机没有立绘时退回像素图标 ═══════════
for (const [name, art] of [['有立绘', true], ['没有立绘', false]]) {
  const ctx = await b.newContext({ viewport: { width: 1000, height: 720 } });
  const p = await ctx.newPage();
  p.on('pageerror', (e) => errs.push(`[图标 ${name}] PAGEERROR ${e.message}`));
  const asked = [];
  // 立绘不入库：有图用一张纯色 SVG 代替，缺图按开发服务器和桌面壳的表现返回网页。
  await p.route('**/home/**', (route) => {
    asked.push(new URL(route.request().url()).pathname);
    return route.fulfill(art ? { contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="red"/></svg>' } : { contentType: 'text/html', body: '<p>none</p>' });
  });
  await p.goto(BASE + '?scene=waiting&page=hunt');
  const tile = p.locator('.bd-tile');
  await tile.locator(art ? 'img.sprite.home' : 'canvas.sprite').waitFor({ timeout: 5000 }).catch(() => {});
  const got = { img: await tile.locator('img').count(), canvas: await tile.locator('canvas').count(), asked: [...new Set(asked)] };
  // 运行时画普通配色、出闪后换闪光配色，两张都要备好；配置页的图标按条件只用闪光那张。
  check(`运行页图标（${name}）`, got.img === (art ? 1 : 0) && got.canvas === (art ? 0 : 1) && ['/home/493.webp', '/home/shiny/493.webp'].every((q) => got.asked.some((u) => u.endsWith(q))), JSON.stringify(got));
  await p.goto(BASE + '?scene=setup&page=hunt');
  const icon = p.locator('.hs-hero');
  await icon.locator(art ? 'img.sprite.home' : 'canvas.sprite').first().waitFor({ timeout: 5000 }).catch(() => {});
  const src = await icon.locator('img.sprite.home').first().getAttribute('src', { timeout: 500 }).catch(() => null), pixel = await icon.locator('canvas.sprite').count();
  check(`配置页图标（${name}）`, art ? !!src?.endsWith('/home/shiny/493.webp') : pixel > 0, JSON.stringify({ src, pixel }));
  await ctx.close();
}

// ═══════════ 6c. 换轮与停机后的运行页 ═══════════
{
  const { ctx, p } = await open(1000, 720, '?scene=tid&page=tid');
  await p.getByTestId('round-table').click();
  const opened = await p.getByRole('dialog').count();
  // 循环模式进入下一轮：旧表关掉，新表到了也不自己弹出来盖住倒计时和停止按钮。
  await p.evaluate(() => {
    const b = window.__backend;
    const { runId, summary } = b.run;
    b.emit({ type: 'round.started', summary: { ...summary, round: 3, outcome: 'running', endedAt: undefined, lockedAdv: undefined } });
    b.emit({ type: 'tid.rows', runId, round: 3, total: 1, matches: [511] });
  });
  await p.getByTestId('round-table').waitFor();
  await p.waitForTimeout(200);
  check('TID 换轮后本轮 ID 表不自动弹出', opened === 1 && await p.getByRole('dialog').count() === 0);
  await ctx.close();
}
{
  // 其他窗口启动的火叶流程没有方案快照，不能写成某个 Seed 与帧。
  const { ctx, p } = await open(1000, 720, '?scene=setup&page=frlg&game=frlg');
  await p.evaluate(() => window.__store.setState((s) => ({ task: null, frlgRun: null, nav: { page: 'frlg', seq: Date.now() }, ui: { ...s.ui, game: 'frlg' }, script: { status: 'running', canPause: false, recording: 'off', frlg: true } })));
  await p.waitForTimeout(500);
  const t = await p.locator('[data-tour=run-locked]').innerText().catch(() => '');
  check('火叶没有方案快照时如实说明', t.includes('故无方案信息') && !/Seed|第 [\d\s]+ 帧/.test(t), t);
  await ctx.close();
}

// ═══════════ 6d. 停机后那一步的结果仍在、翻看前几轮不被打断、运行页拖宽监看栏 ═══════════
{
  const { ctx, p } = await open(1000, 720, '?scene=tid&page=tid');
  await p.evaluate(() => window.__store.setState((s) => ({ task: { ...s.task, status: 'stopped', progress: undefined, naming: undefined,
    report: { runId: s.task.runId, round: s.task.round, suggestions: [], code: 'noCandidate', outcome: 'noCandidate', title: '未找到可达的目标号码', detail: 'Adv 0 至 100 万之内，没有可及时触发的目标号码。', phase: 'search', candidateIds: [], evidence: [] } } })));
  await p.waitForTimeout(300);
  await p.getByTestId('round-table').click();
  check('TID 停在搜索时仍能打开本轮 ID 表', await p.getByRole('dialog').filter({ hasText: '第 2 轮的 ID 表' }).isVisible());
  await ctx.close();
}
{
  const { ctx, p } = await open(1000, 720, '?scene=capture&page=hunt');
  await p.evaluate(() => window.__store.setState((s) => ({ task: { ...s.task, phase: 'idle', phaseLabel: '准备中', capture: undefined } })));
  check('任务已开始、阶段未到时说明正在准备', await p.locator('.bd').getByText('准备中').first().isVisible()
    && await p.locator('.bd').getByText('正在核对脚本、设备与画面').first().isVisible());
  // 首轮从校正开始时先定位再搜索：搜索不能提前打勾，也不能说成跳过；第二轮起测种照常执行。
  const states = async (round, phase, locked) => { await p.evaluate(([round, phase, locked]) => window.__store.setState((s) => ({ task: { ...s.task, startPoint: 'correction', round, phase, searchSnapshot: undefined, locked: locked ? { id: '1', adv: 5, species: 493, shiny: 'square', nature: '内敛', ivs: [1, 1, 1, 1, 1, 1] } : undefined } })), [round, phase, locked]); await p.waitForTimeout(60); return p.locator('.bd-steps > li').evaluateAll((els) => els.slice(0, 3).map((e) => e.classList[0]).join()); };
  const got = [await states(1, 'correction', false), await states(1, 'search', false), await states(1, 'waitTrigger', true), await states(2, 'waitTrigger', true)];
  check('从校正开始的流程如实标出各步', got.join(' ') === 'skip,todo,cur skip,cur,todo skip,done,done done,done,done', got.join(' '));
  await ctx.close();
}
// 展开式流程在「本轮详情」里，换步动画在那里验证。换步动画只是表现：阶段连着到来、中途打断后，最终画面必须和关掉动效时逐像素位置一致，不留影子和撑高。
const openFlow = async (p) => {
  await p.click('[data-testid=run-detail]');
  await p.waitForFunction(() => { const m = document.querySelector('.run-detail'); return m && m.getAnimations({ subtree: true }).every((a) => a.playState !== 'running' || a.effect.getComputedTiming().iterations === Infinity); });
};
{
  const final = async (motion, gaps) => {
    const { ctx, p } = await open(1000, 720, `?scene=tid&page=tid&motion=${motion}`);
    await openFlow(p);
    const phases = ['search', 'advance', 'waitTrigger', 'naming', 'seedScript', 'search'];
    let ghosts = 0;
    for (const [i, phase] of phases.entries()) {
      await p.evaluate((phase) => window.__store.setState((s) => ({ task: { ...s.task, phase, phaseLabel: phase, phaseSince: null, progress: undefined } })), phase);
      await p.waitForTimeout(gaps[i]);
      ghosts = Math.max(ghosts, await p.locator('.step-ghost').count());
    }
    await p.waitForTimeout(1000);
    const boxes = await p.locator('.flow, .step, .step-b, .step-dot, .now h2, .past').evaluateAll((els) => els.map((el) => { const r = el.getBoundingClientRect(); return [r.top, r.left, r.width, r.height].map(Math.round).join(); }).join(' '));
    const left = await p.locator('.step-ghost').count(), min = await p.locator('.flow').evaluate((el) => el.style.minHeight);
    await ctx.close();
    return { boxes, left, min, ghosts };
  };
  const [still, slow, quick] = await Promise.all([final(0, [0, 0, 0, 0, 0, 0]), final(1, [700, 700, 700, 700, 700, 700]), final(1, [40, 90, 160, 20, 250, 60])]);
  check('换步动画播完后布局与关掉动效时一致，不留影子', [slow, quick].every((r) => r.boxes === still.boxes && !r.left && !r.min) && still.ghosts === 0 && quick.ghosts > 0,
    JSON.stringify([still, slow, quick].map(({ left, min, ghosts, boxes }) => ({ left, min, ghosts, same: boxes === still.boxes }))));
}
{
  const { ctx, p } = await open(1000, 720, '?scene=tid&page=tid&motion=3');
  await openFlow(p);
  const phase = (phase, more = {}) => p.evaluate(([phase, more]) => window.__store.setState((s) => ({ task: { ...s.task, phase, phaseLabel: `阶段 ${phase}`, capture: undefined, progress: undefined, ...more } })), [phase, more]);
  // 同一步里换阶段、走到下一步：淡出的是旧内容。React 会复用节点改写文字，影子留晚了就成了新内容。
  await phase('seedScript');
  await p.waitForTimeout(2600);
  await phase('capture');
  const first = await p.locator('.step-ghost').textContent().catch(() => '');
  await p.waitForTimeout(2600);
  await phase('search');
  const second = await p.locator('.step-ghost').textContent().catch(() => '');
  check('换步时淡出的是旧内容', first.includes('阶段 seedScript') && !first.includes('阶段 capture') && second.includes('阶段 capture') && !second.includes('阶段 search'), JSON.stringify({ first, second }));
  await ctx.close();
}
{
  // 后端先报等待触发，紧接着才给首份倒计时：卡片要一路长到最终高度，不能播完再跳一截。
  const { ctx, p } = await open(1000, 720, '?scene=tid&page=tid&motion=2');
  await openFlow(p);
  const jump = await p.evaluate(async () => {
    const st = window.__store, progress = st.getState().task.progress;
    const set = (patch) => st.setState((s) => ({ task: { ...s.task, ...patch } }));
    const frame = () => new Promise(requestAnimationFrame);
    set({ phase: 'advance', progress: undefined });
    await new Promise((r) => setTimeout(r, 1800));
    const h = [];
    set({ phase: 'waitTrigger' });
    const body = () => document.querySelector('[data-step=wait] .step-b').getBoundingClientRect().height;
    const t0 = performance.now();
    let sent = false;
    while (performance.now() - t0 < 2000) {
      await frame();
      if (!sent && performance.now() - t0 > 60) { sent = true; set({ progress }); await frame(); }
      h.push(body());
    }
    return { first: h[0], last: h.at(-1), max: Math.max(...h.slice(1).map((v, i) => Math.abs(v - h[i]))) };
  });
  check('展开途中到来的倒计时不让卡片跳高', jump.last > 150 && jump.first < 80 && jump.max < 45, JSON.stringify(jump));
  await ctx.close();
}
{
  const { ctx, p } = await open(1000, 720, '?scene=ocr&page=hunt');
  await p.evaluate(() => window.__store.setState((s) => ({ task: { ...s.task, status: 'stopped', phase: 'idle', progress: undefined,
    report: { runId: s.task.runId, round: 4, suggestions: [], code: 'shinyUnknown', outcome: 'unknown', title: '未能完成自动判闪', detail: '请核对当前游戏画面。', phase: 'ocr', candidateIds: [], evidence: [] } } })));
  await p.waitForTimeout(200);
  await p.click('[data-testid=run-detail]');
  check('判定未知停机时仍列出判闪阈值', /阈值 \d/.test(await p.locator('.run-detail [data-step=ocr]').innerText()));
  await ctx.close();
}
{
  const { ctx, p } = await open(854, 480, '?scene=tid&page=tid');
  // 样例的 TID 只跑过一轮，补足前几轮让页面长到需要滚动。
  await p.evaluate(() => window.__store.setState((s) => ({ task: { ...s.task, round: 9, history: Array.from({ length: 8 }, (_, i) => ({ runId: s.task.runId, round: 8 - i, kind: 'tid', outcome: 'notShiny', startedAt: 1, endedAt: 60_000, frozen: { delay: 50, strategy: 'fixed', scriptWaitFrames: 0 }, warnings: [], candidateCount: 0, researchCount: 0 })) } })));
  await openFlow(p);
  const page = p.locator('.run-detail .modal-b');
  const step = (phase) => p.evaluate((phase) => window.__store.setState((s) => ({ task: { ...s.task, phase } })), phase).then(() => p.waitForTimeout(150));
  const top = () => page.evaluate((el) => Math.round(el.scrollTop));
  await page.evaluate((el) => { el.scrollTop = el.scrollHeight; });
  const away = await top();
  await step('search');
  const kept = await top();
  await page.evaluate((el) => { el.scrollTop = 0; });
  await step('waitTrigger');
  const followed = await page.evaluate((el) => { const r = el.querySelector('.step.cur').getBoundingClientRect(), b = el.getBoundingClientRect(); return r.top >= b.top && r.bottom <= b.bottom + 1; });
  check('换步时跟随当前一步，翻到前几轮时不打断', away > 60 && kept > 0 && followed, JSON.stringify({ away, kept, followed }));
  // 跟到下一步时滚动立刻到位，由整条流程反向位移接住：换步的当下看上去还在原处，再平滑移过去。
  // 各步都留下几条经过，流程长到最后一步要滚动才看得见。
  await p.evaluate(() => window.__store.setState((s) => ({ task: { ...s.task, phase: 'seedScript',
    timeline: ['seedScript', 'search', 'waitTrigger'].flatMap((phase, k) => [1, 2].map((i) => ({ id: 900 + k * 2 + i, runId: s.task.runId, round: s.task.round, ts: Date.now(), phase, text: `经过 ${i}`, kind: 'info' }))) } })));
  await p.waitForTimeout(900);
  const glide = await page.evaluate(async (el) => {
    el.scrollTop = 0;
    const top = () => el.querySelector('.step-dot').getBoundingClientRect().top, was = top();
    window.__store.setState((s) => ({ task: { ...s.task, phase: 'naming' } }));
    for (let i = 0; i < 5 && !el.scrollTop; i++) await null;
    return { scrolled: Math.round(el.scrollTop), jump: Math.round(top() - was) };
  });
  check('跟到下一步时画面不跳', glide.scrolled > 10 && Math.abs(glide.jump) <= 2, JSON.stringify(glide));
  await ctx.close();
}
{
  const { ctx, p } = await open(854, 480, '?scene=guard&page=hunt');
  await p.locator('[data-testid=guard-candidate]').waitFor();
  await p.waitForTimeout(400);
  const got = await p.evaluate(() => { const c = document.querySelector('[data-testid=guard-candidate]').getBoundingClientRect(), f = document.querySelector('.report-f').getBoundingClientRect(); return { card: c.bottom, foot: f.top }; });
  check('小窗停机时匹配个体不被按钮栏盖住', got.card <= got.foot + 1, JSON.stringify(got));
  await ctx.close();
}
await Promise.all([[1000, 720], [854, 480], [1440, 900]].map(async ([w, h]) => {
  // 精灵停在标题旁时标题右移，不能盖住停止按钮；运行很久、文字最长时也一样。
  const { ctx, p } = await open(w, h, '?scene=capture&page=hunt');
  await p.evaluate(() => window.__store.setState((s) => ({ task: { ...s.task, phase: 'seedScript', capture: undefined, locked: undefined, startedAt: Date.now() - 40_000_000 } })));
  await p.waitForTimeout(900);
  const got = await p.evaluate(() => {
    const stop = document.querySelector('[data-testid=stop]'), r = stop.getBoundingClientRect(), box = document.querySelector('.live-page').getBoundingClientRect();
    return { free: [0.03, 0.25, 0.5, 0.97].every((k) => stop.contains(document.elementFromPoint(r.left + r.width * k, r.top + r.height / 2))), in: r.right <= box.right && r.bottom <= box.bottom, away: document.querySelector('.bd').dataset.away };
  });
  check(`${w}×${h} 停止按钮不被标题盖住`, got.free && got.in && got.away === 'false', JSON.stringify(got));
  await shot(p, `45-stop-${w}`);
  await ctx.close();
}));
{
  // 轮次多到放不下时，每跑完一轮只有新的那颗等球落位，其余的一直看得见，键盘焦点也不丢。
  const { ctx, p } = await open(1000, 720, '?scene=waiting&page=hunt');
  const round = (n) => p.evaluate((n) => window.__store.setState((s) => { const base = s.task.summary; return { task: { ...s.task, round: n, summary: { ...base, round: n },
    history: Array.from({ length: n - 1 }, (_, i) => ({ ...base, round: n - 1 - i, outcome: 'notShiny', actualDelay: 100, startedAt: 1, endedAt: 60_000 })) } }; }), n);
  const seen = () => p.locator('.bd-round[data-round]').evaluateAll((els) => els.map((el) => `${el.dataset.round}:${Number(getComputedStyle(el).opacity) > 0.9 ? 1 : 0}`).join(' '));
  await round(9);
  await p.waitForTimeout(2200);
  const got = [await seen()];
  await p.locator('.bd-round[data-round="8"]').focus();
  for (const n of [10, 11]) { await round(n); await p.waitForTimeout(300); got.push(await seen()); await p.waitForTimeout(2000); }
  got.push(await seen());
  const focus = await p.evaluate(() => document.activeElement?.getAttribute('data-round'));
  // 摆得下几轮由窗口宽度决定。各轮编号相连、以刚跑完的一轮结尾；换轮的当下只有它还没出现。
  const steady = got.every((line, k) => { const row = line.split(' '), last = [8, 9, 10, 10][k], fresh = k === 1 || k === 2; return row.length >= 3 && row.join(' ') === row.map((_, i) => { const n = last - row.length + 1 + i; return `${n}:${n === last && fresh ? 0 : 1}`; }).join(' '); });
  check('换轮时前几轮不闪空，键盘焦点还在原来那一轮', steady && focus === '8', `${got.join(' | ')}；焦点 ${focus}`);
  await ctx.close();
}
{
  // 停机结果要立刻看到：详情开着时停机，弹窗自己关掉，报告和返回按钮都在画面里。
  const { ctx, p } = await open(854, 480, '?scene=ocr&page=hunt');
  await p.click('[data-testid=run-detail]');
  const opened = await p.locator('.run-detail').count();
  await p.evaluate(() => window.__store.setState((s) => ({ task: { ...s.task, status: 'stopped', progress: undefined,
    report: { runId: s.task.runId, round: 4, suggestions: [], code: 'shinyFound', outcome: 'shiny', title: '检测到疑似闪光', detail: '对话间隔已达阈值，请于游戏内核对。', phase: 'ocr', candidateIds: [], evidence: Array.from({ length: 6 }, (_, i) => ({ label: `证据 ${i}`, value: '1' })) } } })));
  await p.waitForTimeout(1500);
  const got = await p.evaluate(() => { const box = document.querySelector('.live-page').getBoundingClientRect(), r = document.querySelector('.report-f .btn.primary').getBoundingClientRect(); return { open: document.querySelectorAll('.run-detail').length, back: r.top >= box.top && r.bottom <= box.bottom, shiny: !!document.querySelector('.bd-end[data-end=shiny]') }; });
  check('停机时本轮详情自动关闭，返回按钮在画面内', opened === 1 && got.open === 0 && got.back && got.shiny, JSON.stringify(got));
  // 返回配置后整窗配色要跟着还原。
  await p.locator('.report-f .btn.primary').click();
  await p.waitForTimeout(500);
  const left = await p.evaluate(() => [document.querySelector('.shell').className, document.querySelectorAll('.bd-canvas').length].join());
  check('返回配置后画布和配色一起撤掉', !/beads/.test(left) && left.endsWith(',0'), left);
  await ctx.close();
}
for (const w of [854, 1000, 1150]) {
  const { ctx, p } = await open(w, 720, '?scene=waiting&page=hunt');
  await p.evaluate(() => window.__store.setState((s) => ({ preferences: { ...s.preferences, monitorWidth: 600 } })));
  await p.waitForTimeout(500);
  const width = () => p.locator('.mon-wrap').evaluate((el) => Math.round(el.getBoundingClientRect().width));
  const before = await width();
  const box = await p.locator('.mon-wrap [role=separator]').boundingBox();
  await p.mouse.move(box.x + box.width / 2, box.y + 200);
  await p.mouse.down();
  await p.mouse.move(box.x + box.width / 2 - 6, box.y + 200, { steps: 3 });
  await p.mouse.up();
  await p.waitForTimeout(150);
  check(`${w} 宽运行页向左拖监看栏不会反而缩窄`, await width() >= before - 1, `${before} → ${await width()}`);
  await ctx.close();
}

// ═══════════ 7. 运行页布局：内容再高也不互相遮挡，返回按钮和画面始终可见，日志在自己的列表里跟随 ═══════════
await Promise.all([[1440, 900], [1150, 700], [1100, 720], [1000, 620], [900, 600], [854, 480]].map(async ([w, h]) => {
  const { ctx, p } = await open(w, h, '?scene=tid&page=tid');
  // SPEC-24：错过触发帧停机时，取名结果卡和停机报告同时出现，是内容最高的组合。
  await p.evaluate(() => window.__store.setState((s) => ({ task: { ...s.task, status: 'stopped',
    naming: { round: 1, status: 'skippedLate', targetTid: 123, triggerAdv: 393, actualAdv: 400, targetAdv: 511, waitedMs: 1000 },
    report: { runId: s.task.runId, round: 1, suggestions: [], code: 'error', title: '已错过触发帧', detail: '已错过触发帧 393，实际 Adv 400。', phase: 'naming', candidateIds: [],
      evidence: ['计划触发帧', '实际 Adv', '目标 Adv', 'delay'].map((label) => ({ label, value: '1' })) } } })));
  await p.waitForTimeout(400);
  const got = await p.evaluate(() => {
    const main = document.querySelector('.live-page');
    const box = main.getBoundingClientRect();
    // 报告比窗口高时，返回按钮仍贴在可见区域内。
    const back = [...main.querySelectorAll('.report-f .btn')].some((el) => { const r = el.getBoundingClientRect(); return r.top >= box.top && r.bottom <= box.bottom + 1; });
    // 页首、号码、报告和小结依次排开，任意两块都不相叠。
    const parts = ['.run-head', '.bd-no', '.report', '.bd-sum'].map((q) => [q, document.querySelector(q)?.getBoundingClientRect()]);
    const over = parts.filter(([, r]) => !r).map(([q]) => `缺${q}`);
    parts.forEach(([a, r], i) => parts.slice(i + 1).forEach(([b, s]) => {
      if (r && s && Math.min(r.right, s.right) - Math.max(r.left, s.left) > 1 && Math.min(r.bottom, s.bottom) - Math.max(r.top, s.top) > 1) over.push(`${a}×${b}`);
    }));
    const hit = [...main.querySelectorAll('button')].filter((el) => el.offsetParent).filter((el) => {
      el.scrollIntoView({ block: 'center' });
      const r = el.getBoundingClientRect();
      return !el.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
    }).map((el) => el.textContent);
    return { over, back, hit, stage: Math.round(document.querySelector('.mon-video .stage').getBoundingClientRect().height) };
  });
  check(`${w}×${h} 运行页内容不遮挡、画面不被压没`, !got.over.length && got.back && !got.hit.length && got.stage >= 149, JSON.stringify(got));
  await shot(p, `50-run-${w}x${h}`);
  // 火叶流程的日志：打开时停在最新一条，之后继续跟随。窗口再小，停止按钮也不用滚动就能点到。
  await p.evaluate(() => window.__store.setState((s) => ({ task: null, nav: { page: 'frlg', seq: Date.now() }, ui: { ...s.ui, game: 'frlg' },
    script: { status: 'running', canPause: false, recording: 'off' },
    logs: Array.from({ length: 300 }, (_, i) => ({ id: 90000 + i, ts: Date.now(), level: 'info', source: 'frlg', text: `日志 ${i}` })) })));
  await p.waitForTimeout(900);
  const log = () => p.evaluate(() => { const el = document.querySelector('.mon-wrap .fs-lines'); return { gap: Math.round(el.scrollHeight - el.scrollTop - el.clientHeight), h: el.clientHeight }; });
  const opened = await log();
  await p.evaluate(() => window.__store.setState((s) => ({ logs: [...s.logs, { id: 99999, ts: Date.now(), level: 'info', source: 'frlg', text: '最新' }] })));
  await p.waitForTimeout(200);
  const after = await log();
  check(`${w}×${h} 火叶日志有界并停在最新一条`, opened.gap <= 2 && after.gap <= 2 && after.h > 100 && after.h < h, JSON.stringify({ opened, after }));
  // 右边的字一直在变，场地里正在播的动画不能跟着重来。
  const replayed = await p.evaluate(async (lines) => {
    const names = [];
    document.querySelector('.fs-field').addEventListener('animationcancel', (e) => names.push(e.animationName));
    for (const [i, text] of lines.entries()) {
      window.__store.setState((s) => ({ logs: [...s.logs, { id: 100000 + i, ts: Date.now(), level: 'info', source: 'frlg', text }] }));
      await new Promise((done) => setTimeout(done, 150));
    }
    return names;
  }, ['原生第 0 轮，模式 0，Seed 7422，请求 1 ms', '实测 F1 1 ms、F2 2 ms', '原生第 1 轮，模式 0，Seed 7422，请求 1 ms', '甜甜香气推帧 163，固定段实耗 1 ms', '正在核对野生精灵与名称', '确认普通遭遇，使用球袋第一位']);
  check(`${w}×${h} 火叶运行页的字变化时场地不重播动画`, !replayed.length, replayed.join('、'));
  check(`${w}×${h} 火叶停止按钮不用滚动就能看到`, await inView(p, '[data-testid=frlg-stop]'), JSON.stringify(await p.locator('[data-testid=frlg-stop]').boundingBox()));
  await shot(p, `51-frlg-${w}x${h}`);
  await ctx.close();
}));

// ═══════════ 火叶：准备事项、不能选的目标、声音来源和运行历史，窄窗口下文字不溢出 ═══════════
await Promise.all([[1920, 1080], [1150, 900], [854, 480]].map(async ([w, h]) => {
  const { ctx, p } = await open(w, h, '?scene=setup&page=frlg&game=frlg');
  // 横向排不下的文字：内容比自己的框宽，或伸到容器外面。
  const spill = (box) => p.locator(box).first().evaluate((root) => {
    const edge = root.getBoundingClientRect();
    return [root, ...root.querySelectorAll('p, li, h3, b, label, .callout, .spk-why, .snd-row')].filter((el) => {
      const r = el.getBoundingClientRect();
      return r.width && (el.scrollWidth > el.clientWidth + 1 && getComputedStyle(el).display !== 'inline' || r.right > edge.right + 1 || r.right > innerWidth + 1);
    }).map((el) => el.textContent.slice(0, 40));
  });
  const fits = async (name, box) => { const over = await spill(box); check(`${w}×${h} ${name}文字不溢出`, !over.length && await noHScroll(p), over.join('｜')); };
  await p.waitForSelector('[data-testid=frlg-ready] li');
  await fits('火叶准备事项', '[data-testid=frlg-ready]');
  check(`${w}×${h} 火叶主按钮不用滚动就能点到`, await inView(p, '[data-testid=frlg-plan]'));
  await shot(p, `52-frlg-ready-${w}x${h}`);
  await p.click('[data-say=species]');
  await p.waitForTimeout(600);
  const surf = p.locator('[data-value="Surfing|Golbat"]'), marked = () => p.locator('.spk-why.warn-t').allInnerTexts();
  check(`${w}×${h} 火叶未经实机验证的目标可选并标明`, await surf.isEnabled() && (await marked()).some((t) => t.includes('未经实机验证')));
  await fits('火叶选目标', '[data-testid=stage-species]');
  const kind = (name) => p.getByRole('tablist', { name: '遭遇方式' }).getByRole('tab', { name }).click();
  await kind('定点');
  check(`${w}×${h} 火叶缺图的目标不可选并写明原因`, await p.locator('[data-value="Event|Ho-Oh"]').isDisabled() && (await p.locator('.spk-why').allInnerTexts()).some((t) => t.includes('凤王') && t.includes('图片')));
  await fits('火叶选定点', '[data-testid=stage-species]');
  await kind('野生');
  await p.click('[data-testid=frlg-location]');
  await p.fill('[data-testid=frlg-location]', '华蓝');
  await p.locator('.ss-list [role=option]').first().click();
  await p.fill('[data-testid=frlg-location]', '狩猎');
  const route = p.locator('.ss-list [role=option]').first();
  await route.click({ force: true });
  check(`${w}×${h} 火叶不能运行的地点点了也不换`, await route.getAttribute('aria-disabled') === 'true' && (await p.locator('[data-say=conds]').innerText()).includes('华蓝洞窟'));
  await shot(p, `53-frlg-target-${w}x${h}`);
  await p.keyboard.press('Escape');
  await p.click('[data-testid=stage-done]');
  await p.click('[data-say=run]');
  await p.waitForSelector('[data-testid=frlg-history] [data-run]');
  await fits('火叶运行方式与运行历史', '[data-testid=frlg-run-rows]');
  await p.locator('[data-run]').first().getByRole('button', { name: '导出第 7 轮的复现脚本' }).click();
  await p.waitForFunction(() => window.__store.getState().toasts.some((t) => t.text.includes('第 7 轮')));
  check(`${w}×${h} 火叶按轮导出复现脚本`, true);
  await p.click('[data-testid=chip-video]');
  await p.selectOption('#sound-device', 'sample-mic');
  await p.waitForSelector('[data-testid=frlg-sound-source] .callout');
  await fits('火叶声音来源', '[data-testid=frlg-sound-source]');
  await p.locator('[data-testid=frlg-sound-source] .callout').scrollIntoViewIfNeeded();
  check(`${w}×${h} 火叶静音提示能滚到`, await inView(p, '[data-testid=frlg-sound-source] .callout'));
  await shot(p, `54-frlg-sound-${w}x${h}`);
  await p.keyboard.press('Escape');
  // #104：默认机型 Switch 1 能选、能搜、能开始，各处都标明未经实机验证，停止按钮不被挤出窗口。
  await p.evaluate(() => window.__store.setState((s) => ({ frlgSaves: { active: '1', saves: [{ id: '1', name: '存档 1', game: 'fr_nx', tid: 0, sid: 0 }] }, ui: { ...s.ui, popover: null } })));
  await p.click('[data-say=species]');
  await p.waitForSelector('[data-testid=stage-species] [data-testid=frlg-target-unverified]');
  await p.fill('[data-testid=frlg-location]', '1号');
  await p.locator('.ss-list [role=option]').first().click();
  await p.click('[data-value="Grass|Rattata"]');
  const words = await p.locator('[data-testid=frlg-ready]').first().innerText();
  check(`${w}×${h} 火叶 Switch 1 能选目标并标明未经实机验证`, (await p.locator('[data-testid=frlg-target-name]').innerText()) === '小拉达' && words.includes('未经实机验证') && !words.includes('仅能搜索方案'));
  await fits('火叶 Switch 1 选目标', '[data-testid=stage-species]');
  await shot(p, `56-frlg-switch1-${w}x${h}`);
  await p.click('[data-testid=stage-done]');
  await p.click('[data-testid=frlg-plan]');
  await p.waitForSelector('[data-testid=frlg-unverified]');
  await p.waitForTimeout(700);
  check(`${w}×${h} 火叶 Switch 1 搜到方案后写明标记，仍能开始`, await inView(p, '[data-testid=frlg-run]') && await p.locator('[data-testid=frlg-run]').isEnabled());
  await p.click('[data-testid=frlg-run]');
  await p.waitForSelector('[data-testid=frlg-run-unverified]');
  await p.waitForTimeout(700);
  check(`${w}×${h} 火叶运行页写明标记，停止按钮不用滚动就能看到`, await inView(p, '[data-testid=frlg-run-unverified]') && await inView(p, '[data-testid=frlg-stop]'));
  await shot(p, `57-frlg-unverified-${w}x${h}`);
  await p.click('[data-testid=frlg-stop]');
  await p.waitForSelector('[data-testid=frlg-close]');
  await p.click('[data-testid=frlg-close]');
  // 日版只能搜御三家。其余仍可选，但写明原因，不说能搜索。
  await p.evaluate(() => window.__store.setState(() => ({ frlgSaves: { active: '1', saves: [{ id: '1', name: '存档 1', game: 'fr_jpn_nx', tid: 0, sid: 0 }] } })));
  await p.click('[data-say=species]');
  await p.waitForFunction(() => document.querySelector('[data-testid=frlg-ready]')?.textContent.includes('不能搜索方案'));
  const honest = !(await p.locator('[data-testid=frlg-ready]').first().innerText()).includes('仅能搜索方案');
  await p.getByRole('tablist', { name: '遭遇方式' }).getByRole('tab', { name: '定点' }).click();
  await p.click('[data-value="Starter|Bulbasaur"]');
  await p.waitForFunction(() => document.querySelector('[data-testid=frlg-ready]')?.textContent.includes('仅能搜索方案'));
  check(`${w}×${h} 火叶日版只有御三家写能搜索方案，其余写明原因`, honest && !(await p.locator('.spk-i:disabled').count()));
  await fits('火叶日版选目标', '[data-testid=stage-species]');
  await p.click('[data-testid=stage-done]');
  // 声音没听清与没读出来同时出现，各占一行。
  await p.evaluate(() => window.__store.setState((s) => ({ script: { status: 'running', canPause: false, recording: 'off' },
    logs: ['原生第 0 轮，模式 0，Seed 7422，请求 1 ms', '原生第 1 轮，模式 0，Seed 7422，请求 1 ms', '声音判闪，没听清：音频静音或音量过低，时长 9.603 秒', '第 1 轮能力没读出来，连续 1 轮']
      .map((text, i) => ({ id: 90000 + i, ts: Date.now(), level: 'info', source: 'frlg', text })) })));
  await p.waitForSelector('[data-testid=frlg-heard]');
  await p.waitForTimeout(900);
  await fits('火叶声音结果', '[data-testid=frlg-live]');
  check(`${w}×${h} 火叶有声音结果时停止按钮仍看得到`, await inView(p, '[data-testid=frlg-stop]'));
  await shot(p, `55-frlg-heard-${w}x${h}`);
  await ctx.close();
}));

console.log('\nconsole errors:', errs.length ? '\n' + errs.join('\n') : 'none');
const fails = results.filter((r) => !r.ok);
console.log(`\n${results.length - fails.length}/${results.length} passed`);
await b.close();
process.exit(fails.length || errs.length ? 1 : 0);
