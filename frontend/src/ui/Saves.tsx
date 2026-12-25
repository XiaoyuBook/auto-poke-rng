import { useEffect, useState, type ReactNode } from 'react';
import type { FrlgSave, SaveLayout, ShortcutDirection, TrainerSave } from '../contract/types';
import { errorText } from '../lib/frames';
import { activeSave, MASTER_BALL_MAX, newSave, normalizeLayout, normalizeSaves, SAVE_LIMIT, SAVE_NAME_MAX, saveError, savesError, SHORTCUT_DIRECTIONS, VERSION_LABELS } from '../lib/saves';
import {
  activeFrlgSave, FRLG_CONSOLE_LABELS, FRLG_LANGUAGE_LABELS, FRLG_VERSION_LABELS, frlgGameKey, frlgGameLabel, frlgGameParts, frlgSaveError,
  frlgSavesError, frlgSaveVersion, newFrlgSave, type FrlgConsole, type FrlgGameParts, type FrlgLanguage, type FrlgVersion,
} from '../lib/frlg-saves';
import { getState, refreshFrlgSaves, refreshSaves, saveFrlgSaves, saveSaves, setUi, toast, useStore } from '../store';
import { HintIcon, Modal, NumInput, Seg, VersionMark } from './common';
import { I, Spinner } from './icons';

/** 读取一次存档列表并在重连后重读。读取失败由调用方通过 savesError 提示。 */
export function useSaves() {
  const saves = useStore((s) => s.saves);
  const failed = useStore((s) => !!s.savesError);
  const connected = useStore((s) => s.connected);
  useEffect(() => {
    // 失败原因已记在 savesError，页面显示重试入口，这里不重复提示。
    if (connected && !saves && !failed) refreshSaves().catch(() => undefined);
  }, [connected, saves, failed]);
  return saves;
}

export const openSaves = () => setUi({ modal: 'saves', popover: null });
const pad5 = (n: number) => String(n).padStart(5, '0');

/** 侧栏底部的存档入口，与设备状态并列，显示当前存档与版本。 */
export function SavesDock() {
  const saves = useSaves();
  const failed = useStore((s) => s.savesError);
  const open = useStore((s) => s.ui.modal === 'saves');
  const current = activeSave(saves);
  const value = current ? current.name : failed ? '读取失败' : '…';
  return (
    <button
      className={'dock-row ' + (open ? 'open ' : '') + (failed && !current ? 'warn' : 'connected')}
      onClick={openSaves}
      data-testid="saves-dock"
      aria-label={current ? `玩家存档：${current.name}，${VERSION_LABELS[current.version]}` : '玩家存档'}
      aria-haspopup="dialog"
      title={current ? `${current.name} · ${VERSION_LABELS[current.version]} · TID ${pad5(current.tid)} · SID ${pad5(current.sid)}` : failed || '玩家存档'}
    >
      <span className="dock-k"><I.user s={15} /><span className="dock-l">存档</span></span>
      <span className="dock-v">
        {current && <VersionMark v={current.version} size={18} />}
        <b className="dock-s">{value}</b>
      </span>
    </button>
  );
}

const SCRIPT_DEFAULT = 'script';
const DIRECTION_OPTIONS = [{ v: SCRIPT_DEFAULT, l: '按脚本' }, ...SHORTCUT_DIRECTIONS] as const;

/** 快捷道具方向的一行。选「按脚本」时清除该项，运行时沿用脚本里写的默认值。 */
function DirectionRow({ label, name, value, onChange, disabled }: {
  label: string; name: string; value: ShortcutDirection | undefined; onChange: (value: ShortcutDirection | undefined) => void; disabled: boolean;
}) {
  return (
    <div className="save-form-row">
      <span className="save-form-l">{label}</span>
      <Seg<string> size="sm" label={`快捷道具里${name}的方向`} value={value ?? SCRIPT_DEFAULT} disabled={disabled}
        onChange={(v) => onChange(v === SCRIPT_DEFAULT ? undefined : (v as ShortcutDirection))}
        options={DIRECTION_OPTIONS.map(({ v, l }) => ({ v, l }))} />
    </div>
  );
}

/** 单个存档的编辑表单。提交期间整张表单只读，提交结果与界面上的内容一致；ID 原样保留，小数和越界由校验提示。 */
export function SaveForm({ draft, onChange, onDone, onCancel, busy, isNew }: {
  draft: TrainerSave; onChange: (save: TrainerSave) => void; onDone: () => void; onCancel: () => void; busy: boolean; isNew: boolean;
}) {
  const problem = saveError(draft);
  const setLayout = (patch: Partial<SaveLayout>) => onChange({ ...draft, layout: normalizeLayout({ ...draft.layout, ...patch }) });
  const ball = draft.layout.masterBall;
  return (
    <div className="save-form" data-testid="save-form">
      <div className="save-form-row">
        <label htmlFor="save-name">名称</label>
        <input id="save-name" className="inp sm" value={draft.name} autoFocus maxLength={SAVE_NAME_MAX * 2} disabled={busy}
          onChange={(e) => onChange({ ...draft, name: e.target.value })}
          onKeyDown={(e) => { if (e.key === 'Enter' && !problem && !busy) onDone(); }} />
      </div>
      <div className="save-form-row">
        <span className="save-form-l">版本</span>
        <Seg size="sm" label="游戏版本" value={draft.version} disabled={busy} onChange={(version) => onChange({ ...draft, version })}
          options={(['BD', 'SP'] as const).map((v) => ({ v, l: <><VersionMark v={v} size={15} />{VERSION_LABELS[v]}</> }))} />
      </div>
      <div className="save-form-row">
        <label htmlFor="save-tid">表 ID</label>
        <NumInput id="save-tid" className="sm" width={120} value={draft.tid} min={0} max={65535} disabled={busy} onChange={(tid) => onChange({ ...draft, tid })} />
        <label htmlFor="save-sid" className="save-form-l2">里 ID</label>
        <NumInput id="save-sid" className="sm" width={120} value={draft.sid} min={0} max={65535} disabled={busy} onChange={(sid) => onChange({ ...draft, sid })} />
      </div>
      <div className="save-form-sec">
        <span>脚本设置</span>
        <HintIcon>运行脚本前，用这里的设置替换脚本里的 _钓竿方向、_单车方向、_大师球位置。选「按脚本」时沿用脚本自己写的值；脚本没有用到的项不起作用。</HintIcon>
      </div>
      <DirectionRow label="钓鱼竿" name="钓鱼竿" value={draft.layout.rod} disabled={busy} onChange={(rod) => setLayout({ rod })} />
      <DirectionRow label="自行车" name="自行车" value={draft.layout.bike} disabled={busy} onChange={(bike) => setLayout({ bike })} />
      <div className="save-form-row">
        <span className="save-form-l">大师球</span>
        <Seg<string> size="sm" label="大师球在扔球界面的位置" value={ball === undefined ? SCRIPT_DEFAULT : 'set'} disabled={busy}
          onChange={(v) => setLayout({ masterBall: v === SCRIPT_DEFAULT ? undefined : ball ?? 1 })}
          options={[{ v: SCRIPT_DEFAULT, l: '按脚本' }, { v: 'set', l: '指定' }]} />
        {ball !== undefined && (
          <span className="save-form-ball">
            第<NumInput className="sm" width={56} value={ball} min={1} max={MASTER_BALL_MAX} disabled={busy}
              aria-label="大师球是扔球界面的第几个" onChange={(masterBall) => setLayout({ masterBall })} />个
          </span>
        )}
      </div>
      <small className="hint-d save-form-note">运行脚本前，用这里的设置替换脚本里的 _钓竿方向、_单车方向、_大师球位置。选「按脚本」时沿用脚本自己写的值；脚本没有用到的项不起作用。</small>
      <div className="save-form-f">
        {problem && <span className="bad-t">{problem}</span>}
        <span className="sp" />
        <button className="btn ghost sm" onClick={onCancel} disabled={busy}>取消</button>
        <button className="btn primary sm" onClick={onDone} disabled={busy || !!problem} data-testid="save-done">{busy ? <Spinner /> : null}{isNew ? '添加' : '完成'}</button>
      </div>
    </div>
  );
}

/** 存档列表弹窗用到的条目字段：编号与名称，其他字段由各游戏的表单和摘要处理。 */
interface SaveItem { id: string; name: string }
interface SaveList<S extends SaveItem> { active: string; saves: S[] }

/**
 * 存档列表弹窗：切换、新增、编辑、删除。每次确认都整份提交，后端校验通过才替换；
 * 失败时列表保持原样并显示原因。珍钻复刻与火红叶绿共用，表单、版本标记与摘要由调用方提供。
 * 以 Hook 形式在各游戏的弹窗组件里调用，编辑与确认状态属于调用它的弹窗。
 */
function useSaveListModal<S extends SaveItem>({ title, note, saves, loadError, busy, onRetry, validate, submit, newSave, mark, sub, form, width = 480 }: {
  title: ReactNode;
  /** 弹窗宽度（像素），摘要较长的游戏可加宽。 */
  width?: number;
  note: ReactNode;
  saves: SaveList<S> | null;
  loadError: string;
  busy: boolean;
  onRetry: () => void;
  validate: (next: SaveList<S>) => string | null;
  submit: (next: SaveList<S>) => Promise<unknown>;
  newSave: (list: SaveList<S>) => S;
  mark: (save: S) => ReactNode;
  sub: (save: S) => string;
  form: (props: { draft: S; onChange: (save: S) => void; onDone: () => void; onCancel: () => void; busy: boolean; isNew: boolean }) => ReactNode;
}) {
  const [editing, setEditing] = useState<{ draft: S; isNew: boolean } | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);
  const [problem, setProblem] = useState('');
  const close = () => setUi({ modal: null });

  const commit = async (next: SaveList<S>) => {
    const error = validate(next);
    if (error) { setProblem(error); return false; }
    setProblem('');
    try {
      await submit(next);
      return true;
    } catch (cause) {
      setProblem(errorText(cause));
      // 编辑框已经关掉时，失败原因改用全局提示，玩家仍能知道这次修改没有生效。
      if (getState().ui.modal !== 'saves') toast(`存档未保存：${errorText(cause)}`, 'error');
      return false;
    }
  };
  const finishEdit = async (list: SaveList<S>) => {
    if (!editing) return;
    const { draft, isNew } = editing;
    const next = isNew
      ? { active: draft.id, saves: [...list.saves, draft] }
      : { ...list, saves: list.saves.map((save) => (save.id === draft.id ? draft : save)) };
    if (await commit(next)) setEditing(null);
  };
  const remove = async (list: SaveList<S>, id: string) => {
    const rest = list.saves.filter((save) => save.id !== id);
    if (await commit({ active: list.active === id ? rest[0].id : list.active, saves: rest })) setConfirming(null);
  };

  let body;
  if (!saves) {
    body = loadError
      ? <div className="callout warn" role="alert">存档读取失败：{loadError}<button className="btn sm" onClick={onRetry}>重试</button></div>
      : <div className="save-loading"><Spinner /></div>;
  } else {
    const rows = editing?.isNew ? [...saves.saves, editing.draft] : saves.saves;
    body = (
      <>
        <ul className="save-list" data-testid="save-list">
          {rows.map((save) => {
            const active = save.id === saves.active;
            if (editing?.draft.id === save.id) {
              return (
                <li key={save.id} className="save-row editing">
                  {form({
                    draft: editing.draft, isNew: editing.isNew, busy,
                    onChange: (draft) => setEditing({ ...editing, draft }),
                    onDone: () => finishEdit(saves), onCancel: () => { setEditing(null); setProblem(''); },
                  })}
                </li>
              );
            }
            if (confirming === save.id) {
              return (
                <li key={save.id} className="save-row confirm" data-testid="save-confirm">
                  <span className="save-main"><b>删除「{save.name}」？</b><small>删除后无法恢复。</small></span>
                  <button className="btn ghost xs" onClick={() => setConfirming(null)} disabled={busy}>取消</button>
                  <button className="btn xs danger" onClick={() => remove(saves, save.id)} disabled={busy} data-testid="save-delete-confirm">删除</button>
                </li>
              );
            }
            return (
              <li key={save.id} className={'save-row' + (active ? ' on' : '')} data-save={save.id}>
                <button className="save-pick" aria-pressed={active} disabled={busy || !!editing}
                  onClick={() => { if (!active) commit({ ...saves, active: save.id }); }} title={active ? '当前存档' : '切换到这个存档'}>
                  <span className="save-radio" aria-hidden="true">{active && <I.check s={12} />}</span>
                  {mark(save)}
                  <span className="save-main">
                    <b>{save.name}</b>
                    <small className="num">{sub(save)}</small>
                  </span>
                </button>
                <button className="btn ghost xs" disabled={busy || !!editing} onClick={() => { setProblem(''); setEditing({ draft: { ...save }, isNew: false }); }} aria-label={`编辑：${save.name}`}>编辑</button>
                <button className="btn ghost xs" disabled={busy || !!editing || saves.saves.length <= 1}
                  title={saves.saves.length <= 1 ? '至少保留 1 个存档' : undefined}
                  onClick={() => { setProblem(''); setConfirming(save.id); }} aria-label={`删除：${save.name}`}>删除</button>
              </li>
            );
          })}
        </ul>
        {problem && <p className="save-problem bad-t" role="alert">{problem}</p>}
      </>
    );
  }
  return (
    <Modal
      title={<span className="row" style={{ gap: 6 }}>{title}<HintIcon>{note}</HintIcon></span>}
      onClose={close}
      width={width}
      footer={
        <>
          <button className="btn ghost" style={{ marginRight: 'auto' }} disabled={!saves || busy || !!editing || saves.saves.length >= SAVE_LIMIT}
            onClick={() => { if (saves) { setProblem(''); setConfirming(null); setEditing({ draft: newSave(saves), isNew: true }); } }} data-testid="save-add">
            <I.plus s={14} />新增存档
          </button>
          <button className="btn primary" onClick={close}>完成</button>
        </>
      }
    >
      <small className="hint-d save-note">{note}</small>
      {body}
    </Modal>
  );
}

/** 管理 BDSP 玩家存档。 */
export function SavesModal() {
  const saves = useSaves();
  const loadError = useStore((s) => s.savesError);
  const busy = useStore((s) => s.savesBusy);
  return useSaveListModal<TrainerSave>({
    title: '玩家存档',
    note: '晶灿钻石和明亮珍珠的独占定点不同，启动定点时按当前存档的版本检查目标。表 ID / 里 ID 只影响展示的 PID。',
    saves, loadError, busy,
    onRetry: () => refreshSaves().catch(() => undefined),
    validate: savesError,
    submit: (next) => saveSaves(normalizeSaves(next)),
    newSave,
    mark: (save) => <VersionMark v={save.version} size={24} />,
    sub: (save) => `${VERSION_LABELS[save.version]} · TID ${pad5(save.tid)} · SID ${pad5(save.sid)}`,
    form: (props) => <SaveForm {...props} />,
  });
}

// ───────────── 火红叶绿 ─────────────

/** 读取一次火红叶绿存档并在重连后重读。读取失败由调用方通过 frlgSavesError 提示。 */
export function useFrlgSaves() {
  const saves = useStore((s) => s.frlgSaves);
  const failed = useStore((s) => !!s.frlgSavesError);
  const connected = useStore((s) => s.connected);
  useEffect(() => {
    if (connected && !saves && !failed) refreshFrlgSaves().catch(() => undefined);
  }, [connected, saves, failed]);
  return saves;
}

/** 侧栏底部的火红叶绿存档入口，与珍钻复刻的存档入口相同，显示当前存档与版本图标。 */
export function FrlgSavesDock() {
  const saves = useFrlgSaves();
  const failed = useStore((s) => s.frlgSavesError);
  const open = useStore((s) => s.ui.modal === 'saves');
  const current = activeFrlgSave(saves);
  const value = current ? current.name : failed ? '读取失败' : '…';
  return (
    <button
      className={'dock-row ' + (open ? 'open ' : '') + (failed && !current ? 'warn' : 'connected')}
      onClick={openSaves}
      data-testid="saves-dock"
      aria-label={current ? `玩家存档：${current.name}，${frlgGameLabel(current.game)}` : '玩家存档'}
      aria-haspopup="dialog"
      title={current ? `${current.name} · ${frlgGameLabel(current.game)} · TID ${pad5(current.tid)} · SID ${pad5(current.sid)}` : failed || '玩家存档'}
    >
      <span className="dock-k"><I.user s={15} /><span className="dock-l">存档</span></span>
      <span className="dock-v">
        {current && <VersionMark v={frlgSaveVersion(current)} size={18} />}
        <b className="dock-s">{value}</b>
      </span>
    </button>
  );
}

/** 火红叶绿单个存档的编辑表单：名称、版本、语言、机型与 ID。语言或机型组合不受支持时由校验提示。 */
export function FrlgSaveForm({ draft, onChange, onDone, onCancel, busy, isNew, games }: {
  draft: FrlgSave; onChange: (save: FrlgSave) => void; onDone: () => void; onCancel: () => void; busy: boolean; isNew: boolean; games: readonly string[];
}) {
  const problem = frlgSaveError(draft, games);
  const parts = frlgGameParts(draft.game) ?? { version: 'FR', language: 'en', console: 'nx' };
  const setPart = (patch: Partial<FrlgGameParts>) => onChange({ ...draft, game: frlgGameKey({ ...parts, ...patch }) });
  return (
    <div className="save-form" data-testid="save-form">
      <div className="save-form-row">
        <label htmlFor="save-name">名称</label>
        <input id="save-name" className="inp sm" value={draft.name} autoFocus maxLength={SAVE_NAME_MAX * 2} disabled={busy}
          onChange={(e) => onChange({ ...draft, name: e.target.value })}
          onKeyDown={(e) => { if (e.key === 'Enter' && !problem && !busy) onDone(); }} />
      </div>
      <div className="save-form-row">
        <span className="save-form-l">版本</span>
        <Seg<FrlgVersion> size="sm" label="游戏版本" value={parts.version} disabled={busy} onChange={(version) => setPart({ version })}
          options={(['FR', 'LG'] as const).map((v) => ({ v, l: <><VersionMark v={v} size={15} />{FRLG_VERSION_LABELS[v]}</> }))} />
      </div>
      <div className="save-form-row">
        <span className="save-form-l">语言</span>
        <Seg<FrlgLanguage> size="sm" label="游戏语言" value={parts.language} disabled={busy} onChange={(language) => setPart({ language })}
          options={(['en', 'ja'] as const).map((v) => ({ v, l: FRLG_LANGUAGE_LABELS[v] }))} />
      </div>
      <div className="save-form-row">
        <span className="save-form-l">机型</span>
        <Seg<FrlgConsole> size="sm" label="主机机型" value={parts.console} disabled={busy} onChange={(console) => setPart({ console })}
          options={(['nx', 'nx2'] as const).map((v) => ({ v, l: FRLG_CONSOLE_LABELS[v] }))} />
      </div>
      <div className="save-form-row">
        <label htmlFor="save-tid">表 ID</label>
        <NumInput id="save-tid" className="sm" width={120} value={draft.tid} min={0} max={65535} disabled={busy} onChange={(tid) => onChange({ ...draft, tid })} />
        <label htmlFor="save-sid" className="save-form-l2">里 ID</label>
        <NumInput id="save-sid" className="sm" width={120} value={draft.sid} min={0} max={65535} disabled={busy} onChange={(sid) => onChange({ ...draft, sid })} />
      </div>
      <div className="save-form-f">
        {problem && <span className="bad-t">{problem}</span>}
        <span className="sp" />
        <button className="btn ghost sm" onClick={onCancel} disabled={busy}>取消</button>
        <button className="btn primary sm" onClick={onDone} disabled={busy || !!problem} data-testid="save-done">{busy ? <Spinner /> : null}{isNew ? '添加' : '完成'}</button>
      </div>
    </div>
  );
}

/** 管理火红叶绿玩家存档。版本、语言、机型和 ID 决定搜索用的游戏与闪光判定。 */
export function FrlgSavesModal() {
  const saves = useFrlgSaves();
  const loadError = useStore((s) => s.frlgSavesError);
  const busy = useStore((s) => s.frlgSavesBusy);
  const games = useStore((s) => s.frlgGames);
  return useSaveListModal<FrlgSave>({
    title: '玩家存档',
    note: '搜索方案按当前存档的版本、语言和机型计算初始 Seed，按表 ID / 里 ID 判定是否闪光。切换存档后需要重新搜索方案。',
    saves, loadError, busy,
    onRetry: () => refreshFrlgSaves().catch(() => undefined),
    validate: (next) => frlgSavesError(next, games),
    submit: saveFrlgSaves,
    newSave: newFrlgSave,
    mark: (save) => <VersionMark v={frlgSaveVersion(save)} size={24} />,
    sub: (save) => `${frlgGameLabel(save.game)} · TID ${pad5(save.tid)} · SID ${pad5(save.sid)}`,
    form: (props) => <FrlgSaveForm {...props} games={games} />,
    width: 540,
  });
}
