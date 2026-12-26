import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';

export const demoFiles = ['frame-cave.jpg', 'iv-species-bdsp.json'];

// 正式包只接收仓库清单，不依赖 public/sample 是否残留开发资源或用户文件。
export function releaseFiles(root) {
  const docs = resolve(root, '../docs/assets');
  const sprites = resolve(docs, 'pokemon');
  const files = [
    ['fonts/MiSans-Regular.otf', 'fonts/MiSans-Regular.otf'],
    ['fonts/MiSans-Medium.otf', 'fonts/MiSans-Medium.otf'],
    ['fonts/MiSans-LICENSE.pdf', 'fonts/MiSans-LICENSE.pdf'],
    ['icon.png', 'app-icon.png'],
  ];
  if (existsSync(sprites)) {
    for (const name of readdirSync(sprites).filter((name) => name.endsWith('.png'))) {
      files.push([`sprites/${name}`, `pokemon/${name}`]);
    }
  }
  return files.map(([name, source]) => [name, resolve(docs, source)]);
}

// 不入库的本机素材：宝可梦立绘与版本图标。只认这几个固定文件名，public 里的其他文件不会混进来。
export function localArt(root) {
  return [['home', /^\d+\.webp$/], ['home/shiny', /^\d+\.webp$/], ['versions', /^[a-z]{2}\.png$/]].flatMap(([dir, name]) => {
    const source = resolve(root, 'public', dir);
    return existsSync(source) ? readdirSync(source).filter((file) => name.test(file)).map((file) => [`${dir}/${file}`, resolve(source, file)]) : [];
  });
}

// 每次构建后立即检查所有分块，防止只检查最后一次 dist 丢失前序污染证据。
export function checkRelease(dist, paths) {
  const forbidden = ['SampleBackend', 'estimateHuntDelay', 'fixtureCandidates', 'SampleMatcher', 'computeTid',
    '__backend', '__store', '__director', '__framingStage', '开发预览 · 场景回放', '静态样例', ...demoFiles];
  for (const path of paths) {
    if (/(^|\/)sample(\/|$)/i.test(path) || demoFiles.some((name) => path.endsWith(name))) {
      throw new Error(`正式包包含开发资源 ${path}`);
    }
    if (!/\.m?js$/i.test(path)) continue;
    const text = readFileSync(resolve(dist, path), 'utf8');
    for (const token of forbidden) if (text.includes(token)) throw new Error(`正式分块 ${path} 包含开发内容 ${token}`);
  }
}
