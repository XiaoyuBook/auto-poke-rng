// 舞台时钟：出片与校验共用。页面里的时间只由这里推进，同一份脚本每次得到逐帧相同的画面。
// 定时器、Date 与动画帧由 Playwright 的 page.clock 从外部冻结和推进；CSS 动画与过渡走浏览器自己的时间轴，
// page.clock 管不到，由 pin 逐个暂停并摆到同一时刻。应用内不做虚拟时钟。

/** 浏览器启动参数。文字按整页栅格化，不留局部重绘的亚像素差别；关闭字形微调，字距与 Windows 上一致。 */
export const STAGE_ARGS = ['--disable-partial-raster', '--disable-lcd-text', '--font-render-hinting=none', '--disable-gpu-rasterization', '--disable-threaded-animation', '--disable-threaded-scrolling', '--disable-checker-imaging', '--disable-frame-rate-limit', '--disable-gpu-vsync'];

/** 装进页面：把正在播的 CSS 动画、过渡和 `animate()` 摆到页面时钟的当前时刻，返回这次有没有播完的。第一次见到的从零开始算。 */
function installPin() {
  const born = new WeakMap();
  const pin = () => {
    const now = performance.now();
    let ended = false;
    for (const a of document.getAnimations()) {
      const at = born.get(a) ?? now;
      if (at === 'done') continue;
      if (!born.has(a)) { born.set(a, now); a.pause(); }
      if (now - at < Number(a.effect?.getComputedTiming().endTime)) a.currentTime = now - at;
      else { born.set(a, 'done'); a.finish(); ended = true; }
    }
    return ended;
  };
  window.__pinAnimations = pin;
  // 页面加载期间没有人推进时钟，入场动画一开始就要停住，否则先播掉多少取决于加载快慢。
  for (const type of ['animationstart', 'transitionrun']) addEventListener(type, pin, true);
}

/**
 * 打开一个画面并冻结在 `start`，之后只有 `advance` 会让页面里的时间往前走。`url` 是带参数的完整地址。
 * 返回的 `errors` 收集脚本错误与加载失败：缺字体、缺帧图时两次截图可能一样地缺内容，必须单独核对。
 */
export async function openStage(browser, url, { width = 1440, height = 900, scale = 1, start = '2026-01-01T09:30:00+08:00' } = {}) {
  const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: scale, locale: 'zh-CN', timezoneId: 'Asia/Shanghai' });
  const page = await context.newPage();
  // 并发页面同时请求同一本地静态资源时，Windows Edge 的 HTTP 缓存偶发 ERR_CACHE_WRITE_FAILURE 导致图标丢失；
  // 禁用该页缓存后始终直连本地服务，避免并发写缓存竞态。
  const cdp = await context.newCDPSession(page);
  await cdp.send('Network.setCacheDisabled', { cacheDisabled: true });
  const errors = [], inflight = new Set();
  page.on('pageerror', (error) => errors.push(error.message));
  page.on('request', (request) => inflight.add(request));
  page.on('requestfinished', async (request) => {
    const status = (await request.response())?.status() ?? 0;
    if (status >= 400) errors.push(`${status} ${request.url()}`);
    inflight.delete(request);
  });
  page.on('requestfailed', (request) => {
    errors.push(`${request.failure()?.errorText ?? '请求失败'} ${request.url()}`);
    inflight.delete(request);
  });

  // 时钟冻结后，懒加载模块、样例画面和字体分片仍按真实网络到达。每推进一小段虚拟时间，都先等在途请求全部结束、
  // React 另起的渲染任务做完，再摆好动画、继续推进，使结果与网络快慢和调度先后无关。
  const settle = async () => {
    for (let i = 0; inflight.size && i < 400; i++) await page.waitForTimeout(25);
    if (inflight.size) throw new Error(`请求 10 秒未结束：${[...inflight].map((r) => r.url()).join('、')}`);
    await page.evaluate(async () => {
      const task = () => new Promise((done) => { const { port1, port2 } = new MessageChannel(); port1.onmessage = done; port2.postMessage(0); });
      // 元素尺寸变化要到真实的渲染帧才通知，晚到一步画布就按旧尺寸多画一帧。观察者按创建先后通知，自己最后一个建，轮到它时别人都已收到。
      const frame = () => new Promise((done) => { const last = new ResizeObserver(() => { last.disconnect(); done(); }); last.observe(document.documentElement); });
      await task();
      await document.fonts.ready;
      await frame();
      await task();
      // 播完的事件在下一个渲染帧派发，页面可能据此换内容，也要等到。
      if (window.__pinAnimations()) { await frame(); await task(); }
    });
  };
  /**
   * 推进 `ms` 毫秒，每 `step` 毫秒停下来等页面跟上。`ms` 可以带小数（每秒 30 帧时是 1000 / 30），零头留到下次一并推进。
   * React 在定时器回调之后才渲染，读到的时刻落在一步之内的哪里并不固定：逐帧截图用默认的 16，只看最终画面时用大步快进，
   * 核对倒计时末位时用 1。
   */
  let owed = 0;
  const advance = async (ms, step = 16) => {
    owed += ms;
    let left = Math.floor(owed);
    owed -= left;
    for (; left > 0; left -= step) { await page.clock.runFor(Math.min(step, left)); await settle(); }
  };

  await page.addInitScript(installPin);
  // 打开页面前就冻结，之后只由 runFor 推进。不先调 install：它会让时间按真实流速走到冻结为止，这几毫秒不固定，
  // 而动画帧按 16 毫秒对齐，起点差 1 毫秒，第一帧的步长就不同，球的走位会越差越远。
  await page.clock.pauseAt(new Date(start));
  await page.goto(url);
  // 画面上的匹配分数画在 canvas 上，不会触发网页字体加载，字体到达后也不重画。Windows 有 Cascadia Mono/Consolas，
  // 其他系统会回退到 MiSans：先加载好字体，等帧图解码（图片 onload，不是定时器）后再重发一次叠加层让 canvas 重画。
  await page.evaluate(() => Promise.all(['400 11px MiSans', '500 11px MiSans'].map((font) => document.fonts.load(font))));
  // 时钟已冻结，不能用按动画帧轮询的 waitForFunction；在 Node 侧有限次轮询。
  const ready = () => page.evaluate(() => !!window.__backend);
  for (let i = 0; i < 400 && !(await ready()); i++) await page.waitForTimeout(25);
  if (!(await ready())) throw new Error(`样例后端 10 秒未就绪：${url}`);
  await page.evaluate(async () => { await window.__backend.matcher.ready; window.__backend.pushOverlay(); });
  await settle();

  return {
    page, errors, advance,
    /** 点选择器命中的第一个元素。Playwright 自带的点击要靠动画帧判断元素是否停稳，时钟冻结时等不到。 */
    click: (selector) => page.locator(selector).first().evaluate((el) => el.click()).then(settle),
    /** 按讲解锚点取画面里的位置，单位 CSS 像素；不在画面里时为空。 */
    locate: (tour) => page.evaluate((tour) => {
      for (const el of document.querySelectorAll(`[data-tour="${tour}"]`)) {
        const { x, y, width, height } = el.getBoundingClientRect();
        if (width > 0 && height > 0 && x < innerWidth && x + width > 0 && y < innerHeight && y + height > 0) return { x, y, width, height };
      }
      return null;
    }, tour),
    shot: () => page.screenshot({ animations: 'allow', caret: 'hide' }),
    close: () => context.close(),
  };
}
