import { BASES, setBase, useBase } from '../lib/base-color';
import { I } from './icons';

/** 选底色：点一下整窗马上换。配好的都保证文字看得清，自己调时只给颜色和浓淡，深浅由程序定。 */
export function BaseColorPanel() {
  const base = useBase();
  return (
    <div className="basec" data-testid="base-panel">
      <div className="basec-g" role="radiogroup" aria-label="底色">
        {BASES.map((b) => (
          <button key={b.id} type="button" role="radio" aria-checked={base.id === b.id} className={base.id === b.id ? 'on' : ''} onClick={() => setBase({ id: b.id })} data-base-id={b.id}>
            <i className={'basec-b ' + b.id}>{base.id === b.id && <I.check s={18} />}</i>{b.name}
          </button>
        ))}
      </div>
      <p>「跟目标走」按定点目标的颜色配，换精灵时一起换，切换页面不变。</p>
      <div className={'basec-m' + (base.id === 'mine' ? ' on' : '')}>
        <b>自己调</b>
        <label><span>颜色</span><input type="range" className="hue" min={0} max={360} value={base.h} onChange={(e) => setBase({ id: 'mine', h: +e.target.value })} aria-label="底色的颜色" data-testid="base-hue" /></label>
        <label><span>浓淡</span><input type="range" className="chroma" min={0} max={1.4} step={0.02} value={base.k} onChange={(e) => setBase({ id: 'mine', k: +e.target.value })} aria-label="底色的浓淡" data-testid="base-chroma" /></label>
      </div>
    </div>
  );
}
