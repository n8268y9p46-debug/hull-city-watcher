# hull-city-watcher 变更记录

> 从工作区根目录 `c:\AI A\AGENTS.md` 归档复制至本项目目录，后续变更请直接追加至本文件。

## 变更记录（2026-12-02）

- **新增 Rust 后台工具 `hull-city-watcher`**（位于 `c:\AI A\hull-city-watcher`）：
  - 使用 Rust (`tokio` + `axum` + `reqwest` + `quick-xml` + `tray-icon` + `chrono`) 编写 Windows 系统托盘后台常驻程序（Release 模式无黑框运行），支持一键开关 Windows 开机自启。
  - **本地时间定时调度**：支持在内置 Web 控制面板（`http://127.0.0.1:18306`）手动调整每日晚间新闻汇总时间及比赛日赛前发布会/首发名单/赛后延迟时间，全部按系统本地时间执行。
  - **赫尔城实况数据采集**：接入 ESPN Soccer API（`soccer/all/teams/306`，覆盖联赛与杯赛）与 Google News RSS，自动采集每日新闻、赛前发布会/伤停前瞻、官方首发与替补名单、赛后比分/胜负/技术统计/关键事件/战报/文字解说与媒体评论。
  - **本地保存 + 多渠道推送**：报告自动保存至 `reports/*.md` 与 `.json`，支持 Windows 桌面弹窗通知以及企业微信、飞书、钉钉、PushPlus、Server酱、Telegram、自定义 Webhook 推送。
  - **仅手动触发的 OpenAI Chat 总结**：提供 Base URL / API Key / Model / System Prompt 手动配置界面；后台定时任务绝不自动调用 AI，仅在用户手动点击“手动调用 AI 总结”按钮时才调用，并将中文总结追加保存至本地 Markdown 报告。
  - 已完成 `cargo build --release` 零警告编译，并通过实时接口与端到端抓取验证（已成功生成今日新闻、今晚 `Hull City vs Nottingham Forest` 赛前报告及上一场 `Crystal Palace 2 - 3 Hull City` 赛后报告）。

### 补充更新（2026-12-02 — 接入 Cloud Mail `news@example.com` 自动邮件推送）

- 在 `hull-city-watcher` 中新增 **Cloud Mail (`https://mail.example.com`)** 原生邮件推送渠道并设为默认推送选项：
  - `src/config.rs`：在 `PushConfig` 中新增 `cloudmail_base_url`、`cloudmail_login_email`、`cloudmail_password`、`cloudmail_send_email`（默认 `news@example.com`）、`cloudmail_sender_name` 与 `cloudmail_recipients`（支持多收件人在软件内自由配置）。
  - `src/notify.rs`：实现 `send_cloudmail`，自动调用 `POST /api/login` 获取 Token、`GET /api/account/list` 动态匹配 `news@example.com` 的 `accountId`，并将 Markdown 报告渲染为带赫尔城琥珀黑样式的 HTML + 纯文本邮件后通过 `POST /api/email/send` 自动发信。
  - `src/web.rs` & `src/ui.html`：新增 Cloud Mail 配置表单（含收件人邮箱配置、密码显隐切换与测试发信按钮），并在报告详情页新增「📧 发送邮件/推送」接口（`POST /api/reports/{id}/push`），支持手动补发（含已生成的 AI 中文总结）。
  - 已完成 `cargo build --release` 零警告重编与接口/UI 实测验证。

### 补充更新（2026-12-02 — Cloud Mail `X-API-Key` 一步发信同步升级）

- 同步升级 `c:\AI A\hull-city-watcher`：
  - `src/config.rs`、`src/notify.rs`、`src/ui.html`：新增 `cloudmail_api_key` 配置；填写 `X-API-Key` 后直接一步 `POST /api/external/send` 发信（无需存放管理员密码），未填时自动回退至原登录发信模式。
  - 已完成 `cargo build --release` 零警告编译。

### 补充更新（2026-12-02 — 嵌入「赫尔城中文站」新图标与 EXE 自签名）

- 在 `c:\AI A\hull-city-watcher` 中接入用户上传的「赫尔城中文站（HULL CITY CN · EST. 1904）」徽章图标：
  - 生成多分辨率透明背景 `assets/app.ico`（16/32/48/64/128/256）、`assets/tray_32x32.rgba` 与 `assets/icon.png`。
  - 新增 `build.rs`（`winres`）将 `.ico` 与 PE 元数据（`ProductName` / `CompanyName` / `FileDescription`）嵌入 `hull-city-watcher.exe`；同步替换系统托盘图标（`src/tray.rs`）和 Web 控制面板 Favicon/头部 Logo（`src/web.rs`、`/logo.png`、`src/ui.html`）。
- 完成 `cargo build --release` 零警告编译，生成 SHA256 自签名代码证书（`CN=Hull City CN (Hull City Watcher)`，指纹 `CFC138F37DB44E90491F639726944466D6E539F3`），已完成 `hull-city-watcher.exe` 签名并导出 `certs/HullCityCN-CodeSign.cer`，提供一键 `信任证书并校验.bat` 与 `sign-release.ps1` 供本机导入根证书信任。

### 补充更新（2026-12-02 — 扩容赫尔城官网、英超官网、官方 YouTube/社媒与权威英媒并行抓取）

- 升级 `src\fetcher.rs`：
  - 新增直连赫尔城官方 YouTube 频道 Atom Feed（`UC8MRV5E-Bi5qWomGjOF0ZQg`）抓取器 `fetch_hull_youtube_feed`，自动获取官方赛前新闻发布会、赛后主帅采访、专访与集锦视频。
  - 在每日新闻、赛前汇总与赛后汇总中并行接入 **赫尔城官网 (`wearehullcity.co.uk`)**、**英超官网 (`premierleague.com`)**、**球队官方社媒 (`@HullCity` X/Twitter/Instagram)**、**权威英媒（BBC Sport / Sky Sports / Hull Live）**、ESPN 与 Google News 全网源，并按栏目分块去重展示。
- 完成 `cargo build --release` 零警告重编，复用 Hull City CN 代码签名证书（指纹 `CFC138F37DB44E90491F639726944466D6E539F3`）重签且复检 `Status=Valid`；实测抓取信息量大幅提升（每日新闻 `24.7 KB`、赛前 `11.8 KB`、赛后 `21.0 KB`）。

### 补充更新（2026-12-02 — 精细化推送与赛前 60 分钟 + 每 10 分钟关键更新自动 AI 总结）

- 调整 `c:\AI A\hull-city-watcher` 推送与 AI 调用策略（`src/config.rs`、`src/storage.rs`、`src/fetcher.rs`、`src/scheduler.rs`、`src/web.rs`、`src/tray.rs`、`src/ui.html`）：
  - **手动抓取彻底静默**：点击控制面板或托盘的「抓取今日新闻 / 赛前 / 赛后」仅保存本地 `.md`/`.json`，不再自动推送邮件也不自动调用 AI（需要时可在报告页手动点 AI 总结或发送邮件）。
  - **平常固定时间推送**：每日仅在设定的本地时间（`daily_time`）自动汇总并推送一次邮件（默认不自动调 AI，可在设置中开关 `daily_auto_ai`）。
  - **赛前 60 分钟首次自动抓取 + 自动调用 OpenAI API 总结 + 推送邮件**：由 `prematch_start_minutes_before`（默认 `60`）控制。
  - **赛前每 10 分钟巡检关键更新**：由 `prematch_poll_interval_minutes`（默认 `10`）控制直至开球；通过 `PrematchSnapshot` 指纹比对检测「官方首发首次公布 / 首发替补临场变动 / 新增官网、官方社媒、YouTube 或伤停阵容关键动态」，**仅在检测到关键更新时**才再次自动调用 AI 总结并推送 `[赛前关键更新]` 邮件，无变化则静默跳过。
- 已完成 `cargo build --release` 零警告重编、复用 Hull City CN 证书重签（`Status=Valid`）及接口实测（确认手动抓取 `pushed=False`、`ai_summary=null`）。

### 补充更新（2026-12-02 — 比赛开球简短推送提醒）

- 在 `c:\AI A\hull-city-watcher` 中新增比赛开始时的轻量级推送提醒（`src/storage.rs`、`src/scheduler.rs`）：
  - 检测到比赛开球（实时状态进入进行中或到达本地开球时间）时，自动推送一条简短消息（标题 `⚽ 比赛开始：主队 vs 客队`，正文仅包含对阵双方主客、赛事、球场、本地开球时间与开球状态），**不调用 AI**，且通过 `fired_kickoff` 状态持久化确保每场比赛仅提醒一次。
  - 已完成 `cargo build --release` 零警告编译并复用 Hull City CN 证书重签（`Status=Valid`）。

### 补充更新（2026-12-02 — 本地 AI 调接桥与 `config.json` 密钥混淆）

- **`c:\AI A\hull-city-watcher` 新增本地 AI 调接桥与密钥混淆**：
  - 新增 `src/obfuscate.rs`：使用机器绑定 + 随机 nonce 流混淆（`obf:v1:` 前缀），在保存 `config.json` 时自动混淆 `openai.api_key`、`cloudmail_api_key`、`cloudmail_password`、`token`、`webhook_url`，并在加载时透明还原且自动迁移旧明文配置。
  - 新增 `src/bridge.rs`（严格监听 `127.0.0.1`）：提供 `/api/bridge/info`、`/api/bridge/debug`（脱敏诊断+内存环形日志）、`/api/bridge/logs`、`/api/bridge/reports`、`/api/bridge/reports/{id}/raw`、`/api/bridge/reports/{id}/summary`（本地 AI 写回总结并可选推送）与 `/api/bridge/action`；已在 `src/scheduler.rs`、`src/web.rs`、`src/ui.html` 集成。
  - 完成 `cargo build --release` 零警告编译、复用 Hull City CN 证书重签（`Status=Valid`）及全链路实测（`disk_has_plaintext=False`、`disk_has_obf_v1=True`、`runtime_restored=True`、7 条桥接接口正常）。

### 补充更新（2026-12-02 — 接入 Windows 原生 WinRT 本地 OCR 识别官方首发图 + 大名单模糊纠错）

- 在 `c:\AI A\hull-city-watcher` 中新增零外网/零第三方安装依赖的本地 OCR 模块 [src/ocr.rs](src/ocr.rs)：
  - 调用 Windows 10/11 原生内置 `Windows.Media.Ocr.OcrEngine`（优先 `en-US`）在本地毫秒级识别官方 `LINE-UP` 首发海报。
  - 自动拉取 ESPN 赫尔城最新 34 人一线队大名单（支持 `eng.1` / `eng.2` / `eng.3` 自动回退），基于 Levenshtein 编辑距离对 OCR 姓氏进行模糊纠错并补全球衣号码、全名与位置。
  - 集成到赛前抓取链路（[src/fetcher.rs](src/fetcher.rs)）：当 ESPN 尚未更新文字首发时自动探测官网首发图并执行本地 OCR；默认赛前首次抓取窗口提前至开球前 `75` 分钟（匹配英超官方公布时间）。
  - 在 Web 控制面板与 API 中新增 `POST /api/ocr/lineup` 与「🖼️ 首发图本地 OCR」弹窗（[src/web.rs](src/web.rs)、[src/ui.html](src/ui.html)），支持上传本地首发图或粘贴图片 URL 一键识别并保存为赛前报告。
- 已通过 `cargo test test_ocr_parser_with_live_squad` 实测用户提供的两场官方首发图（vs 水晶宫、vs 诺丁汉森林），两张图均达到 **首发 11/11 + 替补 9/9（40/40，100% 准确率）**，总耗时 `2.75s`。


## 2026-12-26 - WebView2 XSS 防护、配置脱敏、DPAPI 加密与 OCR/调度器加固

- **XSS 与凭据防护（`src/ui.html`、`src/web.rs`、`src/config.rs`）**：
  - `escapeHtml()` 补齐双引号（`&quot;`）与单引号（`&#39;`）转义；`renderMd()` 严格校验链接 URL 协议与非法字符，防止属性逃逸。
  - 赛程与报告列表移除内联 `onclick="..."`，改为 `data-match-id` / `data-report-id` + 事件委托，并白名单过滤/转义 `r.kind`。
  - `GET /api/config` 与 `POST /api/config` 返回值对敏感字段（`api_key`、`cloudmail_api_key`、`cloudmail_password`、`token`、`webhook_url`）统一脱敏为 `********`；保存时仅在用户提交非掩码新值时覆盖原密钥。
- **密钥存储升级（`src/obfuscate.rs`）**：移除注释中的密钥片段示例，在 Windows 下默认采用 DPAPI（`CryptProtectData` / `CryptUnprotectData`，前缀 `dpapi:v2:`）加密落盘，同时保留旧版 `obf:v1:` 解密与自动迁移兼容层。
- **OCR 防 SSRF 与非阻塞化（`src/ocr.rs`、`src/web.rs`）**：限制 `image_url` 仅允许解析至公网 IP 的 `https://` 地址（含重定向逐跳校验），强制 10 MB 响应体上限，并将同步 PowerShell WinRT OCR 移入 `tokio::task::spawn_blocking`。
- **OpenAI 端点与调度/存储修复（`src/ai.rs`、`src/scheduler.rs`、`src/storage.rs`）**：
  - `build_endpoint()` 修复裸根域名漏拼 `/v1/chat/completions` 的问题。
  - `daily_time` 改为 `chrono::NaiveTime` 解析（支持 `"9:30"`）；排除 `STATUS_POSTPONED` 等非进行状态防止误报开球。
  - `ft_detected_at` 仅首次写入落盘减少 60s 重复写盘；配置/状态/报告写入统一改为临时文件 + 原子重命名，`save_report` 强制对 `report.id` 执行 `sanitize_id`。

- **Release 重编、重签与实机替换上线**：停止旧版进程，完成 `cargo build --release` 优化重编并通过 `sign-release.ps1` 重新签名（`Status=Valid`），已重启新版托盘进程并实测 `/api/bridge/info`（200）与 `/api/config` 密钥脱敏掩码（200，`****` 掩码生效）。
