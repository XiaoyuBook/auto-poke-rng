import { Square } from 'lucide-react';

export type RunTask = {
  id: string; gameLabel: string; title: string; detail: string; stopLabel: string;
  stopping?: boolean; current: boolean; onStop: () => void; onView: () => void;
};

// A running task stays visible and stoppable from every page and game.
export function RunIndicator({ tasks }: { tasks: RunTask[] }) {
  if (!tasks.length) return null;
  return <div className="run-indicator" role="group" aria-label="正在运行的任务">
    {tasks.map(task => <div key={task.id} className="run-indicator-task" data-current={task.current || undefined}>
      <button type="button" className="run-indicator-view" onClick={task.onView} title={`查看${task.gameLabel} · ${task.title}`}>
        <span className="run-indicator-pulse" aria-hidden="true" />
        <span className="run-indicator-game">{task.gameLabel}</span>
        <strong>{task.title}</strong>
        {task.detail && <span className="run-indicator-detail">{task.detail}</span>}
      </button>
      <button type="button" className="run-indicator-stop" aria-label={task.stopLabel} title={task.stopLabel} disabled={task.stopping} onClick={task.onStop}>
        <Square size={11} fill="currentColor" aria-hidden="true" /><span>{task.stopping ? '停止中' : '停止'}</span>
      </button>
    </div>)}
  </div>;
}
