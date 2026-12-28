import type { ReactNode } from 'react';
import type { FrlgOptions, FrlgPlan, FrlgPlanRequest, FrlgRunOptions } from '../contract/types';
import { STATS_SHORT } from '../data/game';
import { fmtElapsed, fmtInt } from '../lib/format';
import { planSpan } from '../lib/frlg-progress';
import { frlgSay } from '../lib/frlg-words';
import { HintIcon, NumInput, rowKey, Seg } from '../ui/common';
import { setUi } from '../store';
import { FrlgHistory } from './FrlgHistory';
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
            <div><dt>开机至目标帧<HintIcon>按正常推进估算。目标帧较大时，流程会借教学电视（Teachy TV）快进，实际用时远短于此。</HintIcon></dt><dd className="num">{planTime(plan.initial_seed.total_time)}</dd></div>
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
          <div className="lrow">{rowKey('帧数范围', '默认 3000 至 100000。反查以目标帧减 100 为下界，目标帧低于 100 时无法运行。')}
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

/** 校准的轮数：只跑一轮、按首轮偏差再验一次、一直修正到命中。 */
export type Calibration = 'single' | 'verify' | 'continuous';
const CALIBRATION: Record<Calibration, { label: string; say: string }> = {
  single: { label: '单轮', say: '仅试捕一次，测出与目标的偏差。' },
  verify: { label: '复测一次', say: '首轮仅得一个普通解且须修正时，按实测偏差重启游戏，再验证一次。' },
  continuous: { label: '连续', say: '每轮按偏差修正后重启游戏，直至命中目标或出闪；连续三轮没有反查出唯一个体即停止。' },
};

export function RunPanel({ calibration, setCalibration, locked, options, opt, ready, gift, tv, exportDiagnostics, exportScript }: {
  calibration: Calibration; setCalibration: (mode: Calibration) => void;
  /** 正在准备或运行，校准方式不能再改 */
  locked: boolean;
  options: FrlgRunOptions; opt: (patch: Partial<FrlgRunOptions>) => void;
  /** 选中的目标开跑前要准备什么 */
  ready?: ReactNode;
  /** 目标是领取的定点，没有战斗 */
  gift: boolean;
  /** 目标帧较大，要用教学电视快进 */
  tv: boolean;
  exportDiagnostics: () => void;
  /** 导出一轮的按键，不指定时取最近一轮 */
  exportScript: (at?: { run: string; round: number }) => void;
}) {
  return (
    <>
      <div className="fs-h"><h2>运行方式</h2></div>
      <p className="fs-tip warn-t">开始后将自 HOME 重启游戏，未保存的进度会丢失。</p>
      <div className="hs-rows" data-testid="frlg-run-rows">
        <p className="fs-tip dim">支持英文版火红与叶绿，Switch 与 Switch 2 均可。标有「未经实机验证」的目标仅经离线核对，站位与画面可能不符，请使用可以丢弃的存档。{gift ? '未能领到即停止' : '未能捕获即停止'}。</p>
        {ready}
        {tv && <p className="fs-tip dim">此方案的目标帧较大，需要看电视推帧。</p>}
        <p className="fs-tip dim">反查出多个候选时，将使用道具首位的神奇糖果逐级区分；没有糖则停止。</p>
        <p className="fs-tip dim">主机的系统语言须为简体中文，主题须为浅色，并关闭「跳过选择用户」。</p>
        <div className="lrow">{rowKey('校准方式')}
          <Seg label="校准方式" value={calibration} onChange={setCalibration} disabled={locked} options={(Object.keys(CALIBRATION) as Calibration[]).map((v) => ({ v, l: CALIBRATION[v].label }))} />
        </div>
        <p className="fs-tip dim">{CALIBRATION[calibration].say}</p>
        <Switch label="存档已开启神秘礼物" hint="请照实选择。开启后，继续菜单的位置有所不同。" checked={!!options.mysteryGiftEnabled} onChange={(mysteryGiftEnabled) => opt({ mysteryGiftEnabled })} testId="frlg-gift" />
        {options.mysteryGiftEnabled && <p className="fs-tip warn-t">已开启神秘礼物的存档，目前只有洛奇亚与代欧奇希斯可以自动运行。</p>}
        <Switch label="出闪自动录像" hint={gift ? '领取类定点出闪后不再按任何键，不会自动录像。' : undefined} checked={!!options.recordShinyVideo} onChange={(recordShinyVideo) => opt({ recordShinyVideo })} />
        {!gift && <p className="fs-tip dim" data-testid="frlg-sound">{options.soundDevice?.trim() ? '同时用画面和声音判闪。' : '没有选声音来源，只用画面判闪。'}</p>}
        {!gift && <p className="fs-tip"><button className="btn link" onClick={() => setUi({ popover: 'video' })}>选择声音来源</button></p>}
        <Switch label="完整调试日志" checked={(options.debugLogOutput ?? 1) === 1} onChange={(on) => opt({ debugLogOutput: on ? 1 : 0 })} />
        <p className="fs-tip"><button className="btn link" onClick={exportDiagnostics}>导出最近一次失败诊断</button></p>
        <FrlgHistory exportScript={exportScript} />
      </div>
    </>
  );
}

/** 运行方式写成几个短句：校准方式在前，后面只点出和默认不同的项。 */
export const runWords = (mode: Calibration, o: FrlgRunOptions): string[] => [{ single: '单轮校准', verify: '校准后复测一次', continuous: '连续校准' }[mode],
  ...(o.mysteryGiftEnabled ? ['已开启神秘礼物'] : []), ...(o.recordShinyVideo ? ['出闪录像'] : []), ...(o.debugLogOutput === 0 ? ['精简日志'] : [])];
