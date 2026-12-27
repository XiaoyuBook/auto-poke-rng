import { useState } from 'react';
import type { FrlgEntry, FrlgOptions, FrlgPackageInfo, FrlgPlan, FrlgPlanRequest, FrlgRunOptions, FrlgRunSupport } from '../contract/types';
import { STATS_SHORT } from '../data/game';
import { fmtElapsed, fmtInt } from '../lib/format';
import { planSpan } from '../lib/frlg-progress';
import { frlgSay } from '../lib/frlg-words';
import { HintIcon, NumInput, rowKey, Seg } from '../ui/common';
import { I, Spinner } from '../ui/icons';
import { GENDER_LABEL, TYPE_LABEL } from './FrlgTarget';

/** 点「方案」「运行」那两句话以后上台的内容。改动立即写回，没有确定按钮。 */

/** 方案个体的闪光分类。 */
export const SHINY_RESULT_LABEL: Record<string, string> = { None: '非闪', Star: '星闪', Square: '方闪' };
export const ivList = (ivs: FrlgPlan['target']['ivs']) => [ivs.hp, ivs.attack, ivs.defense, ivs.sp_attack, ivs.sp_defense, ivs.speed];
export const japanese = (game: string) => game.includes('_jpn_');
/** 从开机走到目标帧要多久，按正常走帧算。读不懂的格式显示原文。 */
const planTime = (text: string) => { const ms = planSpan(text); return ms === null ? text : `约 ${fmtElapsed(ms)}`; };

function Switch({ label, hint, checked, onChange, testId }: { label: string; hint?: string; checked: boolean; onChange: (v: boolean) => void; testId?: string }) {
  return (
    <label className="lrow" data-testid={testId}>
      {rowKey(label, hint)}
      <input className="switch" type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} />
    </label>
  );
}

export function PlanPanel({ plan, planning, request, options, natureZh, saveText, edit, setDirect, search, searchBlocked }: {
  plan: FrlgPlan | null; planning: boolean; request: FrlgPlanRequest; options: FrlgOptions; natureZh: Record<string, string>;
  /** 搜索按哪个存档算，存档还没读到时为空 */
  saveText: string;
  edit: (patch: Partial<FrlgPlanRequest>) => void; setDirect: (on: boolean) => void;
  search: () => void; searchBlocked: string;
}) {
  const t = plan?.target?.pid ? plan.target : undefined, jp = japanese(request.game), direct = !!request.directMode;
  // 不能运行的原因，后端在路线、运行支持和提醒里各给一份。这里只写一遍，写在提醒之前。
  const notes = plan ? [...new Set([...(plan.route_support.can_start ? [] : [plan.route_support.summary]), ...(plan.runSupport.canRun || !plan.runSupport.reason ? [] : [plan.runSupport.reason])].map(frlgSay))] : [];
  const tips = plan ? [...new Set(plan.warnings.map(frlgSay))].filter((text) => !notes.includes(text)) : [];
  return (
    <>
      <div className="fs-h">
        <h2>{direct ? '指定方案' : plan ? '搜索结果' : '搜索方案'}</h2>
        {plan && !direct && <button className="btn link" disabled={planning || !!searchBlocked} title={searchBlocked || undefined} onClick={search}>重新搜索</button>}
      </div>
      {plan ? (
        <div className="fs-plan">
          <dl className="fs-big">
            <div><dt>初始 Seed</dt><dd className="num">{plan.initial_seed.seed}</dd></div>
            <div><dt>目标帧</dt><dd className="num">{fmtInt(plan.initial_seed.advances)}</dd></div>
            <div><dt>Seed 模式</dt><dd className="num">{plan.seedMode ?? '—'}</dd></div>
            <div><dt>开机至目标帧<HintIcon>按正常推进估算。目标帧较大时，脚本会借教学电视（Teachy TV）快进，实际用时远短于此。</HintIcon></dt><dd className="num">{planTime(plan.initial_seed.total_time)}</dd></div>
          </dl>
          {t ? (
            <>
              <p className="fs-one">
                <span>{[
                  <span key="s" className={t.shiny === 'None' ? undefined : 'gold'}>{SHINY_RESULT_LABEL[t.shiny] ?? t.shiny}</span>,
                  natureZh[t.nature] ?? t.nature, t.level ? `${t.level} 级` : '', t.gender && t.gender !== '-' ? GENDER_LABEL[t.gender] ?? t.gender : '', t.ability ? options.abilityZh[t.ability] ?? t.ability : '',
                  t.hidden_type ? `觉醒力量 ${TYPE_LABEL[t.hidden_type] ?? t.hidden_type}${t.hidden_power ? ` ${t.hidden_power}` : ''}` : '',
                ].filter(Boolean).map((part, i) => <span key={i}>{i > 0 && '、'}{part}</span>)}</span>
                <span className="dim">PID <span className="num">{t.pid}</span></span>
              </p>
              <ul className="fs-ivs" aria-label="个体值">{ivList(t.ivs).map((v, i) => <li key={i} data-full={v === 31 || undefined}><b className="num">{v}</b><small>{STATS_SHORT[i]}</small></li>)}</ul>
            </>
          ) : <p className="dim">按指定的 Seed 与帧数运行，故无个体信息。</p>}
          {notes.map((text) => <p key={text} className="warn-t">{text}</p>)}
          {tips.map((text) => <p key={text} className="dim">{text}</p>)}
        </div>
      ) : <p className="hs-p">{direct ? '跳过搜索，直接采用下方填写的初始 Seed 与帧数。' : saveText ? `依存档${saveText}推算，找出最快抵达目标的初始 Seed 与帧数。` : '读取存档后即可搜索。'}</p>}
      <h3>{plan ? `更改以下任一项，均须重新${direct ? '生成' : '搜索'}` : direct ? '初始 Seed 与帧数' : '搜索范围'}</h3>
      <div className="hs-rows">
        <Switch label="指定 Seed 与帧数" hint="跳过搜索，直接以已知的初始 Seed 与帧数生成方案。" checked={direct} onChange={setDirect} testId="frlg-direct" />
        {direct ? (
          <div className="lrow">{rowKey('初始 Seed 与帧数')}
            <span className="row">
              <input className="inp num" aria-label="初始 Seed" placeholder="0000–FFFF" style={{ width: 116 }} value={request.directSeed ?? ''} onChange={(e) => edit({ directSeed: e.target.value.toUpperCase() })} />
              <NumInput aria-label="目标帧数" value={request.directAdvances ?? 0} min={0} max={10000000} width={104} onChange={(directAdvances) => edit({ directAdvances })} />
            </span>
          </div>
        ) : (
          <div className="lrow">{rowKey('帧数范围', '原版默认 3000 至 100000。2.0 脚本以目标帧减 100 为搜索下界，目标帧低于 100 时无法运行。')}
            <span className="row">
              <NumInput aria-label="最小帧数" value={request.minAdvances} min={0} max={10000000} width={104} onChange={(minAdvances) => edit({ minAdvances })} />
              <span className="dim">至</span>
              <NumInput aria-label="最大帧数" value={request.maxAdvances} min={0} max={10000000} width={104} onChange={(maxAdvances) => edit({ maxAdvances })} />
            </span>
          </div>
        )}
        <div className="lrow">{rowKey('Seed 模式', jp ? '日版仅有模式 0。' : '自动选用启动等待最短的模式。')}
          <select className="sel" aria-label="Seed 模式" value={request.seedMode ?? ''} onChange={(e) => edit({ seedMode: e.target.value === '' ? null : Number(e.target.value) })}>
            <option value="">自动</option>
            {(jp ? [0] : [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]).map((mode) => <option key={mode} value={mode}>{mode}</option>)}
          </select>
        </div>
      </div>
    </>
  );
}

/** 原生校准的轮数：只跑一轮、按首轮偏差再验一次、一直修正到命中。 */
export type Calibration = 'single' | 'verify' | 'continuous';
const CALIBRATION: Record<Calibration, { label: string; say: string }> = {
  single: { label: '单轮', say: '仅试捕一次，测出与目标的偏差。' },
  verify: { label: '复测一次', say: '首轮仅得一个普通解且须修正时，按实测偏差重启游戏，再验证一次。' },
  continuous: { label: '连续', say: '每轮按偏差修正后重启游戏，直至命中目标或出闪；连续三轮反查无解即停止。' },
};
export interface NativeRun {
  calibration: Calibration; setCalibration: (mode: Calibration) => void;
  /** 识图来源：ImgLabel 或它的上一级 */
  dir: string; setDir: (dir: string) => void;
  /** 本机识图库能用 */
  ready: boolean;
  importing: boolean; imported: { ok: boolean; text: string } | null; run: () => void;
  /** 目标帧较大，要用教学电视快进 */
  tv: boolean;
  exportDiagnostics: () => void;
}

function NativeRows({ native: n, locked, options, opt }: { native: NativeRun; locked: boolean; options: FrlgRunOptions; opt: (patch: Partial<FrlgRunOptions>) => void }) {
  return (
    <>
      <p className="fs-pkg-say warn-t">开始后将自 HOME 重启游戏，未保存的进度会丢失。</p>
      <p className="fs-pkg-say dim">仅适用于英文版火红、Switch 2、华蓝洞窟 1F 草丛。队伍须留一个空位，队首须会甜甜香气，球袋首位须为大师球{n.tv ? '，道具首位须为神奇糖果，重要道具首位须为已登记的 TEACHY TV' : ''}。未能捕获即停止。</p>
      <p className="fs-pkg-say dim">主机的系统语言须为简体中文，主题须为浅色，并关闭「跳过选择用户」。</p>
      <div className="lrow fs-pkg">{rowKey('识图来源', '识图库已随程序内置，原生校准无需导入外部图片；此导入入口将在后续版本移除。')}
        <input className="inp" aria-label="识图来源" value={n.dir} disabled={locked} onChange={(e) => n.setDir(e.target.value)} placeholder="已使用程序内置识图库，无需导入" title={n.dir || undefined} />
        <button className="btn" data-testid="frlg-import" disabled={locked || !n.dir.trim()} onClick={n.run}>{n.importing ? <><Spinner s={13} />正在导入</> : '导入'}</button>
      </div>
      {n.imported ? <p className={'fs-pkg-say' + (n.imported.ok ? '' : ' warn-t')} role={n.imported.ok ? 'status' : 'alert'}>{n.imported.ok && <I.check s={13} className="good-t" />}{n.imported.text}</p>
        : n.ready && <p className="fs-pkg-say"><I.check s={13} className="good-t" />本机识图库已就绪</p>}
      <div className="lrow">{rowKey('校准方式')}
        <Seg label="校准方式" value={n.calibration} onChange={n.setCalibration} disabled={locked} options={(Object.keys(CALIBRATION) as Calibration[]).map((v) => ({ v, l: CALIBRATION[v].label }))} />
      </div>
      <p className="fs-pkg-say dim">{CALIBRATION[n.calibration].say}</p>
      <Switch label="出闪自动录像" checked={!!options.recordShinyVideo} onChange={(recordShinyVideo) => opt({ recordShinyVideo })} />
      <Switch label="完整调试日志" checked={(options.debugLogOutput ?? 1) === 1} onChange={(on) => opt({ debugLogOutput: on ? 1 : 0 })} />
      <p className="fs-pkg-say"><button className="btn link" onClick={n.exportDiagnostics}>导出最近一次失败诊断</button></p>
    </>
  );
}

export function RunPanel({ entry, setEntry, locked, packageDir, setPackageDir, leaveDir, check, pkg, options, opt, support, supervision, setSupervision, project, native }: {
  entry: FrlgEntry | 'native'; setEntry: (entry: FrlgEntry | 'native') => void;
  native: NativeRun;
  /** 正在准备、运行或导入，入口不能再改 */
  locked: boolean;
  packageDir: string; setPackageDir: (dir: string) => void;
  /** 离开目录输入框：目录变过就检查一次 */
  leaveDir: () => void;
  /** 点「检查」：同一个目录也重新检查 */
  check: () => void;
  pkg: FrlgPackageInfo | null;
  options: FrlgRunOptions; opt: (patch: Partial<FrlgRunOptions>) => void; support: FrlgRunSupport | null;
  supervision: boolean; setSupervision: (on: boolean) => void;
  /** 上次生成的工程所在目录 */
  project: string;
}) {
  const [tune, setTune] = useState(false);
  const tab = (here: boolean, text: string, go: () => void, test: string) => <button type="button" role="tab" aria-selected={here} className={here ? 'on' : ''} onClick={go} data-testid={test}>{text}</button>;
  return (
    <>
      <div className="hs-tabs">
        <div className="hs-tabl" role="tablist" aria-label="运行设置">
          {tab(!tune, '运行方式', () => setTune(false), 'frlg-tab-run')}
          {entry !== 'native' && tab(tune, '校准与调试', () => setTune(true), 'frlg-tab-tune')}
        </div>
      </div>
      {tune && entry !== 'native' ? (
        <div className="hs-rows" data-testid="frlg-tune">
          <div className="lrow">{rowKey('Seed 校准方案', '原始众数取原版 12 轮的众数；锁定细调为实验功能。')}
            <Seg value={options.seedCalibrationScheme ?? 0} onChange={(seedCalibrationScheme) => opt({ seedCalibrationScheme })} options={[{ v: 0, l: '原始众数' }, { v: 1, l: '锁定细调' }]} label="Seed 校准方案" />
          </div>
          <div className="lrow">{rowKey('Seed 启动方案')}
            <Seg value={options.seedStartupScheme ?? 0} onChange={(seedStartupScheme) => opt({ seedStartupScheme })} options={[{ v: 0, l: 'HOME_BUFFER' }, { v: 1, l: '固定 HOME' }]} label="Seed 启动方案" />
          </div>
          <Switch label="存档已开启神秘礼物" hint="开启后，帧奇偶修正仅可采用菜单方案，预校准的帧修正亦单独记录。" checked={!!options.mysteryGiftEnabled} onChange={(mysteryGiftEnabled) => opt(mysteryGiftEnabled ? { mysteryGiftEnabled, frameParityScheme: 1 } : { mysteryGiftEnabled })} />
          <div className="lrow">{rowKey('帧奇偶修正')}
            <Seg value={options.mysteryGiftEnabled ? 1 : options.frameParityScheme ?? 1} disabled={!!options.mysteryGiftEnabled} onChange={(frameParityScheme) => opt({ frameParityScheme })} options={[{ v: 0, l: 'F1/F2' }, { v: 1, l: '菜单' }]} label="帧奇偶修正" />
          </div>
          <Switch label="HOME_BUFFER 低分自适应" hint="仅接受连续稳定的唯一最高分，默认关闭。" checked={!!options.homeBufferAdaptiveThreshold} onChange={(homeBufferAdaptiveThreshold) => opt({ homeBufferAdaptiveThreshold })} />
          <Switch label="命中后更新预校准" hint="仅在完整命中目标后保存，按版本、机型、Seed 模式、启动方案、入口与流程分别记录；帧修正另按帧奇偶方案与神秘礼物区分。" checked={!!options.updatePrecalibration} onChange={(updatePrecalibration) => opt({ updatePrecalibration })} />
          <Switch label="标签故障保护" hint="识图阶段超时或脚本报告失败时，立即停止并归中手柄，默认关闭。" checked={supervision} onChange={setSupervision} />
          <Switch label="完整调试日志" checked={(options.debugLogOutput ?? 1) === 1} onChange={(on) => opt({ debugLogOutput: on ? 1 : 0 })} />
        </div>
      ) : (
        <div className="hs-rows">
          <div className="lrow">{rowKey('入口', '正式版与时间轴版均按原版流程运行，后者另行输出时间轴；原生校准无需脚本包，由程序直接识别画面并操作。')}
            <Seg label="入口" value={entry} onChange={setEntry} disabled={locked} options={[{ v: 'formal', l: '正式版' }, { v: 'timeline', l: '时间轴版' }, { v: 'native', l: '原生校准' }]} />
          </div>
          {entry === 'native' ? <NativeRows native={native} locked={locked} options={options} opt={opt} /> : <>
          <div className="lrow fs-pkg">{rowKey('脚本包目录', '原版 2.0 脚本包（含两个入口、lib 与 ImgLabel）所在目录。')}
            <input className="inp" aria-label="脚本包目录" value={packageDir} onChange={(e) => setPackageDir(e.target.value)} onBlur={leaveDir} placeholder="例如 D:\NS火叶全自动一键乱数2.0" title={packageDir || undefined} />
            <button className="btn" onClick={check}>检查</button>
          </div>
          {pkg && (pkg.problem
            ? <p className="fs-pkg-say warn-t" role="alert">{pkg.problem}</p>
            : <p className="fs-pkg-say"><I.check s={13} className="good-t" />脚本包可用，版本 {pkg.version ?? '未登记'}，含 {pkg.libraries} 个库、{pkg.labels} 个标签</p>)}
          {pkg && !pkg.problem && (pkg.warnings ?? []).map((warning) => <p key={warning} className="fs-pkg-say warn-t">{warning}</p>)}
          <Switch label="遇到其他闪光时停止" checked={options.stopOnNonTargetShiny ?? true} onChange={(stopOnNonTargetShiny) => opt({ stopOnNonTargetShiny })} />
          <Switch label="出闪后继续捕捉" checked={!!options.continueCaptureAfterShiny} onChange={(continueCaptureAfterShiny) => opt({ continueCaptureAfterShiny })} />
          <Switch label="出闪自动录像" checked={!!options.recordShinyVideo} onChange={(recordShinyVideo) => opt({ recordShinyVideo })} />
          {support?.captureOptions && <Switch label="先行麻痹" checked={!!options.paralysis} onChange={(paralysis) => opt({ paralysis })} />}
          {support?.captureOptions && <Switch label="以点到为止削减 HP" checked={!!options.falseSwipe} onChange={(falseSwipe) => opt({ falseSwipe })} />}
          {support?.itemRngMode && <Switch label="道具乱数模式" checked={!!options.itemRngMode} onChange={(itemRngMode) => opt({ itemRngMode })} />}
          {support?.itemRngMode && options.itemRngMode && (
            <div className="lrow">{rowKey('队伍空位', '脚本将保存同等数量的携带道具目标。')}
              <NumInput aria-label="队伍空位" value={options.partyEmptySlots ?? 1} min={1} max={5} width={64} onChange={(partyEmptySlots) => opt({ partyEmptySlots })} />
            </div>
          )}
          {project && <p className="fs-pkg-say dim">上次生成的工程<HintIcon>每次开始均另行复制一份脚本包再作修改，仅保留最近 3 份，原脚本包不受影响。</HintIcon><span className="path">{project}</span></p>}
          </>}
        </div>
      )}
    </>
  );
}

/** 原生校准的那句话。 */
export const nativeWords = (mode: Calibration, o: FrlgRunOptions): string[] => ['原生校准', CALIBRATION[mode].label, ...(o.recordShinyVideo ? ['出闪录像'] : []), ...(o.debugLogOutput === 0 ? ['精简日志'] : [])];

/** 运行设置写成几个短句：入口在前，后面只点出和默认不同的项。这个目标用不上的不提。 */
export function runWords(entry: FrlgEntry, o: FrlgRunOptions, support: FrlgRunSupport | null, supervision: boolean): string[] {
  const changed = [
    o.stopOnNonTargetShiny === false && '遇到其他闪光不停止', o.continueCaptureAfterShiny && '出闪后继续捕捉', o.recordShinyVideo && '出闪录像',
    support?.captureOptions && o.paralysis && '先行麻痹', support?.captureOptions && o.falseSwipe && '点到为止',
    support?.itemRngMode && o.itemRngMode && `道具乱数保存 ${o.partyEmptySlots ?? 1} 个`,
    o.seedCalibrationScheme === 1 && '锁定细调', o.seedStartupScheme === 1 && '固定 HOME', o.mysteryGiftEnabled ? '已开启神秘礼物' : o.frameParityScheme === 0 && 'F1/F2 修正',
    o.homeBufferAdaptiveThreshold && '低分自适应', o.updatePrecalibration && '命中后更新预校准', supervision && '标签故障保护', o.debugLogOutput === 0 && '精简日志',
  ].filter((x): x is string => !!x);
  const shown = changed.length > 4 ? [...changed.slice(0, 3), `另有 ${changed.length - 3} 项已调整`] : changed;
  return [entry === 'formal' ? '正式版' : '时间轴版', ...(shown.length ? shown : ['其余为默认设置'])];
}
