import { BASES, setBase, useBase } from '../lib/base-color';
import { I } from './icons';

/** 选底色：点选后整窗随即更换。备好的各色均保证文字清晰，自定时只给色相与浓淡，深浅由程序决定。 */
export function BaseColorPanel() {
  const base = useBase();
  return (
    <div className="basec" data-testid="base-panel" data-tour="base-panel">
      <div className="pop-h">底色</div>
      <div className="basec-g" role="radiogroup" aria-label="底色">
        {BASES.map((b) => (
          <button key={b.id} type="button" role="radio" aria-checked={base.id === b.id} className={base.id === b.id ? 'on' : ''} onClick={() => setBase({ id: b.id })} data-base-id={b.id}>
            <i className={'basec-b ' + b.id}>{base.id === b.id && <I.check s={22} />}</i>{b.name}
          </button>
        ))}
      </div>
      <p>「随目标」取定点目标的主色，更换目标时随之变化。</p>
      <div className={'basec-m' + (base.id === 'mine' ? ' on' : '')}>
        <b>自定</b>
        <label><span>色相</span><input type="range" className="hue" min={0} max={360} value={base.h} onChange={(e) => setBase({ id: 'mine', h: +e.target.value })} aria-label="底色的色相" data-testid="base-hue" /></label>
        <label><span>浓淡</span><input type="range" className="chroma" min={0} max={1.4} step={0.02} value={base.k} onChange={(e) => setBase({ id: 'mine', k: +e.target.value })} aria-label="底色的浓淡" data-testid="base-chroma" /></label>
      </div>
    </div>
  );
}
