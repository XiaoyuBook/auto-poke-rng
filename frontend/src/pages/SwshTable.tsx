import type { ReactNode } from 'react';
import type { SwshKind, SwshRow } from '../contract/types';
import { natureMods, STATS, STATS_SHORT } from '../data/game';
import { fmtInt } from '../lib/format';
import { hasAura } from '../lib/swsh-search';
import { IvCell, Shiny } from '../ui/common';

/** 剑盾搜索结果：一行写些什么，以及页首那一只。列按搜索时的遭遇类型取，不随表单变化。 */

const GENDER: Record<SwshRow['gender'], string> = { genderless: '无性别', male: '雄性', female: '雌性', opposite: '与队首相反' };
const SLOT = ['特性 1', '特性 2', '隐藏特性'];
const nature = (row: SwshRow) => row.natureName ?? '与队首相同';
const dash = <span className="dim">—</span>;

interface Column { key: string; label: string; title?: string; right?: boolean; cell: (row: SwshRow) => ReactNode }
const pick = (on: boolean, column: Column) => (on ? [column] : []);

/** 前两列出闪时显示成金色。SPEC-SWSH：结果按推进数从近到远，不提供改排序。 */
export function columnsOf(kind: SwshKind): Column[] {
  const wild = kind !== 'static';
  return [
    { key: 'adv', label: '推进数', title: '从 Seed 起算，推进这么多次后遇敌', cell: (row) => fmtInt(row.adv) },
    { key: 'shiny', label: '异色', cell: (row) => <Shiny v={row.shiny} /> },
    ...pick(wild, { key: 'species', label: '宝可梦', cell: (row) => row.speciesName }),
    { key: 'level', label: '等级', right: true, cell: (row) => row.level },
    { key: 'nature', label: '性格', cell: nature },
    ...STATS_SHORT.map((label, i): Column => ({ key: `iv${i}`, label, right: true, cell: (row) => <IvCell v={row.ivs[i]} /> })),
    { key: 'ability', label: '特性', cell: (row) => <span title={SLOT[row.ability]}>{row.abilityName}</span> },
    { key: 'gender', label: '性别', cell: (row) => GENDER[row.gender] },
    { key: 'height', label: '体型', right: true, cell: (row) => row.height },
    { key: 'mark', label: '证章', cell: (row) => row.markName ?? dash },
    ...pick(hasAura(kind), { key: 'aura', label: '气场', cell: (row) => (row.brilliant ? '有' : dash) }),
    ...pick(hasAura(kind), { key: 'egg', label: '蛋招式', cell: (row) => row.eggMoveName ?? dash }),
    ...pick(kind === 'hidden', { key: 'step', label: '步数', title: '走到第几步遇敌', right: true, cell: (row) => row.step }),
    ...pick(wild, { key: 'item', label: '持有物', cell: (row) => row.itemName ?? dash }),
    { key: 'motion', label: '动作', title: '这一帧在队伍列表里看到的动作，用来核对推进到了哪里', cell: (row) => (row.motion === 'physical' ? '物理' : '特殊') },
    { key: 'consumed', label: '遇敌前消耗', title: '关菜单、雨点和飞行一共用掉的推进数', right: true, cell: (row) => row.consumed },
    { key: 'pid', label: 'PID', cell: (row) => row.pid },
    { key: 'ec', label: 'EC', cell: (row) => row.ec },
    { key: 'seed', label: '这一帧的 Seed', cell: (row) => <span className="sw-state">{row.seed0} {row.seed1}</span> },
  ];
}

/** 页首写选中的一只，排法与 `Specimen` 相同，内容换成剑盾的。 */
export function SwshSpecimen({ row, acts }: { row: SwshRow; acts?: ReactNode }) {
  const mods = natureMods(row.natureName ?? '');
  return (
    <div className="dk-one" data-testid="swsh-one">
      <p className="num"><b>推进 {fmtInt(row.adv)}</b><span>{row.speciesName}</span><span>{row.level} 级</span>{row.shiny !== 'none' && <Shiny v={row.shiny} />}<span>{row.natureName ?? '性格与队首相同'}</span><span>{row.abilityName}</span>{row.markName && <span>{row.markName}</span>}{row.brilliant && <span>有气场</span>}</p>
      <dl className="num">{STATS.map((name, i) => (
        <div key={name} className={row.ivs[i] === 31 ? 'iv31' : row.ivs[i] === 0 ? 'iv0' : undefined}>
          <dt>{name}{mods[i] !== 1 && <i className={'aba-t ' + (mods[i] > 1 ? 'up' : 'down')} title={mods[i] > 1 ? '性格提升' : '性格降低'} />}</dt>
          <dd>{row.ivs[i]}</dd>
        </div>
      ))}</dl>
      <p className="dim num"><span>PID {row.pid}</span><span>EC {row.ec}</span><span>体型 {row.height}</span>{acts}</p>
    </div>
  );
}
