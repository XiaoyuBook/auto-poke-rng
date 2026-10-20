// Read-only presentation of native V2 observations. Nothing here feeds back
// into calibration, predicts a landing, or imports the legacy voting rules.
const axis = [-4, -3, -2, -1, 0, 1, 2, 3, 4];
const integer = value => Number.isSafeInteger(value);
function request(value) {
  if (!value || !['seed_ms', 'f1', 'tv', 'f2'].every(key => integer(value[key]) && value[key] >= 0)
      || value.seed_ms < 1 || typeof value.menu !== 'boolean') return null;
  return { seedMs: value.seed_ms, f1: value.f1, tv: value.tv, f2: value.f2, menu: value.menu };
}
const key = value => JSON.stringify(value);
const fittedAxis = values => {
  const step = Math.max(1, Math.ceil(Math.max(4, ...values.map(Math.abs)) / 4));
  return axis.map(value => value * step);
};

class FrlgV2Bingo {
  constructor() { this.rows = new Map(); this.epoch = 0; this.latest = 0; this.current = null; this.scope = null; this.tv = false; }
  start(row) {
    const sent = request(row?.request);
    if (!sent || !integer(row.seq) || row.seq <= this.epoch || row.seq < this.latest || this.rows.has(row.seq)) return this.snapshot();
    this.latest = row.seq; this.scope = sent; this.tv ||= sent.tv > 0;
    this.current = { seq: row.seq, request: sent, pending: true };
    return this.snapshot();
  }
  observe(decision) {
    const epoch = integer(decision.evidence_epoch_start) ? decision.evidence_epoch_start
      : integer(decision.run_attempts) ? decision.attempts - decision.run_attempts : this.epoch;
    if (!integer(epoch) || epoch < 0 || !integer(decision.attempts) || epoch > decision.attempts || epoch < this.epoch || decision.attempts < this.latest) return this.snapshot();
    if (epoch > this.epoch) { this.rows.clear(); this.current = null; this.epoch = epoch; }
    this.latest = decision.attempts;
    const sent = request(decision.last_executed_request), next = request(decision.next_request);
    this.scope = (decision.attempts > this.epoch ? sent || next : next || sent) || this.scope; this.tv ||= !!(sent?.tv || next?.tv);
    if (sent && decision.attempts > this.epoch && decision.round_id === `attempt-${decision.attempts}` && decision.observation) {
      const evidence = decision.observation;
      const resolved = evidence.joint_known === true && evidence.confidence === 'independent_landing'
        && [evidence.adv_error, evidence.q, evidence.r].every(integer);
      const success = decision.action === 'SUCCESS' || decision.state === 'SUCCESS';
      this.current = { seq: decision.attempts, request: sent, pending: false, success,
        resolved: resolved && !success, seed: !success && evidence.seed_index_known !== false && integer(evidence.seed_error) ? evidence.seed_error : null,
        total: resolved && !success ? evidence.adv_error : null, q: resolved && !success ? evidence.q : null,
        phase: resolved && !success ? evidence.r : null, confidence: evidence.confidence };
      this.tv ||= resolved && evidence.q !== 0;
      this.rows.set(this.current.seq, this.current);
    }
    return this.snapshot();
  }
  snapshot() {
    for (const seq of this.rows.keys()) if (seq <= Math.max(this.epoch, this.latest - 24)) this.rows.delete(seq);
    if (!this.scope) return null;
    const rows = [...this.rows.values()].filter(row => key(row.request) === key(this.scope));
    const points = rows.filter(row => row.resolved && row.seed !== null);
    const seeds = fittedAxis(points.map(row => row.seed)), frames = fittedAxis(points.map(row => row.phase));
    const counts = new Map();
    for (const row of points) {
      const id = `${row.seed}:${row.phase}`;
      counts.set(id, { seed: row.seed, frame: row.phase, count: (counts.get(id)?.count || 0) + 1, marker: '' });
    }
    const grid = seeds.map(seed => frames.map(frame => counts.get(`${seed}:${frame}`) || { seed, frame, count: 0, marker: '' }));
    const extra = [...counts.values()].filter(cell => !seeds.includes(cell.seed) || !frames.includes(cell.frame));
    if (extra.length) grid.push(extra);
    const current = this.current, located = !!current?.resolved && current.seed !== null;
    const circles = rows.filter(row => row.resolved);
    // Whole-circle bars keep their actual integer q (including q=23), rather
    // than assigning a far observation to a nearby tick or the target centre.
    const circleValues = [...new Set([-2, -1, 0, 1, 2, ...circles.map(row => row.q)])].sort((a, b) => a - b);
    const cells = circleValues.map(frame => ({ seed: 0, frame, count: circles.filter(row => row.q === frame).length, marker: '' }));
    return { version: 2, source: 'calibration_v2', observed: !!current || rows.length > 0, axis, axes: { seed: seeds, frame: frames }, seedText: [], grid,
      reverseCount: rows.filter(row => !row.success).length, confirmedCount: circles.length,
      unconfirmedCount: rows.filter(row => !row.resolved && !row.success).length,
      outsideCount: points.filter(row => Math.abs(row.seed) > 4 || Math.abs(row.phase) > 4).length,
      scope: { window: 24, request: this.scope, completed: rows.length, plotted: points.length,
        unlocated: circles.length - points.length, successes: rows.filter(row => row.success).length },
      current: { seed: located ? current.seed : 0, frame: located ? current.phase : 0,
        hitSeed: integer(current?.seed) ? current.seed : 0, hitFrame: integer(current?.total) ? current.total : 0,
        inRange: located, inDeadZone: false, confirmed: !!current?.resolved, hasPoint: located,
        seedKnown: integer(current?.seed), frameKnown: integer(current?.total), pending: !!current?.pending, success: !!current?.success,
        reason: current?.success ? '已确认目标出闪，本轮无需反查' : current?.pending ? '本轮执行中，等待新的反查落点'
          : located ? '独立反查已确定实际落点' : current?.resolved ? '实际 Seed 索引存在别名，二维坐标尚未确定' : '候选尚未唯一确定，未计入落点分布' },
      context: { seedTolerance: 0, targetIndex: 0, seedMaxIndex: 0, game: 0, seedMode: 0, enterTv: this.tv, tvFrameCost: 313 },
      stable: { type: 0, count: 0, threshold: 0, seed: 0, frame: 0, result: false }, count: points.length,
      tv: { enabled: this.tv, current: integer(current?.q) ? current.q : 0, hasCurrent: !!current?.resolved,
        prediction: 0, radius: -1, counts: cells.map(cell => cell.count), cells } };
  }
}
module.exports = { FrlgV2Bingo, calibrationRequest: request };
