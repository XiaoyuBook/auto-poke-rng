import type { ReactNode } from 'react';
import type { Candidate } from '../contract/types';
import { natureMods, STATS } from '../data/game';
import { fmtInt } from '../lib/format';
import { ABILITY_TEXT, GENDER_TEXT } from '../lib/target';
import { Shiny } from './common';

/** 页首写选中的一只：六项个体值为主，性格、特性写在上面，PID 与 EC 写在下面。定点数据与轮次记录共用，两页的读法一致。 */
export function Specimen({ row, stats, note, acts, testId, tour }: {
  row: Omit<Candidate, 'id'>;
  /** 捕获时的能力值，跟在个体值后面。 */ stats?: number[];
  /** 紧跟在 Adv 后面的标记，如「锁定目标」。给出时特性与性别移到下一行，身高体重从略，免得首行折断。 */ note?: ReactNode;
  /** 复制、导出这一只的小按钮。 */ acts?: ReactNode;
  testId?: string; tour?: string;
}) {
  const mods = natureMods(row.nature), body = <><span>{ABILITY_TEXT[row.ability]}</span><span>{GENDER_TEXT[row.gender]}</span></>;
  return (
    <div className="dk-one" data-testid={testId} data-tour={tour}>
      <p className="num"><b>Adv {fmtInt(row.adv)}</b>{note}{row.shiny !== 'none' && <Shiny v={row.shiny} />}<span>{row.nature}</span>{row.characteristic && <span>{row.characteristic}</span>}{!note && body}</p>
      <dl className="num">{STATS.map((name, i) => (
        <div key={name} className={row.ivs[i] === 31 ? 'iv31' : row.ivs[i] === 0 ? 'iv0' : undefined}>
          <dt>{name}{mods[i] !== 1 && <i className={'aba-t ' + (mods[i] > 1 ? 'up' : 'down')} title={mods[i] > 1 ? '性格提升' : '性格降低'} />}</dt>
          <dd>{row.ivs[i]}</dd>{stats && <small>{stats[i]}</small>}
        </div>
      ))}</dl>
      <p className="dim num">{note && body}<span>PID {row.pid}</span><span>EC {row.ec}</span>{!note && <><span>身高 {row.height}</span><span>体重 {row.weight}</span></>}{acts}</p>
    </div>
  );
}
