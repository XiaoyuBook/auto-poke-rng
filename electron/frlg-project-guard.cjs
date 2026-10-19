const path = require('node:path');
const fs = require('node:fs/promises');
const { createHash } = require('node:crypto');
const { calibrationPolicyVersion } = require('../shared/frlg-controller-options.cjs');
const sha256 = value => createHash('sha256').update(value).digest('hex');
async function inspectFrlgProject(main, text, readFile = fs.readFile) {
  const v2 = text.includes('# FRLG_CALIBRATION_V2 controller_version=2');
  let manifest;
  try { manifest = JSON.parse(await readFile(path.join(path.dirname(main), 'plan.json'), 'utf8')); }
  catch (error) {
    if (error.code !== 'ENOENT') throw error;
    if (v2 || (text.includes('FUNC 执行自动校准与等待更新') && text.includes('$TV单次消耗帧 = 314'))) throw Error('火叶项目缺少清单，请通过火叶页面重新生成并开始运行。');
    return null;
  }
  if (!manifest.easycon118_options || !manifest.plan) return null;
  const options = manifest.easycon118_options;
  const stale = () => { throw Error('火叶生成项目版本已过期，请通过火叶页面重新搜索并正常开始运行。'); };
  if (options.controller_selection_version !== 2) stale();
  const scriptSha256 = sha256(text);
  if (options.controller_version === 1) {
    if (v2 || manifest.precalibration?.cache_version !== 2) stale();
    return { manifest, controllerVersion: 1, tvAdvPerFrame: 314, scriptSha256 };
  }
  if (options.controller_version !== 2 || !v2) stale();
  const config = JSON.parse(await readFile(path.join(path.dirname(main), 'calibration_v2.json'), 'utf8'));
  if (config.controller_version !== 2 || config.policy_version !== calibrationPolicyVersion || config.tv_adv_per_frame !== 313) throw Error(`V2 执行配置必须使用 controller=2 / policy=${calibrationPolicyVersion} / K=313。`);
  if (JSON.stringify(config) !== JSON.stringify(manifest.runtime_overrides?.calibration_v2)) throw Error('V2 执行配置与生成清单不一致，请重新生成。');
  if (scriptSha256 !== config.context?.frame_identity?.script_sha256) throw Error('V2 脚本与生成指纹不一致，请重新生成。');
  for (const [name, hash] of Object.entries(config.context.frame_identity.timing_libraries || {})) {
    if (name.includes('/') || name.includes('\\') || name === '..') throw Error('V2 库路径无效。');
    if (sha256(await readFile(path.join(path.dirname(main), 'lib', name))) !== hash) throw Error('V2 计时库与生成指纹不一致，请重新生成。');
  }
  return { manifest, controllerVersion: 2, policyVersion: config.policy_version, tvAdvPerFrame: 313, scriptSha256 };
}
module.exports = { inspectFrlgProject, sha256 };
