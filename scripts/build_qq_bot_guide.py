"""Generate the Markdown QQ setup guide from the walkthrough's step data."""
from __future__ import annotations

import json
from pathlib import Path
from posixpath import normpath


def main():
    root = Path(__file__).resolve().parents[1]
    source = root / "docs/assets/guide-qq/steps.js"
    text = source.read_text(encoding="utf-8")
    steps = json.loads(text.removeprefix("const QQ_STEPS = ").strip().removesuffix(";"))
    lines = [
        "# QQ 机器人注册与通知配置", "",
        "本页对应 Tauri 桌面版。使用 PySide6 版的玩家请看 [v3.4.5 通知设置指南](https://github.com/XiaoyuBook/auto-poke-rng/blob/v3.4.5/docs/QQ_BOT_SETUP.md)。", "",
        "点击主窗口右上角的铃铛，在「QQ 机器人通知」中保存凭据、绑定接收方并发送测试。已有可用凭据时，可直接跳到[验证凭据并绑定接收方](#验证凭据并绑定接收方)。", "",
        "跟随下面 12 步创建自己的 QQ 机器人，取得 AppID 和 AppSecret。截图依据 2026 年 9 月的平台界面，实际页面文案可能调整。", "",
        "开始前准备好用于登录的 QQ 账号，打开 [QQ 开放平台](https://q.qq.com/#/apps)。这是机器人管理入口；已有机器人时，可直接进入管理页并从第 9 步的「开发设置」继续；已有可用 AppSecret 时无需重置。", "",
        "## 步骤导航", "",
    ]
    lines.extend(f"{i + 1}. [步骤 {i + 1}：{step['title']}](#step-{i + 1})" for i, step in enumerate(steps))
    for i, step in enumerate(steps):
        image = root / "docs/assets/guide-qq" / step["image"]
        if not image.is_file():
            raise FileNotFoundError(image)
        lines.extend(["", f'<a id="step-{i + 1}"></a>', "", f"## {i + 1}. {step['title']}", ""])
        link = step.get("link")
        inline_link = bool(link and any(link["text"] in action for action in step["actions"]))
        markdown_link = ""
        if link:
            href = link["href"]
            if not href.startswith(("https://", "http://")):
                href = normpath("assets/guide-qq/" + href)
            markdown_link = f"[{link['text']}]({href})"
        for j, action in enumerate(step["actions"]):
            if inline_link:
                action = action.replace(link["text"], markdown_link)
            lines.append(f"{j + 1}. {action}")
        lines.extend(["", ("> " if step.get("caution") else "") + step["detail"], ""])
        if link and not inline_link:
            lines.extend([markdown_link, ""])
        lines.extend([
            f"![第 {i + 1} 步：{step['title']}](assets/guide-qq/{step['image']})", "",
            f"**完成后：** {step['result']}",
        ])
    lines.extend([
        "", "## 验证凭据并绑定接收方", "",
        "1. 点击主窗口右上角的铃铛，填入 AppID、AppSecret。按需打开「记住 AppSecret」。点击「保存」，再点「验证凭据」。",
        "2. 接收私聊时，点击「私聊」一行的「绑定」，等界面显示六位绑定码，再从目标 QQ 账号私聊发送该码。接收群聊时，把机器人加入目标群，点击「群聊」一行的「绑定」，在群内 @ 机器人并发送当前绑定码。监听就绪后每 60 秒更新一次，请以界面当前显示的号码为准。",
        "3. 收到正确绑定码后，软件会自动保存并启用该接收方，界面显示「已绑定」。点击「发送测试」，到 QQ 确认收到文字和软件 Logo 图片。重绑私聊或主群时只更新所选接收方。",
        "4. 打开「启用 QQ 远程通知」，选择要接收的事件和是否附带截图，再次点击「保存」。", "",
        "自动通知默认覆盖出闪或任务完成、异常停机。需要手动停止提醒时，勾选「手动停止」。启用「附带截图」后，软件发送任务事件发生时取得的画面，无可用画面时发送软件 Logo。", "",
        "打开「记住 AppSecret」会使用操作系统的加密存储。只在当前会话使用密钥时，下次启动请重新填写 AppSecret。", "",
        "## 常见情况", "",
        "- **无法添加机器人或收发消息**　检查平台的「服务范围」与「开发体验号码设置」。发送失败时查看通知面板的错误提示。",
        "- **绑定码已更新**　请发送界面当前显示的新绑定码。群聊里记得 @ 机器人。",
        "- **迟迟未显示绑定码**　先查看面板连接状态。连接失败或断线时，确认凭据、开放平台事件设置及本机网络后，重新发起绑定。",
        "- **从旧版换用**　PySide6 版的通知设置不会导入，请重新填写 AppID、AppSecret 并绑定。整份复制改名前测试版的数据目录时，已绑定的接收方可以沿用，验证凭据后先发送测试，确认目标仍正确。",
        "- **重置后原来的程序鉴权失败：** 更新那些程序中保存的 AppSecret，旧密钥已失效。",
        "- **别人只是接收通知：** 无需向他提供 AppSecret。共用机器人进行客户端发送需要另行设计服务端转发；本教程演示本人用自己的机器人直接连接。", "",
    ])
    output = root / "docs/QQ_BOT_SETUP.md"
    output.write_text("\n".join(lines), encoding="utf-8", newline="\n")
    print(f"Generated {output.name}: {len(steps)} steps")


if __name__ == "__main__":
    main()
