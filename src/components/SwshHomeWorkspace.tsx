export function SwshHomeWorkspace({ onOpenScript }: { onOpenScript: () => void }) {
  return <section className="bdsp-home-workspace" aria-label="剑盾首页">
    <header className="bdsp-home-heading"><h2>剑／盾</h2><p>剑盾专属乱数与自动流程暂未接入。</p></header>
    <div className="bdsp-home-empty"><h3>通用脚本工具可用</h3><p>可以使用脚本编辑、脚本库及设备工具运行自己的剑盾脚本。</p><button className="button" type="button" onClick={onOpenScript}>打开脚本编辑</button></div>
  </section>;
}
