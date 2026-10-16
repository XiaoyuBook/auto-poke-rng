const { RuntimeClient } = require('./runtime-client.cjs');
const fs = require('node:fs');
const { runtimeExecutable } = require('./runtime-path.cjs');

const METHODS = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14];
const validImage = value => typeof value === 'string' && /^[A-Za-z0-9+/]+={0,2}$/.test(value)
  && Buffer.byteLength(value, 'base64') <= 12 * 1024 * 1024;
const validRect = value => value && ['x', 'y', 'width', 'height'].every(key => Number.isSafeInteger(value[key]))
  && value.x >= 0 && value.y >= 0 && value.width > 0 && value.height > 0;

class ImageLabelMatcher {
  constructor({ executable, createClient = options => new RuntimeClient(options) } = {}) {
    this.executable = runtimeExecutable(executable);
    this.createClient = createClient;
    this.workers = new Set(); this.closed = false;
  }
  get children() { return new Set([...this.workers].map(worker => worker.client.child).filter(Boolean)); }
  async match({ imageBase64, label } = {}) {
    if (!validImage(imageBase64) || !validImage(label?.imageBase64)) throw Error('匹配图像无效或过大。');
    if (!METHODS.includes(label.searchMethod) || !Number.isFinite(label.threshold)
      || !validRect(label.range) || !validRect(label.target)) throw Error('匹配参数无效。');
    if (this.closed) throw Error('图像匹配服务已关闭。');
    let worker = [...this.workers].find(worker => !worker.busy);
    if (!worker && this.workers.size >= 2) throw Error('图像匹配正在进行，请稍后再试。');
    if (!fs.existsSync(this.executable)) throw Error('图像匹配原生运行时尚未构建，请先运行 npm run build:runtime。');
    if (!worker) {
      worker = { client: this.createClient({ role: 'image', executable: this.executable, maxResponseLength: 64 * 1024 }), busy: false, cancel: null };
      this.workers.add(worker);
    }
    worker.busy = true;
    const cancelled = new Promise((_, reject) => { worker.cancel = reject; });
    // The deadline includes startup as well as matching. RuntimeClient owns
    // JSONL validation, process supervision and restart after an idle crash.
    const timer = setTimeout(() => worker.cancel?.(Error('图像匹配超时。')), 15000);
    try {
      return await Promise.race([worker.client.call('image.preview', { imageBase64, label }, 15000), cancelled]);
    } catch (error) {
      this.workers.delete(worker); worker.client.terminate(); throw error;
    } finally {
      clearTimeout(timer); worker.cancel = null; worker.busy = false;
    }
  }
  close() {
    this.closed = true;
    for (const worker of this.workers) { worker.cancel?.(Error('图像匹配服务已关闭。')); worker.client.terminate(); }
    this.workers.clear();
  }
}
module.exports = { ImageLabelMatcher };
