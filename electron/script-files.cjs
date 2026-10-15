const fs = require('node:fs/promises');
const path = require('node:path');
const { createHash, randomUUID } = require('node:crypto');
const { safePath, scriptInventory } = require('./script-paths.cjs');
const bundledPackages = require('../resources/script-catalog.json').packages;

const MAX_BYTES = 1024 * 1024;
const MAX_LABEL_BYTES = 12 * 1024 * 1024;
const revision = body => createHash('sha256').update(body).digest('hex');
const validName = name => typeof name === 'string' && name.length > 0 && name.length <= 100
  && !/[<>:"/\\|?*\x00-\x1f]/.test(name) && !/[. ]$/.test(name)
  && !/^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(name);
const validLabelName = name => typeof name === 'string' && name.length > 0 && name.length <= 100
  && !/[<>:"/\\|?*\x00-\x1f]/.test(name) && !/[. ]$/.test(name)
  && !/^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(name);

function scriptMetadata(manifests) {
  const files = new Map(), folders = new Map();
  const executable = file => safePath(file?.path) && /\.(txt|rng|ecs)$/i.test(file.path);
  const categoryName = value => typeof value === 'string' && value.length > 0 && value.length <= 50 ? value : undefined;
  for (const game of ['珍钻复刻', 'BDSP']) {
    for (const category of ['测种脚本', '撞帧脚本', '过帧脚本', '过场脚本', '反查脚本', '逃跑脚本', '取名脚本']) {
      for (const name of [category, category.replace(/脚本$/, '')]) folders.set(`${game}/${name}`, { category });
    }
  }
  // Installed per-file categories take precedence. The bundled catalog keeps
  // old installations and legacy TXT/RNG paths usable without a network read.
  for (const manifest of [...bundledPackages, ...manifests]) {
    if (!Array.isArray(manifest.files)) continue;
    const bundled = bundledPackages.find(item => item.id === manifest.id);
    const bundledCategories = new Set(bundled?.files.filter(executable).map(file => categoryName(file.category)));
    const fallbackCategory = bundledCategories.size === 1 ? [...bundledCategories][0] : undefined;
    const entries = manifest.files.filter(executable).map(file => ({
      file,
      metadata: {
        category: categoryName(file.category) ?? categoryName(bundled?.files.find(item => item.path === file.path)?.category) ?? files.get(`${manifest.installFolder}/${file.path}`)?.category ?? fallbackCategory,
        ...(manifest.id === 'bdsp-name' || files.get(`${manifest.installFolder}/${file.path}`)?.automationRole === 'name' ? { automationRole: 'name' } : {}),
      },
    }));
    const categories = new Set(entries.map(entry => entry.metadata.category));
    folders.set(manifest.installFolder, { category: categories.size === 1 ? entries[0]?.metadata.category : undefined, ...(manifest.id === 'bdsp-name' ? { automationRole: 'name' } : {}) });
    for (const { file, metadata } of entries) {
      files.set(`${manifest.installFolder}/${file.path}`, metadata);
      const legacy = manifest.legacyPaths?.[file.path];
      if (safePath(legacy) && /\.(txt|rng)$/i.test(legacy)) {
        files.set(legacy, metadata);
        files.set(legacy.replace(/\.(txt|rng)$/i, (_, extension) => extension.toLowerCase() === 'txt' ? '.rng' : '.txt'), metadata);
      }
    }
  }
  const byFolder = [...folders].sort(([left], [right]) => right.length - left.length);
  return relative => files.get(relative) ?? byFolder.find(([folder]) => relative.startsWith(folder + '/'))?.[1];
}

function createScriptStore(rootDirectory, { serialize: sharedSerialize } = {}) {
  if (typeof rootDirectory === 'function') {
    const run = sharedSerialize || (action => action());
    return Object.fromEntries(['list', 'read', 'create', 'save', 'labelsList', 'labelRead', 'labelSave'].map(operation =>
      [operation, payload => run(async () => {
        const root = rootDirectory();
        await require('./script-storage.cjs').assertDirectory(root);
        return createScriptStore(root)[operation](payload);
      })]));
  }
  const rootPath = path.resolve(rootDirectory);
  let writes = Promise.resolve();
  const serialize = action => {
    if (sharedSerialize) return sharedSerialize(action);
    const next = writes.then(action);
    writes = next.catch(() => {});
    return next;
  };

  async function resolveEntry(relative, { directory = false, allowMissing = false } = {}) {
    if (typeof relative !== 'string' || relative.includes('\\') || relative.includes(':') || path.isAbsolute(relative)
      || relative.split('/').some(part => part === '.' || part === '..' || (!part && relative !== ''))) {
      throw new Error('脚本路径无效。');
    }
    await fs.mkdir(rootPath, { recursive: true });
    const rootInfo = await fs.lstat(rootPath);
    if (rootInfo.isSymbolicLink() || !rootInfo.isDirectory()) throw new Error('scripts 必须是普通文件夹。');
    const parts = relative ? relative.split('/') : [];
    let current = rootPath;
    for (let index = 0; index < parts.length; index++) {
      current = path.join(current, parts[index]);
      let info;
      try { info = await fs.lstat(current); }
      catch (error) {
        if (error.code === 'ENOENT' && allowMissing && index === parts.length - 1) return current;
        throw error;
      }
      if (info.isSymbolicLink()) throw new Error('脚本库不读取或写入链接文件。');
      const needsDirectory = index < parts.length - 1 || directory;
      if (needsDirectory ? !info.isDirectory() : !info.isFile()) throw new Error('脚本路径类型无效。');
    }
    if (!directory && (!relative || !['.txt', '.rng', '.ecs'].includes(path.extname(relative).toLowerCase()))) throw new Error('请选择 .txt 或 .ecs 脚本文件。');
    return current;
  }

  async function read(relative) {
    const absolute = await resolveEntry(relative);
    if ((await fs.stat(absolute)).size > MAX_BYTES) throw new Error('脚本超过 1 MB，无法打开。');
    const body = await fs.readFile(absolute, 'utf8');
    return { path: relative, name: path.posix.basename(relative).slice(0, -4), body, revision: revision(body) };
  }

  async function list() {
    await resolveEntry('', { directory: true });
    const folders = [], files = [], warnings = [];
    async function visit(folder) {
      const directory = await resolveEntry(folder, { directory: true });
      const entries = await fs.readdir(directory, { withFileTypes: true });
      entries.sort((a, b) => a.name.localeCompare(b.name, 'zh-CN', { numeric: true }));
      for (const entry of entries) {
        if (entry.name === '.rng-repository' || entry.name === '.frlg-runs') continue;
        const relative = folder ? folder + '/' + entry.name : entry.name;
        if (entry.isSymbolicLink()) { warnings.push('已跳过链接：' + relative); continue; }
        try {
          if (entry.isDirectory()) {
            folders.push({ path: relative, name: entry.name });
            await visit(relative);
          } else if (entry.isFile() && ['.txt', '.rng', '.ecs'].includes(path.extname(entry.name).toLowerCase())) files.push(await read(relative));
        } catch (error) { warnings.push(relative + '：' + error.message); }
      }
    }
    await visit('');
    const { aliases, manifests } = await scriptInventory(rootPath);
    const metadata = scriptMetadata(manifests);
    // Migrated originals stay on disk as backups; editing them must not appear
    // to affect the new script that execution now resolves to.
    return { rootPath, folders, files: files.filter(file => !aliases[file.path]).map(file => ({ ...file, ...metadata(file.path) })), aliases, warnings };
  }

  const create = ({ folder }) => serialize(async () => {
    const directory = await resolveEntry(folder, { directory: true });
    const body = '# 在此编写脚本\n';
    for (let index = 1; index < 10000; index++) {
      const name = '未命名脚本' + (index === 1 ? '' : ' ' + index) + '.txt';
      try {
        await fs.writeFile(path.join(directory, name), body, { encoding: 'utf8', flag: 'wx' });
        return read(folder ? folder + '/' + name : name);
      } catch (error) { if (error.code !== 'EEXIST') throw error; }
    }
    throw new Error('未能生成可用的脚本名称。');
  });

  const save = ({ path: relative, name, body, expectedRevision }) => serialize(async () => {
    const trimmed = typeof name === 'string' ? name.trim() : '';
    if (!validName(trimmed)) throw new Error('脚本名称不能为空，或包含文件名不支持的字符。');
    if (typeof body !== 'string' || Buffer.byteLength(body, 'utf8') > MAX_BYTES) throw new Error('脚本内容无效或超过 1 MB。');
    const source = await resolveEntry(relative);
    const current = await read(relative);
    if (current.revision !== expectedRevision) throw new Error('文件已在外部修改，请保留当前编辑并刷新查看，避免覆盖。');
    const parent = path.posix.dirname(relative);
    // Preserve the original extension, including its case, when renaming.
    const targetRelative = (parent === '.' ? '' : parent + '/') + trimmed + path.posix.extname(relative);
    const target = await resolveEntry(targetRelative, { allowMissing: true });
    if (targetRelative !== relative) {
      try { await fs.lstat(target); throw new Error('此文件夹已有同名脚本，请换一个名称。'); }
      catch (error) { if (error.code !== 'ENOENT') throw error; }
    }
    const temporary = path.join(path.dirname(source), '.save-' + randomUUID() + '.tmp');
    try {
      await fs.writeFile(temporary, body, { encoding: 'utf8', flag: 'wx' });
      if (targetRelative === relative) await fs.rename(temporary, target);
      else {
        // link creates the destination exclusively; rename would overwrite on some platforms.
        await fs.link(temporary, target);
        await fs.unlink(source);
      }
    } finally { await fs.rm(temporary, { force: true }); }
    return { path: targetRelative, name: trimmed, body, revision: revision(body) };
  });

  async function resolveLabelDirectory(folder, { allowMissing = false } = {}) {
    const scriptDirectory = await resolveEntry(folder || '', { directory: true });
    const directory = path.join(scriptDirectory, 'ImgLabel');
    try {
      const info = await fs.lstat(directory);
      if (info.isSymbolicLink() || !info.isDirectory()) throw new Error('ImgLabel 必须是普通文件夹。');
    } catch (error) {
      if (error.code === 'ENOENT' && allowMissing) return directory;
      throw error;
    }
    return directory;
  }

  const labelPath = (folder, name) => {
    const relativeFolder = folder ? folder + '/' : '';
    return relativeFolder + 'ImgLabel/' + name + '.IL';
  };

  async function readLabelFile(absolute, relative) {
    const info = await fs.stat(absolute);
    if (info.size > MAX_LABEL_BYTES) throw new Error('图像标签文件超过 12 MB。');
    let data;
    try { data = JSON.parse(await fs.readFile(absolute, 'utf8')); }
    catch (error) { throw new Error(`图像标签 ${relative} 不是有效的 JSON。`); }
    if (!data || typeof data !== 'object' || typeof data.ImgBase64 !== 'string') throw new Error(`图像标签 ${relative} 格式无效。`);
    return {
      name: path.posix.basename(relative).replace(/\.il$/i, ''), path: relative,
      searchMethod: Number(data.searchMethod), threshold: Number(data.threshold) || 0,
      imageBase64: data.ImgBase64,
      range: { x: Number(data.RangeX), y: Number(data.RangeY), width: Number(data.RangeWidth), height: Number(data.RangeHeight) },
      target: { x: Number(data.TargetX), y: Number(data.TargetY), width: Number(data.TargetWidth), height: Number(data.TargetHeight) },
    };
  }

  const labelsList = async ({ folder = '' } = {}) => {
    const directory = await resolveLabelDirectory(folder, { allowMissing: true });
    try { await fs.access(directory); }
    catch (error) { if (error.code === 'ENOENT') return { folder, labels: [], warnings: [] }; throw error; }
    const entries = await fs.readdir(directory, { withFileTypes: true });
    const labels = [], warnings = [];
    for (const entry of entries.sort((a, b) => a.name.localeCompare(b.name, 'zh-CN', { numeric: true }))) {
      if (entry.isSymbolicLink()) { warnings.push('已跳过链接：' + entry.name); continue; }
      if (!entry.isFile() || path.extname(entry.name).toLowerCase() !== '.il') continue;
      try {
        const item = await readLabelFile(path.join(directory, entry.name), entry.name);
        labels.push({ ...item, imageBase64: undefined });
      } catch (error) { warnings.push(entry.name + '：' + error.message); }
    }
    return { folder, labels, warnings };
  };

  const labelRead = async ({ folder = '', name } = {}) => {
    const trimmedName = typeof name === 'string' ? name.trim() : '';
    if (!validLabelName(trimmedName)) throw new Error('图像标签名称无效。');
    const directory = await resolveLabelDirectory(folder);
    const absolute = path.join(directory, trimmedName + '.IL');
    const relative = labelPath(folder, trimmedName);
    return readLabelFile(absolute, relative);
  };

  const labelSave = ({ folder = '', name, searchMethod, threshold, range, target, imageBase64 }) => serialize(async () => {
    const trimmedName = typeof name === 'string' ? name.trim() : '';
    if (!validLabelName(trimmedName)) throw new Error('图像标签名称无效。');
    const method = Number(searchMethod);
    if (method === 107) {
      if (typeof imageBase64 !== 'string' || !imageBase64.trim() || imageBase64.length > 2000) throw new Error('图像标签文本无效或过长。');
    } else if (!imageBase64 || typeof imageBase64 !== 'string' || !/^[A-Za-z0-9+/]+={0,2}$/.test(imageBase64) || Buffer.byteLength(imageBase64, 'base64') > MAX_LABEL_BYTES) {
      throw new Error('图像标签截图无效或过大。');
    }
    const rect = value => value && Number.isInteger(value.x) && Number.isInteger(value.y)
      && Number.isInteger(value.width) && Number.isInteger(value.height)
      && value.x >= 0 && value.y >= 0 && value.width > 0 && value.height > 0;
    if (!rect(range) || !rect(target) || target.x < range.x || target.y < range.y
      || target.x + target.width > range.x + range.width || target.y + target.height > range.y + range.height) {
      throw new Error('图像标签的范围和目标坐标无效。');
    }
    if (![0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14, 107].includes(method)) throw new Error('图像标签搜索方法无效。');
    const scoreThreshold = Number(threshold);
    if (!Number.isFinite(scoreThreshold)) throw new Error('图像标签阈值无效。');
    const directory = await resolveLabelDirectory(folder, { allowMissing: true });
    await fs.mkdir(directory, { recursive: true });
    const rootInfo = await fs.lstat(path.dirname(directory));
    if (rootInfo.isSymbolicLink()) throw new Error('脚本库不读取或写入链接文件。');
    const absolute = path.join(directory, trimmedName + '.IL');
    const relative = labelPath(folder, trimmedName);
    const data = {
      searchMethod: method, threshold: [0, 2, 4].includes(method) ? scoreThreshold : Math.max(0, Math.min(100, scoreThreshold)), ImgBase64: method === 107 ? imageBase64.trim() : imageBase64,
      RangeX: range.x, RangeY: range.y, RangeWidth: range.width, RangeHeight: range.height,
      TargetX: target.x, TargetY: target.y, TargetWidth: target.width, TargetHeight: target.height,
    };
    const temporary = path.join(directory, '.save-' + randomUUID() + '.tmp');
    try {
      await fs.writeFile(temporary, JSON.stringify(data, null, 2) + '\n', { encoding: 'utf8', flag: 'wx' });
      await fs.rename(temporary, absolute);
    } finally { await fs.rm(temporary, { force: true }); }
    return readLabelFile(absolute, relative);
  });

  return { list, read, create, save, labelsList, labelRead, labelSave };
}

function registerScriptFiles({ getMainWindow, rootDirectory, getLabelWindows = () => [], serialize, isMigrating = () => false }) {
  const { ipcMain } = require('electron');
  const store = createScriptStore(rootDirectory, { serialize });
  const handlers = { list: 'list', create: 'create', save: 'save', labelsList: 'labels-list', labelRead: 'label-read', labelSave: 'label-save' };
  const labelOperations = new Set(['labelsList', 'labelRead', 'labelSave']);
  for (const [operation, channel] of Object.entries(handlers)) {
    ipcMain.handle('scripts:' + channel, (event, payload) => {
      const main = getMainWindow();
      const mainSender = main && !main.isDestroyed() && event.sender === main.webContents && event.senderFrame === main.webContents.mainFrame;
      const labelSender = labelOperations.has(operation) && getLabelWindows().some(window => window && !window.isDestroyed() && event.sender === window.webContents && event.senderFrame === window.webContents.mainFrame);
      if (!mainSender && !labelSender) {
        throw new Error('Main window required');
      }
      if (isMigrating()) throw Error('脚本目录正在迁移，请稍后重试。');
      return store[operation](payload);
    });
  }
}

module.exports = { createScriptStore, registerScriptFiles };
