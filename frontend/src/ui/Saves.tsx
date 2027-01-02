import { useEffect, useState, type ReactNode } from 'react';
import type { FrlgSave, SaveLayout, ShortcutDirection, SwshSave, TrainerSave } from '../contract/types';
import { errorText } from '../lib/frames';
import { activeSave, MASTER_BALL_MAX, newSave, normalizeLayout, normalizeSaves, SAVE_LIMIT, SAVE_NAME_MAX, saveError, savesError, SHORTCUT_DIRECTIONS, VERSION_LABELS } from '../lib/saves';
import {
  activeFrlgSave, FRLG_CONSOLE_LABELS, FRLG_LANGUAGE_LABELS, FRLG_VERSION_LABELS, frlgGameKey, frlgGameLabel, frlgGameParts, frlgSaveError,
  frlgSavesError, frlgSaveVersion, newFrlgSave, type FrlgConsole, type FrlgGameParts, type FrlgLanguage, type FrlgVersion,
} from '../lib/frlg-saves';
import { activeSwshSave, cardId, newSwshSave, swshSaveError, swshSavesError, SWSH_VERSION_LABELS } from '../lib/swsh-saves';
import { getState, refreshFrlgSaves, refreshSaves, refreshSwsh, saveFrlgSaves, saveSaves, saveSwshSaves, setUi, toast, useStore } from '../store';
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
      title={current ? `${current.name}，${VERSION_LABELS[current.version]}，TID ${pad5(current.tid)}，SID ${pad5(current.sid)}` : failed || '玩家存档'}
    >
      <I.cart s={20} className='dock-ic' v={current ? current.version : undefined} />
      <b className='dock-s'>{value}</b>
    </button>
  );
}

const SCRIPT_DEFAULT = 'script';
const SCRIPT_NOTE = '运行脚本前，以此处的设置替换脚本中的 _钓竿方向、_单车方向与 _大师球位置。选「按脚本」则沿用脚本原值；脚本未用到的项不生效。';
const DIRECTION_OPTIONS = [{ v: SCRIPT_DEFAULT, l: '按脚本' }, ...SHORTCUT_DIRECTIONS] as const;

/** 快捷道具方向的一行。选「按脚本」时清除该项，运行时沿用脚本里写的默认值。 */
function DirectionRow({ label, name, value, onChange, disabled }: {
  label: string; name: string; value: ShortcutDirection | undefined; onChange: (value: ShortcutDirection | undefined) => void; disabled: boolean;
}) {
  return (
    <div className="save-form-row">
      <span className="save-form-l">{label}</span>
      <Seg<string> label={`快捷道具中${name}的方向`} value={value ?? SCRIPT_DEFAULT} disabled={disabled}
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
        <input id="save-name" className="inp" value={draft.name} autoFocus maxLength={SAVE_NAME_MAX * 2} disabled={busy}
          onChange={(e) => onChange({ ...draft, name: e.target.value })}
          onKeyDown={(e) => { if (e.key === 'Enter' && !problem && !busy) onDone(); }} />
      </div>
      <div className="save-form-row">
        <span className="save-form-l">版本</span>
        <Seg label="游戏版本" value={draft.version} disabled={busy} onChange={(version) => onChange({ ...draft, version })}
          options={(['BD', 'SP'] as const).map((v) => ({ v, l: <><VersionMark v={v} size={18} />{VERSION_LABELS[v]}</> }))} />
      </div>
      <div className="save-form-row">
        <label htmlFor="save-tid" title="表 ID">TID</label>
        <NumInput id="save-tid" width={120} value={draft.tid} min={0} max={65535} disabled={busy} onChange={(tid) => onChange({ ...draft, tid })} />
        <label htmlFor="save-sid" className="save-form-l2" title="里 ID">SID</label>
        <NumInput id="save-sid" width={120} value={draft.sid} min={0} max={65535} disabled={busy} onChange={(sid) => onChange({ ...draft, sid })} />
      </div>
      <div className="save-form-sec">
        <span>脚本设置</span>
        <HintIcon>{SCRIPT_NOTE}</HintIcon>
      </div>
      <DirectionRow label="钓鱼竿" name="钓鱼竿" value={draft.layout.rod} disabled={busy} onChange={(rod) => setLayout({ rod })} />
      <DirectionRow label="自行车" name="自行车" value={draft.layout.bike} disabled={busy} onChange={(bike) => setLayout({ bike })} />
      <div className="save-form-row">
        <span className="save-form-l">大师球</span>
        <Seg<string> label="大师球在投球界面的位置" value={ball === undefined ? SCRIPT_DEFAULT : 'set'} disabled={busy}
          onChange={(v) => setLayout({ masterBall: v === SCRIPT_DEFAULT ? undefined : ball ?? 1 })}
          options={[{ v: SCRIPT_DEFAULT, l: '按脚本' }, { v: 'set', l: '指定' }]} />
        {ball !== undefined && (
          <span className="save-form-ball">
            第<NumInput width={60} value={ball} min={1} max={MASTER_BALL_MAX} disabled={busy}
              aria-label="大师球在投球界面的序位" onChange={(masterBall) => setLayout({ masterBall })} />个
          </span>
        )}
      </div>
      <small className="hint-d save-form-note">{SCRIPT_NOTE}</small>
      <div className="save-form-f">
        {problem && <span className="bad-t">{problem}</span>}
        <span className="sp" />
        <button className="btn ghost" onClick={onCancel} disabled={busy}>取消</button>
        <button className="btn primary" onClick={onDone} disabled={busy || !!problem} data-testid="save-done">{busy ? <Spinner /> : null}{isNew ? '添加' : '完成'}</button>
      </div>
    </div>
  );
}

/** 存档列表弹窗用到的条目字段：编号与名称，其他字段由各游戏的表单和摘要处理。 */
interface SaveItem { id: string; name: string }
interface SaveList<S extends SaveItem> { active: string; saves: S[] }

/**
 * 存档列表弹窗：切换、新增、编辑、删除。每次确认都整份提交，后端校验通过才替换；
 * 失败时列表保持原样并显示原因。各游戏共用，表单、版本标记与摘要由调用方提供。
 * 以 Hook 形式在各游戏的弹窗组件里调用，编辑与确认状态属于调用它的弹窗。
 */
function useSaveListModal<S extends SaveItem>({ title, note, saves, loadError, busy, onRetry, validate, submit, newSave, mark, sub, form, width = 580, empty }: {
  title: ReactNode;
  /** 弹窗宽度（像素），摘要较长的游戏可加宽。 */
  width?: number;
  /** 允许一个存档也没有，此时显示这段话。不给出时至少保留一个。 */
  empty?: ReactNode;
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
    if (await commit({ active: list.active === id ? rest[0]?.id ?? '' : list.active, saves: rest })) setConfirming(null);
  };

  let body;
  if (!saves) {
    body = loadError
      ? <div className="callout warn" role="alert"><span className="grow">存档读取失败：{loadError}</span><button className="btn sm" onClick={onRetry}>重新读取</button></div>
      : <div className="save-loading"><Spinner /></div>;
  } else {
    const last = !empty && saves.saves.length <= 1;
    // 新存档提交成功后先出现在列表里，随后才退出编辑，此间只画一行。
    const rows = editing?.isNew && !saves.saves.some((save) => save.id === editing.draft.id) ? [...saves.saves, editing.draft] : saves.saves;
    body = (
      <>
        {!rows.length && <p className="save-empty">{empty}</p>}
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
                  <button className="btn ghost" onClick={() => setConfirming(null)} disabled={busy}>取消</button>
                  <button className="btn danger" onClick={() => remove(saves, save.id)} disabled={busy} data-testid="save-delete-confirm">删除</button>
                </li>
              );
            }
            return (
              <li key={save.id} className={'save-row' + (active ? ' on' : '')} data-save={save.id}>
                <button className="save-pick" aria-pressed={active} disabled={busy || !!editing}
                  onClick={() => { if (!active) commit({ ...saves, active: save.id }); }} title={active ? '当前存档' : '切换至此存档'}>
                  {mark(save)}
                  <span className="save-main">
                    <b>{save.name}{active && <em><I.check s={14} />使用中</em>}</b>
                    <small className="num">{sub(save)}</small>
                  </span>
                </button>
                <button className="btn ghost" disabled={busy || !!editing} onClick={() => { setProblem(''); setEditing({ draft: { ...save }, isNew: false }); }} aria-label={`编辑：${save.name}`}>编辑</button>
                <button className="btn ghost" disabled={busy || !!editing || last}
                  title={last ? '至少须保留一个存档' : undefined}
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
      title={<span className="row">{title}<HintIcon>{note}</HintIcon></span>}
      onClose={close}
      width={width}
      footer={editing ? undefined :
        <>
          <button className="btn ghost" style={{ margin: '0 auto 0 -14px' }} disabled={!saves || busy || saves.saves.length >= SAVE_LIMIT}
            onClick={() => { if (saves) { setProblem(''); setConfirming(null); setEditing({ draft: newSave(saves), isNew: true }); } }} data-testid="save-add">
            <I.plus s={16} />新建存档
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
    note: '两个版本的独占定点各不相同，启动时依当前存档的版本核对目标。TID 与 SID 仅影响所示的 PID。',
    saves, loadError, busy,
    onRetry: () => refreshSaves().catch(() => undefined),
    validate: savesError,
    submit: (next) => saveSaves(normalizeSaves(next)),
    newSave,
    mark: (save) => <VersionMark v={save.version} size={40} />,
    sub: (save) => `${VERSION_LABELS[save.version]}，TID ${pad5(save.tid)}，SID ${pad5(save.sid)}`,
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
      title={current ? `${current.name}，${frlgGameLabel(current.game)}，TID ${pad5(current.tid)}，SID ${pad5(current.sid)}` : failed || '玩家存档'}
    >
      <I.cart s={20} className='dock-ic' v={current ? frlgSaveVersion(current) : undefined} />
      <b className='dock-s'>{value}</b>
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
        <input id="save-name" className="inp" value={draft.name} autoFocus maxLength={SAVE_NAME_MAX * 2} disabled={busy}
          onChange={(e) => onChange({ ...draft, name: e.target.value })}
          onKeyDown={(e) => { if (e.key === 'Enter' && !problem && !busy) onDone(); }} />
      </div>
      <div className="save-form-row">
        <span className="save-form-l">版本</span>
        <Seg<FrlgVersion> label="游戏版本" value={parts.version} disabled={busy} onChange={(version) => setPart({ version })}
          options={(['FR', 'LG'] as const).map((v) => ({ v, l: <><VersionMark v={v} size={18} />{FRLG_VERSION_LABELS[v]}</> }))} />
      </div>
      <div className="save-form-row">
        <span className="save-form-l">语言</span>
        <Seg<FrlgLanguage> label="游戏语言" value={parts.language} disabled={busy} onChange={(language) => setPart({ language })}
          options={(['en', 'ja'] as const).map((v) => ({ v, l: FRLG_LANGUAGE_LABELS[v] }))} />
      </div>
      <div className="save-form-row">
        <span className="save-form-l">机型</span>
        <Seg<FrlgConsole> label="主机机型" value={parts.console} disabled={busy} onChange={(console) => setPart({ console })}
          options={(['nx', 'nx2'] as const).map((v) => ({ v, l: FRLG_CONSOLE_LABELS[v] }))} />
      </div>
      <div className="save-form-row">
        <label htmlFor="save-tid" title="表 ID">TID</label>
        <NumInput id="save-tid" width={120} value={draft.tid} min={0} max={65535} disabled={busy} onChange={(tid) => onChange({ ...draft, tid })} />
        <label htmlFor="save-sid" className="save-form-l2" title="里 ID">SID</label>
        <NumInput id="save-sid" width={120} value={draft.sid} min={0} max={65535} disabled={busy} onChange={(sid) => onChange({ ...draft, sid })} />
      </div>
      <div className="save-form-f">
        {problem && <span className="bad-t">{problem}</span>}
        <span className="sp" />
        <button className="btn ghost" onClick={onCancel} disabled={busy}>取消</button>
        <button className="btn primary" onClick={onDone} disabled={busy || !!problem} data-testid="save-done">{busy ? <Spinner /> : null}{isNew ? '添加' : '完成'}</button>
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
    note: '搜索方案时，依当前存档的版本、语言与机型推算初始 Seed，依 TID 与 SID 判定闪光。切换存档后须重新搜索。',
    saves, loadError, busy,
    onRetry: () => refreshFrlgSaves().catch(() => undefined),
    validate: (next) => frlgSavesError(next, games),
    submit: saveFrlgSaves,
    newSave: newFrlgSave,
    mark: (save) => <VersionMark v={frlgSaveVersion(save)} size={40} />,
    sub: (save) => `${frlgGameLabel(save.game)}，TID ${pad5(save.tid)}，SID ${pad5(save.sid)}`,
    form: (props) => <FrlgSaveForm {...props} games={games} />,
    width: 600,
  });
}

// ───────────── 剑盾 ─────────────

/** 读取一次剑盾的选项目录与设置，重连后重读。读取失败由调用方通过 `swsh.error` 提示。 */
export function useSwshSaves() {
  const saves = useStore((s) => s.swsh.saves);
  const failed = useStore((s) => !!s.swsh.error);
  const connected = useStore((s) => s.connected);
  useEffect(() => {
    if (connected && !saves && !failed) refreshSwsh().catch(() => undefined);
  }, [connected, saves, failed]);
  return saves;
}

/** 侧栏底部的剑盾存档入口。列表可以为空，此时提示新建。 */
export function SwshSavesDock() {
  const saves = useSwshSaves();
  const failed = useStore((s) => s.swsh.error);
  const open = useStore((s) => s.ui.modal === 'saves');
  const current = activeSwshSave(saves), warn = !current && (!!saves || !!failed);
  return (
    <button
      className={'dock-row ' + (open ? 'open ' : '') + (warn ? 'warn' : 'connected')}
      onClick={openSaves}
      data-testid="saves-dock"
      aria-label={current ? `玩家存档：${current.name}，${SWSH_VERSION_LABELS[current.version]}` : '玩家存档'}
      aria-haspopup="dialog"
      title={current ? `${current.name}，${SWSH_VERSION_LABELS[current.version]}，TID ${pad5(current.tid)}，SID ${pad5(current.sid)}` : failed || '玩家存档'}
    >
      <I.cart s={20} className='dock-ic' v={current?.version} />
      <b className='dock-s'>{current ? current.name : saves ? '新建存档' : failed ? '读取失败' : '…'}</b>
    </button>
  );
}

/** 填写中的编号：只留数字，空白记为 `NaN`。越界的照实留着，由校验说明，不悄悄改成别的数。 */
const readId = (text: string) => {
  const digits = text.replace(/[０-９]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0)).replace(/\D/g, '');
  return digits ? Number(digits) : NaN;
};
const idText = (value: number) => (Number.isNaN(value) ? '' : String(value));

/** 剑盾单个存档的编辑表单。 */
export function SwshSaveForm({ draft, onChange, onDone, onCancel, busy, isNew }: {
  draft: SwshSave; onChange: (save: SwshSave) => void; onDone: () => void; onCancel: () => void; busy: boolean; isNew: boolean;
}) {
  const problem = swshSaveError(draft), card = cardId(draft.tid, draft.sid);
  return (
    <div className="save-form" data-testid="save-form">
      <div className="save-form-row">
        <label htmlFor="save-name">名称</label>
        <input id="save-name" className="inp" value={draft.name} autoFocus maxLength={SAVE_NAME_MAX * 2} disabled={busy}
          onChange={(e) => onChange({ ...draft, name: e.target.value })}
          onKeyDown={(e) => { if (e.key === 'Enter' && !problem && !busy) onDone(); }} />
      </div>
      <div className="save-form-row">
        <span className="save-form-l">版本</span>
        <Seg label="游戏版本" value={draft.version} disabled={busy} onChange={(version) => onChange({ ...draft, version })}
          options={(['SW', 'SH'] as const).map((v) => ({ v, l: SWSH_VERSION_LABELS[v] }))} />
      </div>
      <div className="save-form-row">
        <label htmlFor="save-tid" title="内部表 ID">TID</label>
        <input id="save-tid" className="inp num save-id" inputMode="numeric" maxLength={6} placeholder="0–65535" value={idText(draft.tid)} disabled={busy} aria-invalid={draft.tid > 65535} onChange={(e) => onChange({ ...draft, tid: readId(e.target.value) })} />
        <label htmlFor="save-sid" className="save-form-l2" title="内部里 ID">SID</label>
        <input id="save-sid" className="inp num save-id" inputMode="numeric" maxLength={6} placeholder="0–65535" value={idText(draft.sid)} disabled={busy} aria-invalid={draft.sid > 65535} onChange={(e) => onChange({ ...draft, sid: readId(e.target.value) })} />
      </div>
      {/* SPEC-SWSH：两种编号容易混淆，填错只会让闪光判定悄悄出错，所以把换算结果摆出来供玩家核对。 */}
      <div className="save-form-row">
        <span className="save-form-l">卡片 ID</span>
        <output className="num save-card" data-testid="save-card">{card ?? '—'}</output>
      </div>
      <p className="save-form-note">TID 与 SID 填游戏内部的编号，不是训练家卡上的 6 位 ID。卡片 ID 由两者换算，与训练家卡上显示的一致，才说明填对了。</p>
      <div className="save-form-row">
        <span className="save-form-l">护符</span>
        {([['shinyCharm', '闪耀护符'], ['markCharm', '证章护符']] as const).map(([key, label]) => (
          <label key={key} className="save-charm"><input type="checkbox" className="switch" checked={draft[key]} disabled={busy} onChange={(e) => onChange({ ...draft, [key]: e.target.checked })} />{label}</label>
        ))}
      </div>
      <div className="save-form-f">
        {problem && <span className="bad-t" role="status">{problem}</span>}
        <span className="sp" />
        <button className="btn ghost" onClick={onCancel} disabled={busy}>取消</button>
        <button className="btn primary" onClick={onDone} disabled={busy || !!problem} data-testid="save-done">{busy ? <Spinner /> : null}{isNew ? '添加' : '完成'}</button>
      </div>
    </div>
  );
}

/** 管理剑盾玩家存档。版本决定遭遇表，TID/SID 与护符决定闪光和证章的判定。 */
export function SwshSavesModal() {
  const saves = useSwshSaves();
  const loadError = useStore((s) => s.swsh.error);
  const busy = useStore((s) => s.swsh.savesBusy);
  return useSaveListModal<SwshSave>({
    title: '玩家存档',
    note: '搜索依当前存档的版本取遭遇表，依内部 TID、SID 与护符判定闪光和证章。切换存档后须重新搜索。',
    empty: '尚未建立存档。请先查得存档的内部 TID 与 SID，再点「新建存档」填写。',
    saves, loadError, busy,
    onRetry: () => refreshSwsh().catch(() => undefined),
    validate: swshSavesError,
    submit: saveSwshSaves,
    newSave: newSwshSave,
    mark: (save) => <VersionMark v={save.version} size={40} />,
    sub: (save) => [`${SWSH_VERSION_LABELS[save.version]}，TID ${pad5(save.tid)}，SID ${pad5(save.sid)}，卡片 ID ${cardId(save.tid, save.sid)}`, save.shinyCharm && '闪耀护符', save.markCharm && '证章护符'].filter(Boolean).join('，'),
    form: (props) => <SwshSaveForm {...props} />,
    width: 620,
  });
}
