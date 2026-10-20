import type { FrlgPlannerRequest } from './frlgAutomation';
import { normalizeFrlgControllerOptions } from '@shared/frlg-controller-options';
export { normalizeFrlgControllerOptions } from '@shared/frlg-controller-options';

export type FrlgRunOptions = {
  controller_version?: 1 | 2; controller_selection_version?: 2; policy_version?: 1 | 2 | 3; tv_adv_per_frame?: 313;
  calibration_max_attempts?: number; calibration_f1_probe?: boolean; calibration_menu_probe?: boolean;
  calibration_scene_id?: string; calibration_transport_id?: string;
  entry?: 'formal' | 'timeline';
  paralysis?: boolean; false_swipe?: boolean; continue_capture_after_shiny?: boolean;
  home_buffer_adaptive_threshold?: boolean; seed_startup_scheme?: number; seed_calibration_scheme?: number;
  item_rng_mode?: boolean; party_empty_slots?: number; update_precalibration?: boolean;
  debug_log_output?: number; frame_parity_scheme?: number;
  refinement_candy_budget?: number; refinement_time_budget_ms?: number;
  reverse_expansion_layers?: number; reverse_expansion_seed_tolerances?: number[];
  reverse_expansion_frame_half_widths?: number[]; togepi_seed_reverse_frame_half_width?: number;
  record_shiny_video?: boolean; stop_on_non_target_shiny?: boolean;
  auto_complete_pokedex?: boolean;
  precalibration_seed_ns1?: number; precalibration_seed_ns2?: number;
  precalibration_frame_ns1?: number; precalibration_frame_ns2?: number;
};
export type FrlgRunLog = {
  id: string;
  time: string;
  source: '火叶' | 'ECS';
  level: 'info' | 'success' | 'warning' | 'error';
  message: string;
  phase?: string;
  line?: number;
  detailOnly?: boolean;
};
export type FrlgBingoCell = { seed: number; frame: number; count: number; marker: string };
export type FrlgBingoState = {
  version: number; axis: number[]; seedText: string[]; grid: FrlgBingoCell[][];
  source?: 'calibration_v2'; axes?: { seed: number[]; frame: number[] };
  scope?: { window: number; request: FrlgCalibrationRequest; completed: number; plotted: number; unlocated: number; successes: number };
  observed?: boolean;
  reverseCount?: number; outsideCount?: number;
  confirmedCount?: number; unconfirmedCount?: number; calibrationCount?: number;
  calibration?: { seedTrusted?: boolean; frameTrusted?: boolean; tvTrusted?: boolean; frameFrozen?: boolean; skipped?: boolean; inRange: boolean; tvInRange: boolean; reason: string };
  prediction?: { seed: number; seedRadius: number; frame: number; frameRadius: number };
  tv: { enabled: boolean; current: number; hasCurrent?: boolean; inRange?: boolean; prediction: number; radius: number; counts: number[]; cells: FrlgBingoCell[]; calibrationCount?: number };
  current: { seed: number; frame: number; hitSeed: number; hitFrame: number; inRange: boolean; inDeadZone: boolean; confirmed?: boolean; hasPoint?: boolean; reason?: string;
    seedKnown?: boolean; frameKnown?: boolean; pending?: boolean; success?: boolean };
  context: { seedTolerance: number; targetIndex: number; seedMaxIndex: number; game: number; seedMode: number; enterTv: boolean; tvFrameCost: number };
  stable: { type: number; count: number; threshold: number; seed: number; frame: number; result: boolean };
  count: number;
};
export type FrlgRunState = {
  status: 'idle' | 'preparing' | 'running' | 'stopping' | 'stopped' | 'completed' | 'failed';
  runId: string | null; profileId: string | null; message: string; logs: string[]; logEntries?: FrlgRunLog[];
  progress?: { source: string; line: number; action: string; text: string } | null;
  calibrationUpdated?: boolean; bingo?: FrlgBingoState | null;
  executionIdentity?: { controllerVersion: number; policyVersion?: number; tvAdvPerFrame: number; runtimePath: string; runtimeSha256: string; scriptSha256: string; buildId: string; nativeInitialized?: boolean } | null;
  calibration?: { version: 2; state: string; reason: string; attempts: number; holdRemaining: number; probeRemaining: number;
    action?: string; totalAttempts?: number; pending?: boolean; activeRound?: number;
    executedRequest?: FrlgCalibrationRequest; nextRequest?: FrlgCalibrationRequest;
    observation?: { confidence: string; seedError: number | null; advError: number | null; actualAdv?: number | null; seedIndex?: number | null; q: number | null; r: number | null;
      frameBounds?: { advErrorMin: number; advErrorMax: number; circleMin: number; circleMax: number } } } | null;
  dexCompletion?: { speciesId: number; evidence: 'target_shiny' | 'full_target_hit' } | null;
};
export type FrlgCalibrationRequest = { seedMs: number; f1: number; tv: number; f2: number; menu: boolean };
export type FrlgRunInput = { request: FrlgPlannerRequest; profileId: string; options: FrlgRunOptions };
export const frlgRunBusy = (state: FrlgRunState | null) => !!state && ['preparing', 'running', 'stopping'].includes(state.status);

type RunRoute = Pick<FrlgPlannerRequest, 'method' | 'category' | 'location'>;
export function frlgRunCapabilities(request: RunRoute, options: FrlgRunOptions) {
  const wild = request.method.toLowerCase().includes('wild');
  const safari = wild && request.location.startsWith('Safari Zone');
  const battle = !safari && (wild || ['Stationary', 'Legend', 'Event', 'Roaming'].includes(request.category));
  const forcedCapture = safari || (wild && !!options.item_rng_mode);
  const continues = forcedCapture || !!options.continue_capture_after_shiny;
  const battleSkills = battle && (continues || (wild && options.stop_on_non_target_shiny === false));
  return { wild, safari, battle, forcedCapture, battleSkills, homeAdaptive: options.seed_startup_scheme !== 1 };
}

export function frlgEffectiveRunOptions(request: RunRoute, options: FrlgRunOptions): FrlgRunOptions {
  options = normalizeFrlgControllerOptions(options);
  const capability = frlgRunCapabilities(request, options);
  return { ...options, item_rng_mode: capability.wild && !!options.item_rng_mode,
    paralysis: capability.battleSkills && !!options.paralysis,
    false_swipe: capability.battleSkills && !!options.false_swipe,
    continue_capture_after_shiny: capability.forcedCapture || (capability.battle && !!options.continue_capture_after_shiny),
    home_buffer_adaptive_threshold: capability.homeAdaptive && !!options.home_buffer_adaptive_threshold };
}

export const isFrlgDiagnosticLog = (message: string, detailOnly = false) => {
  const text = String(message).trim();
  return detailOnly
    || text.startsWith('FRLG_CALIBRATION_INIT|') || text.startsWith('FRLG_CALIBRATION_V2|') || text.startsWith('FRLG_CALIBRATION_REQUEST|')
    || text.startsWith('FRLG_STAGE|BEGIN|')
    || text.startsWith('FRLG_STAGE|END|')
    || text.startsWith('FRLG_STAGE|PROGRESS|')
    || text.startsWith('FRLG_STAGE|THRESHOLD|')
    || /^阶段(?:开始|完成)：/.test(text);
};

export function loadFrlgRunOptions(profileId: string): FrlgRunOptions {
  try {
    const value = JSON.parse(localStorage.getItem('auto-poke-frlg-run:' + profileId) || '{}');
    const options = normalizeFrlgControllerOptions(value);
    try { localStorage.setItem('auto-poke-frlg-run:' + profileId, JSON.stringify(options)); } catch { /* The migrated options remain usable in memory. */ }
    return options;
  }
  catch { return normalizeFrlgControllerOptions({}); }
}
