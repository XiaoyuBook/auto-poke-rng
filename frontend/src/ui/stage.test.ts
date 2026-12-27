import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import type { PreflightItem } from '../contract/types';
import { fileName } from '../lib/format';
import { bad, LaunchCheck, Sentence, SlotString, type Say } from './stage';

const seeded = (seed: number) => { let x = seed; return (max: number) => { x = (Math.imul(x, 1664525) + 1013904223) >>> 0; return (x >>> 8) % max; }; };
const plain = (html: string) => html.replace(/<[^>]*>/g, '').replace(/&quot;/g, '"').replace(/&amp;/g, '&');

const IDS = ['target', 'parameters', 'delay', 'video', 'easycon', 'seedConfig', 'transitionConfig', 'shiny', 'reverse', 'ocr'];
type Case = { checks: PreflightItem[]; values: Partial<Record<string, string>> };
function draw({ checks, values }: Case) {
  const missing = checks.filter((p) => p.required && p.status === 'missing');
  const html = renderToStaticMarkup(createElement(LaunchCheck, {
    id: 'c', testId: 'check', listId: 'list', checks, values, missing, ready: checks.filter((p) => p.required && p.status === 'ok').length,
    idle: { text: '启动条件已就绪', tone: 'ok' }, onFix: () => {}, direct: true,
  }));
  const rows = html.split('<div class="check"').slice(1).map((part) => ({
    label: plain(/<span class="ck-l">(.*?)<\/small>/.exec(part)![1].split('<small')[0]).replace('（可选）', ''),
    say: plain(/<small[^>]*>(.*?)<\/small>/.exec(part)![1]), title: /<small[^>]*title="([^"]*)"/.exec(part)![1],
    issue: part.includes('class="issue"'), fix: /data-fix="([^"]*)"/.exec(part)?.[1],
  }));
  return { html, rows, missing };
}

// SPEC-15/22：玩家据此判断还差什么、将用什么启动。三条不变量：未就绪的写原因、已就绪的写取值且绝不写原因、要处理的排在前面。
// 原反例：已就绪的视频源写着「视频源未就绪，或已更换」；缺的一项排在十来行之后，须滚动才看得到。
it.each([2, 23, 20261226])('启动检查：未就绪的写原因，已就绪的写取值，待处理的排在最前 seed=%i', (seed) => {
  const n = seeded(seed);
  for (let round = 0; round < 200; round += 1) {
    const checks = IDS.filter(() => n(3) > 0).map((id, i): PreflightItem => {
      const status = (['ok', 'missing', 'warn'] as const)[round ? n(3) : 0];
      return { id, label: `第${i}项`, group: 'device', required: n(4) > 0, status, why: `原因${i}`, ...(status !== 'ok' && n(2) ? { detail: `详情${i}` } : {}),
        ...(status !== 'ok' && n(3) ? { fix: { kind: 'pickScript', slot: 'shiny' } as const } : {}) };
    });
    const values = Object.fromEntries(checks.filter(() => n(3) > 0).map((p) => [p.id, n(6) ? `取值-${p.id}` : '']));
    const { html, rows, missing } = draw({ checks, values }), ctx = `第 ${round} 次`;
    const rank = (p: PreflightItem) => (p.required && p.status === 'missing' ? 0 : p.status !== 'ok' ? 1 : 2);
    const order = [0, 1, 2].flatMap((want) => checks.filter((p) => rank(p) === want));
    expect(rows.map((r) => r.label), ctx).toEqual(order.map((p) => p.label));
    order.forEach((p, i) => {
      expect(rows[i].say, `${ctx} ${p.label}`).toBe(p.status === 'ok' ? values[p.id] || '已就绪' : p.detail ?? p.why);
      expect(rows[i].title, `${ctx} ${p.label}`).toBe(rows[i].say);
      expect(rows[i].issue, `${ctx} ${p.label}`).toBe(p.status !== 'ok');
      expect(rows[i].fix, `${ctx} ${p.label}`).toBe(p.status !== 'ok' && (p.fix || p.id === 'transitionConfig') ? p.id : undefined);
    });
    const head = plain(html.split('ab-check-chev')[0]);
    if (missing.length === 1) expect(head, ctx).toContain(`尚缺 1 项：${missing[0].label}`);
    else expect(head, ctx).toContain(missing.length ? `尚缺 ${missing.length} 项` : '启动条件已就绪');
    // 只差一项时不展开清单也能补齐，多于一项时须展开后逐项处理。
    expect(html.includes('data-testid="blocker-direct"'), ctx).toBe(missing.length === 1 && !!missing[0].fix);
  }
});

// 清单里的一句话由若干半句组成：没有内容的半句不留下多余的逗号，出问题的半句单独标出。
it.each([5, 41, 20261226])('清单的一句话逐段用逗号相接，只有出问题的半句标出 seed=%i', (seed) => {
  const n = seeded(seed);
  for (let round = 0; round < 300; round += 1) {
    const say: Say[] = Array.from({ length: n(6) }, (_, i) => ([false, undefined, `平常${i}`, bad(`有误${i}`), ''] as const)[n(5)]);
    const shown = say.filter((x): x is string | { bad: string } => !!x).map((x) => (typeof x === 'string' ? x : x.bad));
    const html = renderToStaticMarkup(createElement(Sentence, { say }));
    expect(plain(html)).toBe(shown.join('，'));
    expect([...html.matchAll(/<span class="no">(.*?)<\/span>/g)].map((m) => m[1].replace('，', ''))).toEqual(shown.filter((x) => x.startsWith('有误')));
  }
});

it('脚本的珠串写出选用的文件，未启用与有误各有说明', () => {
  const html = renderToStaticMarkup(createElement(SlotString<'a' | 'b' | 'c'>, { slot: 'b', onPick: () => {}, slots: [
    { key: 'a', label: '测种', value: '目录/甲.txt' }, { key: 'b', label: '过帧' }, { key: 'c', label: '撞闪', value: '乙.txt', bad: '乙（不可用）' },
  ] }));
  expect([...html.matchAll(/<b>(.*?)<\/b><small[^>]*>(.*?)<\/small>/g)].map((m) => [m[1], m[2]])).toEqual([['测种', fileName('目录/甲.txt')], ['过帧', '未启用'], ['撞闪', '乙（不可用）']]);
  expect(html.match(/aria-current="true"[^>]*data-slot="(\w)"/)?.[1]).toBe('b');
});
