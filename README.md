# Hull City Watcher（赫尔城新闻与比赛日后台助手）

一款使用 **Rust** 编写的 Windows 轻量级后台常驻小工具：
- 静默驻留系统托盘（无黑框，低内存占用，支持一键开启 Windows 开机自启）
- 全部定时逻辑严格按照 **本机本地时间** 运行
- 每日固定时间（可随时在面板中手动调整）自动汇总赫尔城（Hull City AFC）最新新闻
- 比赛日自动检测赛程并在 **赛前**（发布会/伤停前瞻 + 官方首发/替补名单）与 **赛后**（胜负比分、技术统计、关键事件、赛后战报、文字解说与媒体/球迷评论）自动抓取汇总
- **本地保存 + 外部推送双通道**：每次抓取均保存为 `reports/*.md`（与 `.json`），支持 Windows 桌面弹窗通知及企业微信 / 飞书 / 钉钉 / PushPlus / Server酱 / Telegram / 自定义 Webhook 推送
- **按需手动 AI 总结（OpenAI Chat 协议）**：支持在界面中手动填写 `Base URL`、`API Key`、`Model` 与 `System Prompt`；**后台定时任务绝不自动调用大模型 API**，仅在您手动点击「✨ 手动调用 AI 总结」按钮时才调用，并将中文总结同步写入本地 Markdown 报告。

## 快速开始

### 1. 编译（本机已安装 Rust）

```powershell
cd "."
cargo build --release
```

编译产物位于：`target\release\hull-city-watcher.exe`

### 2. 运行方式

- **正常后台托盘模式（推荐）**：直接双击 `target\release\hull-city-watcher.exe`（或带 `--open` 参数启动时自动弹出控制面板）。
  - 系统托盘出现**琥珀黑条纹（赫尔城配色）**图标。
  - 左键点击托盘图标，或右键选择「打开控制面板 (Web UI)」，即可访问 `http://127.0.0.1:18306`。
- **命令行无托盘模式（调试/服务器）**：
  ```powershell
  .\target\release\hull-city-watcher.exe --headless
  ```

### 3. 数据与配置文件位置

- `config.json`：定时时间、比赛日提前/延迟分钟数、OpenAI Chat 协议 Key、推送渠道配置（全部本地存储）
- `state.json`：定时去重状态（防止重启后重复推送）
- `reports/`：所有已生成的 `.md` 报告与 `.json` 元数据

## 数据来源

- **赛程、首发阵容、比分、技术统计、关键事件、战报与解说**：ESPN Soccer 公开数据接口（`soccer/all/teams/306`，自动覆盖联赛及杯赛）
- **每日新闻、赛前新闻发布会、伤停前瞻与赛后媒体评论**：Google News RSS（`Hull City` 专项检索）+ ESPN Team News

## Cloud Mail (`news@hullcity.org.uk`) 自动邮件推送配置

已原生接入 `https://mail.hullcity.org.uk`（Cloud Mail v3）的登录、账号查询与发信接口，支持全自动后台发信：
1. 打开控制面板 →「⚙️ 定时 / OpenAI Key / 推送设置」。
2. 勾选 **启用外部消息推送**，推送渠道选择 **Cloud Mail 邮件推送 (`news@hullcity.org.uk`)**（已默认选中）。
3. 填写 Cloud Mail 登录密码（登录邮箱默认 `admin@hullcity.org.uk`，发件邮箱默认 `news@hullcity.org.uk`，均可在界面自定义）。
4. 在 **收件人邮箱地址** 中填入你的收件箱（支持多个，用英文逗号、分号或换行分隔），点击「💾 保存所有设置」并点击「🔔 测试桌面通知 & 推送」即可验证真实发信。
5. 定时任务触发后会自动以 `news@hullcity.org.uk` 发送带赫尔城琥珀黑样式的 HTML+纯文本邮件；在报告详情页也可随时点击「📧 发送邮件/推送」手动补发（如生成 AI 中文总结后再发一次）。

### 多源扩容（官网 / 英超官网 / 官方社媒 / 权威英媒）

- **赫尔城官网**：`wearehullcity.co.uk` 专项抓取
- **英超官网**：`premierleague.com` 赫尔城专题抓取
- **球队官方 YouTube 频道**：直连官方 Atom Feed（`UC8MRV5E-Bi5qWomGjOF0ZQg`），自动收录官方赛前新闻发布会、主帅赛后采访、训练视频与比赛集锦
- **球队官方社媒**：`@HullCity`（X / Twitter / Instagram）公开动态聚合
- **权威英媒 & 赛事数据**：BBC Sport、Sky Sports、Hull Live、ESPN Soccer API 及 Google News 全网去重补充

## 更新记录（2026-12-03）· Windows 独立控制面板

- 双击 `启动 Hull City Watcher.bat`，或在托盘选择「打开控制面板」，即可在独立 Windows 窗口打开原有界面。窗口使用本机 Microsoft Edge WebView2 Runtime，具有系统标题栏和任务栏入口。
- 点击右上角关闭按钮会把窗口收回托盘，后台服务继续运行。从托盘菜单选择「退出 Hull City Watcher」可退出程序。重复以 `--open` 启动会唤回已有窗口。
- 直接运行 EXE 仍可静默驻留托盘，`--headless` 用于仅运行本地服务的场景。控制面板加载本地服务，报告里的外部文章链接可用默认浏览器打开。
- 已在 Windows 查看现有报告，并确认关闭面板后桥接接口仍可读取报告，再次启动可恢复同一个窗口。Release EXE 的 Authenticode 签名复检为 `Valid`。
