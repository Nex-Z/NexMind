# 开源参考入口与验收范围

基准提交 `83d18e3af95960a9791aacd662c0d6e38a929934`。按主责功能域归集 server/routes 下全部 139 个非测试 TypeScript 文件，含分派表和辅助模块。每个文件归入一组，跨模块验收还需核对共享状态和实际调用入口。

[路由索引](route-index.csv) 列出 487 个按文件去重的路径字面量或匹配表达式，并附首次出现行号。索引包含 server/index.ts 中可静态识别的内联入口。一个表达式可以处理多个 HTTP 方法，也可能只是前缀、内部请求地址或能力探测。由变量拼装的地址需要追到常量定义和分派处。它是查阅索引，功能覆盖按 coverage.md 的实际场景计数。

## HTTP 与界面

### 会话、回复和频道

读取历史和分支，稳定定位消息，按频道和任务归属路由。运行中可停止、等待、排队、引用、反馈和撤销。跨用户分享需要另行核对会话所有权。

界面核对入口包括 ChatView、Composer、ChatMoreMenu、ChatFindBar、room-feed。

server/routes 下的文件：`bot-messages.ts`、`channels.ts`、`conversation-share.ts`、`fork-request.ts`、`group-order.ts`、`groups.ts`、`jobs.ts`、`pinned-client-thread.ts`、`reactions.ts`、`room-holds.ts`、`saved-steps.ts`、`stop-line.ts`、`suggested-reply.ts`、`tasks.ts`、`thread-models.ts`、`threads.ts`、`undo.ts`、`waits.ts`。

### 机器人、侧栏与技能

创建与编辑、排序、部门及模板、持久记忆、归档与恢复。技能收据分享另有开关；移动机器人需协调两端状态。

界面核对入口包括 Sidebar、bot-panel、bot-settings、ArchivedBotsPanel、skill-burger。

server/routes 下的文件：`bot-holds.ts`、`bot-library.ts`、`bot-lifecycle.ts`、`bot-memory.ts`、`bot-moves.ts`、`bot-order.ts`、`bot-patch.ts`、`bot-presets.ts`、`bot-settings.ts`、`bot-skills.ts`、`bots-create.ts`、`bulk-delete.ts`、`setup-import.ts`、`setup-request.ts`、`share.ts`、`sidebar-sections.ts`、`skill-share.ts`、`skills-for-all-bots.ts`。

### 模型、实例与决策

实例配置与本机引擎检测，按会话选择模型、用量与限额、图像及辅助决策。网络提供商和本机引擎须分别验收。

界面核对入口包括 bot-settings、usage、EngineUsage、模型选择器。

server/routes 下的文件：`antigravity-accounts.ts`、`antigravity-leftovers.ts`、`bot-usage.ts`、`burst.ts`、`config.ts`、`config-engine-effect.ts`、`decider.ts`、`engine-limits.ts`、`helper-suggestion.ts`、`helper-tools.ts`、`image-settings.ts`、`image-tools.ts`、`instances.ts`、`internal-models.ts`、`limit-resets.ts`、`usage.ts`、`usage-caps.ts`、`x-research.ts`。

### 数据连接、凭据与授权卡

发现连接、设置及更换凭据、按发起者批准或拒绝。列表只展示可公开字段。独立验证普通本机、共享会话和个人凭据访问。

界面核对入口包括 keys、settings、github、AppGrantPrompt、ApprovalCard、AskCard。

server/routes 下的文件：`app-suggestions.ts`、`cloud-connections.ts`、`connectors-listing.ts`、`email.ts`、`email-sign-in.ts`、`github-sign-in.ts`、`logins.ts`、`mcp-servers.ts`、`postiz.ts`、`secret-cards.ts`、`sign-in-cards.ts`、`team-connections.ts`、`vault.ts`、`x-connector.ts`。

### 设备、预览与语音

设备状态、可用性、实时预览、独占与释放、配对和通话。断开订阅后检查采集及后台任务。普通工作区与云端借用分别核对。

界面核对入口包括 devices、browser、ComputerPanel、AndroidDevicePanel、BotLiveVoiceSelect。

server/routes 下的文件：`bot-computers.ts`、`browser-evidence.ts`、`browser-sites.ts`、`browser-viewers.ts`、`call-route.ts`、`cloud-computer-recovery.ts`、`computer-frames.ts`、`computer-journal.ts`、`computer-usage.ts`、`computers.ts`、`desktop-viewer.ts`、`live.ts`、`phone-gate.ts`、`phone-push.ts`、`phone-screen.ts`、`phones.ts`、`shared-computers.ts`、`tts.ts`。

### 自动化和提醒

安排和执行任务、接收外部事件、收件箱和未读提醒。Webhook 的投递监听与管理监听分开，凭据地址仅向持有权限的操作方返回。

界面核对入口包括 automations、routines、inbox、通知设置。

server/routes 下的文件：`check-backs.ts`、`inbox.ts`、`mausbot-notifications.ts`、`notifications.ts`、`time-zone.ts`、`today.ts`、`webhooks.ts`、`what-changed.ts`。

### 团队和远程工作区

团队文件、身份、共享范围、看板、跨工作区迁移及云端开关。对绑定托管身份的环境保留拒绝路径。源文件在开源目录并不能证明普通本机拥有该服务。

界面核对入口包括 team-files、bot-access、conversation-share、cloud-welcome、设置。

server/routes 下的文件：`board.ts`、`board-tools.ts`、`bot-access.ts`、`bot-link.ts`、`cli-login.ts`、`cloud-send.ts`、`cloud-signed.ts`、`cloud-sync.ts`、`custom-domain.ts`、`hosted-slack.ts`、`internal-chief-team.ts`、`me.ts`、`move-freeze.ts`、`places-elsewhere.ts`、`presence.ts`、`remote-teammates.ts`、`seats.ts`、`sign-in.ts`、`starter-awake.ts`、`team-context.ts`、`team-files.ts`、`team-owners.ts`、`team-phone.ts`、`team-slack.ts`、`teams.ts`、`workspace-banner.ts`。

### 应用、发布与内部协议

应用数据、卡片与发布、能力作用域和 MCP 边界。原生桌面需为支持的交互提供 GPUI 入口，发布结果与桌面渲染分别验收。

界面核对入口包括 app、published-apps、data、widget。

server/routes 下的文件：`app-hosting.ts`、`app-settings.ts`、`bot-page-rpc.ts`、`chat-apps.ts`、`internal-mcp.ts`、`internal-threads.ts`、`internal-tools.ts`、`own-mcp-http.ts`、`own-mcp-http-path.ts`、`published-apps.ts`、`published-pages.ts`、`web-panels.ts`。

### 宿主、设置与维护

宿主状态、版本与版别、升级、缓存和诊断。WebSocket 升级继承 HTTP 鉴权与维护状态；table 负责分派。

界面核对入口包括 settings、whats-new、onboarding、AboutDialog。

server/routes 下的文件：`announcements.ts`、`caches.ts`、`perf-diagnostics.ts`、`status.ts`、`table.ts`、`update-check.ts`、`upgrades.ts`。

## 原生宿主与其他进程

electron/bridge-contract.json 固定了旧版对外契约的 258 个路径，分布在 66 个根名下。下表给出契约中的真实根名与路径数，供逐项核对 GPUI、系统对话框和宿主事件。新增宿主接口还需核对当前 preload、主进程注册及平台实现。

| 契约根名（括号为路径数） |
| --- |
| `alwaysOnHome` (3)、`androidDevice` (4)、`app` (3)、`applySkin` (1)、`approvals` (2) |
| `beginScreenPreviewIntent` (1)、`callActive` (1)、`cloudAccount` (29)、`cloudAdd` (9)、`cloudPlan` (11) |
| `cloudSendPage` (11)、`companion` (10)、`companionAccount` (7)、`companyBackups` (10)、`computerSharing` (10) |
| `confirm` (1)、`copyText` (1)、`desktopAnalytics` (3)、`desktopLanguage` (4)、`desktopNotices` (4) |
| `desktopProfile` (2)、`desktopViewer` (5)、`desktopWorkspace` (6)、`environments` (11)、`exportDiagnostics` (1) |
| `getCapabilities` (1)、`getPathForFile` (1)、`home` (8)、`localControl` (5)、`onCapabilitiesChanged` (1) |
| `onChatLink` (1)、`onOpenAppSettings` (1)、`onPackageInstall` (1)、`onSpeechEnd` (1)、`onSpeechTranscript` (1) |
| `openAtLogin` (3)、`openExternal` (1)、`openFolder` (1)、`openHtmlInBrowser` (1)、`openInstallTerminal` (1) |
| `openLogsFolder` (1)、`organization` (9)、`permOpenSettings` (1)、`permRequestMic` (1)、`permStatus` (1) |
| `pickFolder` (1)、`platform` (1)、`rail` (8)、`relaunch` (1)、`remoteClient` (5) |
| `revealInFolder` (1)、`routines` (3)、`saveFile` (1)、`screenFrame` (1)、`setCredential` (1) |
| `setUnreadCount` (1)、`speechFinish` (1)、`speechStart` (1)、`speechStop` (1)、`talkShortcut` (3) |
| `twoPlaces` (5)、`updater` (5)、`updatesConsent` (3)、`windowControls` (6)、`windowFrame` (3) |
| `workspaces` (15) |

companion/src、packages/phone-protocol 对应手机会话与配对，relay/src 对应转发，connector/src 和 connector/host 对应外部连接。server/drivers 与 server/host 还承担无独立 HTTP 路由的模型生命周期、异步事件和恢复。逐项验证须观察关闭、失败、取消和重启时的行为。

## 权限与视觉对照

server/request-auth.ts 在路由前区分本机所有者、受限服务和配对会话。读取后还可能检查当前可见性、卡片所有者或本轮能力。server/routes/board.ts 只在满足团队环境和开关时提供看板。server/routes/secret-cards.ts 按会话主体判断谁可以输入值。reference/LICENSING.md 和开源侧 server/enterprise.ts 定义无专有适配器的退化行为。

桌面视觉证据以 docs/screenshots 下的 agent-profile-desktop.png、approval-card.png、app-settings.png、computer-panel.png 等对应界面为准。聊天先比对左侧会话、中央记录和输入区，再比对按需打开的资料面板、覆盖层和空态。窄窗、暗色、焦点及关闭后的状态分别登记。各平台运行证据见 coverage.md。
