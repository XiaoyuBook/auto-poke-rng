// 视频画面的可复现校验：同一画面在相同的固定时钟下截图两次，字节必须一致；出片要用的讲解锚点必须在画面里。
// 先运行 npm run dev，再执行 npm run verify:video；地址可由参数或 BASE 指定，EDGE 指定 Chromium 路径，
// ONLY 只跑名称含某段文字的画面。不一致时两张截图写入 SCREENSHOT_DIR（默认 screenshots/）下的 video-determinism/。
// 时钟的冻结与推进见 stage-clock.mjs，出片脚本用同一份。
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright-core';
import { openStage, STAGE_ARGS } from './stage-clock.mjs';

const base = process.argv[2] ?? process.env.BASE ?? 'http://127.0.0.1:5173/';
const edge = process.env.EDGE ?? 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const out = join(process.env.SCREENSHOT_DIR ?? fileURLToPath(new URL('../screenshots/', import.meta.url)), 'video-determinism');
const SEED = 'seed0=52894F4C57C832DD&seed1=FB09215F46310E06';

/**
 * 每个画面：地址参数，要点的东西（选择器，依次点），点完再放多久（毫秒），画面里要有的锚点。
 * 锚点清单与 README「制作视频」一致，改版时在这里一并核对。带 `motion` 的按正常动效回放，其余关闭动效。
 */
const HUNT = 'hunt-target hunt-options hunt-item-eye hunt-item-scripts hunt-item-timing hunt-item-more hunt-start';
const RUN = 'run-hero run-locked run-timeline run-rounds run-actionbar monitor-video monitor-log';
const RECORDS = 'records-filter records-rounds records-export record-log';
const VIEWS = {
  '定点配置': { q: 'scene=setup', tour: `shell-game-switcher nav-hunt nav-tid nav-static nav-capture nav-iv nav-ocr nav-label nav-script nav-records device-dock monitor-video ${HUNT}` },
  '定点配置，点开测种配置': { q: 'scene=setup', click: ['[data-topic=eye]'], tour: `${HUNT} hunt-stage` },
  '测种配置弹窗': { q: 'scene=setup', click: ['[data-topic=eye]', '[data-testid=seed-config-edit]'], tour: 'seed-editor seed-score seed-threshold seed-timing' },
  '定点等待触发': { q: 'scene=waiting', tour: RUN },
  '运行时翻看其他页': { q: 'scene=waiting&page=static', tour: 'shell-beacon' },
  '定点停机报告': { q: 'scene=guard', tour: 'run-report run-timeline run-stats run-rounds' },
  '御三家等待选择': { q: 'scene=starter', tour: RUN },
  'TID 配置': { q: 'scene=setup&page=tid', tour: 'tid-target tid-pool tid-options tid-item-eye tid-item-scripts tid-item-timing tid-item-more tid-start' },
  'TID 等待取名': { q: 'scene=tid', tour: RUN },
  'TID 取名完成': { q: 'scene=tidDone', tour: 'tid-result run-report run-timeline run-stats' },
  '独立 ID 表': { q: `scene=setup&page=tid&view=id-table&${SEED}`, click: ['[data-testid=tid-table-generate]'], after: 1500, tour: 'idt-seed idt-range idt-targets idt-generate idt-rows' },
  '定点数据': { q: `scene=setup&page=static&${SEED}`, click: ['[data-testid=generate]'], after: 1500, tour: 'static-seed static-save static-item-species static-item-range static-item-lead static-item-filter static-generate static-one static-rows' },
  '测种': { q: 'scene=setup&page=capture', tour: 'capture-beads capture-config capture-score capture-go' },
  '个体值计算': { q: 'scene=setup&page=iv', tour: 'iv-species iv-levels iv-abacus iv-nature iv-characteristic iv-hidden-power iv-calculate' },
  '脚本': { q: 'scene=setup&page=script', tour: 'script-name script-edit script-code script-go' },
  'OCR 区域': { q: 'scene=setup&page=ocr', tour: 'canvas ocr-now ocr-regions ocr-go' },
  '搜图标签': { q: 'scene=setup&page=label', tour: 'canvas label-list label-name label-template label-method label-test label-save label-new label-use' },
  '轮次记录': { q: 'scene=guard&page=records', tour: `${RECORDS} record-summary record-steps record-numbers record-seed record-report` },
  '候选快照': { q: 'scene=guard&page=records&view=cands', tour: `${RECORDS} record-one record-rows` },
  '火叶一键乱数': { q: 'scene=setup&page=frlg&game=frlg', tour: 'nav-frlg frlg-species frlg-conds frlg-plan frlg-run hunt-start' },
  '回放：点「开始」起演': { q: 'scene=setup&play=shiny', click: ['[data-testid=start]'], motion: 1, after: 2000, tour: RUN },
  '回放：出闪停机': { q: 'scene=setup&play=shiny&from=ocr', motion: 1, after: 5000, tour: 'run-report run-timeline' },
  '回放：手动测种': { q: 'scene=setup&page=capture&play=solved', click: ['[data-testid=capture-seed]'], motion: 1, after: 3000, tour: 'capture-beads capture-go' },
};

mkdirSync(out, { recursive: true });
const browser = await chromium.launch({ executablePath: edge, args: STAGE_ARGS });
let failed = 0;

async function capture({ q, click = [], after = 0, motion = 0, tour }) {
  const stage = await openStage(browser, `${base}?${q}&mode=record&motion=${motion}`);
  // 关闭动效时只看最终画面，大步快进；按正常动效回放时逐帧走。
  const step = motion ? 16 : 100;
  await stage.advance(2800, step);
  for (const selector of click) { await stage.click(selector); await stage.advance(600, step); }
  await stage.advance(after, step);
  // 最后 200 ms 按 1 ms 推进，让每个定时器都恰好落在步末，倒计时无论何时渲染都读到同一时刻。
  await stage.advance(200, 1);
  const lost = [];
  for (const name of tour.split(' ')) if (!(await stage.locate(name))) lost.push(name);
  const state = await stage.page.evaluate(() => ({
    // 成片里不能出现「样例」字样，包括悬停提示和读屏文字。
    sample: [...document.querySelectorAll('.shell, .shell *')].flatMap((el) => [...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.data).concat(el.getAttribute('title') ?? '', el.getAttribute('aria-label') ?? '')).filter((text) => text.includes('样例')),
    motion: document.documentElement.style.getPropertyValue('--motion-scale'),
  }));
  const shot = await stage.shot();
  await stage.close();
  return { shot, state, lost, errors: stage.errors };
}

// 同一段文字偶尔以不同的亚像素位置栅格化（多见于吸顶表头和倒计时），肉眼不可见，单个像素却能差上百个色阶。
// 半个像素的错位只在笔画边上搬动亮度，5×5 的平均值差不过二十几；换一个数字、挪动一个像素都在 45 以上。
// 它也只沿着笔画边缘出现，连不成片：只要有一块 7×7 的方块全都变了，就是颜色或亮度不同，差得再少也不放过。
const NOISE = 32, PATCH = 7;
const alike = (diff) => diff.mean <= NOISE && !diff.solid;
async function pixelDiff(a, b) {
  const page = await browser.newPage();
  const result = await page.evaluate(async ([a, b, patch]) => {
    const load = async (base64) => {
      const img = new Image();
      img.src = `data:image/png;base64,${base64}`;
      await img.decode();
      const canvas = new OffscreenCanvas(img.width, img.height);
      const g = canvas.getContext('2d');
      g.drawImage(img, 0, 0);
      return { w: img.width, h: img.height, d: g.getImageData(0, 0, img.width, img.height).data };
    };
    const [p, q] = await Promise.all([load(a), load(b)]);
    if (p.w !== q.w || p.h !== q.h) return { changed: Infinity, mean: Infinity, solid: true };
    let changed = 0, mean = 0;
    // 记录每个像素在各 RGB 通道的增减方向（6 位掩码）：同向变化连成 patch×patch 才算成片变色，
    // 汉字亚像素微移时笔画左右边缘正负交替，不会形成同向方块，但整块微弱变色仍会触发。
    const signs = new Uint8Array(p.w * p.h);
    for (let i = 0; i < p.d.length; i += 4) {
      if (p.d[i] === q.d[i] && p.d[i + 1] === q.d[i + 1] && p.d[i + 2] === q.d[i + 2]) continue;
      changed++;
      let bits = 0;
      for (let c = 0; c < 3; c++) {
        const d = p.d[i + c] - q.d[i + c];
        if (d > 0) bits |= 1 << (c * 2);
        else if (d < 0) bits |= 1 << (c * 2 + 1);
      }
      signs[i / 4] = bits;
      const x = (i / 4) % p.w, y = Math.floor(i / 4 / p.w);
      for (let c = 0; c < 3; c++) {
        let sum = 0, n = 0;
        for (let v = Math.max(0, y - 2); v <= Math.min(p.h - 1, y + 2); v++) for (let u = Math.max(0, x - 2); u <= Math.min(p.w - 1, x + 2); u++) {
          const k = (v * p.w + u) * 4 + c;
          sum += p.d[k] - q.d[k];
          n++;
        }
        mean = Math.max(mean, Math.abs(sum / n));
      }
    }
    // 以每个像素为右下角的同向全变方块最大能有多大，任一通道方向够到 patch 就是连成了片。
    let solid = false;
    for (let bit = 1; bit < 64 && !solid; bit <<= 1) {
      const side = new Uint16Array(p.w * p.h);
      for (let y = 0, k = 0; y < p.h && !solid; y++) for (let x = 0; x < p.w; x++, k++) {
        if (!(signs[k] & bit)) continue;
        side[k] = x && y ? 1 + Math.min(side[k - 1], side[k - p.w], side[k - p.w - 1]) : 1;
        if (side[k] >= patch) { solid = true; break; }
      }
    }
    return { changed, mean: Math.round(mean), solid };
  }, [a.toString('base64'), b.toString('base64'), PATCH]);
  await page.close();
  return result;
}

function check(name, ok, detail = '') {
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? `：${detail}` : ''}`);
  if (!ok) failed++;
}

async function verify(name, view) {
  const a = await capture(view), b = await capture(view);
  const { sample, motion } = a.state, { lost } = a;
  check(`${name} 视频参数生效，锚点齐全`, !sample.length && motion === String(view.motion ?? 0) && !lost.length,
    [sample.length && `出现样例字样：${sample.join('、')}`, lost.length && `画面里没有 ${lost.join('、')}`, `动效倍率 ${motion}`].filter(Boolean).join('；'));
  check(`${name} 无页面脚本错误，资源全部加载`, !a.errors.length && !b.errors.length, [...a.errors, ...b.errors].join(' | '));
  if (a.shot.equals(b.shot)) return check(`${name} 两次截图一致`, true, `字节相同，${a.shot.length} 字节`);
  const diff = await pixelDiff(a.shot, b.shot);
  const same = alike(diff);
  if (!same) {
    writeFileSync(join(out, `${name}-a.png`), a.shot);
    writeFileSync(join(out, `${name}-b.png`), b.shot);
  }
  check(`${name} 两次截图一致`, same, same
    ? `仅有亚像素栅格差别，${diff.changed} 个像素，局部平均最多差 ${diff.mean}`
    : `${diff.changed} 个像素不同，局部平均最多差 ${diff.mean}${diff.solid ? '，已连成片' : ''}，已保存到 ${join(out, name)}-a.png 与 -b.png`);
}

/**
 * 校验本身也要可信：倒计时末位差 100 毫秒、一小块地方略微变色，都必须认得出来；
 * 文字只错开不到半个像素则属栅格差别，不能误报。
 */
async function selfCheck() {
  const stage = await openStage(browser, `${base}?scene=waiting&mode=record&motion=0`);
  await stage.advance(1000, 100);
  await stage.advance(200, 1);
  const was = await stage.shot();
  const against = async (style) => {
    const tag = await stage.page.addStyleTag({ content: style });
    const diff = await pixelDiff(was, await stage.shot());
    await tag.evaluate((el) => el.remove());
    return diff;
  };
  const tint = await against('body::after { content: ""; position: fixed; left: 40%; top: 40%; width: 24px; height: 24px; background: rgba(255, 255, 255, 0.02); z-index: 99; }');
  check('一小块地方略微变色认得出不同', tint.changed > 0 && !alike(tint), `${tint.changed} 个像素，局部平均最多差 ${tint.mean}`);
  const nudge = await against('.run-meta { transform: translateX(0.3px); }');
  check('文字错开不到半个像素仍视为一致', nudge.changed > 0 && alike(nudge), `${nudge.changed} 个像素，局部平均最多差 ${nudge.mean}`);
  await stage.advance(100, 1);
  const later = await pixelDiff(was, await stage.shot());
  await stage.close();
  check('相差 100 毫秒的两帧认得出不同', !alike(later), `局部平均最多差 ${later.mean}`);
}

const views = Object.entries(VIEWS).filter(([name]) => name.includes(process.env.ONLY ?? ''));
try {
  // 各画面的时钟彼此独立，几个一起跑不影响结果。
  const queue = [...views];
  await selfCheck();
  await Promise.all(Array.from({ length: 6 }, async () => { for (let next = queue.shift(); next; next = queue.shift()) await verify(...next); }));
} finally {
  await browser.close();
}
console.log(failed ? `\n${failed} 项未通过` : `\n${views.length} 个画面全部可复现`);
process.exit(failed ? 1 : 0);
