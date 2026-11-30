import { useState } from 'react';
import { ArrowRight, Check, Clock3, Copy, FilePlus2, FolderOpen, Pencil, Play, Save, Square, Trash2 } from 'lucide-react';
import { newBlinkConfig, roiFitsEye, eyeTemplateSize, type BlinkController, type BlinkMode } from '../blink';
import type { VideoState } from '../devices';
import { Dialog } from './Dialog';

const timingFields = [
  ['timeDelay', '时间延迟', '眨眼时间延迟', 0, 999, .1, 'Timeline 切换后等待的秒数'],
  ['advanceDelay', '帧数延迟', '眨眼帧数延迟', 0, 9999, 1, '时间延迟结束后一次性增加的推进数'],
  ['advanceDelay2', '帧数延迟 2', '眨眼帧数延迟2', 0, 9999, 1, 'Timeline 第 11 次事件前追加一次'],
  ['timelineNpc', 'Timeline NPC 数', 'Timeline NPC 数', -1, 999, 1, '每 1.017 秒的推进来源数为此值 +1；-1 表示没有此类来源'],
  ['pokemonNpc', '宝可梦 NPC 数', '宝可梦 NPC 数', 0, 999, 1, 'Timeline 中使用随机眨眼间隔的宝可梦数量'],
] as const;
const DRAFT = '__draft__';

export function BlinkWorkspace({ blink, video, onSendSeed }: { blink: BlinkController; video: VideoState; onSendSeed?: (pair: string[]) => void }) {
  const [nameDialog, setNameDialog] = useState<{ mode: 'save-as' | 'rename'; value: string } | null>(null);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [copied, setCopied] = useState('');
  const { config, setConfig, state, busy } = blink;
  const update = (values: Partial<typeof config>) => setConfig(current => ({ ...current, ...values }));
  const rect = config.roi;
  const sizeMismatch = !roiFitsEye(config);
  const resolutionMismatch = video.status === 'connected' && !!config.sourceWidth && (config.sourceWidth !== video.width || config.sourceHeight !== video.height);
  const ready = Boolean(config.eye && rect && !sizeMismatch && video.status === 'connected' && config.sourceWidth === video.width && config.sourceHeight === video.height);
  const locked = busy || Boolean(blink.selection) || blink.selecting;
  const unavailable = !ready || Boolean(blink.selection) || blink.selecting || (busy && state.status !== 'tracking') || !window.desktop?.blink;
  const capturing = ['starting', 'capturing', 'solving'].includes(state.status) || (state.status === 'stopping' && !state.tracking);
  const hasSeed = config.seed.length === 4 && config.seed.every(word => /^[\da-f]{1,8}$/i.test(word)) && config.seed.some(word => !/^0+$/.test(word));
  const pair = state.result?.pair?.length === 2 ? state.result.pair : null;
  const advances = state.tracking?.advances ?? state.result?.baselineAdvances;
  const eyeSize = eyeTemplateSize(config);
  const actionButton = (mode: BlinkMode, label: string, primary = false) => {
    const active = capturing && state.mode === mode;
    return <button className={'button' + (active ? ' danger' : primary ? ' primary' : '')} type="button"
      aria-label={active ? `停止${label}` : label}
      title={mode === 'reidentify' && !active && !hasSeed ? '先捕捉 Seed 或选择已有预设，再进行校正' : undefined}
      disabled={active ? state.status === 'stopping' : unavailable}
      onClick={() => {
        if (active) { void blink.stop(); return; }
        if (mode === 'reidentify' && !hasSeed) { blink.setNotice('请先捕捉 Seed 或选择已有配置，再进行校正。'); return; }
        void blink.run(mode);
      }}>{active ? <><Square size={13} />停止</> : <>{mode === 'recover' && <Play size={14} />}{label}</>}</button>;
  };
  const reason = !window.desktop?.blink ? '请在桌面应用中使用眨眼捕获。' : video.status !== 'connected' ? '需要先连接视频源（左上角电视图标）。' : !config.eye || !rect ? '先截取眼睛并框选识别区域。' : resolutionMismatch ? `预设分辨率 ${config.sourceWidth}×${config.sourceHeight} 与当前视频 ${video.width}×${video.height} 不同，请重新框选。` : '';
  const message = blink.notice || (sizeMismatch ? 'ROI 小于眼睛模板，请扩大 ROI 或重新截取更小的眼睛。' : state.status === 'error' ? state.message : !busy && ready ? blink.observation?.error : '');
  const messageError = !blink.notice && (sizeMismatch || state.status === 'error' || Boolean(blink.observation?.error));
  const copy = async (label: string, text: string) => {
    try { await navigator.clipboard.writeText(text); setCopied(label); window.setTimeout(() => setCopied(current => current === label ? '' : current), 1500); }
    catch { blink.setNotice('复制失败，请手动选中文字复制。'); }
  };
  const selectedValue = blink.savedName ?? DRAFT;
  const presetState = !blink.savedName ? '草稿 · 未保存' : blink.dirty ? '有未保存修改' : '已保存';
  return <section className="blink-workspace" aria-label="眨眼捕获工作区">
    <header className="blink-heading"><h2>眨眼捕获</h2><span>Project_Xs 算法 · 需要视频源</span></header>
    <div className="blink-scroll">
      <div className="blink-form">
        <section className="blink-section" aria-label="捕捉操作">
          <h3>捕获 Seed<small>当前预设：{blink.savedName ?? (config.name.trim() || '未命名草稿')}{blink.dirty ? '（有未保存修改）' : ''}</small></h3>
          <div className="blink-capture-actions">{actionButton('recover', '捕捉 Seed', true)}{actionButton('munchlax', 'TID/SID 测种', true)}{actionButton('reidentify', '校正')}<button className="button" title="捕获或校正成功后可切换 Timeline" disabled={state.status !== 'tracking' || state.mode === 'munchlax'} onClick={() => void blink.timeline()}><Clock3 size={14} />Timeline</button></div>
          {reason && !busy && <p className="blink-requirement">{reason}</p>}
          {message && <p className="blink-action-message" role={messageError ? 'alert' : 'status'}>{message}</p>}
        </section>
        <section className="blink-section blink-result" aria-label="捕获结果">
          <h3>结果与去向</h3>
          {pair ? <>
            <dl className="blink-result-values">
              <div><dt>当前帧数</dt><dd className="num">{advances?.toLocaleString() ?? '—'}</dd></div>
              {pair.map((value, index) => <div key={index}><dt>Seed {index}</dt><dd><code className="num">{value}</code><button type="button" className="icon-button" aria-label={`复制 Seed ${index}`} title={`复制 Seed ${index}`} onClick={() => void copy(`seed${index}`, value)}>{copied === `seed${index}` ? <Check size={13} /> : <Copy size={13} />}</button></dd></div>)}
            </dl>
            <div className="blink-result-actions">
              {onSendSeed && <button type="button" className="button primary" onClick={() => onSendSeed(pair)}>填入定点数据<ArrowRight size={14} /></button>}
              <span>校正、Timeline 与自动流程会继续使用这次捕获的状态。</span>
            </div>
          </> : <p className="blink-result-empty">捕获完成后在这里显示 Seed，可复制或一键填入定点数据查看候选。</p>}
        </section>
        <section className="blink-section blink-presets" aria-label="测种预设">
          <h3>测种预设<small>保存眼睛模板、识别区域与时序，自动流程可直接选用</small></h3>
          <div className="blink-config-row">
            <label className="blink-config-picker"><span className="sr-only">选择测种预设</span>
              <select aria-label="选择测种预设" value={selectedValue} disabled={locked} onChange={event => { if (event.target.value !== DRAFT) blink.select(event.target.value); }}>
                {!blink.savedName && <option value={DRAFT}>{config.name.trim() ? `${config.name.trim()}（未保存）` : '未命名草稿'}</option>}
                {blink.configs.map(saved => <option key={saved.name} value={saved.name}>{saved.name}</option>)}
              </select>
            </label>
            <span className="state-chip" data-tone={blink.dirty ? 'warn' : 'ok'} aria-label={`预设状态：${presetState}`}>{presetState}</span>
            <div className="blink-config-actions">
              <button className="button" type="button" aria-label="保存预设" disabled={locked || (!blink.dirty && !!blink.savedName)} onClick={() => blink.savedName ? blink.save() : config.name.trim() ? blink.saveAs(config.name) : setNameDialog({ mode: 'save-as', value: '' })}><Save size={13} />保存</button>
              <button className="button" type="button" aria-label="另存为预设" disabled={locked} onClick={() => setNameDialog({ mode: 'save-as', value: '' })}>另存为</button>
              <button className="icon-button" type="button" aria-label="重命名预设" title="重命名预设" disabled={locked || !blink.savedName} onClick={() => setNameDialog({ mode: 'rename', value: blink.savedName || '' })}><Pencil size={14} /></button>
              <button className="icon-button danger-icon" type="button" aria-label="删除预设" title="删除预设" disabled={locked || !blink.savedName} onClick={() => setDeleteOpen(true)}><Trash2 size={14} /></button>
              <button className="icon-button" type="button" aria-label="新建空白预设" title="新建空白预设" disabled={locked} onClick={() => { setConfig({ ...newBlinkConfig(), name: '' }); blink.setNotice('已新建空白草稿，框选眼睛后保存为预设。'); }}><FilePlus2 size={14} /></button>
              <button className="icon-button" type="button" aria-label="导入 Project_Xs 配置" title="导入 Project_Xs 配置（JSON）" disabled={locked || !window.desktop?.blink} onClick={() => void blink.importConfig()}><FolderOpen size={14} /></button>
            </div>
          </div>
        </section>
        <section className="blink-section" aria-label="识别区域">
          <h3>识别区域<small>点按钮后，在右侧视频上按住右键拖动框选</small></h3>
          <div className="blink-region-actions">
            <button className="button" title="点击后在右侧视频中右键拖动框选" disabled={locked || video.status !== 'connected'} onClick={() => void blink.beginSelection('eye')}>截取眼睛</button>
            <button className="button" title="点击后在右侧视频中右键拖动框选" disabled={locked || video.status !== 'connected'} onClick={() => void blink.beginSelection('roi')}>框选眼睛区域</button>
          </div>
          <dl className="blink-region-status">
            <div data-ok={!!config.eye || undefined}><dt>眼睛模板</dt><dd>{config.eye ? eyeSize ? `${eyeSize.width}×${eyeSize.height}` : '已设置' : '未截取'}</dd></div>
            <div data-ok={!!rect || undefined}><dt>识别区域</dt><dd>{rect ? `${rect.width}×${rect.height}` : '未框选'}</dd></div>
            <div><dt>预设分辨率</dt><dd>{config.sourceWidth ? `${config.sourceWidth}×${config.sourceHeight}` : '—'}</dd></div>
          </dl>
          <label className="blink-npc" title="玩家眨眼捕获和持续推进时的 NPC 数量">NPC 数<input aria-label="眨眼NPC数" className="num" type="number" min={0} max={999} step={1} value={config.npc} disabled={locked} onChange={event => update({ npc: Number(event.target.value) })} /></label>
        </section>
        <details className="blink-section blink-advanced" aria-label="高级时序">
          <summary><h3>Timeline 时序<small>{timingFields.length + 2} 项 · 仅 Timeline 与特殊场景需要</small></h3></summary>
          <div className="blink-form-fields">
            {timingFields.map(([key, label, aria, min, max, step, help]) => <label key={key} title={help}>{label}<span className="blink-unit-input"><input aria-label={aria} className="num" type="number" min={min} max={max} step={step} value={config[key]} disabled={locked} onChange={event => update({ [key]: Number(event.target.value) })} />{key === 'timeDelay' && <span>秒</span>}</span></label>)}
            <label className="blink-check"><input type="checkbox" checked={config.noisy} disabled={locked} onChange={event => update({ noisy: event.target.checked, ...(event.target.checked ? { pokemonNpc: 1 } : {}) })} />1 PK NPC 校正</label>
            <label className="blink-check" title="对应 Project_Xs 的 +1 on menu close"><input type="checkbox" checked={config.menuClose} disabled={locked} onChange={event => update({ menuClose: event.target.checked })} />关闭菜单 +1</label>
          </div>
        </details>
      </div>
    </div>
    {nameDialog && <Dialog title={nameDialog.mode === 'rename' ? '重命名预设' : '另存为预设'} close={() => setNameDialog(null)} className="blink-name-dialog">
      <form className="dialog-body" onSubmit={event => { event.preventDefault(); const ok = nameDialog.mode === 'rename' ? blink.rename(blink.savedName || '', nameDialog.value) : blink.saveAs(nameDialog.value); if (ok) setNameDialog(null); }}>
        <label className="field"><span className="field-label">预设名称</span><input autoFocus aria-label="预设名称" maxLength={40} value={nameDialog.value} placeholder="例如：洞窟入口眨眼" onChange={event => setNameDialog({ ...nameDialog, value: event.target.value })} /></label>
        {blink.notice && <p className="panel-error" role="alert">{blink.notice}</p>}
        <div className="dialog-actions"><button type="button" className="button" onClick={() => setNameDialog(null)}>取消</button><button type="submit" className="button primary" disabled={!nameDialog.value.trim()}>{nameDialog.mode === 'rename' ? '保存名称' : '确认保存'}</button></div>
      </form>
    </Dialog>}
    {deleteOpen && blink.savedName && <Dialog title="删除预设" close={() => setDeleteOpen(false)} className="blink-name-dialog">
      <div className="dialog-body"><p>删除预设“{blink.savedName}”？自动流程中选用它的流程需要重新选择。当前编辑内容会保留为未保存草稿。</p>
        <div className="dialog-actions"><button type="button" className="button" onClick={() => setDeleteOpen(false)}>取消</button><button type="button" className="button danger" onClick={() => { blink.remove(blink.savedName!); setDeleteOpen(false); }}>删除预设</button></div></div>
    </Dialog>}
  </section>;
}
