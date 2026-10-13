const { spawn } = require('node:child_process');
const path = require('node:path');
const fs = require('node:fs');

const METHODS = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14];
const validImage = value => typeof value === 'string' && /^[A-Za-z0-9+/]+={0,2}$/.test(value)
  && Buffer.byteLength(value, 'base64') <= 12 * 1024 * 1024;
const validRect = value => value && ['x', 'y', 'width', 'height'].every(key => Number.isSafeInteger(value[key]))
  && value.x >= 0 && value.y >= 0 && value.width > 0 && value.height > 0;

class ImageLabelMatcher {
  constructor({ executable } = {}) {
    this.executable = executable || process.env.AUTO_POKE_RUNTIME || path.join(__dirname, '..', 'runtime', 'bin', 'Release', 'poke-runtime.exe');
    this.children = new Set(); this.closed = false;
  }
  async match({ imageBase64, label } = {}) {
    if (!validImage(imageBase64) || !validImage(label?.imageBase64)) throw Error('匹配图像无效或过大。');
    if (!METHODS.includes(label.searchMethod) || !Number.isFinite(label.threshold)
      || !validRect(label.range) || !validRect(label.target)) throw Error('匹配参数无效。');
    if (this.closed) throw Error('图像匹配服务已关闭。');
    if (this.children.size >= 2) throw Error('图像匹配正在进行，请稍后再试。');
    if (!fs.existsSync(this.executable)) throw Error('图像匹配原生运行时尚未构建，请先运行 npm run build:runtime。');
    const child = spawn(this.executable, ['--role', 'image', '--parent-pid', String(process.pid)], {
      windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, OPENCV_LOG_LEVEL: 'ERROR' },
    });
    this.children.add(child);
    return new Promise((resolve, reject) => {
      let output = '', diagnostic = '', settled = false;
      const finish = (error, result) => {
        if (settled) return;
        settled = true; clearTimeout(timer); this.children.delete(child);
        if (error) { child.kill(); reject(error); } else resolve(result);
      };
      const timer = setTimeout(() => finish(Error('图像匹配超时。')), 15000);
      child.once('error', error => finish(error));
      child.stdin.on('error', error => finish(error));
      child.stderr.setEncoding('utf8');
      child.stderr.on('data', data => { diagnostic = (diagnostic + data).slice(-2000); });
      child.stdout.setEncoding('utf8');
      child.stdout.on('data', data => {
        output += data;
        if (output.length > 64 * 1024) finish(Error('图像匹配响应超过限制。'));
      });
      child.once('close', code => {
        if (code !== 0) { finish(Error(diagnostic || `图像匹配进程退出 (${code})`)); return; }
        try {
          const messages = output.trim().split('\n').map(line => JSON.parse(line));
          if (messages.length !== 2 || messages[0].event !== 'runtime.ready' || messages[0].role !== 'image'
            || messages[0].protocol !== 1 || messages[1].id !== 1) throw Error('图像匹配响应协议无效。');
          const response = messages[1];
          if (!response.ok) throw Error(response.error?.message || '图像匹配失败。');
          finish(null, response.result);
        } catch (error) { finish(error); }
      });
      // One request per isolated worker; EOF releases image resources promptly.
      child.stdin.end(JSON.stringify({ version: 1, id: 1, method: 'image.preview', params: { imageBase64, label } }) + '\n');
    });
  }
  close() { this.closed = true; for (const child of this.children) child.kill(); }
}
module.exports = { ImageLabelMatcher };
