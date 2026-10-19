// Version 2 marks a choice made after V2 became the default. An old persisted
// controller_version=1 is a historical default, not an explicit opt-out.
const selectionVersion = 2;
const calibrationPolicyVersion = 3;
const scalarKeys = ['precalibration_seed_ns1', 'precalibration_seed_ns2', 'precalibration_frame_ns1', 'precalibration_frame_ns2'];
const v2Keys = ['policy_version', 'tv_adv_per_frame', 'calibration_max_attempts', 'calibration_f1_probe', 'calibration_menu_probe'];
function normalizeFrlgControllerOptions(value) {
  const options = value && typeof value === 'object' && !Array.isArray(value) ? { ...value } : {};
  if (options.controller_version != null && ![1, 2].includes(options.controller_version)) throw Error('火叶控制器版本无效');
  if (options.controller_selection_version != null && options.controller_selection_version !== selectionVersion) throw Error('火叶控制器选择版本无效');
  const legacy = options.controller_version === 1 && options.controller_selection_version === selectionVersion;
  const migrated = !legacy && options.controller_selection_version !== selectionVersion;
  options.controller_version = legacy ? 1 : 2;
  options.controller_selection_version = selectionVersion;
  if (legacy) {
    for (const key of v2Keys) delete options[key];
  } else {
    if (migrated) for (const key of scalarKeys) delete options[key];
    delete options.seed_calibration_scheme;
    delete options.frame_parity_scheme;
    if (options.policy_version == null || [1, 2].includes(options.policy_version)) options.policy_version = calibrationPolicyVersion;
    options.tv_adv_per_frame ??= 313;
  }
  return options;
}
module.exports = { normalizeFrlgControllerOptions, selectionVersion, calibrationPolicyVersion };
