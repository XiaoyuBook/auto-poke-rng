import type { ScriptFile } from '../contract/types';
import { api } from '../store';

/** 脚本的用途分类，按一轮里先后用到的次序排列。 */
export const SCRIPT_KINDS: Record<string, string> = { seed: '测种', advance: '过帧', transition: '过场', shiny: '撞闪', reverse: '捕捉反查', escape: '逃跑', record: '录像', naming: '取名', misc: '其他' };

let cache: ScriptFile[] | null = null;
/** 脚本目录里的全部脚本。`force` 为真时重新读取，否则沿用上一次读到的。 */
export async function listScripts(force = false) {
  if (!cache || force) cache = await api().request('scripts.list', {});
  return cache;
}
