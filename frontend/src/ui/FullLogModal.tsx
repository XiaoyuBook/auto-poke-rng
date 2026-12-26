import { useEffect, useMemo, useRef, useState } from 'react';
import type { Commands, Level, LogEntry, LogSettings, LogSource } from '../contract/types';
import { api, setUi, toast, useStore } from '../store';
import { isTauri } from '../desktop/backend';
import { copyText, downloadText, fmtDateTime, fmtInt } from '../lib/format';
import { errorText } from '../lib/frames';
import { I } from './icons';
import { Modal } from './common';
import './fullLogModal.css';

const LOG_LIMIT = 10_000;
const PAGE_SIZE = 200;
const SOURCES: Record<LogSource, string> = {
  app: '应用', hunt: '定点', tid: 'TID', capture: '捕捉', ocr: 'OCR', video: '视频', easycon: '伊机控', script: '脚本', frlg: '火叶',
};
const LEVELS: Record<Level, string> = { debug: '调试', info: '信息', warn: '警告', error: '错误' };

type LogQuery = Commands['logs.query']['req'];
type LogLevel = '' | 'warnAndError' | Level;

export function LogModal() {
  const context = useStore((s) => s.ui.logContext);
  return <LogView key={JSON.stringify(context ?? {})} initialRun={context?.runId} initialRound={context?.round}
    initialSource={Object.hasOwn(SOURCES, context?.source ?? '') ? context?.source as LogSource : undefined} />;
}

function LogView({ initialRun, initialRound, initialSource }: { initialRun?: string; initialRound?: number; initialSource?: LogSource }) {
  const liveId = useStore((s) => s.logs.at(-1)?.id ?? 0);
  const liveIdRef = useRef(liveId);
  const [liveRevision, setLiveRevision] = useState(liveId);
  const [rows, setRows] = useState<LogEntry[]>([]);
  const [loadedQuery, setLoadedQuery] = useState<LogQuery>();
  const [queryError, setQueryError] = useState('');
  const [error, setError] = useState('');
  const [q, setQ] = useState('');
  const [runId, setRunId] = useState(initialRun ?? '');
  const [round, setRound] = useState(initialRound?.toString() ?? '');
  const [source, setSource] = useState<LogSource | ''>(initialSource ?? '');
  const [level, setLevel] = useState<LogLevel>('');
  const [afterId, setAfterId] = useState<number>();
  const [page, setPage] = useState(0);
  const [loadedSettings, setSettings] = useState<LogSettings>();
  const liveSettings = useStore((s) => s.logSettings);
  const settings = liveSettings ?? loadedSettings;
  const [exportId, setExportId] = useState<string>();
  const activity = useStore((s) => s.activity);
  const savingExport = activity.blockers.some((item) => item.id === exportId && item.stage === 'saving');
  const [savingSettings, setSavingSettings] = useState(false);
  const [pending, setPending] = useState(false);
  const list = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  const [autoFollow, setAutoFollow] = useState(true);

  useEffect(() => { liveIdRef.current = liveId; }, [liveId]);
  useEffect(() => {
    const timer = window.setInterval(() => setLiveRevision(liveIdRef.current), 300);
    return () => window.clearInterval(timer);
  }, []);

  const query = useMemo<LogQuery>(() => ({
    runId: runId.trim() || undefined,
    round: round.length && Number.isSafeInteger(Number(round)) && Number(round) > 0 ? Number(round) : undefined,
    sources: source ? [source] : undefined,
    q: q.trim() || undefined,
    level: level === 'warnAndError' ? undefined : level || undefined,
    minLevel: level === 'warnAndError' ? 'warn' : undefined,
    afterId,
    limit: LOG_LIMIT,
  }), [runId, round, source, q, level, afterId]);
  const showingQuery = loadedQuery === query;
  const pageCount = Math.max(1, Math.ceil((showingQuery ? rows.length : 0) / PAGE_SIZE));
  const safePage = Math.min(page, pageCount - 1);
  const visible = showingQuery ? rows.slice(safePage * PAGE_SIZE, (safePage + 1) * PAGE_SIZE) : [];

  useEffect(() => {
    let active = true;
    api().request('logs.query', query).then((result) => {
      if (!active) return;
      setRows(result);
      setLoadedQuery(query);
      setQueryError('');
      if (follow.current) setPage(Math.max(0, Math.ceil(result.length / PAGE_SIZE) - 1));
    }).catch((err: unknown) => { if (active) setQueryError(errorText(err)); });
    return () => { active = false; };
  }, [query, liveRevision]);

  useEffect(() => {
    if (list.current && !follow.current) list.current.scrollTop = 0;
  }, [safePage, query]);

  useEffect(() => {
    if (list.current && follow.current) list.current.scrollTop = list.current.scrollHeight;
  }, [safePage, rows]);

  useEffect(() => {
    if (!isTauri) return;
    let active = true;
    api().request('logs.settings', {}).then((value) => { if (active) setSettings(value); })
      .catch((err: unknown) => { if (active) setError(errorText(err)); });
    return () => { active = false; };
  }, []);

  const setFollow = (enabled: boolean) => {
    follow.current = enabled;
    setAutoFollow(enabled);
    if (enabled) {
      setPage(pageCount - 1);
      if (list.current) list.current.scrollTop = list.current.scrollHeight;
    }
  };

  const changePage = (next: number) => {
    setFollow(false);
    setPage(next);
  };

  const resetSearch = () => {
    setRunId('');
    setRound('');
    setSource('');
    setLevel('');
    setQ('');
    setPage(0);
  };

  const clearView = async () => {
    setPending(true);
    setError('');
    try {
      const latest = await api().request('logs.query', { limit: 1 });
      setAfterId(Math.max(latest.at(-1)?.id ?? 0, liveId, afterId ?? 0));
      setPage(0);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setPending(false);
    }
  };

  const saveAuto = async (autoSave: boolean) => {
    setSavingSettings(true);
    setError('');
    try {
      setSettings(await api().request('logs.saveSettings', { autoSave }));
    } catch (err) {
      setError(errorText(err));
    } finally {
      setSavingSettings(false);
    }
  };

  const copyLogs = async () => {
    setError('');
    try {
      if (!await copyText(formatLogs(rows))) throw new Error('无法写入剪贴板。');
      toast(`已复制 ${fmtInt(rows.length)} 条日志`, 'good');
    } catch (err) {
      setError(errorText(err));
    }
  };

  const exportLogs = async () => {
    setPending(true);
    setError('');
    try {
      if (isTauri) {
        const operationId = crypto.randomUUID();
        setExportId(operationId);
        const result = await api().request('logs.export', { ...query, operationId });
        if ('path' in result) toast(`已导出 ${fmtInt(result.rows)} 条日志`, 'good');
      } else {
        downloadText('会话日志.txt', formatLogs(rows), 'text/plain;charset=utf-8');
      }
    } catch (err) {
      setError(errorText(err));
    } finally {
      setExportId(undefined);
      setPending(false);
    }
  };

  return <Modal title={<>完整日志{query.runId && <small className="full-log-context" title={query.runId}>运行 {query.runId}{query.round !== undefined && `，第 ${query.round} 轮`}</small>}</>}
    onClose={() => setUi({ modal: null })} width={940} height="86vh" className="full-log"
    footer={<div className="row wrap full-log-footer">
      <span className="dim num" role="status">{showingQuery ? `共 ${fmtInt(rows.length)} 条` : queryError ? '查询失败' : '正在查询…'}</span>
      {pageCount > 1 && <div className="sh-turn">
        <button className="btn ghost icon" aria-label="最早一页" title="最早" disabled={safePage === 0} onClick={() => changePage(0)}><I.first s={17} /></button>
        <button className="btn ghost icon" aria-label="上一页" title="上一页" disabled={safePage === 0} onClick={() => changePage(safePage - 1)}><I.chevron s={17} style={{ transform: 'scaleX(-1)' }} /></button>
        <span className="num">{safePage + 1} / {pageCount}</span>
        <button className="btn ghost icon" aria-label="下一页" title="下一页" disabled={safePage === pageCount - 1} onClick={() => changePage(safePage + 1)}><I.chevron s={17} /></button>
        <button className="btn ghost icon" aria-label="最新一页" title="最新" disabled={safePage === pageCount - 1} onClick={() => changePage(pageCount - 1)}><I.last s={17} /></button>
      </div>}
      <span className="sp" />
      <button className="btn" disabled={!showingQuery || !rows.length || pending} onClick={() => void copyLogs()}><I.copy s={16} />复制筛选结果</button>
      {exportId && (savingExport ? <span role="status">正在保存…</span> : <button className="btn" onClick={() => {
        void api().request('logs.cancelTransfer', { operationId: exportId }).catch((err: unknown) => setError(errorText(err)));
      }}>取消导出</button>)}
      <button className="btn primary" disabled={!showingQuery || !rows.length || pending || activity.mode !== 'normal'} onClick={() => void exportLogs()}><I.download s={16} />导出筛选结果</button>
    </div>}>
    <div className="full-log-body" data-tour="full-log">
      <div className="full-log-filters">
        <select className="sel" aria-label="日志来源" value={source} onChange={(event) => { setSource(event.target.value as LogSource | ''); setPage(0); }}>
          <option value="">全部来源</option>
          {Object.entries(SOURCES).map(([key, label]) => <option key={key} value={key}>{label}</option>)}
        </select>
        <select className="sel" aria-label="日志级别" value={level} onChange={(event) => { setLevel(event.target.value as LogLevel); setPage(0); }}>
          <option value="">全部级别</option>
          {Object.entries(LEVELS).map(([key, label]) => <option key={key} value={key}>{label}</option>)}
          <option value="warnAndError">警告与错误</option>
        </select>
        <input className="inp full-log-keyword" aria-label="日志关键词" placeholder="关键词" value={q}
          onChange={(event) => { setQ(event.target.value); setPage(0); }} />
        <input className="inp num full-log-run" aria-label="日志运行 ID" placeholder="运行 ID" value={runId}
          onChange={(event) => { setRunId(event.target.value); setPage(0); }} />
        <input className="inp num full-log-round" aria-label="日志轮次" inputMode="numeric" placeholder="轮次" value={round}
          onChange={(event) => { if (/^\d*$/.test(event.target.value)) { setRound(event.target.value); setPage(0); } }} />
      </div>
      <div className="row wrap full-log-tools">
        <label className="chk"><input type="checkbox" checked={autoFollow} onChange={(event) => setFollow(event.target.checked)} />跟随最新</label>
        {isTauri && <>
          <label className="chk" title="所有会话合计至多保留最近 8 段，另行保留旧版 session-*.jsonl 文件。">
            <input type="checkbox" checked={settings?.autoSave ?? false} disabled={!settings || savingSettings}
              onChange={(event) => void saveAuto(event.target.checked)} />自动保存（保留最近 8 段，每段 32 MiB）</label>
          <button className="btn link" title={settings?.logDirectory} onClick={() => {
            setError('');
            api().request('logs.openFolder', {}).catch((err: unknown) => setError(errorText(err)));
          }}>打开日志目录</button>
        </>}
        <span className="sp" />
        <button className="btn link" disabled={!(runId || round || source || level || q)} onClick={resetSearch}>重置筛选</button>
        {afterId !== undefined && <button className="btn link" onClick={() => { setAfterId(undefined); setPage(0); }}>恢复显示</button>}
        <button className="btn link" disabled={pending} title="仅清空此窗口的显示，日志仍予保留" onClick={() => void clearView()}>清空显示</button>
      </div>
      {(error || queryError) && <div className="callout warn" role="alert">{error || queryError}</div>}
      {(settings?.writeError || settings?.error) && <div className="callout warn" role="alert">
        {settings.writeError ?? settings.error}<button className="btn sm" disabled={savingSettings} onClick={() => void saveAuto(true)}>恢复自动保存</button>
      </div>}
      {settings?.retentionWarning && <div className="callout warn" role="status">{settings.retentionWarning}{settings.autoSave && '。当日日志仍正常写入。'}</div>}
      <div className="full-log-list" ref={list} data-testid="log-modal-list">
        {visible.map((entry) => <FullLogLine key={entry.id} entry={entry} />)}
        {showingQuery && !visible.length && <div className="empty">{afterId !== undefined ? '尚无符合条件的新日志' : '没有符合条件的日志'}</div>}
      </div>
    </div>
  </Modal>;
}

function FullLogLine({ entry }: { entry: LogEntry }) {
  const timestamp = fmtDateTime(entry.ts);
  const source = SOURCES[entry.source] ?? entry.source;
  return <div className={`log-li ${entry.level}`}>
    <time dateTime={new Date(entry.ts).toISOString()}>{timestamp}</time>
    <span className="lv">{LEVELS[entry.level] ?? entry.level}</span>
    <span className="src">{source}</span>
    <span className="txt">
      <span>{entry.text}</span>
      {entry.runId && <span className="dim num" title={`运行 ${entry.runId}`}>{entry.round !== undefined ? `第 ${entry.round} 轮` : entry.runId}</span>}
    </span>
  </div>;
}

function formatLogs(rows: LogEntry[]): string {
  return rows.map(({ ts, source, level, text, runId, round }) => {
    const context = runId ? ` [${runId}${round === undefined ? '' : ` #${round}`}]` : '';
    return `${new Date(ts).toISOString()} [${level.toUpperCase()}] [${source}]${context} ${text}`;
  }).join('\r\n');
}
