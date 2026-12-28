import { useEffect, useState } from 'react';
import type { FrlgSoundLevel } from '../contract/types';
import { errorText } from '../lib/frames';
import { api, frlgPreparing, frlgRunning, refreshFrlgSaves, saveFrlgSound, useStore } from '../store';
import { I } from './icons';

/** 两次读音量之间的间隔，毫秒。后端取最近 300 毫秒的峰值，短促的声音不会漏掉。 */
const READ_EVERY = 150;
/** 音量条最左端对应的分贝。判「音量过低」的门槛 0.001 正好是 −60 分贝。 */
const FLOOR_DB = -60;
/** 峰值换算成音量条的长度，0～100。按分贝走，轻的声音也看得出来。 */
export const levelPercent = (peak: number) => (peak > 0 ? Math.round(Math.min(1, Math.max(0, 1 - (20 * Math.log10(peak)) / FLOOR_DB)) * 100) : 0);

/** 弹窗开着时一直读 `device` 的音量，读完一次再读下一次。关掉弹窗就不再读，后端随后关闭设备。 */
function useLevel(device: string) {
  const [level, setLevel] = useState<FrlgSoundLevel | null>(null), [error, setError] = useState('');
  useEffect(() => {
    setLevel(null); setError('');
    if (!device) return;
    let active = true, timer: ReturnType<typeof setTimeout> | undefined;
    const read = () => void api().request('frlg.soundLevel', { device }).then((next) => {
      if (!active) return;
      setLevel(next); setError('');
    }, (e: unknown) => { if (active) { setLevel(null); setError(errorText(e)); } })
      .finally(() => { if (active) timer = setTimeout(read, READ_EVERY); });
    read();
    return () => { active = false; clearTimeout(timer); };
  }, [device]);
  return { level, error };
}

function Meter({ device }: { device: string }) {
  const { level, error } = useLevel(device), percent = levelPercent(level?.peak ?? 0);
  const problem = error || (level?.state === 'failed' ? level.reason ?? '录音设备已断开' : '');
  return (
    <>
      <div className="snd-row"><span>音量</span>
        <span className="snd-bar" role="meter" aria-label="音量" aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent} data-testid="frlg-level"><i style={{ width: `${percent}%` }} /></span>
      </div>
      {problem ? <div className="callout warn" role="alert">录音设备打不开：{problem}。在恢复之前，只用画面判闪。</div>
        : level?.quiet ? <div className="callout warn" role="status">一直几乎没有声音，录音设备可能选错或被系统静音。请在游戏有声音时查看。</div>
        : level?.state === 'connecting' ? <p>正在接通录音设备…</p> : null}
    </>
  );
}

/** 视频源弹窗里的声音来源：选择立即保存，下次开始时生效。列不出设备、打不开或保存失败都写明原因，不影响只用画面判闪。 */
export function FrlgSoundPanel() {
  const saved = useStore((s) => s.frlgSound), unread = useStore((s) => s.frlgSavesError);
  const busy = useStore((s) => frlgRunning(s) || frlgPreparing(s));
  const [devices, setDevices] = useState<{ id: string; name: string }[] | null>(null);
  const [listError, setListError] = useState(''), [saveError, setSaveError] = useState(''), [saving, setSaving] = useState(false);
  const [round, setRound] = useState(0);
  useEffect(() => {
    let active = true;
    api().request('frlg.soundDevices', {}).then((list) => { if (active) { setDevices(list); setListError(''); } },
      (e: unknown) => { if (active) { setDevices([]); setListError(errorText(e)); } });
    return () => { active = false; };
  }, [round]);
  useEffect(() => { if (saved === null && !unread) refreshFrlgSaves().catch(() => undefined); }, [saved, unread]);
  const device = saved?.trim() ?? '';
  const change = async (next: string) => {
    setSaving(true); setSaveError('');
    try { await saveFrlgSound(next); } catch (e) { setSaveError(errorText(e)); } finally { setSaving(false); }
  };
  return (
    <section className="snd col" data-testid="frlg-sound-source">
      <div className="field"><label htmlFor="sound-device">声音来源</label>
        <div className="row"><select id="sound-device" className="sel grow" value={device} disabled={saving || saved === null} onChange={(e) => void change(e.target.value)}>
          <option value="">不选，只用画面判闪</option>
          {device && !devices?.some((d) => d.id === device) && <option value={device}>{devices ? '上次所选的设备（现未找到）' : '上次所选的设备'}</option>}
          {devices?.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}
        </select><button className="btn icon" title="刷新录音设备列表" aria-label="刷新录音设备列表" onClick={() => setRound(round + 1)}><I.refresh s={16} /></button></div>
      </div>
      {saved === null && unread && <div className="callout warn" role="alert">未能读取声音来源：{unread}</div>}
      {listError ? <div className="callout warn" role="alert">未能列出录音设备：{listError}。仍可只用画面判闪。</div>
        : devices && !devices.length && <p>未发现录音设备，仍可只用画面判闪。</p>}
      {saveError && <div className="callout warn" role="alert">声音来源保存失败，仍为原来的选择：{saveError}</div>}
      {device ? <Meter key={device} device={device} /> : <p>选择采集卡的录音设备后，会同时用画面和声音判闪；不选则只用画面判闪。</p>}
      {busy && <p>正在进行的运行不受影响，更改于下次开始时生效。</p>}
    </section>
  );
}
