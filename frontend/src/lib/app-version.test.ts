import { describe, expect, it } from 'vitest';

// 前端 tsconfig 不带 Node 类型，测试在 Node 里运行，按需取 fs。
const { readFileSync } = await import('node:fs' as string) as { readFileSync(path: URL, encoding: 'utf8'): string };
const read = (path: string) => readFileSync(new URL(`../../../${path}`, import.meta.url), 'utf8');
const json = (path: string) => JSON.parse(read(path));
/** 取 TOML 指定小节里的 `version`。清单里依赖也写 `version`，因此先定位小节。 */
const toml = (path: string, section: string) => read(path).split(`[${section}]`)[1]?.match(/^version = "([^"]+)"/m)?.[1];

// 发布工作流和安装包取 tauri.conf.json，窗口左侧显示的是网关 crate 的版本，两者不同时玩家会看到两个版本号。
describe('程序版本号', () => {
  const { version } = json('tauri-shell/tauri.conf.json');

  it.each([
    ['tauri-shell/Cargo.toml', () => toml('tauri-shell/Cargo.toml', 'package')],
    ['crates/Cargo.toml', () => toml('crates/Cargo.toml', 'workspace.package')],
    ['frontend/package.json', () => json('frontend/package.json').version],
    ['frontend/package-lock.json', () => json('frontend/package-lock.json').version],
    ['frontend/package-lock.json 的根包', () => json('frontend/package-lock.json').packages[''].version],
  ])('%s 与 tauri.conf.json 一致', (_, actual) => {
    expect(actual()).toBe(version);
  });

  // 检查更新会忽略 1.0.0～3.4.5 的发行版，见 update_check.rs 的 PYSIDE6。
  it('不落在留给 PySide6 版的号段', () => {
    const [major, minor, patch] = version.split('.').map(Number);
    const number = major * 1e6 + minor * 1e3 + patch;
    expect(number < 1_000_000 || number > 3_004_005).toBe(true);
  });
});
