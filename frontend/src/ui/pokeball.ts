import { css, type RGB } from './paint';

/** 一颗大精灵球。俯看一点点，腰带是往下弯的弧线。圆心在 (x, y)，`tilt` 是整颗转过的角度（弧度）。 */
type G = CanvasRenderingContext2D;
const INK = '#2b2038', DEEP: RGB = [60, 20, 60];

export function drawPokeball(g: G, x: number, y: number, r: number, { tilt, top }: { tilt: number; /** 上半的颜色。 */ top: RGB }) {
  if (r < 0.6) return;
  const bend = r * 0.2, belt = r * 0.135;
  g.save();
  g.translate(x, y);
  g.rotate(tilt);
  const bowl = new Path2D();
  bowl.arc(0, 0, r, 0, Math.PI * 2);
  g.fillStyle = '#ffffff';
  g.fill(bowl);
  g.save();
  g.clip(bowl);
  g.fillStyle = 'rgba(96, 88, 158, 0.24)';
  g.beginPath(); g.arc(0, 0, r * 1.02, 0, Math.PI * 2); g.arc(-r * 0.2, -r * 0.18, r * 1.04, 0, Math.PI * 2, true); g.fill();
  g.restore();
  g.save();
  const cap = new Path2D();
  cap.arc(0, 0, r, Math.PI, 0); cap.ellipse(0, 0, r, bend, 0, 0, Math.PI); cap.closePath();
  g.fillStyle = css(top); g.fill(cap);
  g.save();
  g.clip(cap);
  g.fillStyle = css(DEEP, 0.17);
  g.beginPath(); g.arc(0, 0, r * 1.02, 0, Math.PI * 2); g.arc(-r * 0.2, -r * 0.12, r * 1.02, 0, Math.PI * 2, true); g.fill();
  g.fillStyle = 'rgba(255, 255, 255, 0.42)';
  g.beginPath(); g.ellipse(-r * 0.42, -r * 0.56, r * 0.25, r * 0.135, -0.62, 0, Math.PI * 2); g.fill();
  g.restore();
  g.strokeStyle = INK; g.lineWidth = belt;
  g.save(); g.beginPath(); g.arc(0, 0, r, 0, Math.PI * 2); g.clip();
  g.beginPath(); g.ellipse(0, 0, r * 1.01, bend, 0, 0, Math.PI); g.stroke();
  g.restore();
  g.restore();
  g.fillStyle = INK; g.beginPath(); g.arc(0, bend, r * 0.29, 0, Math.PI * 2); g.fill();
  g.fillStyle = '#ffffff'; g.beginPath(); g.arc(0, bend, r * 0.19, 0, Math.PI * 2); g.fill();
  g.fillStyle = 'rgb(223, 227, 242)'; g.beginPath(); g.arc(0, bend, r * 0.125, 0, Math.PI * 2); g.fill();
  g.restore();
}
