import { Gamepad2, TerminalSquare, Tv } from 'lucide-react';

// Sword/Shield has no dedicated RNG tools yet; point straight at what does work.
export function SwshHomeWorkspace({ onOpenScript }: { onOpenScript: () => void }) {
  return <section className="bdsp-home-workspace swsh-home" aria-label="剑盾首页">
    <header className="bdsp-home-heading"><h2>剑／盾</h2><p>剑盾专属乱数与自动流程暂未接入。</p></header>
    <div className="bdsp-home-empty">
      <h3>通用脚本工具可用</h3>
      <p>可以使用脚本编辑、脚本库及设备工具运行自己的剑盾脚本。</p>
      <ul className="swsh-capabilities">
        <li><TerminalSquare size={15} aria-hidden="true" /><span><strong>脚本编辑</strong>离线编写与语法检查；连接伊机控后可运行和录制</span></li>
        <li><Tv size={15} aria-hidden="true" /><span><strong>视频预览与图像标签</strong>连接视频源后为脚本截取搜图标签</span></li>
        <li><Gamepad2 size={15} aria-hidden="true" /><span><strong>虚拟手柄</strong>连接伊机控后用键盘直接操作游戏</span></li>
      </ul>
      <button className="button primary" type="button" onClick={onOpenScript}>打开脚本编辑</button>
    </div>
  </section>;
}
