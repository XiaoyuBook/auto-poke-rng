const { EventEmitter } = require('node:events');
const { isDeepStrictEqual } = require('node:util');
const { RuntimeClient } = require('./runtime-client.cjs');
const { normalizeFrlgControllerOptions } = require('../shared/frlg-controller-options.cjs');

class FrlgRngClient extends EventEmitter {
  constructor({ executable } = {}) {
    super();
    this.executable = executable;
    this.native = this.createNative();
    this.generation = 0;
    this.lastPlan = null;
    this.computeRequests = new Set();
  }
  createNative() {
    const native = new RuntimeClient({ role: 'rng', executable: this.executable });
    native.on('offline', error => { if (this.native === native) this.emit('offline', error); });
    return native;
  }
  call(method, params = {}, timeout = 120000) {
    if (method === 'prepare') {
      if (!this.lastPlan || !isDeepStrictEqual(params.request, this.lastPlan.request)) return Promise.reject(new Error('方案已失效，请重新搜索'));
      params = { ...params, options: normalizeFrlgControllerOptions(params.options), nativePlan: this.lastPlan };
    }
    return this.compute(method, params, timeout);
  }
  async compute(method, params, timeout) {
    const generation = this.generation;
    const token = {};
    const native = this.native;
    this.computeRequests.add(token);
    if (method === 'search') this.lastPlan = null;
    try {
      const result = await native.call('frlg.' + method, params, timeout);
      if (generation !== this.generation) throw new Error('FRLG RNG 搜索已取消。');
      if (method === 'search') this.lastPlan = result;
      return result;
    } catch (error) {
      if (generation !== this.generation) throw new Error('FRLG RNG 搜索已取消。');
      if (method === 'prepare' && error.message === '设备响应超时，连接已关闭，请重新连接。') {
        await this.close();
        throw new Error('FRLG RNG 搜索超时。');
      }
      throw error;
    } finally { this.computeRequests.delete(token); }
  }
  isBusy() { return this.computeRequests.size > 0; }
  close() {
    ++this.generation;
    this.lastPlan = null;
    this.computeRequests.clear();
    const native = this.native;
    this.native = this.createNative();
    const nativeChild = native.child;
    native.terminate();
    const stopped = nativeChild && nativeChild.exitCode === null ? new Promise(resolve => {
      const timer = setTimeout(resolve, 2000);
      nativeChild.once('exit', () => { clearTimeout(timer); resolve(); });
    }) : Promise.resolve();
    return stopped;
  }
}

function registerFrlgRng({ ipcMain, getMainWindow, isBusy = () => false, client = new FrlgRngClient() }) {
  const requireWindow = event => {
    if (!event.sender || event.sender !== getMainWindow()?.webContents || event.senderFrame !== event.sender.mainFrame) throw new Error('Unknown FRLG RNG sender');
  };
  ipcMain.handle('frlg-rng:validate', async (event, request) => { requireWindow(event); if (isBusy()) throw new Error('请先停止其他自动流程。'); return client.call('validate', request, 15000); });
  ipcMain.handle('frlg-rng:search', async (event, request) => { requireWindow(event); if (isBusy()) throw new Error('请先停止其他自动流程。'); return client.call('search', request); });
  ipcMain.handle('frlg-rng:cancel', async event => { requireWindow(event); if (isBusy()) throw new Error('请使用自动流程的停止按钮。'); client.close(); });
  return { client, close: async () => client.close(), isBusy: () => client.isBusy() };
}

module.exports = { FrlgRngClient, registerFrlgRng };
