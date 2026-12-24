/** canvas 绘制用的语义色。canvas 读不到 CSS 变量，取值与 styles.css 的 :root 保持一致。 */
export const PALETTE = {
  sig: '#4dc8ff',
  gold: '#ffd23f',
  warn: '#ff9a4d',
  bad: '#ff7f8a',
  good: '#4fe0ab',
  linkSoft: 'rgba(94, 164, 255, 0.6)',
} as const;
