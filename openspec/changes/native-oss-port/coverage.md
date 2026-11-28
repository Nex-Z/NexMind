# 已验证的功能覆盖

上次逐场景核验时，157 个场景中 Windows 验收通过 124 个（79.0%）。本轮逐文件统计有 177 个 Scenario 标题。沿用已核验的 124 项，已确认通过率下限为 70.1%；新增及拆分场景仍需逐项复核。下文按验收顺序保留各阶段的记录，首批基线为 1/11。全项目仍在盘点，分母会随新增场景变化。

| 场景 | 证据 | 与参考项目的差异 |
| --- | --- | --- |
| 本地服务健康检查 | cargo test 验证进程标识及能力；真实回环 HTTP 请求验证状态和 PID | 产品标识为 nexmind，无静态前端，能力表为空 |
| 其余 10 个场景 | 待实现和测试 | 原生界面尚未形成可比截图 |

参考提交 83d18e3af95960a9791aacd662c0d6e38a929934。上游路由文件还涉及设备配对、分享、GitHub 登录、发布页面、任务板、用量、通知及恢复等；须逐入口判定开源可用行为，再扩展分母。

## 固定版本复验台账

本次新增 23 个场景。新口径要求分别登记功能、视觉、交互；原有记录保留其验证范围。全项目盘点目前归类了路由目录的 139 个源文件，并登记 487 个静态路径表达式。桌面入口、条件开关和后台事件仍在逐项盘点，全项目暂无法计算完成比例。当前三个维度均有同条件双端证据的核心页面为 0。

|页面或执行路径|固定版本证据（reference/ 下）|场景|原生实现或接入点|功能证据|视觉复验|交互复验|
|---|---|---|---|---|---|---|
|侧栏、聊天、详情|src/App.tsx、src/components/Sidebar、ChatView、BotSettingsDialog|UI01、UI02|src/desktop.rs、desktop/panel.rs|已有 SQLite 和桌面切换记录|四张双端并排图见 UI01，视觉有差异|阅读末行、Escape 和 Enter 已回放|
|主会话、任务、分支|server/routes/threads.ts、src/components/ForkPanel|CHAT01、CHAT02|branches.rs、export.rs、desktop/composer.rs|历史分支及导出记录见下|待测|跨分支搜索、引用待复验|
|审批、提问、活动|src/components/ChatView、server/routes|CARD01|questions.rs、desktop/questions.rs|提问已有历史记录|待测|重复操作及重启待测|
|引擎设置、机器人资料|server/drivers/builtIn.ts、server/instance-fleets.ts、src/components/EngineLibrary|CLI01–04、SK01–02|desktop/panel.rs、ollama.rs、memory_files.rs|HTTP 记录见下；Codex 真实账号及三类故障恢复通过|已保存桌面截图，引擎页双端待测|无 Magpie 的桌面回放通过|
|自动化与收件箱|server/host/check-backs.ts、proactive.ts、server/routes|AUTO01–04|routines.rs、headless.rs、inbox.rs|定时任务已有历史验证|待测|五分钟同私聊跨重启已实测，忙碌与去重继续验证|
|技能、MCP 与站内派工|docs/custom-mcp-servers.md、docs/mcp-server.md、server/routes|SK01、MCP01–02、PEER01|tool_calls.rs、person_messages.rs|真实回合见 evidence/skill-authorized-mcp.json，A/B 派工及回传见 evidence/peer-local-dispatch.json，对外 stdio 分项证据见下文|待测|授权、重启待测|
|设备、预览、语音|src/App.tsx、src/components/LiveCallHost|DEV01、VOC01|desktop/speech.rs、speech.rs|本地朗读已有记录|待测|断线与麦克风授权待测|
|首次启动、通知、应用、发布|src/App.tsx、src/components/onboarding|APP01–02|desktop.rs、desktop/inbox.rs|待按部署条件核对|待测|待测|
|外部 IM|docs/team-slack.md|IM01|待接入|Slack 托管 Team/Home 条件待实测|待测|待测|

CLI 单列协议模拟、真实子进程、原生桌面三层证据。Codex 的协议、真实进程和桌面验收见文末。旧截图、后台调用和单组件画面均按原范围计量。允许的平台差异逐帧注明系统字体的字形度量、窗口装饰及原生文件对话框所属系统；其他差异修复并复测后勾选。

## SQLite 与桌面首轮验证

Windows 上 cargo test --locked 通过 3 项测试。数据库重开后，两名机器人的消息仍按各自顺序恢复。两个频道的成员、目录、指令和记录分别恢复，包含无效成员的创建事务整体回滚。参考入口为 server/routes/channels.ts 和 server/routes/threads.ts。当前读取最近 100 条，历史翻页、分支、附件及运行事件待实现。

GPUI Component 桌面入口支持创建机器人、切换会话、输入并保存用户消息，cargo check --features desktop --bin nexmind-desktop 通过。尚待键鼠与截图验证；模型回复和频道桌面入口待实现。上述存储测试属于局部覆盖，首批端到端场景仍为 1/11。

频道桌面入口现已接入。可创建频道、切换、保存成员、共享指令和目录，私聊与频道分别保存记录。Windows 完成 cargo build --locked --features desktop --bin nexmind-desktop，启动后按进程 PID 枚举到 GPUI 的 Zed::Window 原生窗口。更新后重跑 3 项测试全部通过。窗口创建仅覆盖启动；点击操作、重启回放、截图和模型回复仍待验证。

## 长会话分页

新增一个验收场景后，登记场景为 12 项。SQLite 对私聊和频道各写入 100 条，读取末页后再追加一条，验证前页完整、顺序正确、未知游标被拒绝。Windows GPUI 在独立数据目录启动，100 条私聊记录的首屏末条为 Message 100；点击加载后入口消失，末条仍在视口。cargo test --locked 共 4 项通过，桌面二进制构建成功。

参考 server/index.ts 默认页长为 50，server/routes/threads.ts 区分 before 与 around，use-transcript-viewport.ts 支持顶部自动翻页。桌面已接入手动加载与虚拟列表；另在独立的 100 条频道记录上实际点击加载并上滚，窗口显示 Message 001 至 Message 016，右侧仍为 Work 频道设置。手动分页场景已通过，累计 2/12。顶部自动触发及 around 定位仍待实现。


## 自动翻页和本地模型

登记场景增至 14 项。Windows GPUI 对私聊、频道各预置 150 条消息，连续发送滚轮事件，未点击加载按钮；两个实际窗口都显示 Message 001 至 Message 016。参考 use-transcript-viewport.ts 的顶部触发行为，加载入口已移入虚拟列表。累计通过 3/14；像素级滚动锚点仍待测。

参考 server/drivers/ollama.ts，使用回环地址的 /api/tags 获取聊天模型。桌面协议验证采用隔离 SQLite 与本机 HTTP 测试服务，通过原生窗口选择模型、输入并发送消息。服务收到 /v1/chat/completions，核查指定模型及末条用户消息，之后检查数据库确有用户文本与返回文本。cargo test --locked 通过 6 项，包含模型过滤、选择与助手角色重开恢复。实际权重推理未验，模型场景暂不计入通过数。桌面已支持非流式文本回复和失败后重试；取消、流式增量与更多供应商待实现。

## 兼容端点、多轮对话与停止

登记场景 16 个，累计通过 5 个。使用独立 SQLite 工作区启动 Windows 桌面，从 127.0.0.1:3425/v1/models 读取 37 项，在原生搜索框缩小到 workbuddy/hy4flash-free 并点击选择。第一轮请求回复指定词，第二轮追问刚回复的词，两个助手记录均为 RIVER。服务端配置取自 NEXMIND_MODEL_BASE_URL 与 NEXMIND_MODEL_API_KEY；数据库仅保存端点与模型标识。未配置地址时仍使用原有 Ollama。

流式协议测试覆盖分段文本、CRLF、完成原因、DONE 和无结束标志的截断。另用可控本机 SSE 服务在真实窗口中执行停止与重试，分别验证接收首段后服务端观察到连接关闭且 SQLite 只有首段、第一次截断后第二次成功且只存一条助手回复。参考驱动 openai-chat-stream-retry.test.ts 与 ModelPicker.tsx 的流结束和模型搜索行为。兼容端点走 Chat Completions；Responses、Anthropic、多引擎选择器和服务端自动重试策略仍待移植。

## 频道模型回复

新增频道点名与全员回应场景，累计通过 6/17 个已登记场景。参考 shared/room-mentions.ts、server/store.ts、room-steer-addressee.ts 及 src/components/room-panel/ResponderPage.tsx。默认成员、全员、仅点名和未启用决策服务时的 Auto 回退已接入右侧频道设置。频道消息与发言者身份在同一事务中保存。不同响应者使用本频道记录和共享指令，各自的私聊记录独立。

Windows GPUI 真实测试使用两名成员 Review、Writer 及 workbuddy/hy4flash-free。先验证初始负责人与单人点名，再在界面选择 Writer 为负责人、切换 Auto 并保存。未点名消息由 Writer 回答，点名 Review 只产生 Review 的回答，@everyone 顺序产生两条署名回答。四条回答均遵循频道共享指令，私聊表记录数为零。截图核对了右侧响应者选择、聊天发言者与消息顺序。cargo test --locked 通过 10 项，覆盖重复名称、Unicode 点名边界、成员移除、重开后恢复和发言角色。

剩余差异包括决策服务开启时的智能选择、生成期间追加消息、每成员多轮和同名成员点选；尚未将整个模型路由模块标为完成。

## 每成员轮数

7/18 个登记场景完成验收。与 room-round-turns.ts 对照，每次发送固定此轮成员顺序和轮数，每人默认一轮，最多五轮。多轮时仅在最后一轮向每名响应者提供收尾指令。Windows GPUI 从两人频道选择 2 并发送 @everyone；workbuddy/hy4flash-free 真实生成的四条发言依次为 Review、Writer、Review、Writer，前两条 ORCHID，后两条按收尾指令为 TULIP。重开同一工作区可见四条署名消息且第二档仍选中。11 项自动化测试通过。

## 机器人右键菜单

8/19 个登记场景通过。Windows 实际右键第二个机器人 Writer，置顶后出现在 Review 前，标为未读后出现标记，再右键复制后打开 Writer copy 的空会话。SQLite 检查确认副本继承对应端点的模型。12 项自动化测试通过，包括独立副本、重开排序、未读标记与原消息隔离。参考 SidebarBotMenu.tsx 和 bot-duplicate.ts。截图与 reference/docs/screenshots/context-menu.png 对照，现已实现其中三个操作；资料编辑、隐藏、删除、菜单图标、侧栏摘要与主题仍有差异。

## 文本资料和侧栏搜索

10/21 个登记场景通过。与 shared/bot-profile.ts、src/lib/bot-duplicate.ts 和 agent-profile-desktop.png 对照，GPUI 右侧资料编辑器支持名称、职位、简介及长期指令，支持保存和取消；头像、裁切、语音与通知仍有差异。Windows 右键 Writer 修改为 Writer II，保存资料后从同一窗口发送私聊。workbuddy/hy4flash-free 根据新指令回答 MAGNOLIA，随后复制机器人的数据库记录包含相同长期指令并且消息数为零。自动化验证覆盖 UTF-16 长度、UTF-8 指令大小上限中的字节超限、非法单行资料、事务一致性与重开读取。

参考 Sidebar.tsx、sidebar-preview.ts 及 profile 截图，侧栏顶部提供搜索和加号，选中项使用背景高亮。Windows 实测搜索 WRIT 仅显示 Writer，仍显示原会话；选择 Writer 后新建 Project Notes 频道，SQLite 记录、当前标题与侧栏选中态一致，搜索清空并显示 Review 的旧消息摘要。当前支持名称搜索与文本摘要；全文消息搜索、工具状态摘要及统一的全局搜索仍待补充。

## 搜索消息与定位

累计 11/22 个已登记场景通过。参考 server/message-search-query.ts、server/routes/threads.ts 与 host/message-pages.ts。Windows 窗口在 Review 会话中输入 haystack，选择 Writer 的摘要后高亮第 30 条，返回最新记录后显示第 130 条。自动化覆盖大小写转换后长度变化的 Unicode、百分号、下划线、反斜线、私聊与频道混排、取消查询、历史页首末以及不属于当前会话的游标。15 项测试通过。

迁移前的两张消息表没有时间戳，旧消息按各表原有顺序合并，无法恢复跨表的精确先后。新消息的全局顺序由同一 SQLite 事务记录。分支、非文本消息及当前会话范围筛选仍待验证。

## 历史文本引用

12/23 个登记场景通过。Windows 桌面在有 130 条消息的 Writer 私聊中右键第 30 条并回复。第 30 条在模型最近 50 条上下文之外；workbuddy/hy4flash-free 正确回答 HAYSTACK。点击已发送气泡内的引用后，界面再次高亮第 30 条。隔离 SQLite 的自动化测试验证了私聊与频道重开、拒绝跨会话引用、Auto 优先级与被引用成员移除后的回退，共 17 项测试通过。参考 server/replies.ts、server/room-quoted-replies.e2e.test.ts、ReplyQuote.tsx。当前引用覆盖纯文本，卡片、附件和其他消息类型仍待移植。

窗口证据见 [搜索结果](evidence/search-hit.png)、[输入框引用条](evidence/quote-draft.png)、[回复与引用](evidence/quote-sent.png)、[跳回原文](evidence/quote-jump.png)。

## 频道切换、键盘发送与重启

累计 14/24 个已登记场景通过。Windows 实际键鼠在 Work 和 Notes 两个频道分别输入两条消息，Shift+Enter 后查询 SQLite 确认尚无记录，Enter 后确认为一条含有换行的消息；继续输入发送第二条。正常关闭窗口、重开相同数据库，重新选择两个频道，核对名称和选中态、各自的两条原文、指令、目录、不同成员与仅点名策略。截图中的目录为测试数据。参考 channels.ts、Composer.tsx 和 send-key.ts。自定义发送键与真实 IME 候选确认仍待实测。

[Work 重启前](evidence/two-channel-before-1.png) · [Work 重启后](evidence/two-channel-restored-1.png) · [Notes 重启前](evidence/two-channel-saved-2.png) · [Notes 重启后](evidence/two-channel-restored-2.png)

## 跨重启的文本草稿

15/25 个登记场景通过。对照 src/lib/drafts.ts，文本输入停顿 500 毫秒后写入 SQLite，失焦、切换会话和正常关闭窗口均刷新草稿。已选择但尚未发送的引用按参考行为保留在本次运行中。Windows 桌面输入两份不同草稿，在频道输入完成后立即关窗，重开时私聊与频道分别恢复。发送频道草稿后 SQLite 只保留私聊草稿。自动化测试覆盖发送失败回滚与发送成功后的独立清理。附件草稿与发送标识恢复仍待实现。[私聊输入框](evidence/draft-restored-private.png) · [频道输入框](evidence/draft-restored-room.png)

## 从历史位置导出 Markdown

16/26 个登记场景通过。参考 ChatMoreMenu.tsx、RoomMoreMenu.tsx、conversation-transcript.ts 和 export-transcript.ts。Windows 在 Writer 第 30 条历史消息处选择导出，通过系统保存对话框写入独立目录。读取文件核对 130 条记录的顺序和总数，确认没有 Review 会话的文字，保存后仍显示第 30 条。自动化验证频道署名、点击后追加消息的排除、未闭合代码块的闭合，以及使用临时文件保护已有输出。新消息记录真实时间，缺少原始时间的旧消息省略时间。纯文本桌面导出已验收；JSON 服务端导出、分支、附件和工具记录仍待实现。复制菜单已实现，本轮窗口回放验证了保存操作。[导出菜单](evidence/export-menu.png) · [保存后的位置](evidence/export-restored.png)

## 普通机器人归档

18/27 个登记场景通过。本轮完成普通机器人右键管理基线中的归档操作，并验收撤销、重开恢复场景。参考 SidebarBotMenu.tsx、bot-archive.ts、ArchivedBotsPanel.tsx 与 room-routing-members.ts。在 Windows 实际窗口归档选中的 Writer，第一次取消并确认数据库没有变化，第二次确认后侧栏转到 Review，点击撤销重新打开 Writer。再次归档并退出，重开后从已归档列表恢复，仍有原先的 130 条消息与模型配置。自动化测试验证最后一个可用机器人保护、频道成员关系保留、Auto 与全员路由跳过已归档机器人，以及恢复后的置顶顺序与草稿。内置机器人专用的侧栏显示开关、Chief 身份与永久删除另行验收。[确认框](evidence/archive-confirm.png) · [切换和撤销](evidence/archive-done.png) · [重启后的恢复入口](evidence/archive-list.png) · [恢复后会话](evidence/archive-restored.png)

## 频道响应期间排队

20/29 个登记场景通过。参考 server/routes/channels.ts、server/channel-queue.ts、server/admission.ts 与 Composer.tsx。Windows 桌面通过可控回环转发将当前频道首轮保持在响应中，推理使用 workbuddy/hy4flash-free。界面连续发送三条，SQLite 此时仅有最初的用户消息。取消第三条后放行，首轮回答 ORCHID；接着两条气泡按序入库，共同触发第二轮回答 LAUREL。实收两次模型请求。第二次回放将第三条移回已有草稿并关窗，重开自动发出剩余两条并得到一次 LAUREL，编辑草稿仍在输入框。已开始的旧模型请求在退出时中断。

测试覆盖无效引用、跨频道取消、同目标合批、两分钟间隔、时间倒退、三十条上限及入库后的重复调度。现有桌面 Chat Completions 驱动采用轮后派发；可在原轮插话的引擎、HTTP sendId 重试、私聊队列与派发后崩溃的运行状态仍待移植。[排队中](evidence/queue-waiting.png) · [两轮回复](evidence/queue-settled.png) · [重开后草稿和回复](evidence/queue-restored.png)

## 同名频道成员的点名

21/30 个登记场景通过。对照 shared/room-mentions.ts、src/lib/mentions.ts、mention-picks.ts、Composer.tsx 的查询、身份选择与发送行为。真实 Windows 桌面在两名 Twin 的频道输入 @Tw，按向下和 Tab 选择职位 Reviewer，再按 Enter 发送。SQLite 保存带 @Twin 的原文以及成员 2 的回复 ACORN。Editor 和 Reviewer 使用同一个 workbuddy/hy4flash-free 模型，各有不同的长期指令。回归测试验证同名未选时报错、多个已选 ID 的顺序、删除点名、Unicode 光标、代码区域及 SQLite 队列重开合批。此处覆盖频道机器人成员，其他类型的点名及消息气泡中的高亮仍待核对。[候选列表](evidence/mention-choices.png) · [成员回复](evidence/mention-response.png)

## 桌面与 Axum 共享文本历史

22/31 个登记场景通过。参考 server/routes/threads.ts、server/host/message-pages.ts 和 server/thread-history.ts。Windows 上同时启动两个 Rust 可执行文件，指向同一临时 SQLite 库。服务先返回空频道，从私聊 130 条记录中按 around 取回第 30 条。随后在 GPUI 向第二名 Twin 发送消息，模型回答 ACORN，无须重启服务即可从 HTTP 读取相同正文、角色、毫秒时间、父消息和成员 ID。测试另覆盖 247 条消息的默认及最大页长、零页长、无效及跨表游标、显式引用、非法来源。26 项 Rust 测试通过。会话公开标识采用 bot-N、channel-N，消息标识采用 dm-N、room-N。现阶段 activeLeafId 指向线性历史末条，分支另行验收。

## 当前会话查找

23/32 个登记场景通过。对照 ChatFindBar.tsx、chat-find.ts 和 ChatMoreMenu.tsx。Windows 实际窗口在 Writer 的输入框按 Ctrl+F 搜索 haystack，首个结果为第 94 条，Enter 定位第 30 条，Shift+Enter 返回第 94 条，Escape 关闭查找，焦点回到输入框。切换到 Review 后同一查询只有该会话的一条结果。界面突出显示原文匹配范围，后台查询按会话使用 SQLite 索引，最多保留 100 个匹配。首次回放发现输入组件接管 Ctrl+F，调整键绑定后重跑通过。分支面板查找与 IME 候选框实测仍待补齐。[第二条结果](evidence/find-earlier.png) · [回到第一条](evidence/find-back.png) · [当前会话隔离](evidence/find-other.png)

## 开源入口盘点与版别

本轮把 9 个可单独复验的场景纳入分母。开源版别与本机读取边界已通过真实回环 HTTP 测试；其余 8 项仍待实现，累计 24/41。对照开源侧 server/enterprise.ts、server/request-auth.ts 和 server/routes/status.ts，版本响应含字段 edition=oss 与 features=[]，带 Sec-Fetch-Site 的匿名浏览器访问返回 401。现有 GPUI 读取链路不依赖浏览器会话。

[参考入口与验收范围](reference-map.md) 归集 139 个路由目录源文件、487 个按文件去重的静态路径表达式及原生宿主桥契约；这些源文件数、表达式数与已通过场景分别计量。每个运行条件、路由方法和非 HTTP 入口的逐项验收仍在进行。

## 频道内单独暂停正在发言的成员

25/41 个登记场景通过。对照 GroupView.tsx、RoomHoldsBanner.tsx、room-holds.e2e.test.ts。在 Windows 的两人全员频道中延迟 Review 的第一条请求，点击暂停后只有 Writer 完成并写入 PEAR。点恢复，再向 Review 询问错过的水果，真实请求包含补充上下文，Review 回答 PEAR，SQLite 随后清空已补读记录。自动化验证重启保留暂停状态、其他频道隔离、同一消息去重、只保留最近 20 条、退出频道后清理。27 项 Rust 测试通过。聊天文字控制暂停、活动记录及 HTTP 成员控制仍需独立验收。[暂停当前发言者](evidence/hold-working.png) · [其他成员完成](evidence/hold-paused.png) · [恢复后追问](evidence/hold-resumed.png)

## Auto 频道自定义决策模型

26/42 个登记场景通过。对照 server/host/room-routing-input.ts 与 server/decider 的 custom、room-routing 及 openrouter。Windows 使用可控决策响应覆盖 0.95 选中 Writer、0.52 回退 Review、超过 1.5 秒回退以及显式 @Writer 跳过决策。四次成员发言均来自真实 workbuddy/hy4flash-free。另以同一模型直连分类请求，在本机实测记录为 决策超时，耗时 1504 ms。SQLite 保留决策结果、耗时和成功分配的置信度。28 项 Rust 测试通过。其他决策供应商及设置页模型发现待验收。[命中成员](evidence/decision-picked.png) · [回退与点名](evidence/decision-fallback.png) · [真实网关最近状态](evidence/decision-live-status.png)

## 私聊生成期间的待发消息

27/43 个登记场景通过。对照 server/steer-queue.ts、admission.ts、routes/bot-messages.ts 与 docs/specs/steer-vs-queue.md。Windows 实际操作 Review 私聊，在首个请求未结束前按 Enter 加入三条消息，点击取消第三条。SQLite 当时只含初始会话与首个问题。真实 workbuddy/hy4flash-free 先回复 ORCHID，再收到其余两条组成的一份输入，回复 LAUREL。两条原文分别入库。测试覆盖不同会话使用相同队列序号、失败保留草稿、编辑保留已有草稿、归档期间暂停、重新打开、引用及超过一页的 64 条合批。30 项 Rust 测试通过。当前驱动支持轮后派发，CLI 引擎的双击 Enter 实时插话另待验收。[生成中编辑与取消](evidence/dm-queue-waiting.png) · [两轮模型回复](evidence/dm-queue-settled.png)

## Axum 导出与 GPUI 文件导出对照

28/44 个登记场景通过。对照 server/routes/threads.ts 及 transcript-fence-export.e2e.test.ts。Windows 在 GPUI 中从搜索结果定位 Writer 的第 30 条消息，使用原生保存对话框导出 Markdown；两个实际进程读取同一 SQLite 库，HTTP Markdown 和 JSON 与桌面文件均包含从第 1 条到第 130 条的完整正文。HTTP 使用上游的简洁标题与发言格式，桌面保留日期与分隔线。测试覆盖 228 条长会话、未关闭代码块、发言者、父消息和引用、空会话、文件名清理、未知格式及会话不可见。服务在后台逐行生成临时下载文件。31 项 Rust 测试通过。当前导出覆盖文本消息；工具活动、卡片及非当前分支仍有单独的移植任务。[保存后阅读位置](evidence/export-http-restored.png)

## 会话详情面板与窄窗导航

29/45 个登记场景通过。对照 ChatHeadPill、RoomHeader、bot-panel/PanelShell 及 side-panel 的宽窄布局。宽窗默认展示侧栏和聊天，点击会话名称打开 320 逻辑像素侧面板。Windows 上先定位 Writer 第 30 条，打开详情，按 Escape 后按 Enter，通过图像比较验证焦点回到标题并重新打开相同资料。收窄至实际客户区 828 × 744 像素后，详情独占窗口；返回后第 30 条消息及后续可见正文与打开前一致，可切换到会话列表。原生头像使用名称缩写。参考许可将原吉祥物列为商标，NexMind 使用自己的视觉标识。知识库、电脑及更多详情页待完成。[定位](evidence/panel-located.png) · [键盘重开详情](evidence/panel-keyboard-open.png) · [窄窗详情](evidence/panel-narrow-details.png) · [返回原位](evidence/panel-narrow-back.png) · [窄窗侧栏](evidence/panel-narrow-sidebar.png)

## Daylight、Midnight 与系统外观

30/46 个登记场景通过。对照 src/lib/skins.ts 和 src/styles.css，GPUI 的背景、侧栏、边界、文字、用户气泡、选中态及菜单采用两套参考色值。在 Windows 工作区菜单切换 Midnight，完全退出并重开，自动恢复。截图实际取样得到 Midnight 聊天区 #121212、侧栏 #0e0e0e；Daylight 分别为 #fcfcfc 和 #f5f5f5。两种外观均完成窄窗详情和键盘返回测试。系统选项恢复为读取桌面外观，并订阅后续系统外观事件，尚未在真实系统外观切换时回放。其他 11 套皮肤、动画与完整无障碍验收继续保留任务。[浅色](evidence/skin-light.png) · [重开后深色](evidence/skin-restored.png) · [深色窄窗](evidence/skin-dark-narrow.png)

## 原生单行发送区

31/47 个登记场景通过。对照参考 Composer、ComposerSendButton 和 composer-light-teal-after.png。文本区与发送控件在同一圆角输入栏，按参考默认阅读宽度将消息和输入区居中。空草稿隐藏发送箭头，输入后显示；生成时可停止，有后续草稿时可点击加入队列。GPUI Component 官方图标资产随桌面构建提供。Windows 回放使用鼠标点击原生发送箭头，然后在等待时分别点击入队、按 Enter 追加，workbuddy/hy4flash-free 返回 ORCHID 和 LAUREL，原文和两次回复从 SQLite 校验。附件、语音及命令功能仍须实现。[输入后](evidence/composer-text.png) · [忙碌时](evidence/composer-busy-draft.png) · [两轮结束](evidence/composer-settled.png)

## 在私聊队列菜单中停止并重新发送

32/48 个登记场景通过。对照 shared/follow-up.ts、server/admission.ts 和 ComposerSendButton。Windows 收到可控上游的部分文本后，先将 CLEMATIS 入队，再在第二条草稿的菜单选“停止当前回复并发送”。先将新草稿提交到 SQLite，随后取消旧流，保留部分回复。两条待发按原顺序共同传给真实 workbuddy/hy4flash-free，回答 CLEMATIS。旧流随后给出的尾部没有进入历史。32 项 Rust 测试通过。[发送方式](evidence/restart-menu.png) · [中断后重发](evidence/restart-settled.png)

## Axum 与桌面共用正文查找

33/49 个登记场景通过。对照 message-search-query.ts、message-search-unicode.test.ts 和 routes/threads.ts。Windows 两个原生进程同时访问数据库；侧栏输入“讨论 école”定位 Writer 的第 30 条消息，HTTP 跨会话检索返回同一正文及 dm-31，截取 UTF-16 偏移 19、长度 8 得到“讨论 ÉCOLE”。限定 Review 后不返回 Writer 的消息。测试覆盖土耳其语小写展开、表情符号、百分号和下划线、空格折叠、结果上限、角色与成员归属、归档后过滤和非法会话。33 项 Rust 测试通过。当前已存历史为线性文本；活动项与分支搜索尚待接入。[桌面命中](evidence/http-search-results.png) · [跳转原文](evidence/http-search-located.png)

## 固定历史消息

34/50 个登记场景通过。对照 PinnedMessagesMenu、ChatView 和 RoomHeader。Windows 在 130 条消息中固定第 30 条，回到尾页、重启并重选会话，通过标题栏菜单再次定位原文，最后取消固定。SQLite 用例同时覆盖频道、替换固定项和过期的取消操作。[固定菜单](evidence/pin-context.png) · [重开后](evidence/pin-menu.png) · [定位原文](evidence/pin-jumped.png) · [取消后](evidence/pin-removed.png)

## Windows 服务压力与恢复抽测

在预置 2,400 条消息的临时工作区持续运行调试版 Axum 服务 300 秒，期间完成 1,337 轮并发分页、查找、健康检查及写入，完整导出 67 次。强制结束测试进程并重启后，最新消息和队列均恢复，待发内容只派发一次。第 28–299 秒的 55 个样本中，工作集 13.37–14.35 MiB，私有字节 2.51–3.67 MiB，句柄 137–141 个。资源数据仅覆盖服务进程和本次负载；跨平台及长期稳定性验收仍待完成。[进程采样](evidence/service-soak-windows.csv)

## 私聊编辑与版本切换

35/51 个登记场景通过。对照 bot-messages 编辑路由、branching.test.ts、VersionSwitch 和 threads 导出路由。Windows 将已有回复 AZALEA 的用户消息编辑重发，workbuddy/hy4flash-free 回答 VIOLET；用版本箭头回到 1/2，重启后仍显示 AZALEA。生成期间禁用编辑和切换。35 项 Rust 回归测试通过，覆盖旧库迁移、跨机器人拒绝、消息引用、冻结导出路径、异步回复归属与非活动版本搜索标志。桌面编辑目前使用原生对话框；HTTP 编辑重发、带请求标识的幂等写入、跨进程运行互斥待验。[编辑](evidence/branch-edit.png) · [第二版](evidence/branch-new.png) · [重开第一版](evidence/branch-reopened.png)

## Linux 原生构建与输入

Ubuntu 24.04 x86_64、Rust 1.100，锁文件构建通过。GPUI 的归档依赖使用 xattr 的不跟随符号链接写入操作，由兼容包转发至 xattr 1.x。系统提供 libxcb、libxkbcommon 及其 X11 开发库。WSLg 的 xdg_wm_base v1 低于当前 GPUI 所需的 v2，启动前探测后自动使用 X11，在默认环境中成功创建具名窗口，直接读取窗口像素核验 640×480 窄窗。另在 1280×800 的隔离 X11 显示中对真实 GPUI 窗口注入鼠标和按键，输入 navy 并按 Enter，SQLite 恢复出对应用户消息。Linux 的 35 项常规测试通过。仍需独立 Wayland、macOS 与长时运行验收。[WSLg 窄窗](evidence/linux-wslg-window.png) · [Linux 宽窗输入](evidence/linux-x11-composer.png)

## 原生格式化回复

36/52 个登记场景通过。对照 ChatMarkdown、CodeBlock 和 RawMarkdownToggle。Windows 实际窗口显示了加粗列表、二列表格和 Rust 代码块；点击复制图标后，剪贴板精确包含代码正文。右键切换 Markdown 源文，围栏和表格分隔符可见。当前采用 GPUI Component 文本组件；原文切换位于右键菜单。消息中的原始 HTML、图片及非网页目标在交给格式化组件前处理，代码围栏内的文字完整保留。流式预览在生成结束前以纯文本展示，数学排版、图表及附件预览待移植。[格式化回复](evidence/markdown-rendered.png) · [原文](evidence/markdown-raw.png)

## 工作区模型连接和系统凭据

37/52 个登记场景通过，覆盖 connections 的“保存凭据并重新读取配置”。对照原项目 EngineSetup、EngineLibrary、模型目录和凭据状态展示。在 Windows 原生对话框填入新的回环端点及一次性测试密钥，模型目录立即收到通过认证的请求。重启后从 Windows 凭据库恢复认证，再次发现模型。通过该端点转发到 workbuddy/hy4flash-free，实际私聊回复 DAHLIA。清空地址后恢复启动配置。测试使用独立临时目录；检查 SQLite 主文件及旁文件均未保存测试密钥。37 项 Rust 回归测试通过。当前只验收 Windows 的系统凭据、回环 HTTP 和 Chat Completions；HTTPS 实际握手、Linux/macOS 凭据服务及其余提供商另行验收。[密钥遮盖](evidence/connection-masked.png) · [实际回复](evidence/connection-replied.png) · [重开后的连接](evidence/connection-restored.png)

## 跨进程等候生成回合

38/52 个登记场景通过。对照 routes/jobs.ts 和 job-view.ts。Windows 的 Axum 客户端以原版本开始长轮询，GPUI 发送后看到 running，点击停止后看到 cancelled/stopped 及完整的可见部分；下一回合由 workbuddy/hy4flash-free 回答 MARIGOLD，回合完成和消息在同一事务入库。第三回合强制结束测试桌面进程，已挂起的请求检测到运行锁释放并报告 failed/interrupted。38 项 Rust 测试通过，覆盖等待超时、断开清理、无效参数、完成结果截断与 full、同一会话竞争运行锁。当前节点为本机模型回合；跨机器人交接树、审批等待和路由决策阶段仍待对照。[运行中](evidence/job-running.png) · [已完成](evidence/job-completed.png) · [接口响应](evidence/jobs-evidence.json)

## 稳定的机器人局部排序

39/53 个登记场景通过。对照 shared/bot-order、routes/bot-order 及桌面侧栏的拖放交互。Windows 启动两个原生窗口和一个 Axum 服务。PUT /api/bots/order 仅重排给定的三个机器人，保留另外两个的位置；再从第二窗口把 Iris 拖到 Aster 前面，第一窗口保留 Review 选中态并显示相同顺序。重复标识返回 400。SQLite 用例验证归档项在恢复时仍占原位、置顶显示独立、下一次新建排在末尾。窗口使用目录事件和 SQLite data_version 刷新侧栏，空闲时无需轮询。39 项 Rust 测试通过。[API 重排](evidence/order-http.png) · [拖放后](evidence/order-drag.png) · [另一窗口](evidence/order-other-window.png)

## 同一机器人下的多个会话

Windows 实窗从旧格式主会话 Review（AZALEA）新建 Botany，沿用机器人的 workbuddy/hy4flash-free，独立得到 PRIMROSE。输入未发送草稿后切回 Review，只显示 AZALEA。将 Botany 改名 Herbarium，重新启动后仍打开 Herbarium，保留 PRIMROSE 和原草稿。见 evidence/tasks-standing-windows.png、tasks-two-windows.png、tasks-reopen-windows.png。SQLite 检查确认只有原有的两个机器人，新会话的消息归属 Review。35 项库测试和 5 项服务测试通过，覆盖按会话隔离的模型覆盖项、并行运行、引用、队列、固定、正文搜索及导出。对照 src/components 下的 TaskPicker 与 server/routes/tasks.ts，本轮涵盖文本会话生命周期；文件夹、收藏、延后和独立分叉仍待验收。

## 会话 API 与独立副本

Windows 36 项库测试、6 项服务测试全部通过。真实回环 Axum 验证 205 条原始历史的完整、两条和仅设置响应，跨机器人请求拒绝。API 与参考 server/routes/tasks.ts 对齐文本会话的创建、标题、选择与来源；审批、工作目录及其他高级设置尚未纳入通过范围。

实窗右键从主会话首条 AZALEA 提问创建独立副本，副本中没有之后的 AZALEA 回复。向副本发送消息得到 workbuddy/hy4flash-free 的 AMARYLLIS，关闭重开仍在副本，源会话的两条消息保持原样。截图见 evidence/fork-at-prompt-windows.png 和 evidence/fork-reopened-windows.png。对照 server/store-forks.ts 与 message-db.ts，复制时保留公开消息标识及引用；SQLite 使用独立本地行处理后续编辑。自动测试覆盖嵌套副本、指定非当前叶、截断、忙碌拒绝、模型覆盖项、导出与查找。

同一机器人多会话阶段的 Linux 回归另已通过 35 项库测试、5 项服务测试和 X11 键鼠回放。

## 机器人任务文件夹

Windows 38 项库测试、6 项服务测试通过。两个本机进程共享工作区，Axum 建立 Email、Research 和另一机器人独有的 Private。桌面展开 Review，在文件夹菜单将 Research 改名 Reading、移到顶部，并把 Triage Gmail 从 Email 移入。重开后在 Reading 继续读取 workbuddy/hy4flash-free 的 FREESIA 回复。经 HTTP 删除 Reading 后，打开的会话及消息保留。验证跨机器人移动、非法表情及重复排序时原状态未改。截图见 evidence/folder-move-windows.png、folder-reopened-windows.png 和 folder-removed-windows.png。

视觉基准为 reference/docs/verification/images/thread-folder-polish/after.png 及 optional-threads/threads-shown.jpg。原生侧栏已实现机器人、可折叠文件夹、会话三层结构、数量和选中态。当前文件夹设置允许输入单个表情，参考项目的表情网格选择器仍待移植。

## 文件夹图标

对照 reference/docs/verification/images/thread-folder-polish/emoji-picker.png 以及 BotProjects.tsx 的 12 个预设。实窗新建 Design，展开图标面板，以向下、向右、Enter 选中 🌱，Escape 仅收起图标面板，保存后由另一进程读取到 Design 与 🌱。支持系统输入法粘贴及默认线框文件夹。见 evidence/palette-picked-windows.png 和 palette-collapsed-windows.png。

## 会话置顶、归档及延后

实窗通过文件夹名 Email 筛到两个会话，用向下和 Enter 进入 Archive mail。通过行菜单归档后，侧栏移除它，选择器仍能定位并恢复它。单独向 Axum 写入 3.9 秒延后期限，观察侧栏先隐藏再自动恢复，全程没有额外写请求。另一次将会话延后至有新动态，恢复并收到 workbuddy/hy4flash-free 的 ZINNIA；重启和读库确认零值延后已清除。见 evidence/picker-filter-windows.png、state-archived-open-windows.png、snooze-before-windows.png、snooze-after-windows.png、state-awake-windows.png。Windows 39 项库测试及 6 项服务测试通过。Linux 此前的文件夹与图标阶段 38 项库测试及 6 项服务测试、X11 图形发送回放通过。

参考 TaskPicker、SidebarThreadRow 和 phone-protocol 的 orderedThreadList。独立核对了归档时间等于零的语义、置顶优先、按本地时间设定 18 点或明晨，以及到期后的显示。频道任务的完成标记 closedBy 属于后续任务。

## 私聊会话删除

对照 server/routes/tasks.ts 和 bulk-delete.ts。在 Windows 两个原生窗口中打开 Triage Gmail，取消一次再确认删除，两个窗口均切回 Archive mail。通过真实 Axum 批量删除剩余两项，重复标识只处理一次，自动新建 task-3；三个旧会话读取均返回 404，SQLite 外键检查为空。见 evidence/delete-confirm-windows.png、delete-sibling-windows.png 和 delete-last-windows.png。事务测试另验证运行中拒绝删除、仅关闭范围、选择恢复、分叉和删除前的导出快照。Windows 与 Ubuntu 24.04 各通过 40 项库测试及 6 项服务测试，Linux X11 键鼠发送与入库通过。

删除功能完成后的 300 秒服务压力测试完成 1330 轮并发历史、搜索和健康检查以及 67 次全量导出。重启服务后，持久化待发项仅派发一次。

## 同一频道的独立讨论与完成标记

Windows 实窗在 Work 中选择 Spring review，点名 Writer 询问频道口令，workbuddy/hy4flash-free 根据频道指令仅回复 ORCHID。主讨论仍为空。右键标记完成，重启后侧栏仍显示完成勾和原文，重新打开后完成者和完成时间一起清除。真实 Axum 验证重复关闭保留时间、跨频道失败以及拒绝伪造完成者；标题栏加号和输入栏获得焦点时的 Ctrl+T 分别新建独立讨论。截图见 evidence/room-close-menu-windows.png、room-closed-reopened-windows.png、room-shortcut-windows.png。

对照参考的 SidebarGroupThreadList、RoomHeader、routes/channels.ts 与 ui-group-header/after-header-crop-w840.png。侧栏保留已完成讨论，标题栏可切换。参考图中的横向响应者工具栏、频道信息流和并排详情尚有差异。Windows 与 Ubuntu 24.04 各通过 41 项库测试及 7 项服务测试，Linux 原生 X11 键鼠发送、重读 SQLite 通过。203 条频道历史的完整读取、尾页和仅设置三种响应另有服务回归测试。

## 频道讨论信息流

对照 RoomFeedView、RoomFeedRow、use-room-threads 与 start-thread。独立工作区包含一个首帖、12 项连续完成的讨论和一项归档的预算讨论。真实窗口将 12 项折叠成一行，点击展开最近十项，开启归档筛选后出现 Budget item。草稿 Draft for feed 在重启后恢复。信息流中输入 @Writer 问频道口令，在旁边新开的讨论得到 workbuddy/hy4flash-free 的 ORCHID。SQLite 验证频道默认讨论仍为 channel-1，独立草稿已清空。服务摘要返回一条回复，最近参与者为 Writer。截图见 evidence/feed-base-windows.png、feed-unfold-windows.png、feed-archived-windows.png、feed-reopen-draft-windows.png、feed-split-windows.png。

Windows 和 Ubuntu 24.04 均通过 42 项库测试、7 项服务测试，Linux X11 实窗发送回放通过。单元回归核查首帖 400 个 UTF-16 码元、空讨论、零时间戳归档、回复人数去重和最近五位上限、创建失败回滚。信息流中的附件、问答和待读标记依赖相关模块，尚待验收。

## 频道讨论的独立副本与清理

Windows 实窗在 Product review 的第二条消息 First comments 上右键建立独立讨论。副本保留 Writer 和 room-2，第三条 Private continuation 仅在原讨论中。之后经本机服务清理关闭的主讨论，跳过置顶来源和未知标识；尝试删除所有剩余讨论返回 400，原数据可读。侧栏确认删除来源后只保留副本，仍显示两条原消息、来源标识及 Writer。见 evidence/room-fork-source-windows.png、room-fork-copy-windows.png、room-surviving-copy-windows.png 和 room-surviving-transcript-windows.png。对照 routes/channels.ts、store-forks.ts、bulk-delete.ts。Windows 和 Ubuntu 各通过 44 项库测试及 7 项服务测试，覆盖嵌套副本导出、忙碌拒绝、关闭范围、删除快照和外键完整性。两个 GPUI 进程同时停留在来源讨论，从第二个窗口确认删除后，两个窗口均回到信息流，只剩完整副本。见 evidence/room-delete-window-a-windows.png 和 room-delete-window-b-windows.png。

## 多桌面进程的私聊回复

两个原生窗口共用 SQLite，使用 workbuddy/hy4flash-free 经本机测试代理人为延后第一次响应。两次用户发送分别得到 LAVENDER 和 CROCUS，两个窗口都显示完整的四条新增消息，代理恰好收到两个请求。强制退出占用第一回合的测试进程后，第二个窗口自动接手，第一回合持久化为 failed/interrupted，第二回合正常完成；队列为空、外键检查通过。见 evidence/dual-wait-windows.png、dual-finished-a-windows.png、dual-finished-b-windows.png、dual-recovered-windows.png。对照参考的任务发送、send-idempotency 和排队体验。Windows 与 Ubuntu 各通过 45 项库测试、7 项服务测试，Linux X11 实窗发送通过。

## 频道讨论的独立已读游标

桌面在同一频道同时显示 Release checklist 和已经完成的 Budget forecast 两个未读讨论。浏览信息流后两者仍为未读，打开 Budget forecast 只清该项，回到列表后恢复完成项折叠，重启仍保留另一项的标记。批量清除接受重复及无效标识，实际只清一项；SQLite 的公开游标分别为 room-1、room-2。宽屏并排显示原文，中等宽度进入讨论后提供返回列表的入口。截图见 evidence/reads-feed-windows.png、reads-selected-windows.png、reads-fold-windows.png、reads-clear-windows.png、reads-medium-discussion-windows.png。对照 server/routes/channels.ts、group-task-state.ts、RoomFeedView。Windows 和 Ubuntu 各通过 46 项库测试、7 项服务测试，Linux X11 键鼠回放通过。通知的已读联动留在收件箱场景。

## 长频道信息流

21 个有正文的讨论在原生窗口中虚拟滚动。底部显示上方未读入口，点击后第一项 Budget opening 仍为未读，停留在信息流。卡片右键重命名为 Planning 并置顶；之后添加位于另一端的未读标记，再向下跳转到 Sprint notes 19。底层回复窗口没有被打开。真实测试发现悬浮按钮起初会穿透到下一层卡片，已阻止穿透并重新回放。参考 RoomFeedRow、unread-offscreen，双向都有未读时当前按相隔行数选较近的一边，上游按像素距离。见 evidence/jump-at-bottom-windows.png、jump-reveal-windows.png、jump-menu-windows.png、jump-other-end-windows.png、jump-down-windows.png。Windows/Ubuntu 的 46 项库、7 项服务和 1 项桌面逻辑测试通过。

## 回复等待时间与超时恢复

Windows 实窗将工作区默认值改为 8 分钟，在讨论中依次选择 30 分钟、输入 1 分钟，重启后验证并还原默认。真实 workbuddy/hy4flash-free 对话经过本机延迟代理，先转发可见正文，之后只转发心跳。约 62 秒后客户端关闭上游连接，保留已收到的正文，SQLite 记录 timed_out。重启后仍可在原讨论重试，模型重新读取中断前的问题并回复 ORCHID。显示和存储的正文排除了网关偶尔在流首携带的内部标记段。对照 RoomTurnDeadline、ConversationTurnLimit 和 RoomTurnTimeoutSettings。休眠折算及有效进度延期另有时钟测试。实窗发现 Windows 调试版在频道详情与信息流并排时主线程栈不足；将详情拆成独立渲染组件后，重复打开、修改和还原均通过。见 evidence/limit-presets-windows.png、limit-custom-restored-windows.png、limit-restarted-windows.png、limit-recovered-windows.png。工具执行及等待人的计时规则须随对应运行模块验收。

## 私聊提问卡

在三个独立工作区，workbuddy/hy4flash-free 都生成 Which quarter? 并提供建议 Q4。分别在重启后点击 Q4、从填写回答对话框发送 Q2、在输入栏直接发送 Q3。每次均恰好两次模型生成，每个答案仅写入一条用户消息，后续真实模型确认了所选季度。重复向 Axum 提交相同答案没有再次入队，从另一个机器人提交返回 404。数据库测试还覆盖带前文的问题、多语言否定占位、取消待发、分支/副本归属和公开 options 消息。参考 runtime-coordinator、host/ask-cards 和 bot-messages 的 respond 路由。见 evidence/question-restored-windows.png、question-answered-windows.png、question-custom-windows.png、question-typed-windows.png。Windows/Ubuntu 均通过 50 项库、8 项服务和 1 项桌面测试，Linux X11 原生输入回放通过。结构化工具多选、频道及收件箱副本仍待验收。

## 关闭已答问题卡

两个 Windows GPUI 进程打开同一组真实季度问答，从第二个窗口关闭已答卡片，两边均显示“已回答 · 已关闭”。服务仍返回原答案 Q4；在未答或已关闭状态提交关闭返回 409，其他会话返回 404。关闭前后总计两次模型生成。对照 card-dismissal.ts 和 card-answer.ts，服务接受 dismiss 标志及兼容消息两种形式。截图见 evidence/question-before-close-windows.png、question-closed-a-windows.png、question-closed-b-windows.png。Windows、Ubuntu 各通过 50 项库测试、8 项服务测试、1 项桌面逻辑测试。

## 频道中的提问卡

Writer 在 Work 频道中的独立讨论提出 Which day? 并给出 Friday。手动完成讨论后，信息流仍显示“待你回答”，重启后卡片保持可答。第二个 GPUI 进程点击 Friday，两个窗口均显示相同的已答卡与真实模型确认；SQLite 仅有一条引用原问题的用户回答、两次 Writer 运行。新回答重开讨论。从其他讨论回答返回 404，重复提交同一回答不再入队。成员暂停、移除与副本归属另外通过存储测试。对照 room-thread-close、RoomFeedView 和 bot-messages/respond。截图见 evidence/room-question-wait-windows.png、room-question-restored-windows.png、room-answer-a-windows.png、room-answer-b-windows.png。Windows 和 Ubuntu 各通过 51 项库、8 项服务、1 项桌面逻辑测试，Ubuntu X11 实窗回放通过。

## 本地服务发送私聊

关闭桌面，两次并发 POST 同一 sendId，workbuddy/hy4flash-free 只运行一次并回复 CEDAR。重启服务，相同载荷返回原始消息，改动正文返回 409，另一机器人提交该会话返回 404。重新打开桌面能同时看到原先的 AZALEA 和服务生成的 CEDAR。见 evidence/headless-restored-windows.png。进程级回归测试还覆盖在另一进程持锁时排队和取消、跨会话取消拒绝、关闭服务后重新领取、对引用原文的访问。对照 bot-messages 的普通文本发送、待发取消和 send-idempotency。首次接受异步发送返回 202 与可查询的队列编号；即时转向、guarded 发送及实时输出跨窗口同步仍待各自验收。

## 桌面关闭后答复问题

两个独立工作区从桌面生成真实提问，关闭桌面后分别向机器人和讨论的 respond 路由并发提交两次。私聊只续跑一次并确认 Q4；频道暂停 Writer 期间只记录待发答案，重启服务后解除暂停，由 Writer 确认 Friday。两次确认均来自 workbuddy/hy4flash-free，重开窗口看到原问题、引用和已答状态。截图见 evidence/headless-dm-card-windows.png 和 evidence/headless-room-card-windows.png。服务只自动领取经服务提交的答案，桌面和服务通过相同运行锁与事务竞争。同一讨论有更早的普通频道待发文字时，沿用原频道的先进先出顺序；该批普通频道文字的服务侧运行待验收。

发送模块完成后，Windows 单独运行 180 秒稳定性用例，完成 808 轮并发历史、搜索和健康读取，41 次完整导出，重启后待发消息只派发一次。Ubuntu 通过进程级发送回归与 X11 输入回放。

## 跨进程停止文本生成

Windows 从本地服务停止 GPUI 正在生成的回复，然后在另一个工作区反向操作，重开 GPUI 并点击绿色停止按钮结束服务中的生成。两种方向都经过真实 workbuddy/hy4flash-free 推理；延迟代理收到断开，两个数据库均保留停止前收到的正文和 cancelled/stopped 结果。全部或指定机器人的批量操作支持去重，包含未知标识时整批拒绝，旧运行编号不能取消下一次生成。参考 server/routes/bot-holds.ts 的 turns/stop，尚未实现的例程、转派与部门暂停另行验收。截图见 evidence/before-external-stop-windows.png、stop-from-service-windows.png、stop-from-desktop-windows.png。Windows 通过 52 项库、8 项服务、1 项桌面逻辑与 1 项进程集成测试。

## 跨窗口实时正文

真实模型输出 GREEN FOREST；测试代理将返回的正文分两段放行。服务单独生成后才打开桌面，先看到 GREEN，切换到 Writer 时该预览消失，在另一半返回后切回 Review 能看到 GREEN FOREST。两个 GPUI 进程也完成同样回放。结束后 SQLite 只留下一个正式答复，临时增量记录清空。增量以运行编号隔离，一般按 450 毫秒合并写入，首段和达到 32 KiB 的批次提前发布；查看窗口按游标追加。对应参考聊天中的进行中答复与最终消息，当前预览仍放在输入区上方。图见 evidence/live-first-windows.png、live-away-windows.png、live-return-windows.png、live-second-update-windows.png、live-finished-windows.png。

## 指定主会话

在 Windows 会话树右键将 Forecast 设为 Review 的主会话，阅读位置仍为原对话；第二个进程打开相同菜单，可见“当前主会话”已禁用。服务拒绝其他机器人的会话和已归档项。归档 Forecast 后由最早仍开放的会话接替；恢复 Forecast 没有改变接替结果。再次指定、删除和清除选择亦经真实 HTTP 验证。原版对应 SidebarThreadRow、SidebarBotMenu 和 bot-patch.mainThreadChoice。截图见 evidence/main-choose-windows.png、main-choice-saved-windows.png。设置与 API 用例和完整 Windows 回归通过；自动化例程选择报告会话的行为仍在例程模块范围内。

## 私聊中的停止行和重试

对照上游 docs/pr-screenshots/quiet-chat-rescue/3-you-stopped-this.png、CancelledTurnRow 和 ChatView.regenerate。Windows 中停止真实模型的输出 GRE，重启可见“已由你停止。”和行内重试。第二个窗口点击重试，模型收到的用户文本与第一次完全一致，输出 GREEN FOREST。SQLite 保留旧分支，当前分支只有一条用户请求。过期重试和无输出中断另有测试。截图见 evidence/cancelled-try-windows.png、cancelled-retried-windows.png、cancelled-other-windows.png。上游示例为英语暗色主题，验收使用中文浅色主题。

## 本机收件箱的问题

Review 私聊询问季度，Writer 在 Work 讨论中询问日期。原生收件箱并列显示两个来源；点击全部已读后仍显示 2 个待处理问题，直接标记问题完成返回 409。从收件箱定位到原季度问题后，再回收件箱点击 Friday 和 Q4，两个作者各自在原会话确认对应答案，计数变为 0。四次生成均使用 workbuddy/hy4flash-free。SQLite 回归覆盖开关阅读标志、排除副本、原对话出现后续人类发言、频道中无关的消息与退出重开。对照 place-inbox、person-wait、InboxPanel 以及本地回归 place-inbox.e2e.test.ts。右侧面板截图见 evidence/inbox-pending-windows.png、inbox-read-windows.png、inbox-origin-windows.png 和 inbox-empty-windows.png。当前实测来源为文本提问，普通消息、通知、例程结果和团队副本另行验收。

## 模型向本机用户投递普通消息

真实 workbuddy/hy4flash-free 在服务进程中调用 message_person，Review 私聊的收件箱行和消息页均指向 dm-4，最终回复 POSTED 保留在同一分支。原生窗口回复 MAPLE 后，引用 dm-4，两个回合均成功，收件箱计数归零。在双成员频道，Writer 发出 CEDAR；从收件箱回复后，只有 Writer 运行，正文为 Confirmed: MAPLE，引用指向 room-2。SQLite 测试另验证停止后的工具调用、重复编号、十条限流、已读与完成的区别、无关频道发言。残缺的 SSE 工具指令不会投递。对照 agents-person-tools.ts、place-inbox.ts 以及上游 place-inbox.e2e.test.ts；早期原生回复弹窗与原版面板内的阅读页有差异，列入 5.48。截图见 evidence/news-before-windows.png、news-reply-windows.png、news-room-windows.png 和 news-room-done-windows.png。

## 收件箱的原生阅读页

Windows 用同一工作区打开 Review 私聊和 Writer 频道投递的两条消息。打开第一条，向后切换，再回到 Writer，服务读取到两个持久化的已读标记。直接在右栏输入 ELM，Writer 收到带 room-2 引用的回复并确认 ELM；阅读页自动前进到尚待处理的 Review。重开后实测 Escape 返回列表、再次 Escape 关闭右栏。证据见 evidence/reader-list-windows.png、reader-current-windows.png、reader-reply-windows.png、reader-advance-windows.png、reader-back-verified-windows.png 和 reader-closed-verified-windows.png。对照上游 InboxPanel、InboxReading、InboxAnswer 及 docs/verification/evidence/followups/handoff-inbox-light.png。已补齐面板内阅读和回复，原版收件箱中的活跃会话汇总和筛选仍有差异。

## 同一机器人不同私聊的独立笔记

Windows 使用服务向 Client 会话写入 JUNIPER，同时打开主会话的 GPUI 笔记编辑器。服务先写入 VIOLET，桌面尝试保存旧草稿时显示冲突提示，保留草稿，原笔记未被覆盖。点击重新载入后改为 WILLOW。向两个会话发送完全相同的提问，workbuddy/hy4flash-free 分别返回 JUNIPER、WILLOW。将 Client 设为主会话后，两处 scoped 标志互换；删除 Client 笔记后 exists 为 false。跨机器人读、旧哈希、非法请求与内容上限均有验证。对照上游 bot-memory、thread-notes、MemoryPage.dom.test 对独立编辑区的行为。当前 GPUI 的入口位于资料侧栏，用显式保存对话框完成编辑；原版包含同页的机器人通用记忆和自动保存。截图见 evidence/notes-panel-windows.png、notes-conflict-windows.png、notes-reloaded-windows.png 和 notes-confirmed-windows.png。

## 机器人通用记忆与 Markdown 文件

Review 的右侧记忆页展示 MEMORY.md、Client.md 主题和日期日志，切换主题可见原文。原生编辑将 SAGE 改成 BASIL；未点击保存，读取磁盘与本机接口均已变更。使用 workbuddy/hy4flash-free 向同一机器人的两个会话、另一名机器人分别发送同一个问题，答复依次是 BASIL、BASIL、NONE。过期哈希返回 409，独立私聊笔记路径不能通过通用文件接口访问。对照 memory-store、bot-memory、MemoryPage.dom.test 和侧栏布局参考图 docs/verification/images/memory-layer/2-memory-upkeep.png。截图见 evidence/memory-page-windows.png、memory-topic-windows.png 和 memory-basil-windows.png。参考图中的记忆整理、容量提示及文件夹外部打开交互需分别验收。

## 修改记录、来源与撤回

真实 Windows 工作区从本机编辑器修改 Client.md，下一次查看历史出现 person/disk。验收脚本又在 Catalog 的真实模型回合中修改同一文件，以复核原版按回合边界归属磁盘变化的规则。记录显示 bot/turn、Catalog、修改前后的差异和时间。通过 GPUI 撤回后，文件内容恢复为 Friday became Monday.，最新记录来源为 revert。私聊笔记不出现在共享历史。SQLite 回归另模拟两种中断：文件尚未替换时丢弃未完成记录，文件已替换时按实际哈希恢复记录。Linux 额外通过符号链接目录和文件边界测试。截图见 evidence/journal-turn-windows.png、journal-reverted-windows.png。此处的回合归属来自文件变化的时间范围；写入动作本身由验收脚本执行。

## 记忆容量及外部编辑器入口

索引保存 205 行、1,531 字节，服务和 GPUI 均显示加载前 200 行、1,491 字节。点击打开文件夹后，通过 Windows Shell 核对资源管理器的实际位置与服务返回值均为当前测试机器人目录，其路径含中文和空格。Linux 调用真实 Axum 进程，隔离的 xdg-open 接收器验证了目录参数、带中文及井号的百分号编码 Obsidian URI，以及打开失败的 500 响应和原目录。Obsidian 部分验证到操作系统分派边界，未将测试目录注册为用户的 Obsidian 库。与上游 openMemoryLocation 及 memoryCapacity 核对；截图见 evidence/memory-capacity-windows.png。

## 模型按会话范围写入记忆

在 Windows 的 Client agreement 会话，workbuddy/hy4flash-free 调用 memory_update 保存 CEDAR，只写入会话笔记。回复下方出现一次“已保存到此会话”。随后在同一会话显式指定 everywhere 保存 OOLONG，修改历史记录了实际机器人、工具和会话。回到主会话提问，真实回复为 OOLONG。两个回复中只有私聊写入显示保存提示。截图见 evidence/memory-update-windows.png。与 server/thread-memory.e2e.test.ts 对照了消息顺序、主会话与其他私聊的作用域。回归用例覆盖同一调用号重放、重叠的中文匹配、替换、过期、保留历史的更新、移除及停止后拒绝写入。

## 通用记忆归档和检索

在 Windows 用普通编辑请求准备 200 行索引，然后由真实模型追加一条新事实。含过敏信息的一行和新事实仍在 MEMORY.md；旧的 ROOKERY 条目连同迁移日期进入 memory/archive.md，在 GPUI 的主题列表中可直接打开。另一个私聊使用 session_search 搜索 ROOKERY，workbuddy/hy4flash-free 返回了仅保存在归档中的 LINDEN。截图见 evidence/memory-archive-windows.png。归档优先级、按 UTF-8 字节和行数触发、缩进续行及受保护内容对照了 server/workspace.ts 与 memory-entries.ts。模型工具目前支持 memory 搜索范围。

模拟在归档落盘后、索引替换前退出，重开恢复索引和调用收据；若期间有外部编辑，则保留编辑结果。数据库回归覆盖中文检索、其他机器人的隔离以及查询普通主题时排除过期、划线内容。Windows 回归为 71 个库测试、8 个服务测试、1 个桌面测试和 2 个集成测试。Ubuntu 24.04 对应为 72、8、1、2，X11 实际窗口输入 navy 后通过 SQLite 复核。长时测试独立运行。

## 个人资料和机器人学到的偏好

在 Client agreement 私聊，Review 通过真实模型把偏好 VELLUM 保存到 About me，并记录原文、时间和来源机器人。另一个机器人 Writer 在自己的主会话读到 VELLUM。Windows 的工作区菜单可以打开“关于我”，查看手写资料、带来源的偏好及移除按钮。点击移除后手写行保留，重新请求相同偏好没有添加记录；服务重复移除返回 404。在原生编辑器输入 FONT 后，服务独立读取确认自动保存。对照 AboutMeSettings、profile-learned、routes/bot-memory 和参考图 docs/verification/images/memory-layer/5-about-me-learned.png。当前工作区菜单直接打开一个原生对话框，原版置于通用设置页内。截图见 evidence/profile-learned-windows.png、profile-removed-windows.png 和 profile-edited-windows.png。

## 忘记指定事项

对照 memory-forget、thread-notes 及 profile-learned。实际模型按 scope=thread 忘记 SCARLET，随后分别读取通用索引、主题、归档、当前私聊笔记及 About me 验证清理。与指令无关的蓝色文件和纸张偏好保留；另一个机器人实际回复 BLUE。日期日志按原版语义保留。截图见 evidence/forgotten-index-windows.png 和 evidence/forget-log-windows.png。另一次模型调用移除了三处共享记录与个人资料并保留当前私聊，说明验收需要核实具体作用域，不能仅看模型确认。SQLite 用例覆盖旧文本位于缩进续行、来源名称和标题、词边界、其他私聊和其他机器人隔离，以及再次明确保存事实后清除对应遗忘标记。此操作作用于记忆层，聊天记录和历史导出按各自的生命周期处理。

## 机器人记忆开关

Review 已保存测试织物 TAFFETA。另一个进程通过 PATCH 关闭记忆，打开中的 GPUI 记忆页同步取消勾选，原文件仍可手工查看。真实模型在新会话答 NONE。重新启动桌面，原开关仍关闭。用原生复选框启用后，向另一个新会话发同样的问题，workbuddy/hy4flash-free 返回 TAFFETA。回归验证私聊与通用上下文、更新和搜索工具、其他机器人及忙碌保护。对照 BotSettingsDialog 和 MemorySection 的勾选状态与忙碌约束。截图见 evidence/toggle-reopen-windows.png、toggle-on-windows.png。

## 按需查阅同一机器人的其他会话

Birch invoice 的私聊笔记保存运输标记 IVORY，实际消息记录发票 HAZEL。Client agreement 自身没有这些笔记。在其中要求真实模型检索并读取 Birch 会话，回答 IVORY HAZEL；读取结束后 Client agreement 的私聊笔记仍为空。Writer 使用同一会话编号查询，答 NONE。对照 reachThreads 和 memory-search-text，验证标题优先、按更新时间排序、每页至多 25 条、当前会话排除、游标翻页、关闭记忆时仍可按需读取会话文字但隐藏笔记。窗口见 evidence/recall-verified-windows.png。普通全文会话检索、自动召回及团队范围另行验收。

## 5.59 私聊阅读游标与手动未读

Windows 用两个独立进程打开同一 SQLite 工作区。在原生会话树里将正在显示的 Review 标为未读，窗口保持前台，服务 POST read(reason=seen) 仍返回 dm-2 锚点。点击该会话后仅清除该行，Client agreement 的未读和机器人总标记均保留。[手动未读](evidence/held-unread-windows.png) · [读完一项](evidence/sibling-unread-windows.png)。真实 workbuddy/hy4flash-free 在空会话首次回复 MAPLE 后释放手动锚点，未查看的回复仍未读。SQLite 回归验证其他机器人的请求被拒、用户续写保持锚点、慢回复落在旁支、编辑改变路径、旧画面不能提前消费新回复和重开恢复。对照 server/host/room-reads.ts、server/routes/bot-settings.ts、server/routes/bot-patch.ts。本项验收范围为私聊。

## 5.60 收件箱的会话列表

参考 src/components/inbox/InboxActive.tsx、FinishedThreads.tsx、thread-filter.ts 及 InboxPanel.tsx。原生面板保留置顶、活跃、已完成三组，可按成员或频道与工作状态筛选；先筛选再取最新十项。Windows 实测以一个频道讨论、十二个已读 Report、一个置顶会话和真实 workbuddy 回复 BIRCH 的未读私聊打开收件箱。选择 Work 后可见原本排在十项之外的 Weekly minutes，点击打开原频道；切回全部成员点开活跃项，SQLite 显示选中正确私聊并清除其未读。单测另检查排队、空会话、归档及三组互斥。[收件箱](evidence/inbox-list-initial-windows.png) · [按频道筛选](evidence/inbox-list-room-filter-windows.png) · [频道来源](evidence/inbox-list-room-source-windows.png) · [私聊来源](evidence/inbox-list-direct-source-windows.png)。桌面采用紧凑文字行，参考版行内头像、相对时间和侧栏常驻开关仍有差异。

## 5.61 机器人整理本人的私聊

对照 server/routes/internal-threads.ts、server/drivers/agents-catalog.ts 和 server/routes/bulk-delete.ts。Windows 的 workbuddy/hy4flash-free 将运行中的讨论改名为 Fern notebook、设为主会话、按另一条讨论的标题查找并关闭它；回执 READY 与三个修改事务逐条核对。原生选择器保留已完成行，默认树收起，Axum 返回 closedBy。重新发起请求后该讨论收到 HEDERA 并恢复。单测覆盖百项分页、其他机器人的私聊、排队拒绝和限定关闭范围删除时保护置顶项。Windows 79 个库测试、Linux 80 个库测试通过，各平台另通过 8 个服务测试、1 个桌面测试和 2 个集成测试；Linux X11 实际录入 navy。跨机器人委派来源及关闭仍计在 5.32。[选择器](evidence/organized-picker-windows.png) · [重新打开](evidence/organized-reopened-windows.png)。

收件箱另对照参考截图 reference/docs/verification/evidence/followups/handoff-inbox-light.png。两版均在右侧栏先显示待办，再展示活跃和已结束的会话；参考紧凑行的状态图标及相对更新时间仍待补齐。

## 5.62 侧栏固定与收件箱行样式

参考 src/components/inbox/attention-pinned.ts、SidebarThreadRow.tsx、docs/verification/evidence/followups/handoff-inbox-light.png。Windows 打开收件箱后点击固定，左侧出现未读 Client agreement，右侧仍可筛选。重开桌面后仍可从侧栏取消固定，SQLite 确认标志随即清除。重开时实际显示该讨论并读到 BIRCH，活跃行消失，取消固定仍可用。已读行第二行包含“刚刚”或分钟数，前导图标区分已读及进行中状态。库测试使用两条独立连接核对选项持久化及侧栏独立于面板筛选。[两处列表](evidence/pin-both-windows.png) · [重开恢复](evidence/pin-reopened-windows.png)。

## 5.63 本地一次性及固定间隔例程

Windows 桌面与服务同时运行时，同一次性计划只产生一条 THYME；服务退出后桌面独立执行 BASIL；关闭桌面、单独打开服务后执行 CLOVE。三种状态都调用 workbuddy/hy4flash-free，原有讨论选择未变。在原生页面点击“立即运行”后已暂停的间隔例程返回 ANISE；键盘输入 Evening review 和指令，选择固定间隔并保存，核对 SQLite 中为 60 分钟。双连接竞争、跨三个周期只补跑最近一期、旧期计数、过期一次性计划、暂停恢复、自动发起的运行没有人的偏好写入来源均通过测试。Windows 80 项库测试、Linux 81 项库测试通过，另各通过 8 项服务、1 项桌面、2 项集成测试和 Linux X11 真实键入。参考 server/routine-input.ts、routine-schedules.ts、routine-catch-up.ts 及 docs/screenshots/tasks-routines.png；原生实现左下入口、日/三天/周视图、机器人筛选、创建编辑、计划与结果。cron、限定星期与时段、限额重置、房间目标、附件及结果汇总讨论仍待独立移植。[计划和结果](evidence/routine-list-windows.png) · [原生表单](evidence/routine-interval-form-windows.png) · [桌面独立运行](evidence/routine-desktop-only-windows.png)。

## 5.64 例程取消与运行历史

参考 server/routine-stops.ts、routine-run-window.ts、routines.ts 及 /api/routine-runs 路由。Windows 真实运行进入 running 后请求取消，执行 job 与例程均进入 cancelled，再次取消返回 404。按讨论和时间范围查询，核对来源名称、删除计划后保存的旧编号。将隔夜未执行的一次性计划作为离线恢复输入，真实时钟生成 missed 记录；GPUI 点击“所有异常标为已读”后再次批量确认返回空数组。测试还覆盖取消尚未领取的队列、读取到期账目、与其他例程隔离及保留最近运行窗口。[异常记录](evidence/routine-missed-windows.png) · [确认之后](evidence/routine-history-seen-windows.png)。Windows 81 个库测试和全部常规服务、桌面及集成测试通过。

## 5.65 例程等待用户并继续

对照 server/routine-waits.ts 及 routine-stops.ts。真实 workbuddy/hy4flash-free 从 Packing slip 例程发出“Which shipping mark?”，计划页显示等待，收件箱出现来源和建议回答。点击原生建议 SAFFRON 后，原编号 1 的运行继续，最终回复 SAFFRON 并移出收件箱；数据库分别记录等待 30141 毫秒、两段工作共 5486 毫秒。另一轮等待中暂停计划，记录变为 cancelled，收件箱卡同步撤下。Windows 82 项库测试、Linux 83 项库测试，以及两端常规服务、桌面、集成测试通过，Linux X11 实际输入正常。[等待](evidence/routine-waiting-windows.png) · [收件箱卡片](evidence/routine-inbox-ask-windows.png) · [同一运行的结果](evidence/routine-answered-windows.png)。本场景验证的是向人提问，外部引擎权限审批仍由其独立任务跟踪。
## 5.66 本地日期与星期例程

对照 server/routine-schedules.ts 和原版任务日历。Windows 周五 04:35 仅投递一次，工作模型回复 MINT，周六跳过，下一期为周日 04:35。GPUI 编辑保存为 12:17，服务确认星期仍为周日与周五。双连接重开、跨月补跑计数、无效钟点和日历日期边界通过库测试。[到期结果](evidence/routine-weekly-result-windows.png) · [本地星期编辑器](evidence/routine-weekly-edit-windows.png)。

## 5.67 固定间隔计划的日期限制

对照 server/routine-intervals.ts 和 routine-schedules.ts。Windows 桌面和服务同时打开时，截止时间恰等于毫秒锚点的一期收到 SAGE，账目只有一条，计划随即结束。原生编辑将时段改为 00:00 至 22:55，清空截止时间，保存保留了星期和锚点的 321 毫秒；通过 API 显式清除限制并恢复，下期恰为五分钟后。覆盖时段右端排除、截止毫秒包含、非法时段、跨周补跑、重开后部分更新保留旧限制。Windows 85 项、Linux 86 项库测试通过，两端另通过 8 项服务、1 项桌面、2 项集成测试，Linux X11 实际输入成功。[日期限制表单](evidence/routine-windowed-interval-edit-windows.png) · [截止运行](evidence/routine-windowed-interval-result-windows.png)。

## 5.68 指定时区的 cron 计划

UTC 11 月 26 日 20:46 的计划显示在香港 11 月 27 日 04:46；双进程只产生一条结果 DILL。桌面将表达式改为每月最后一天 09:00，时区改为 Asia/Kolkata，预览与 API 读回均定位到印度时间 11 月 30 日 09:00。验证纽约春季跳时、秋季重复钟点、闰月日数、不可能日期和无效表达式的事务回滚、离线补跑以及重开。对照 packages/phone-protocol/src/routine-schedule.ts 与 server/routine-cron.e2e.test.ts。Windows 87、Linux 88 项库测试通过，两端服务与桌面常规回归及 Linux 原生键入通过。由模型创建和撤销触发器仍另计。[到期结果](evidence/routine-cron-result-windows.png) · [月末预览](evidence/routine-cron-preview-windows.png)。

## 5.69 Responses 会话与工具续轮

本机模型网关的 /v1/responses 接口，模型 workbuddy/hy4flash-free。服务单独运行时模型调用 rename_thread 将当前讨论改为 Spice log，接收工具回执并回复 CUMIN；下一轮生成中经 Axum 停止，运行账目为 cancelled/stopped。关闭服务并重开桌面，在同一讨论实际键入后收到 CARAWAY。原生状态行保留了中断记录。测试覆盖 SSE 分段与最终输出去重、工具项未完成即断流、服务返回 incomplete 和频道分类器的结构化请求响应。[停止及工具结果](evidence/responses-chat-windows.png) · [桌面独立回复](evidence/responses-result-windows.png)。参考 server/drivers/openai-responses.ts。

## 5.70 本机引擎目录、刷新及可用性

参考 server/routes/instances.ts 与 server/harness/registry.ts。本轮实际发现 37 个模型，其中 17 个以 workbuddy/ 开头；桌面搜索返回选定的 hy4flash-free。服务端实例描述、刷新和可用引擎计数一致，未知实例返回 404。服务运行中切换到不可用端点，目录清空、可用数变为 0；恢复后重新发现。自动测试还覆盖缓存到期、显式刷新和跨端点隔离。Windows 89 项库测试、Linux 90 项库测试，两端各 9 项服务、1 项桌面、2 项集成测试及 Linux X11 回放通过。当前描述已配置的本机引擎，多实例管理仍待迁移。[模型搜索](evidence/engine-search-windows.png)。

## 5.71 模型要求更换带工具的协议

对照 server/drivers/openai-responses.ts 的退避顺序。在隔离工作区，测试中继仅对首个不带 reasoning_effort 的工具请求返回原版场景中的 400；后续请求全部送至本机 workbuddy/hy4flash-free。模型先将讨论改名 Coriander ledger 并回复 CARDAMOM，下一轮改名 Fennel ledger 并回复 CAROM。五个请求全保留工具，只有首个使用默认推理设置，第 2 至第 5 次使用 none，第二个用户回合复用了协商结果。单测用回环服务验证 Responses 路径缺失时退回 Chat Completions、无工具请求保持默认、错误凭据及模型不存在不误判。官方域名分支已用协议测试覆盖，未向公共模型服务发送测试数据。Windows 91 项、Linux 92 项库测试通过，另通过两端服务、桌面、集成回归及 Linux X11 录入。[两轮结果](evidence/negotiated-chat-windows.png)。

## 5.72 选择器行内重命名及 5.22 汇总验收

对照 TaskPicker.tsx 与 TaskPicker.test.ts 的单击、双击及右键。在两个机器人、三个私聊的 Windows 工作区，右键非当前行 Draft map 改为 Route sheet，Enter 保存且仍在原讨论。双击置顶的 Design budget 进入行内输入，Escape 后原标题保留；编辑 Route sheet 为 Travel map 并点击搜索框，SQLite 确认提交，随后单击进入正确的 task-2。5.22 同时引用此前文件夹名筛选与键盘选择、延后到期、置顶顺序、已完成行以及重新开启的验收记录，合并任务不重复计数。[右键编辑](evidence/picker-inline-windows.png) · [双击置顶行](evidence/picker-double-windows.png) · [切换后](evidence/picker-opened-windows.png)。


### 5.73 机器人读取例程

Windows 原生会话连接 workbuddy/hy4flash-free，先列表再读取详情，回报指令末尾随机核验码 1FC35D2C44 和最近例程结果 SAFFLOWER。数据库测试验证其他机器人隔离、凭据屏蔽、列表截断及最近十条倒序。Windows 92 项库测试、Linux 93 项库测试通过，两个平台分别通过 9 项服务、1 项桌面和 2 项集成测试。参见 [原生会话](evidence/trigger-info-windows.png)。

### 5.74 会话内创建例程与撤销

真实 workbuddy 会话创建 Spice inventory，服务读回每周一、四 09:15 和 ANISE 指令，原消息树上依次显示已应用卡和 ALOE 回复。Windows 点击撤销、重开窗口，再次调用撤销返回已处理；另一私聊返回 404。事务测试涵盖回执重放、重复计划、分叉只读和持久化，Windows 94 项库测试、Linux 95 项库测试及各自服务、桌面、集成套件通过。对照上游 TriggerCard，卡片的实时状态及暂停和编辑入口另记 5.75。[已应用](evidence/routine-create-before-windows.png) · [重开后已撤销](evidence/routine-create-after-windows.png)。

### 5.75 聊天内的例程状态与操作

对照上游 TriggerCard，Windows 通过聊天卡暂停并恢复计划，点击编辑在会话上方改名为 Garden ledger；实际服务运行后，卡片显示 ANISE、最近及下次时间。标题打开仅该例程的任务记录，返回聊天后服务删除计划，卡片同步成为只读。自动化测试验证另一连接迁移所有者后原会话失去修改权。Windows 94 项和 Linux 95 项库测试及各端服务、桌面和集成套件通过。证据见[编辑器](evidence/routine-card-edit-windows.png)、[执行结果](evidence/routine-card-result-windows.png)、[计划详情](evidence/routine-card-detail-windows.png)和[删除后](evidence/routine-card-removed-windows.png)。

### 5.76–5.77 会话表情与回复

Windows 鼠标及左右键、Enter 选择六个原生表情；重开窗口保留 AZALEA 上的红心。Axum 重复设置无额外效果，错误会话返回 404。真实 workbuddy 从下一条私聊读到静默反馈 ❤️，随后收到带原文引用的 👍 并回复 FENNEL。频道中，Writer 在 Budget 收到 👀，只在另一个讨论的首次运行收到对应提示并回复 CLOVE👀。运行队列、撤回、更换、肯定答复问答卡及分叉隔离由 SQLite 测试验证。Windows 96 项库测试，Linux 97 项库测试，两平台各通过 9 项服务、1 项桌面、2 项集成测试；Linux X11 通过窗口输入。与参考实现的差异是频道未读表情提示存入 SQLite，在服务与窗口之间共享，重新启动可继续交付。[表情选择器](evidence/reaction-picker-windows.png) · [重启后的表情](evidence/reaction-heart-windows.png) · [键盘选择后真实回复](evidence/reaction-key-reply-windows.png)。

### 5.78 本地团队导入

用上游 legacy-botmrr.v1.md 及 legacy-team.v1.json 核对预览一致性。Windows 打开本地目录，预览同名成员 Review 2 和 Writer 2，关闭未写入，再确认导入。重开后频道负责人仍为新增的 Review 2，Morning signals 已暂停，Reddit 待连接；新成员接入实际 workbuddy 后依照导入的长期指令回答 MARJORAM。测试覆盖无效引用以及在写入末段故意失败后的整笔回滚。Windows 98 项、Linux 99 项库测试和各自服务、桌面、集成套件通过。本阶段接入成员、频道、普通本机计划及应用登记；技能、剧本、预设及复杂计划的迁移仍待完成。[原生预览](evidence/team-import-preview-windows.png) · [导入后私聊](evidence/team-import-model-windows.png)。

### 5.79 团队侧栏

Windows 同时显示独立的 Review、Writer、Work 和 Signal Desk 部门。折叠后重开保留设置，搜索 Review 2 只显示对应成员，搜索部门可找到其成员和频道，清空搜索恢复折叠。详情展示实际负责人 Review 2、模板简报及 Reddit 的用途。对照上游 SidebarSectionHeader 和[上游侧栏截图](../../../reference/docs/verification/evidence/sidebar-look-everyone/after-sidebar-plain-daylight.png)，分组标题和会话预览位于同一侧栏；当前成员图标为首字母，顶部、底部工具区布局亦有差异。Windows 98 项、Linux 99 项库测试及两平台服务、桌面、集成套件通过，Linux X11 已验证窗口输入。[分组](evidence/team-section-list-windows.png) · [重开](evidence/team-section-collapsed-windows.png) · [搜索](evidence/team-section-search-windows.png) · [团队详情](evidence/team-section-details-windows.png)。

### 5.80 成员工作手册

按上游 package-format、package-import 与 installed-playbooks 核对字段、成员顺序、短语选择和上下文预算。GPUI 预览可展开 Signal Check，查看绑定到 Review 2 的触发词与完整指令。实际导入与重启后，workbuddy 在含 SIGNAL-brief 的本轮只回复手册中的 TAMARIND，下一轮按新要求回复 LAVENDER；相同词组发给未绑定的 Writer 2 得到 MINT。逐次核对发往模型的系统消息，只有第一次含手册。测试验证重复及局部匹配、三本上限和 24000 个 UTF-16 单位截断；Windows 99 项、Linux 100 项库测试及双平台服务、桌面和集成套件通过。[展开预览](evidence/team-playbook-preview-windows.png) · [实际私聊](evidence/team-playbook-result-windows.png)。

### 5.81 部门简报

对照 SectionContextDialog 和 section-context，原生编辑器有可恢复的放弃确认、实时 UTF-8 字节计数和上次保存时间。窗口编辑 Signal Desk 的简报，返回编辑保留草稿，保存后通过 Axum 读回，重开并向两部门发同一问题。真实 workbuddy 在成员私聊及频道 Signal Room 回复 MEADOW，独立成员回复 LILAC。清空和 24000 字节边界、错误部门、旧库迁移、跨部门混合频道的发言者隔离均已验证。Windows 101 项、Linux 102 项库测试以及各自 9 项服务、1 项桌面和 2 项集成测试通过，另有 1 项集成测试默认忽略。Linux X11 键鼠回放通过。[编辑器](evidence/team-brief-saved-windows.png) · [放弃确认](evidence/team-brief-discard-windows.png) · [频道回复](evidence/team-brief-room-result-windows.png)。

### 5.82 团队地图

在相同四人名册下，分别渲染原版 TeamMapPage 和 Windows GPUI，核对双部门布局、负责人与成员的分栏、模型入口和窗口内的平移缩放。原版截图在独立的临时环境生成，使用实际开源 UI 和等价的只读数据。原生窗口从卡片进入资料、私聊、部门简报和机器人默认模型面板。选择 workbuddy/hy4std 后，SQLite 保留选中子任务的独立模型。真实模型运行由工作中进入等待回答；第二个进程归档成员后，地图人数由四变三。修复首次打开地图时嵌套布局导致的 Windows 栈溢出。Windows 102 项、Linux 103 项库测试通过，两平台另通过 9 项服务、2 项桌面、2 项集成测试及 Linux X11 输入回放。头像、地图输入框、成员设置浮层及设备仍有差异。
[原版地图](evidence/team-map-reference-windows.png) · [GPUI 地图](evidence/team-map-roster-windows.png) · [工作中](evidence/team-map-working-windows.png) · [等待回答](evidence/team-map-waiting-windows.png) · [默认模型](evidence/team-map-model-saved-windows.png) · [归档后](evidence/team-map-archived-windows.png)。

### 5.83 地图布局恢复

在原版 TeamCanvas 和 GPUI 上对同一个 Signal Desk 标题执行拖动、左方向键、Shift+下方向键、重开。两版均在拖动终点向左移 10、向下移 40 个画布单位；最后的横坐标相差约 0.67 单位，源于 Windows 显示缩放下回放坐标取整，纵坐标均为 194。GPUI 小于阈值的点击、Escape 取消均未写库；按下 0 适应窗口后，两次回放的卡片区域像素一致。原生界面按 = 放大至 120%，方向键平移，0 恢复。SQLite 拒绝非有限数、越界坐标和不存在的部门。Windows 103 项、Linux 104 项库测试及两平台服务、桌面、集成与 Linux X11 回放通过。
[原版重开](evidence/map-layout-reference.png) · [原生拖动](evidence/map-layout-drag-windows.png) · [原生重开](evidence/map-layout-reopen-windows.png)。

### 5.84 已有部门重命名

实际渲染原版 TeamDialog，并在 GPUI 上核对名称栏、取消及保存。workbuddy 私聊尚在运行时，API 返回冲突，桌面内联显示原因并保留 Launch 草稿。回复进入收件箱后，同一对话框再次保存成功；重开后私聊、频道、负责人及简报都在原部门 ID 下。通过另一进程改为 Release Desk，两处原生名册同时更新。测试涵盖归档成员、其他部门机器人在本部门频道子会话工作、重名、控制字符、过长名称和仍打开的简报编辑器。Windows 104 项、Linux 105 项库测试以及两平台服务、桌面、集成套件和 Linux X11 输入通过。设备归属和跨部门管理授权仍待实现。
[原版对话框](evidence/team-rename-reference.png) · [GPUI 对话框](evidence/team-rename-dialog.png) · [冲突保留草稿](evidence/team-rename-busy.png) · [双入口刷新](evidence/team-rename-external.png)。

### 5.85 新建部门与调整成员

用上一版 Windows 程序创建四人工作区、导入模板并保存简报、折叠及布局，再升级同一数据库。新版本保留所有 ID、频道、负责人、地图位置及折叠状态，SQLite 外键检查通过。窗口新建 Research 并移入原负责人，同一问题在新部门得到 TANSY，在原部门得到 VIOLET，两次均由实际 workbuddy 作答。再次编辑同时移入普通成员、将负责人移回通用，重启后仍正确。模板手册仍绑定原机器人。测试验证两名负责人交换部门、并发移除失效、重复名称和归档成员的原子回滚。对照原版 TeamDialog，目前原生选择列表使用标准复选框，原版使用带头像的选项；新增机器人入口仍待对齐。Windows 105 项、Linux 106 项库测试及两平台服务、桌面、集成和 Linux X11 回放通过。
[原版新建部门](evidence/department-create-reference.png) · [原生新建](evidence/department-create-windows.png) · [增减成员](evidence/department-edit-windows.png) · [重开地图](evidence/department-members-reopen.png)。

### 5.86 删除部门

实际运行 TeamMapPage 和原生地图对照删除确认。在 GPUI 中按 Escape 后部门和共享简报仍在；确认后成员及频道归回通用，原负责人仍在负责人栏。从原会话可读取真实 workbuddy 的回复，例程与手册保留。重启并重建同名部门后，新部门没有继承旧简报和成员。测试覆盖正在运行时拒绝、双负责人冲突、归档成员、频道历史、模型设置、地图位置和折叠清理；SQLite 外键检查通过。Windows 106 项、Linux 107 项库测试及两平台服务、桌面、集成与 Linux X11 回放通过。
[原版确认](evidence/department-delete-reference.png) · [GPUI 确认](evidence/department-delete-confirm.png) · [移回通用](evidence/department-delete-finished.png) · [同名新部门](evidence/department-delete-fresh.png)。

### 5.87 地图成员排序与跨部门移动

在原版地图用 Alt+上下键换位并重载，跨部门拖动弹出确认。在 Windows GPUI 中把 Writer 拖到通用部门首位，重新打开地图仍排第一，侧栏顺序保持。跨部门拖动后 Escape 保留原归属，再用 Alt+下移恢复地图顺序。第二次跨部门拖动并确认后重开，Writer 已在 Signal Desk。窗口实测发现拖动卡片时底层画布也会平移，现已修复。Windows 107 项、Linux 108 项库测试及两平台服务、桌面、集成和 Linux X11 回放通过。
[原版排序](evidence/map-order-reference.png) · [原生排序重开](evidence/map-order-reopen.png) · [原版跨部门确认](evidence/map-transfer-reference.png) · [原生确认](evidence/map-transfer-native.png) · [移动后重开](evidence/map-transfer-reopen.png)。

### 5.88 私聊文字停止指令

将 19 组本地化命令、引文、普通句子及长度边界同时交给原版 isStopCommand 和本机 Axum，结果一致。Windows GPUI 在收到 workbuddy 的首个流事件后发送 @Review please stop，当前工作标记为取消，停止文字留在聊天中。接着输入 @everyone halt，仅增加空闲活动提示；同一会话随后得到 JADE。事务测试覆盖引用、重复发送、保存半条回复、重试仍指向原问题、仅停止同一机器人的其他私聊任务。Windows 109 项、Linux 110 项库测试及两平台服务、桌面、集成和 Linux X11 回放通过。原版可打断委派的其他工作，相关委派能力仍待移植。
[停止进行中的工作](evidence/typed-stop-active.png) · [空闲全员停止](evidence/typed-stop-idle.png)。

### 5.89 团队地图发送私聊

在原版 TeamMapPage 和 Windows GPUI 输入 @Rev、用 Enter 选中、追加 @everyone 并检查两个目标卡的高亮。真实 workbuddy 在 Review 当前选中的子任务和部门负责人的主会话分别回复 ELM。标记 Signal Desk 后仅该部门两人回复 PINE。每个收件人有独立发送 ID；注入第二个收件人错误时，全部待发项回滚，私聊草稿保留。根据截图调整了地图标题高度、底部留白、缩放控件和蓝色选中边框。原版输入框中的提及有独立文字底色，GPUI 目前用目标卡高亮和收件提示。Windows 111 项及 Linux 112 项库测试、两平台服务与桌面、集成及 Linux X11 回放通过。
[原版提及](evidence/map-mentions-reference.png) · [GPUI 提及](evidence/map-mentions-native.png) · [原版收件预览](evidence/map-delivery-reference.png) · [GPUI 收件预览](evidence/map-delivery-native.png) · [部门回执](evidence/map-receipt-native.png)。

### 5.90 私有团队备份导出

通过 Axum 与 Windows 原生“另存为”分别导出同一工作区，两个文件均通过参考项目原版 parseTeamBackup 校验，成员、频道及例程逐字段相等。实际快照包含 4 名成员、2 个频道、5 个私聊任务、1 个例程，以及 workbuddy 的 TOPAZ 回复。记忆中的测试密钥已遮盖，文件内没有模型设置。单测覆盖隐藏成员记忆、非活动分支、频道子任务、引用、原子保存及数据库路径保护。实测 28 条合计 54.6 MB 的文本触发 50 MiB 限制，原消息全部保留。当前参考版 v1 无法表达 cron 和受限时间窗，导出时会指出对应例程。Windows 112 项、Linux 113 项库测试和两平台套件、Linux X11 回放通过。
[原生导出入口](evidence/backup-menu.png) · [保存完成](evidence/backup-saved.png)。

### 5.91 追加恢复本地团队备份

同一个工作区分别通过 Axum 和 Windows 文件选择器追加同一份备份，得到 10 名成员、5 个频道和 2 个暂停例程。重导出通过参考版 parseTeamBackup，旧选中会话被映射为两个不同的新任务。为新成员单独配置 workbuddy 后，在第二个任务仅要求重复上一条回复，实际返回 TOPAZ。模拟写入频道中途失败时，全事务回滚。测试另外覆盖非末尾活动分支、前向引用、隐藏成员记忆、恢复数据库重开后补写记忆文件。Windows 113 项、Linux 114 项库测试以及服务、桌面、集成和 Linux X11 回放通过。

当前向导提供追加恢复。外部输入任务、带工具限制的成员、机器人间私密频道、非线性频道分支、云端及频道目标例程仍待对应运行时；导入前返回具体原因。记忆文件受本机单文件 256 KiB 上限约束。自定义头像着色和部分时限元数据可随备份往返，原生渲染和运行时应用仍待验收。
[追加确认](evidence/restore-preview.png) · [恢复原活动任务后继续会话](evidence/restore-selected.png)。

### 5.92 频道内跨任务暂停

POST /api/groups/{room}/holds 保存频道级暂停。用两个连接分别运行 GPUI 与 Axum，在另一个进程暂停子任务中的 Review 后，其工作停止，同轮 Writer 继续并回答 PLUM。主讨论与子任务同步显示暂停；桌面点击恢复后，两处同时解除。集成测试覆盖旧工作区按任务暂停的迁移、重复暂停保留时间、其他频道的运行不中断和补读按任务隔离。实测还发现 Windows 调试构建在打开分栏时可能耗尽主线程默认的 1 MiB 栈；只对原生桌面 MSVC 可执行文件将栈地址空间预留改为 8 MiB，重新通过分栏操作。Windows 114 项、Linux 115 项库测试和两平台服务、桌面、集成及 Linux X11 回放通过。
[跨进程暂停后其他成员完成](evidence/group-hold-api.png)。

### 5.93 频道文字暂停和恢复

14 组邻近、远离、引用、动作宾语和多语言指令通过参考版 classifyHoldDirective 与 Rust 校验。Windows GPUI 在真实模型请求尚未结束时发送 @Review please stop，Writer 在原频道子任务中继续回答 PLUM，停止指令写入聊天。随后用 @Review 提问，Review 自动恢复并答出 PLUM，已补读记录清除。新讨论与现有任务使用同一识别器；同名显式选择、忙碌队列的即时效果和非法引用回滚经测试。对照原版 RoomHoldsBanner 真组件的恢复操作，补上原生提示。Windows 116 项、Linux 117 项库测试；两平台服务、桌面、集成及 Linux X11 回放通过。服务器活动行的本地化提示仍待补齐。
[原版暂停提示](evidence/group-hold-reference.png) · [原生暂停提示](evidence/group-hold-typed.png) · [点名后继续会话](evidence/group-hold-released.png)。

### 5.95 多个编辑者增量更新成员资料

对照参考版 bot-profile 和 bot-patch 的文本字段约束。在 Windows GPUI 保持详情打开，通过 Axum 设置职位与简介，面板自动刷新。进入编辑后，由 Axum 另写简介和长期指令；桌面只改职位并保存，两边的修改均保留。随后 workbuddy 在原有会话按新指令答出 SEPIA。超限指令、空值、未知字段、无效成员及多字段失败回滚均经验证。Windows 117 项、Linux 118 项库测试，加上两平台服务、桌面、集成及 Linux X11 回放通过。该场景覆盖名称、职位、简介和长期指令。
[API 更新后自动刷新](evidence/profile-api-refresh.png) · [并发修改与会话实测](evidence/profile-concurrent-save.png)。

### Windows 一小时服务压力与异常恢复（3.2 部分验收）

固定使用完成 5.85 时的 Windows 本机服务二进制和同版测试，在包含 2,400 条初始消息的独立 SQLite 工作区持续运行 3,600 秒。执行 14,838 轮写入与并发历史读取、搜索和健康检查，742 次全量导出逐次核对消息总数、末条文本与会话隔离。强制结束服务进程后从同一数据库重启，持久队列仅消费一次。每约 10 秒采样，共 359 个样本。工作集起点 19.08 MiB，中位 21.18 MiB，峰值 22.71 MiB，末次 21.76 MiB。私有字节从 3.51 MiB 到 7.25 MiB，峰值 7.48 MiB；句柄峰值 163，末次 159。在数据量持续增长的负载下记录此趋势，后续版本与平台须分别测量。此轮数据来自服务进程，桌面显存、长期模型连接与 macOS 运行仍待验收。
[逐次资源采样](evidence/windows-service-hour.csv) · [可重复执行的压力测试](../../../tests/service_stability.rs)。

### 5.96–5.97 消息朗读、按成员选择声音及 WAV 合成

Windows 原生窗口可从消息操作栏朗读，在两位频道成员的回复之间切换，并用停止按钮结束播放。把 Review 的声音改为 Zira 后重新读取资料验证保存。以原版 SpeakButton 的悬停操作和活动状态为基准核对按钮。原版 speech-text 对 15 组文本的分段与本机接口一致，涵盖段落、标题、代码、链接和多语言文本。
[参考操作](evidence/voice-reference.png) · [原生操作](evidence/voice-action.png) · [播放](evidence/voice-play.png) · [切换](evidence/voice-switch.png) · [停止](evidence/voice-stop.png) · [选择成员声音](evidence/voice-picker.png)。

Windows 的 Huihui 与 Zira 对同一句话生成不同的可解码 22,050 Hz 单声道 WAV，PCM 数据分别为 187,584 和 167,092 字节。Linux eSpeak NG 的英语、法语合成分别产生 42,786、42,610 个采样帧。Linux 模拟真实 HTTP 客户端中途断开，观察到合成子进程退出，下一次合成在 0.21 秒内成功。Windows 120 项、Linux 121 项库测试通过，两平台另各通过 13 项服务、桌面和集成测试，Linux X11 实际会话回放通过。macOS 设备播放、云端语音、自动朗读、识别及实时通话仍待分别验收。

### 5.98 从本机服务撤回频道待发项

对照 channels.ts 的 DELETE /api/groups/:group/queue/:line。Windows GPUI 的同一频道任务先显示一条待发消息；向其他频道提交该编号返回 404，向所属频道撤回后该行从打开的面板消失，历史中没有这段文本。重复撤回返回 404。独立进程测试从未被选中的子任务撤回，重开数据库后另一个频道的待发项仍在。Windows 120 项、Linux 121 项库测试通过，两平台另各通过 14 项服务、桌面和集成测试，Linux X11 会话回放通过。配对用户对他人待发项的权限另行验收。
[撤回前](evidence/room-queue-before.png) · [撤回后](evidence/room-queue-after.png)。

### 5.99 本机频道发送、重试与恢复

对照 channels.ts、send-idempotency.ts、RoomTextMessage 和 QueuedComposerMessages。空闲投递返回 202 与消息；忙碌时返回队列编号。重复提交原载荷取回同一回执，改动正文和重发已撤回编号返回 409。显式点选同名成员、引用映射、其他任务隔离、Auto 选择中重启后的回退、手动停止轮次与新窗口竞争均经 SQLite 测试。分叉继承 API 来源标记。

Windows 打开频道子任务，由 Axum 向全员发送铅笔数量问题。workbuddy 的 Review 与 Writer 分别回答 15；排队的引用追问由 Writer 回答 30。在另一个任务强制结束正在生成的服务后重启，首位成员标记 interrupted，第二位成员回答 6，重发初始编号只读回原消息。原版组件与 GPUI 对照后将来源提示放入用户气泡底部，并修复并排视图中长引用挤出正文的问题。GPUI 待发项使用文字操作，参考版使用图标。Windows 122 项、Linux 123 项库测试通过，两平台另各通过 14 项服务、桌面和集成测试；Linux X11 实际发送通过。此场景覆盖 chat 文本；目标模式、指向页面的消息、配对用户和运行中插入队列另行登记。
[原版消息和队列](evidence/room-send-reference.png) · [原生排队](evidence/room-service-queued.png) · [重开后查看引用及回复](evidence/room-service-replies.png)。

### 5.100 源码分发与独立构建

修改前 Cargo 打包清单含参考树的 9,943 个文件，其中 10 个路径属于 enterprise。已改为按仓库根目录限定来源。常规 Cargo 包内有 167 个文件；应用源码归档含 168 个文件，保留原始 Cargo.lock 和 Unix 的 xattr 兼容层。两个归档的实际成员都已检查，参考树及专有目录计数为零；逐文件验证应用源码归档与工作区字节一致。两份随测试分发的 Apache-2.0 格式样本来自参考提交的 shared/package-fixtures，来源已写入 NOTICE。

本轮源码归档 SHA-256 为 `7c2a5930c8a278d3ee70e178e6059d9a390b60071de0044f76648cb0864eb232`。Windows 和 Ubuntu 各自在独立临时目录解压，使用锁定依赖离线构建服务及 GPUI，分别通过 122 和 123 项库测试，各另通过 14 项服务、桌面及集成测试。Linux 另经 X11 窗口发送与读取验证。3.3 的平台二进制分发及依赖授权清单仍待验收。

## UI01 与 CLI01 首次同条件回放

- 原版取固定提交的完整 App、StoreProvider、Sidebar、ChatView、BotSettingsDialog。对测试数据库接口注入两名 Bot 和相同顺序的私聊数据；事件流在本机回环提供。NexMind 使用独立 SQLite。选中 Writer 时有 36 条交替发言，末行为 Writer line 036。两边中文、Daylight、简单界面基线、1536×864 逻辑像素、150% 显示缩放、2304×1296 物理客户区。并排图左边是原版，右边是 NexMind，保留原始像素。
- [侧栏选择 Writer](evidence/chat-replay-simple/writer.png)、[打开详情](evidence/chat-replay-simple/detail.png)、[Escape 关闭](evidence/chat-replay-simple/closed.png)、[Enter 从原按钮重开](evidence/chat-replay-simple/keyboard.png)。[原版布局与实际 DOM 焦点](evidence/chat-replay-simple/reference-geometry.json)。简单模式的侧栏、详情宽度分别为 280 和 320；聊天区随之由 1256 变为 936，两端一致。两端均保留最后一条消息；原版 Escape 后焦点回到资料按钮，再按 Enter 打开。NexMind 已实际验证 Escape、Enter 的同序结果，侧栏点击后的输入焦点另加修复复测。高级模式原版详情宽度为 420，另列待测。
- 界面差异仍可见于顶栏资料按钮的水平中心、侧栏搜索入口、Bot 头像与气泡着色、详情信息分组、输入框两端的操作。消息字距和行高也影响可视条数。视觉继续待验，未将这些差异归入允许的平台差异。
- Codex 的 Rust 驱动入口为 src/codex.rs、src/codex_rpc.rs。真实 CLI 0.162.1 的 account/read、model/list 返回可用账户和 8 个模型。隔离数据库未配置 HTTP 端点；Windows 桌面切换至 Codex CLI、自动检测并保存可执行文件、选中 gpt-6.1-terra。[路径和模型列表](evidence/codex-cli-windows/models.png)
- 桌面连续两轮返回 IRIS54，关闭桌面程序再开，第三轮仍正确返回 IRIS54；三次持久化的原生 thread ID 一致。[两轮上下文](evidence/codex-cli-windows/second.png) · [桌面重启](evidence/codex-cli-windows/restored.png)。独立的真实进程测试 tests/codex_live.rs 两轮各收到 4 个正文增量，重开 SQLite 后比较完整原生 thread ID 通过。
- 流式正文已经写入预览 530 字符时发出停止点击，落库 outcome=stopped，受测桌面的 Codex 子进程退出。[流式预览](evidence/codex-cli-windows/stream.png) · [停止结果](evidence/codex-cli-windows/stopped.png)。单独终止隔离桌面的测试子进程后，原对话显示“Codex CLI 异常退出，请检查程序后重试”；点重试得 ORANGE，SQLite 记录一条失败、一次成功且用户消息只有一条。[异常退出](evidence/codex-cli-windows/fault.png) · [同页重试](evidence/codex-cli-windows/retry-result.png)


- 路径指向已移走的可执行文件，GPUI 显示路径错误。从详情检测并重新保存，再回原会话重试，回复 APPLE。隔离 CODEX_HOME 中没有账号，登录错误明确，切回有账号的配置并重启后重试，回复 CITRON。两次恢复各仅一条用户消息，未配置 HTTP 端点。CLI01、CLI02 在 Windows 通过。 [缺少程序](evidence/codex-cli-windows/missing.png) · [恢复路径](evidence/codex-cli-windows/path-recovered.png) · [隔离配置无登录](evidence/codex-cli-windows/logged-out.png) · [恢复登录](evidence/codex-cli-windows/login-recovered.png)

### AUTO01 真实五分钟回访

原版 server/host/check-backs.ts 对应 src/check_backs.rs、queue.rs、routines.rs 和 GPUI 聊天回访行。workbuddy/hy4flash-free 在 bot-1 的本人私聊调用 check_back，确认后关闭服务并在到期前重启。真实时钟到期后 4.32 秒一次性派发，在同一个 bot-1 回答 TULIP76。SQLite 记录 1 项回访、2 个完成回合。[真实时间及两轮回执](evidence/check-back-five-minutes.json)。取消、忙碌与抢占另测。

### 技能授权及站内派工实测

SK01、MCP01 的真实模型经本机 Axum 安装、启用指定 Bot 的技能，并且重启后仍可调用 FastMCP 1.30.0 的 inventory_total。工作区随机库存总数 50821，模型回复与服务端结果一致；另一个 Bot 和撤权后的原 Bot 都未能调用，服务端只有一张回执。协议为 Streamable HTTP。技能、服务列表及逐工具授权已接入原生窗口，桌面回放待验。[模型、权限和服务端回执](evidence/skill-authorized-mcp.json)

PEER01 在 Coordinator 的 bot-1 私聊派工，Counter 在 task-1 独立读取自己的校准值 OPAL912，结果恢复到 bot-1。重启后保留一条派工、一条回执。深层权限及运行中断恢复继续验证。[三轮发言及 SQLite 记录](evidence/peer-local-dispatch.json)

UI01 修复顶栏资料按钮居中和侧栏选中后输入焦点。直接输入 focus 成功，清空草稿后再拍摄四步回放。[焦点验证](evidence/chat-replay-simple/composer-focus.png) · [选中](evidence/chat-replay-simple/writer-aligned.png) · [打开](evidence/chat-replay-simple/detail-aligned.png) · [关闭](evidence/chat-replay-simple/closed-aligned.png) · [键盘重开](evidence/chat-replay-simple/keyboard-aligned.png)。侧栏入口与详情分组仍待修正。
Windows 回归通过 124 项库测试、9 项服务测试、2 项桌面测试、3 项集成测试及 Codex NDJSON 独立协议套件。全量回归首先发现空数据库上 MCP 索引早于 job_runs 创建，调整迁移顺序后重新从空库运行通过。回访测试另验证取消、忙碌退避、晚到派发、两个数据库连接重复领取、中途进程退出后保持单次执行。

### PEER01 运行中断后的实际恢复

Windows 隔离服务在 Counter 已取得 task-1 后被终止。重开同一数据库后，后台时钟检查接收方的进程锁，将工作记为 interrupted；Coordinator 在原 bot-1 收到一次失败回执，真实模型回复 INTERRUPTED。再次重启仍只有一条派工及一条结果。回归测试另验证运行锁尚在时旁观进程不会误报中断、重复工具调用只派工一次、转派回合不能冒用本人权限。[进程中断回放](evidence/peer-interrupted.json)。单层派工及恢复已实测，多层委派和审批等级继承尚待对照。

PEER01 目标会话选择对照 reference/server/host/work-thread.ts 与 store.ts。new 每次开新任务；standing 从同一发起会话打开且未归档的工作线程中按创建顺序选最近者；显式回执可继续发起 Bot 在该接收方打开的任务。重开 SQLite 后分别重用旧回执、选择长期会话、拒绝未知任务、跳过已归档任务均通过。原版还会按忙碌、容量和未结派工调整去向，并对因完成而归档的任务开放例外，这两类场景继续待验。

AUTO01 时间解析以固定提交的 parseWhen 实际输出生成 78 个对照样本。在纽约、柏林、加尔各答三地核对相对时长、日期与时钟前后顺序、星期简称、上午下午、精确偏移、无偏移日期、夏令时缺口与重复小时及无效输入。[原版期望值](../../../tests/fixtures/check-back-time.json)。Rust 按工作区所在机器的本地时区解析无偏移时间，已登记回访使用 SQLite 中的绝对到期时间。桌面检查回访行与取消按钮仍待实测。

### AUTO01 Windows 桌面取消与重开

workbuddy/hy4flash-free 在 Garden 原私聊设定五分钟回访。对照 reference/src/components/CheckBackLine.tsx，GPUI 将待回访改为单行时间、提示和行内取消按钮；回访说明可悬停查看。实点取消后，按钮消失、行内变为已取消。关闭并重新启动桌面，同一私聊保持已取消；SQLite 为一条 cancelled、started 为空，只有原发起回合。结合此前真实五分钟跨重启到期回放、并发领取与中断测试，Windows 本地一次性回访场景通过。原版按本周或更远的日期采用不同的 weekday 显示，原生中文日期样式仍待视觉复验。
[待回访](evidence/check-back-quiet-pending.png) · [取消后](evidence/check-back-quiet-cancelled.png) · [重启后](evidence/check-back-quiet-reopened.png)。

### SK01、MCP01 Windows 桌面真实工具回合

通过原版技能模板对应的 Axum 入口预装默认关闭的 stock-check。Windows GPUI 工作区菜单进入插件，添加本机 Streamable HTTP 地址，握手发现一个工具；进入 Inventory 资料页启用技能并授权 inventory_total。直接在聊天输入 $stock-check 请求，workbuddy/hy4flash-free 给出 COUNT 42916，工具活动在同一条回复显示 inventory.inventory_total。与库存文件求和相符；服务端恰好一条回执。随后从资料页撤权，数据库权限归零，技能仍启用。结合此前跨重启、另一 Bot 和撤权后真实请求的独立记录，这两个场景在本地 HTTP 传输下通过。参考入口为 McpServersPanel.tsx 与 routes/bot-skills.ts；多页布局、其他传输和凭据方式仍待分别对照。
[检测](evidence/skill-mcp-windows/plugin-tested.png) · [初始权限](evidence/skill-mcp-windows/skill-off.png) · [启用授权](evidence/skill-mcp-windows/skill-on.png) · [真实回复](evidence/skill-mcp-windows/skill-mcp-result.png) · [撤权](evidence/skill-mcp-windows/skill-revoked.png)。

### CLI03 本地实例列表中的 Codex

对照 reference/server/instance-fleets.ts 的 DEFAULT_FLEET.codex 与 server/routes/instances.ts。新工作区的 /api/instances 会列出 Codex 及其实际状态，按实例刷新时重新询问本机 CLI，健康接口统计可用引擎。模型探测按路径缓存 60 秒，并发刷新共用结果。Windows 无 HTTP 端点配置的独立工作区返回 8 个 Codex 模型，主动刷新及服务重启后模型列表一致；路径改为不存在的文件后立即显示不可用及路径提示。实现为 src/http_instances.rs 和 src/service_models.rs。[真实接口记录](evidence/codex-instance-api.json)。该验收覆盖 codex 实例；chatgpt 配置及其余 CLI 继续分项核对。

### CLI03 Claude Code 的安装与登录检测

reference/server/drivers/claude.ts、claude-auth-status.ts 分别检查版本与 CLI 自报的 loggedIn。NexMind 的 src/claude.rs 通过本机可执行文件调用 --version 与 auth status --json，每次限制 8 秒及 64 KiB，读不到登录状态时保留未知。Axum 列表、按实例刷新及 GPUI 工作区菜单已接入。Windows 使用空 PATH 目录验证缺少程序；从 npm 官方平台包解包并核对 SHA-512，在隔离配置中运行真实 Claude Code 2.1.332，服务返回程序可用且 authenticated=false。临时安装未变更日常 PATH 或账号。GUI 提示已编译，仍待实点；授权账号的多轮、模型、停止与重启仍待实现和实测。[实际状态](evidence/claude-detection.json)。

CLI03 Claude 模型目录按参考提交的 model-manifest/bundled.ts、drivers/claude-model-extras.ts 与 readClaudeModelCatalog 实现。安装状态、登录状态和可供选择的目录分别报告。隔离设置加入 local-review，使用缺 CLI 与真实 2.1.332 未登录环境查询 Axum，均得到参考清单相同顺序的 10 个 current 模型、默认 claude-sonnet-5，并保留一个自定义模型；无效 ID 与重复项未进入列表。回归另验 CLI 最低版本提示。[目录回放](evidence/claude-catalog.json)。目录数据来自固定提交，已在 NOTICE 登记；组织权限、动态清单、桌面选择引擎后的实际调用仍待覆盖。

CLI03 本机组织模型权限对照 reference/server/drivers/claude-model-access.ts。读取 Claude 配置目录中优先级较高的非空 .config.json，随后才查找 .claude.json；仅提取顶层 modelAccessCache。明确的布尔 false 为官方模型加 orgBlocked 标记，按规范化模型 ID 匹配日期与 1M 后缀，保留自定义模型，默认选择跳过已禁用或需升级的选项。Windows 使用隔离的合成账号缓存和真实 Claude 程序走 Axum 查询，默认模型从受限的 Sonnet 回退到 Fable；另起进程启用 Vertex 后，旧缓存不生效，恢复默认 Sonnet。仅验证本地目录行为，真实组织账号推理另行验收。[两种后端的接口结果](evidence/claude-org-catalog.json)。

CLI03 私聊与频道运行入口现在按 SQLite 中的机器人引擎与模型启动 Claude Code。GPUI 的资料页可切换 HTTP、Claude 或 Codex；两种本地引擎选择互斥，Claude 列表排除组织禁用和版本不符的项。Claude 驱动以受限子进程、隔离目录和 stream-json 接收正文增量，失败结果交给原有重试流程。Windows 实际运行 2.1.332：隔离未登录真实 CLI 返回登录错误，Axum 提交后回合落库 provider_error；用真实 CLI 对接本地 Anthropic Messages 协议夹具，服务器收到所选 claude-sonnet-5，分别发送 IR 和 IS，SQLite 最终只有一条 IRIS 回复。后者属于协议联调；实际认证推理尚待账号环境。目前从活动聊天历史重建上下文，原生 Claude session resume、跨重启重试与桌面实点仍待验收。
同一协议夹具另跑两轮，核对服务端收到机器人长期指令、第二轮收到第一轮 IRIS，并保留两次独立模型请求的回放记录。[两轮协议结果](evidence/claude-turn-protocol.json)。

CLI03 Claude 原生续聊。对照 claude.ts 的 resume 及分支隔离，Rust 为本机工作区中的每个会话和 Bot 使用稳定工作目录，在 SQLite 保存成功回合返回的 Claude session_id。只有新消息的父节点等于该成功回合的助手回复才调用 --resume；切换到其他分支会使用活动分支历史建立新会话。启动前消费旧绑定，避免 CLI 中途退出后复用已经私下推进的会话。Windows 实际 CLI 2.1.332 与模拟 Messages 服务完成三轮；重启 NexMind 后第二轮原生编号相同，第三轮在测试数据库回到第一条回复并从 Axum 发送兄弟分支消息，原生编号改变，服务收到的请求不含另一分支的追问。[跨进程及分支记录](evidence/claude-resume.json)。此记录覆盖本机私聊；真实认证推理、频道与停止后的行为分项验收。

CLI03 Windows 桌面回放。隔离配置中从机器人详情选择 Claude Code 和 claude-fable-5-2，经真实 Claude Code 2.1.332 进程连接本地模拟 Messages 服务。长回复曾将停止控件推到窗口外，已在 src/desktop.rs 约束聊天列的最小宽度。复测时预览自动折行，点击停止后观察到子进程退出，SQLite 首轮状态为 cancelled/stopped，保留部分回复；在同一私聊继续发送后第二轮为 completed/done，收到 IRIS。四张原始截图记录[模型选择](evidence/claude-cli-windows/claudelist2.png)、[流式输出](evidence/claude-cli-windows/claudestreamfixed.png)、[停止](evidence/claude-cli-windows/claudestopped.png)和[继续对话](evidence/claude-cli-windows/clauderecovered.png)。Claude 账号推理仍待实测，CLI03 维持部分通过。

机器人详情页引擎入口（Windows GPUI，320 逻辑像素面板）：此前 Codex CLI 标签右端被截断。调整 src/desktop/panel.rs 后，Ollama、Claude Code、Codex CLI 均完整可见；点击第二行 Codex CLI 后出现本机路径、检测按钮和模型选择。[面板截图](evidence/claude-cli-windows/engineswrap.png) · [实际点击结果](evidence/claude-cli-windows/engineswrapcodex.png)。此项补充已有交互证据，整页视觉对照仍待完成。

CLI03 Grok Build CLI 检测与目录。固定版 server/instance-fleets.ts 将 grok 映射为 grokAgent；server/drivers/acp/grok.ts 从本机配置读取模型，server/drivers/grok.ts 则属于 xAI HTTP。Rust 的 src/grok.rs 与 src/http_instances.rs 已提供独立的 Grok 本机实例、版本探测、默认模型及自定义模型合并。Windows 隔离 GROK_HOME 回放 GET /api/instances：本机缺少 grok 时显示 unavailable，自定义 test-build 仍可作为目录默认项。未验收已登录账号、ACP 流式回合、桌面引擎分配。[实际接口响应](evidence/grok-missing-cli.json)。

CLI03 Grok 登录检测对照 server/drivers/acp/grok-sign-in.ts。src/grok.rs 只检查 auth.json 元数据，再通过有超时和输出上限的本机 models 子进程判读 stdout 与 stderr；首次收到过期或撤销提示会再探测一次。Windows Axum 协议夹具实测四种结果：无凭据文件调用零次；失效后刷新成功调用两次；连续失效调用两次并显示登出；已有凭据文件但网络错误时沿用文件状态。此次使用模拟 CLI，无真实 Grok 账户参与；参考版按文件变更立即刷新、五分钟后台缓存更新的策略尚待对齐。[协议回放](evidence/grok-login-protocol.json)。

CLI03 Grok 状态缓存：src/service_models.rs 和 src/grok.rs 按可执行文件位置、GROK_HOME 及 auth.json / config.toml 的大小和修改时间区分缓存。Windows Axum 回放使用普通 GET，在同一服务进程中创建、修改、移除隔离凭据文件，四次请求都观察到预期登录状态及探测次数。[进程夹具结果](evidence/grok-cache-transition.json)。服务测试将已保存的快照时间设到 301 秒前，核对首次读取立即拿到旧结果，随后后台探测替换结果。真实 Grok 账号和 ACP 回合仍待验收。

CLI03 Grok 桌面检测：Windows GPUI 工作区菜单打开“检测 Grok Build CLI”，异步检查本机引擎并显示结果。当前环境缺少 grok，点击后显示缺少 CLI 及检查路径的提示，当前聊天保持打开。[菜单入口](evidence/grok-cli-windows/grokprobemenu.png) · [缺少 CLI 的界面反馈](evidence/grok-cli-windows/grokprobeabsent.png)。参考版在引擎设置提供检测与登录入口，现有工作区菜单的位置和完整引擎设置页仍有差异。

CLI03 Grok ACP 消息解析。对照 reference/server/drivers/acp/grok-signals.test.ts，在 src/grok_acp.rs 按 sessionId、promptId、JSON-RPC id 过滤流式文本和结束信号，区分完成通知与含用量的最终响应。错误通知保留服务端诊断，暂时无法确认登录的 401 显示仍已登录。验证方式为 Rust 消息级单测。尚未接入实际 ACP 子进程读写、通知超时结算或聊天 UI，未计入通过数。

CLI03 Grok ACP 子进程握手。src/grok_client.rs 按固定版 server/drivers/acp/grok.ts 的参数顺序启动 stdio，初始化使用 extension 客户端标记、协议版本 1 和实际支持的客户端能力。tests/grok_protocol.rs 通过独立子进程收发 JSON-RPC：双方同时使用编号 1，客户端对未支持的文件请求返回方法错误，握手仍能完成，随后 session/new 收到正确会话编号。另覆盖握手前退出时的错误反馈。验证使用脚本化 ACP 对端；真实 Grok 账号、聊天入口及 session/prompt 仍待联调。

CLI03 Grok ACP 流式回放。对照 reference/server/drivers/acp/host.ts 的两秒结束等待期，src/grok_client.rs 接入 session/prompt。tests/grok_protocol.rs 在同一个 ACP 子进程和同一会话连续发两轮：第一轮过滤其他会话文本，收到完成通知后等待两秒独立返回；第二轮忽略第一轮迟到的 RPC 回复，保留自身流式文本和随正式响应返回的用量。协议夹具通过，实际 Grok CLI 账号、持久化及 GPUI 聊天入口仍待验收。

CLI03 Grok ACP 停止与继续。src/grok_client.rs 在流式回合中发送 session/cancel 通知，使用固定版 server/drivers/acp/grok-signals.ts 的 ctrl_c 标记。tests/grok_protocol.rs 在子进程输出部分文本后触发停止，检查通知的会话归属、无请求编号、取消确认以及下一轮仍使用同一会话。另以拒绝响应停止的进程验证本地五秒期限和强制结束。此期限为 NexMind 的实现选择，尚无真实 Grok CLI 或桌面按钮验收。

CLI03 Grok 新会话模型选择。对照 reference/server/drivers/acp/grok.ts configureSession，src/grok_client.rs 检查 session/new 返回的 currentModelId，相同则复用，不同则先等待 session/set_model 确认。子进程启动时移除 XAI_API_KEY，避免订阅 CLI 意外使用 HTTP 计费凭据。tests/grok_protocol.rs 验证切换成功后才能开始首轮、已选模型跳过切换、未知模型返回原始错误和该账号宣告的可选模型。此记录仅覆盖 ACP 协议层，限定工具配置的会话与真实账号仍待验收。

CLI03 Grok ACP 历史加载。对照 reference/server/drivers/acp/load-replay.ts，src/grok_client.rs 使用原生 sessionId、cwd 调用 session/load。在目标会话有回放且两秒静默时结束等待，随后确认模型；迟到的 load 响应按请求编号过滤。tests/grok_protocol.rs 启动独立夹具，验证回放文本不会进入下一轮、恢复后的 prompt 仍发往同一会话，另验证不支持 load 的错误可见。此项是传输层恢复证据，SQLite 绑定、重启后的桌面体验及真实账号未验收。

CLI03 Grok 私聊的 SQLite 绑定。src/native_sessions.rs 复用 Claude 分支父节点检查，保留原 Claude 表并为 Grok 单独存储原生编号。src/grok_client.rs 在有效的已完成父回合上加载原生会话并发送最新输入，首次会话使用活动历史；领取绑定后中断不会复用可能已推进的原生历史。tests/grok_protocol.rs 两轮分别重新打开 SQLite 并启动新 ACP 子进程，断言第二轮加载第一轮的原生编号。此回放覆盖工作区 API 和协议夹具；服务与桌面聊天入口、真实 Grok 登录仍待验收。

CLI03 Grok 私聊分支和停止后重建。src/grok_client.rs 从工作区的实际角色与文本生成 ACP 输入，续聊传递系统指令和末条输入，新会话传递所选分支历史。tests/grok_protocol.rs 五轮分别重开数据库并启动独立协议对端；用 edit_bot_text 编辑旧消息后，捕获的新 prompt 含共同祖先、排除旧分支；取消后的下一轮新建原生会话并重建活动历史。对照依据为参考版 Grok buildPromptText 与 ACP session/load。实测层级为 Rust 工作区和模拟 ACP 进程，真实模型、图片及桌面入口另验。

CLI03 Grok 图片输入编码。对照 server/drivers/acp/core.ts 与 grok.ts 的 grokAcceptsUnadvertisedImages，src/grok_client.rs 将当前用户输入的内嵌图片转成 ACP image 块，保留 MIME 和 base64 数据；历史图片不随新回合重复传输。握手显式支持图片，或 grokShell 为真且版本符合 1.0.25 起的 1.0.x 时发送图片，其余情况下，当前输入带图会中止发送并提示升级 CLI 或移除图片。Rust 消息构造测试覆盖五种握手组合。此项没有实际导入桌面附件或调用真实视觉模型。

CLI03 订阅认证握手核对 server/drivers/acp/core.ts 和 grok.ts。实际 Rust 子进程夹具覆盖优先 cached_token、仅有 grok.com 时选用该方法、没有可用订阅认证方式、登录已过期四种情况。src/grok_client.rs 在认证完成后才允许打开会话，协议错误向调用方传递。对照握手的附件检查也修正了当前图片不受支持时的行为。真实账号、本地注入模型及瞬时网络错误后的握手重试仍待验收。

CLI03 Grok 握手瞬时故障。对照 reference/server/drivers/acp/rpc-error.ts 的 retryTransient，src/grok_client.rs 对 authenticate 与 session/new 的可识别瞬时服务、网络错误各重试一次。tests/grok_protocol.rs 注入认证阶段 SSL EOF 和建会话阶段 503，断言各自使用新 JSON-RPC 编号、相同方法及参数并恢复成功；登录过期场景仍要求调用方收到原始拒绝原因。仅协议子进程验证，尚未进行真实账号断网恢复实测。

CLI03 Grok 原生历史缺失。对照 reference/server/drivers/acp/rpc-error.ts 的 acpMissingSession，src/grok_client.rs 对 session/load 返回的 -32602 匹配本次请求的原生编号，确认缺失后新建会话并选用 SQLite 中的活动分支历史。其余未识别的 invalid params 仍返回错误。tests/grok_protocol.rs 第六轮用独立进程模拟已移除原生会话，断言先 load 再 new 并继续回合。真实账号及桌面入口仍待实测。

CLI03 Grok ACP 错误反馈。对照 server/drivers/acp/rpc-error.ts，src/grok_acp.rs 从已知 JSON-RPC 文本字段提取原因、服务和方法，使用工作区现有凭据脱敏规则并限制到 1500 个 UTF-16 单元。单测用嵌套供应商错误、模拟密钥、无关私有字段和超长非 BMP 文本核对信息保留与截断。消息解析与协议子进程已纳入测试，真实 GUI 错误回放仍待实测。

CLI03 Grok 订阅与 xAI HTTP 凭据隔离。核对 reference/server/drivers/acp/grok.ts 的 transformEnv 后，src/grok.rs 将版本、登录探测和 ACP 会话启动统一使用订阅子进程环境。Windows Axum 服务携带测试用 XAI_API_KEY，独立 CLI 夹具在 --version 和 models 两个入口断言变量不存在，并完成缺少登录、刷新成功、撤销及离线四项回放。[隔离回放](evidence/grok-login-key-isolation.json)。真实订阅账号仍待验收。

CLI03 Grok 工作区停止后的后台清理。对照 server/drivers/acp/background-work.ts，src/grok_client.rs 在工作区回合返回 cancelled 后检查 close 能力，发送 session/close；单次等待最多十秒，失败再试一次，无法关闭时结束 CLI 进程。tests/grok_protocol.rs 的 SQLite 私聊子进程回放检查取消确认后确实收到两次关闭请求（第一次返回 busy），第二次带正确原生编号并成功；后续回合可继续。非请求回合自动唤醒和真实 Grok 后台任务仍待实测。

UI01 聊天侧栏搜索入口。对照 reference/src/components/Sidebar.tsx 与 SidebarSimpleTop.tsx，src/desktop.rs 在默认聊天布局的新增按钮旁显示搜索图标，按需展开输入框。Windows GPUI 实际点击后直接键入 Garden，Escape 清空并收起，随后无鼠标操作按 Enter 重新打开并键入 Again；查询文字、匹配结果和空态随之变化。[默认布局](evidence/chat-replay-simple/searchcollapsed.png) · [已输入](evidence/chat-replay-simple/searchquery.png) · [Escape 后](evidence/chat-replay-simple/searchescape.png) · [键盘重开](evidence/chat-replay-simple/searchfocus.png)。此证据覆盖 NexMind 操作和固定源码对照，原版同步键盘回放与新版整页并排图仍待补验。

UI01 侧栏消息命中跳转。固定版 Sidebar.tsx 通过 SearchResults 的 onLanded 清除查询并收起搜索框。src/desktop.rs 在定位成功后执行对应更新，跳转失败保留查询。Windows GPUI 实测输入 TULIP76，点击匹配的消息摘要后定位到原消息并突出显示，侧栏恢复会话列表，重新点搜索时输入框为空。[搜索命中](evidence/chat-replay-simple/searchhitbefore.png) · [跳转后](evidence/chat-replay-simple/searchhitlanded.png) · [再次打开搜索](evidence/chat-replay-simple/searchhitreset.png)。此项实测覆盖成功路径；原版同数据全页并排验证仍未完成。

UI01 搜索入口更新后重跑首组操作。使用 Review 与 Writer 两个机器人和 Writer 的 36 条交替消息，Daylight、1536×864 逻辑尺寸、150% 缩放。逐像素核实左图与上一版已归档的原版帧相同，右图为本轮重新启动 GPUI 并依次点击 Writer、打开详情、Escape 关闭和 Enter 重开的 2304×1296 实拍。两边均保持底部第 036 条消息可见。侧栏顶部的搜索与新增入口已对齐，机器人头像、用户气泡颜色、资料内容和底部入口仍有可见差异。原版左图复用了固定版本实拍，本轮未重新执行原版搜索键盘操作。[进入聊天](evidence/chat-replay-simple/writer-sidebar-update.png) · [打开详情](evidence/chat-replay-simple/detail-sidebar-update.png) · [关闭](evidence/chat-replay-simple/closed-sidebar-update.png) · [键盘重开](evidence/chat-replay-simple/keyboard-sidebar-update.png)。

UI01 私聊用户消息气泡。在固定源码运行 userBubbleTone 核对全部 12 个机器人颜色的 Simple 模式背景和文字色，src/appearance.rs 按备份还原外观、团队成员颜色及默认 blue 的顺序读取，src/desktop/appearance.rs 原生绘制。Windows 新建 Writer 回放数据并明确设为参考样本的 cyan，进入聊天后两端消息区域均检测到精确 #008094 实心像素（参考 56797、原生 76743；区域颜色相同，气泡几何仍有差异）。[并排原图](evidence/chat-replay-simple/writer-bot-color.png)。颜色偏好开关、暗色桌面回放和头像仍待验证。

UI01 私聊气泡颜色偏好。对照 AppSettingsRows.tsx 与 user-bubble-preference.ts，默认启用机器人配色，src/appearance.rs 保存工作区偏好，src/desktop/appearance.rs 提供外观菜单开关。Windows GPUI 实拍：Writer 的 cyan 气泡在关闭后立即从 #008094 变成 Daylight 的 #1c1c1c；关闭应用并重新打开同一工作区仍为主题色，再启用后恢复 cyan。四帧取同一区域均检出 76743 个对应色像素。[开关](evidence/chat-replay-simple/bubbleprefmenu.png) · [关闭](evidence/chat-replay-simple/bubbleprefoff.png) · [重启](evidence/chat-replay-simple/bubbleprefrestart.png) · [再启用](evidence/chat-replay-simple/bubbleprefon.png)。原版入口位于应用设置，完整设置布局及暗色仍待对照。

UI01 Simple 消息几何。按 reference/src/components/chat-bubble.ts 的 15/22 排版、12×7 内边距及组间间距调整 src/desktop.rs。Windows 150% 实拍，取 Writer line 023 的青色实心范围（物理像素，边界计入）：原版 192×52，旧版 205×63，本轮 193×54。右边界由 x=2069 对齐至原版 x=2080，相邻两条用户消息的顶部间距由 150 对齐至 156；本轮顶部 y=105，原版 y=121，垂直锚点仍差 16 像素。保留三版测量与本轮原图。[实心区域边界](evidence/chat-replay-simple/writer-bubble-bounds.json) · [原版与 GPUI](evidence/chat-replay-simple/writer-geometry.png)。

UI01 聊天底部锚点。固定版 ChatView.tsx transcript 的 gap 只在相邻行之间生效。GPUI 移除末行多余的半行间距，保持输入框位置不变。Windows 150% 对照同一条 Writer line 023，青色顶部在进入聊天、打开详情、Escape 关闭时均为原版 y=121、NexMind y=117，较上一轮 y=105 缩小 12 个物理像素。三种状态间阅读位置稳定，仍差 4 像素。[聊天](evidence/chat-replay-simple/writer-anchor.png) · [详情打开](evidence/chat-replay-simple/detail-anchor.png) · [详情关闭](evidence/chat-replay-simple/closed-anchor.png)。

### Simple 私聊输入框的收件人与草稿

对照固定参考版的 `src/components/composer-simple.ts` 与 `Composer.tsx`，Rust 实现在 `src/desktop/composer.rs` 和 `src/desktop.rs`。桌面首次打开 Review、选择 Writer、输入草稿、切回 Review、再打开 Writer。实际窗口逐次显示对应机器人名，Writer 的未发送文本在返回后保留。[四步输入框截图](evidence/chat-replay-simple/recipient-draft.png)；[Writer 同尺寸并排截图，左为原版](evidence/chat-replay-simple/writer-recipient.png)。此记录覆盖空闲私聊，聊天页整体视觉和交互继续保持部分通过。桌面二进制编译通过，全套测试 150 项通过、2 项显式跳过，另有 Codex NDJSON 和 Grok ACP 协议回放通过。已登记场景通过数维持 124/156。

Simple 私聊引用回复。原版依据为 `src/components/composer-simple.ts` 的空闲 replying 分支及 `src/locales/zh.json` 的 composer.placeholder.reply。NexMind 在 `src/desktop/composer.rs` 与 `src/desktop.rs` 同步所选会话的引用和运行状态。Windows GPUI 实测在 Writer 消息上打开右键菜单、选择回复，输入框获焦并显示“回复…”，按 Esc 后恢复“给 Writer 发消息”。[操作前后输入区](evidence/chat-replay-simple/quote-escape.png)。本次对照依据是原版源码，未新增原版同操作截图。全套测试 150 项通过、2 项显式跳过。聊天页仍部分通过。

Simple 输入区发送与停止按钮。原版 `src/components/composer-simple.ts::slotColors` 和 `src/lib/bot-button.ts` 使用机器人气泡的底色及前景色。NexMind 的 `src/desktop/composer.rs` 已接入机器人配色。Windows Daylight 实测选择 cyan 的 Writer 并输入草稿，发送按钮所在输入区有 1506 个像素为预期的 #008094。[实际输入区](evidence/chat-replay-simple/writer-send-color.png)。停止、按下、悬浮和 Midnight 尚缺本轮截图，聊天页保持部分通过。桌面构建成功，150 项测试通过、2 项显式跳过。

Grok Build CLI 的常规回合入口已接通。参考版 `server/drivers/builtIn.ts` 注册 GrokAgentDriver，启动与会话协议依据 `server/drivers/acp/grok.ts`。NexMind 在 GPUI 机器人详情增加引擎选择、模型探测和本机缺少 grok 的提示，按机器人的 SQLite 选择在桌面与 headless worker 分派到 ACP。流式片段使用有界异步通道。实现见 `src/desktop/panel.rs`、`src/desktop.rs`、`src/codex.rs`、`src/headless.rs`、`src/grok.rs`。协议回放新增引擎选择重启后保留、与 Claude 切换互斥、非法选择事务回滚验证。desktop 全套 150 项通过、2 项显式跳过，独立 Grok 测试通过。本机 PATH 未发现 grok；真实订阅、两端经常规入口回放及页面截图仍待验，覆盖数维持 124/156。

本地 CLI 私聊与 HTTP 凭据分离。核对 reference/server/drivers/builtIn.ts 的本机驱动注册及 branch 测试，修正 GPUI 的后台队列、启动恢复和编辑重发入口。根据实际待处理会话的机器人持久化引擎决定是否需要 HTTP 凭据。Windows 隔离工作区预设失效的 HTTP 凭据引用，Writer 使用 Grok 且本机没有 grok。实际桌面按 Enter 后消息入库一次，job_runs 为 bot-2 的 provider_error，页面显示“未找到 Grok Build CLI，请检查本机路径”和重试按钮。[桌面故障回放](evidence/grok-queue-missing-cli.png)。tests/grok_protocol.rs 另验证任务继承主机器人引擎、从任务切换引擎及清除选择。真实 Grok 登录回合、该配置下编辑消息与重启恢复的桌面回放仍待验收。桌面测试 150 项通过、2 项跳过，登记通过数维持 124/156。

Windows GPUI 启动恢复与去重实测。关闭桌面后在隔离 SQLite 私聊队列置入一条 Writer 消息，保留无法读取的 HTTP 凭据引用，选用本机已登录 Codex。第一次以旧模型 gpt-5.4 回放，队列成功领取，回合以 provider_error 结束。随后以本机目录的 gpt-6.1-sol 和新标记 RESTART913 重跑，启动 GPUI 后无需点击发送，job_runs 第 3 条为 bot-2/done，收到“RESTART913.”。再次关闭并启动同一工作区，回合总数仍为 3，待发队列为 0，回复正文恰有一条。[第二次重启后的 Writer 私聊](evidence/codex-cli-windows/queue-second-restart.png)。队列初态由 SQLite 测试夹具构造，领取、模型调用、保存与重启均通过真实桌面入口。该补充验证不增加已登记场景分子。

Windows GPUI 编辑并重新发送。沿用 HTTP 凭据失效的隔离 Writer 私聊，右键已完成的用户消息，选择“编辑并重新发送”，在原文后加入新指令，点击“重新发送”。本机 Codex 完成回合并返回 EDIT714。SQLite 中原请求 40、新请求 42 同以 39 为父节点，原回复 41 和新回复 43 分别归属 40 和 42。桌面点击 1/2、2/2 两侧箭头，分别显示 RESTART913. 与 EDIT714。[两个活动分支的实际截图](evidence/codex-cli-windows/edit-branches.png)。对照原版 server/branching.test.ts 的编辑分支行为，本轮已补验该凭据条件下的编辑重发。分支搜索与导出沿用各自验收记录。

编辑重发的并发保护。GPUI 打开对话框时记录当时的活动叶节点。确认时持有会话锁，将叶节点检查、创建分支和登记回复回合放在同一 SQLite 事务内。第二个窗口在回复中提交，或在回复完成后从旧对话框提交，都不会额外创建分支或回合。实现位于 src/branches.rs 和 src/desktop/branches.rs。新增双连接回归 edited_turn_claims_once_and_rejects_a_stale_dialog 验证两种时序，最终仅 1 个回合、3 条消息。desktop 全套 151 项通过、2 项显式跳过。原版 reference/server/branching.test.ts 另要求 HTTP sendId 重试返回同一回执及负载冲突 409，此处仅验证桌面事务，HTTP 验收待补。

HTTP 编辑重发与回执。参考 server/routes/bot-messages.ts 的编辑路由及 server/branching.test.ts。Axum POST /api/bots/{bot}/messages/{message}/edit 对用户文本创建兄弟分支，在一次 SQLite 事务内登记消息、sendId 和回复回合。匹配回执先于忙检查，核对正文、父节点及引用。tests/service_stability.rs 的真实服务并发 POST 及进程重启验证 202、相同回执、异文 409、只创建一个分支与回合。隔离副本使用本机 Codex gpt-6.1-sol 回放，连续提交相同编辑返回 202/dm-44，新增一个 done 回合，正文为 HTTP361。desktop 全套 152 项通过、2 项跳过；末次错误映射调整后专项回归通过。原版 dataContext、特殊发送者及模型可用性前置检查仍待逐项对照；原页面覆盖数维持 124/156。

活动分支 HTTP 与桌面互通。参考 server/routes/bot-messages.ts、store.ts 的 setActiveLeaf 及 branching.test.ts。Axum POST /api/bots/{bot}/active-branch 接收 messageId、可选 threadId，复用 GPUI 的 SQLite 选分支逻辑，返回分支末条消息的对外 ID。真实服务测试验证回合中 409、不存在的消息 404、失败时保留活动路径、更换分支后重开 SQLite 仍生效。Windows 隔离 Writer 私聊通过 HTTP 选择 dm-40，返回 dm-41，随后打开 GPUI 显示 1/2 和 RESTART913.。[桌面实测](evidence/codex-cli-windows/api-selected-branch.png)。原版 task.rewound 的独立标记和已打开窗口实时同步仍待核对。desktop 全套 153 项通过、2 项跳过。

活动分支实时同步与会话复位。Windows GPUI 保持 Writer 聊天页打开并停在末尾，HTTP 从 1/2 选择另一分支，接口返回 dm-43。无需重新选择机器人，侧栏预览与聊天正文均更新为 EDIT714，版本按钮为 2/2。[实时切换截图](evidence/codex-cli-windows/api-live-branch.png)。对照 reference/server/routes/bot-messages.ts、fresh-start.ts 和 index.ts 的 rewound 行为，SQLite 在分支选择事务内记录任务复位标记，下一回合登记时清除本会话的 Codex、Claude、Grok 恢复游标并消费标记。服务回归覆盖工作区重开后标记为 true，下一回合启动时清除。153 项测试通过、2 项跳过。上滚阅读与定位搜索结果时的同步仍待回放。

开始新的上下文。参考 server/fresh-start.ts、server/routes/bot-messages.ts 及 ChatMoreMenu.tsx。GPUI 私聊“更多会话操作”及 Axum start-fresh 在当前分支保留旧消息并写入 compaction.fresh 分隔行。下一回合读取分隔行后的消息，保留机器人系统设置；沿用 rewound 消费路径清除旧的原生会话游标。真实服务测试涵盖空会话、忙时 409、重复调用、重开 SQLite 和切换回未重置分支时的 prompt。Windows 实测从 Writer 更多菜单执行，原回复 EDIT714 仍显示，分隔行出现在末尾。[窗口截图](evidence/chat-replay-simple/fresh-divider.png)。全套 154 项通过，2 项跳过。详情页与输入区上下文菜单的对应入口、真实模型回合和双端视觉对照仍待验收。

CHAT03 部分通过。Windows 隔离工作区以本机已登录 Codex gpt-6.1-sol 回显随机测试词，向 start-fresh 提交后得到分隔行 dm-47。重启 Axum 后问及该词，真实回复为 UNKNOWN。SQLite 确认前后 Codex 会话 ID 不同，旧回复仍在活动路径。GPUI 详情已接入查找与开始新的上下文，复用更多菜单的禁用条件和处理函数。输入区入口和详情的双端实测待补。登记分母新增 1 个场景，全项目盘点继续。

CHAT03 私聊输入区。固定参考版 Composer.tsx 和 ComposerContextMenu.tsx 在输入区控制按钮中提供上下文菜单，Windows 原生实现见 src/desktop/composer.rs。实测选择 Writer、点击输入区上下文按钮、执行开始新的上下文、再次打开菜单；分隔行和旧消息同时可见，重复操作已禁用。[重置后的输入区菜单](evidence/chat-replay-simple/composer-context-after-reset.png)。当前覆盖无用量读数的私聊状态，真实用量、压缩操作、群聊和多端视觉仍待验收。154 项测试通过、2 项显式跳过。

Codex 私聊上下文读数。对照 server/drivers/codex.ts 的 thread/tokenUsage/updated，用最后一次模型调用的 inputTokens 和 modelContextWindow。src/codex.rs 按回合存入 SQLite，GPUI 打开菜单时查询活动路径最近一次完成回合的读数；新分隔行屏蔽其前的记录。tests/codex_protocol.rs 覆盖错误会话和错误回合的读数、重复计算缓存输入风险、其他 Bot 隔离、重启和重置。真实 Codex 两轮分别返回 19707/475000、19711/475000，重开桌面菜单显示第二轮为 4%。[实际菜单](evidence/codex-cli-windows/context-reading.png)。154 项测试通过、2 项跳过。百分比环、其他引擎、群聊与进阶明细仍待验。

Claude Code 私聊上下文读数。按 reference/server/drivers/claude-billing.ts 和 claude.ts 的单次模型调用口径，在 src/claude_turn.rs 合并 message_start 与 message_delta 的新输入、缓存读取和缓存写入。下一次调用重新计数，输出 token 不进入上下文读数，CLI 返回匹配模型窗口时一并保存。真实本机 Claude 可执行文件连接本地模拟 Anthropic Messages 服务，连续两轮均报告 10+75+25=110，窗口 1000000。实际重开 GPUI 后菜单显示 110/1000000。[协议结果](evidence/claude-context-protocol.json)；[桌面截图](evidence/claude-context-menu.png)。155 项测试通过、2 项跳过。在线 Claude 订阅验证待实测，已登记场景通过数保持 124/157。

Grok ACP 上下文占用。固定版 server/drivers/acp/session-reports.ts 的 readUsage 接受 usage_update 的 used/size 及嵌套 usage，size 无效时仍保留有效的已用量。src/grok_acp.rs、grok_client.rs 和 native_sessions.rs 将成功回合的最后有效读数与原生会话绑定在同一事务中保存。独立 stdio 进程回放验证平铺、嵌套、无效值与其他会话交错时最终读到 61/128；单测验证窗口未知及不将 inputTokens/outputTokens 当作上下文。desktop 全套 155 项通过、2 项显式跳过，随后新增的边界单测单独通过。真实 Grok 账号与桌面读数尚待实测，登记通过数保持 124/157。

群聊会话输入区的成员上下文菜单。对照 reference/src/lib/context-usage.ts 的 roomContextReadings 与 reference/server/room-context.ts，src/desktop/composer.rs 按频道成员顺序列出当前讨论的读数，没有读数时显示空态；src/codex.rs 使用会话 ID 和成员 ID 限定读取。新增双频道双成员 SQLite 回归验证同一 Bot 的 12/100 与 73/100 分开显示、成员顺序及默认十分钟过期。157 项测试通过、2 项显式跳过，桌面二进制编译通过。本轮为存储及组件接入；真实群聊窗口、同引擎成员替换、低内存及保温时限、成员压缩和频道主信息流入口仍待复验。仍计 124/157 个登记场景通过。

频道主信息流的成员上下文入口。固定版 room-feed/FeedComposer.tsx 将频道成员上下文传给 RoomComposer，讨论正文的 GroupView 也使用该组件。NexMind 的 desktop/room_feed.rs 与 desktop/composer.rs 现复用同一原生按钮和菜单。Windows GPUI 从侧栏打开 Work，在主信息流输入区展开菜单，依成员顺序显示 Writer 72%、Review 24%。两条读数由隔离 SQLite 夹具提供，已核对显示的成员、顺序及百分比。[主信息流窗口](evidence/room-feed-context.png)。桌面编译成功，157 项测试通过、2 项显式跳过；真实群聊引擎回合、进度环及成员压缩仍待验收。

真实群聊 Codex 回合。隔离 Work 频道通过 Axum 点名 Writer，用本机已登录 gpt-6.1-sol 收到 ROOM417，job_runs 的执行成员为 2，状态 done，实际上下文 19713/475000。[窗口用量](evidence/codex-cli-windows/room-context.png)。同时修复频道主信息流一律要求 HTTP 凭据的问题：src/room_feed.rs 在创建讨论的事务内验证实际路由成员及决策引擎，纯本地 CLI 路由可以创建；需 HTTP 的路径在提交前拒绝。隔离配置保留失效 HTTP 凭据，Windows GPUI 从频道输入区按 Enter 发起讨论，Writer 在 roomtask-1 实际回复 FEED826。[新讨论与真实回复](evidence/codex-cli-windows/room-feed-offline.png)。桌面编译成功、157 项测试通过、2 项显式跳过。讨论标题与身份控件存在重叠，已记录为视觉差异，未将该页面计入全通过。

频道讨论标题修复复验。固定版 ThreadPanelHeading.tsx 将当前讨论名放在讨论面板，频道身份由信息流显示。src/desktop.rs 现将两者分别放在对应面板。Windows 2304×1296、144 DPI，重启后从 Work 的 FEED826 信息流条目进入，右侧显示讨论标题、操作入口与已保存的 Writer 回复，左侧保留频道详情入口。此前记录的身份与标题重叠已消除。[修复后窗口](evidence/codex-cli-windows/room-fixed-header.png)。此次为原版源码核对和原生窗口实测，待相同夹具双端截图核对菜单、窄窗与键盘焦点。登记通过率保持 124/157。

聊天 Markdown 导出对照。固定版 src/lib/export-transcript.ts 将选项卡的标题、副标题、选项与已选状态写入 Markdown。src/export.rs 已通过统一历史读取路径导出原生问题卡、例程卡及恢复的卡片，维持活动分支及 SQLite 快照边界。export::tests::full_snapshot_streams_to_file_without_later_rows_or_other_threads 实际生成频道 Markdown，核对 110 条历史记录的顺序、未闭合代码围栏后的卡片、含反引号的选项与已选标记，并排除快照之后的消息和其他会话。桌面复制与保存对话框仍待同条件回放，本次未提升登记通过率。

Markdown 工具活动与媒体。对照固定版 src/lib/export-transcript.ts，src/export.rs 现在将原生历史中的 MCP 调用显示为工具名，只读取历史记录里的 server.tool。结构化附件、失败工具活动和截屏说明由 restored_media_exports_display_names_and_activity_without_storage_data 验证，覆盖含查询令牌的 URL、data URI 和带反引号的文件名。备份恢复当前仅导入部分消息元数据，该格式测试未覆盖真实媒体备份恢复；用户消息内嵌附件标签的解析、桌面复制和保存仍待验收。登记通过率保持 124/157。

频道讨论桌面复制与保存实测（Windows，2304×1296，144 DPI）。对照固定版 ThreadPanelHeading.tsx，打开 Work → FEED826 → 更多会话操作 → 复制 Markdown，读取系统剪贴板，确认标题、User 指令及 Writer 的 FEED826 回复，未混入相邻讨论 ROOM417。重启后重复同一路径选择保存，系统另存为对话框预填 writer-reply-only-feed826-transcript-2026-11-27.md。保存到新的临时文件并逐字符比较，两份内容仅导出时间允许变化。原生文件对话框遵循 Windows 文件选择习惯。实现位于 src/desktop.rs 的 Chat::export 以及 src/export.rs。[菜单截图](evidence/codex-cli-windows/room-copy-menu.png) · [剪贴板正文](evidence/codex-cli-windows/room-copy.md) · [保存文件](evidence/codex-cli-windows/room-save.md)。频道讨论该操作已有桌面交互证据，原版同条件菜单截图仍待补齐。

频道讨论标题菜单。固定版 ThreadPanelHeading.tsx 与侧栏共用 roomThreadRowActions。GPUI 的讨论标题更多菜单与列表右键菜单现共用 src/desktop/room_threads.rs 的 room_menu_actions，提供重命名、完成或重开、置顶、归档和有其他讨论时删除。Windows 2304×1296、144 DPI 打开 Work → FEED826 → 更多 → 置顶，再次展开后显示取消置顶，侧栏和信息流同步标记；退出桌面后 SQLite 核对当前讨论 pinned=1，其他讨论 pinned=0。[操作菜单](evidence/room-discussion-actions.png) · [置顶后](evidence/room-discussion-pinned.png)。其余菜单项未逐项桌面回放，标题副标题及同条件原版截图仍待验收。登记通过率保持 124/157。

频道讨论标题与重新打开。对照固定版 ThreadPanelHeading.tsx，src/desktop.rs 在频道信息流的讨论面板显示讨论标题及所属频道，完成后副标题显示操作者和本地完成时间，并出现重新打开按钮。Windows GPUI 从 Work 的 FEED826 讨论更多菜单标记完成，核对标题、侧栏和信息流，再直接点击标题栏重新打开。频道副标题恢复，原消息仍在，退出后 SQLite 的 closed 为空且原置顶值仍为 1。[完成状态](evidence/room-completed.png) · [重新打开](evidence/room-reopened.png)。本次核对固定版源码，原版同条件截图、相对时间格式和窄窗仍待验收。登记通过率保持 124/157。

频道标题相对时间。对照 SidebarThreadRow.tsx 的 threadUpdatedLabel 和 stampClock，频道完成副标题与收件箱已完成会话共用时间格式，四舍五入至秒，45 秒转分钟，满七天显示本地日期与时间。Windows 桌面将 FEED826 标为完成后，保持该窗口静置约 64 秒，副标题自行由“刚刚”变为“1 分钟前”。[刚完成](evidence/room-relative-start.png) · [静置后](evidence/room-relative-minute.png)。relative_labels_follow_rounded_thread_clock_boundaries 覆盖未来时间、无效时间及秒、小时、天、七天边界。桌面构建成功，159 项测试通过、2 项跳过。该页面的原版同条件截图和窄窗仍待验收，登记通过率 124/157。

频道讨论自适应导航。固定版 ForkPanel.tsx 在并排布局右上角显示关闭按钮，在原位打开讨论时于标题左侧显示返回按钮。src/desktop.rs 已按这两种布局渲染。Windows 144 DPI 回放从 2304×1296 的双栏将客户区缩至 1418×944，保持 FEED826 讨论、Writer 回复和输入区；点击左箭头后返回含 ROOM417、FEED826 的频道列表，输入焦点回到发起新讨论。[并排](evidence/room-split-close.png) · [收窄](evidence/room-medium-back.png) · [返回列表](evidence/room-medium-list.png)。此回放覆盖保留侧栏的中等宽度。小于 768 逻辑像素和原版同条件截图仍待实测，登记通过率保持 124/157。

频道跨越 768 逻辑像素断点。固定版 use-room-feed.ts 随 sidebarInline 决定频道显示模式，App.tsx 在侧栏不再内嵌时关闭独立讨论。src/desktop.rs 现对正在阅读的频道处理同一切换。Windows 144 DPI，从 Work 信息流打开 FEED826，将客户区缩至 898×944 物理像素，窗口显示共享活动会话 Work 及 Writer 的 ROOM417；扩大到 1878×944 后恢复频道列表，两条讨论和置顶标记均在，输入焦点回到发起新讨论。[窄窗共享会话](evidence/under768-room.png) · [恢复列表](evidence/widen-room-feed.png)。本次覆盖聊天区域，打开详情时跨断点及原版同夹具回放仍待核对，登记通过率保持 124/157。

频道详情打开期间跨越断点。src/desktop.rs 在详情关闭后应用待处理的布局切换，src/desktop/room_feed.rs 的频道详情入口接收归还的键盘焦点。Windows 144 DPI，从 FEED826 讨论打开 Work 详情并缩至 898×944；Escape 回到共享 ROOM417，频道身份控件出现焦点环，Enter 直接重新打开详情。带着详情扩大至 1878×944，再按 Escape、Enter，详情从已恢复的信息流重新打开。对照固定版 App.tsx 和 use-room-feed.ts 的视图条件；原版同条件键盘回放仍待验收。[窄窗关闭焦点](evidence/narrow-details-closed.png) · [窄窗重开](evidence/narrow-details-again.png) · [宽窗重开](evidence/wide-details-again.png)。登记通过率保持 124/157。

频道信息流名称入口。固定版 RoomHeader.tsx 的 simple 分支以频道名称打开详情，并在键盘聚焦时突出显示名称。src/desktop/room_feed.rs 将原生详情入口移至名称处。Windows 回放点击 Work 名称打开详情，Escape 返回后名称显示焦点环，Enter 可再次打开同一频道详情。两条讨论仍显示在原阅读位置。[返回焦点](evidence/feed-name-focused.png) · [Enter 重开](evidence/feed-name-reopened.png)。本次为原版源码核对与 NexMind 桌面实测，原版同条件视觉回放仍待完成；登记通过率保持 124/157。

频道成员管理。对照 RoomHeader、ManageMembersPanel 和 nextMemberIds，src/desktop/room_feed.rs 显示前三位成员与溢出数量，点击进入 room_members.rs 的本机成员选择窗口。保留原成员相对顺序，新增成员依候选顺序追加。src/channel.rs 在 SQLite 写事务内检查打开时的名单并拒绝覆盖并发修改，同时更新响应者策略和成员暂停状态。Windows GPUI 点击 Work 的头像入口，取消全部勾选显示至少保留一位并禁用保存，再仅选 Writer 保存；退出后查询数据库确认只有 Writer。[选择](evidence/room-members-edit.png) · [空选](evidence/room-members-empty.png) · [保存后](evidence/room-members-saved.png)。跨连接旧名单拒绝已加入 channel_context_survives_restart_and_invalid_member_rolls_back。远端成员与原版同条件截图仍待核对；登记通过率保持 124/157。

频道成员并发编辑桌面回放。固定版 ManageMembersPanel 对比打开时与当前 memberIds，冲突时保留选择并提示重新打开。Windows GPUI 打开仅含 Writer 的 Work 成员窗口，第二个 SQLite 连接加入 Review。标题头像自动更新，旧窗口保存时显示中文冲突提示，原选择保留；Escape 后重开，Review 与 Writer 均已勾选。src/desktop/room_feed.rs 的头像从已保存名单读取，src/desktop/order.rs 随外部数据库变更刷新，成员选择与详情编辑使用各自的编辑状态。[冲突](evidence/members-conflict.png) · [重开](evidence/members-reloaded.png)。本次验证本机并发，远端成员和原版同条件截图仍待验证；登记通过率保持 124/157。

归档频道成员。参考 ManageMembersPanel.tsx 的候选条件，Windows GPUI 用隔离数据库打开 Work：已归档的 Review 仍作为已有成员显示，可取消选择后保存，重开名单仅见 Writer。src/channel.rs 在同一写事务内核对新增候选是否仍可见，避免旧窗口将已归档机器人重新加入频道；已有归档成员可保留或移除。回归测试 archived_member_can_be_removed_but_not_added_from_a_stale_picker 使用两个数据库连接验证保存结果。[移除前](evidence/archive-member-before.png) · [重新打开](evidence/archive-member-after.png)。原版同条件视觉对照仍待完成，登记通过率保持 124/157。

频道成员选择行。对照固定版 BotPickerList.tsx，src/desktop/room_members.rs 使用左侧头像和名称、右侧圆形勾选标识，点击行内空白区域也可切换。Windows 实测在 Work 中点击 Review 行空白处，勾选消失且计数减为一；点取消后重开，两位成员仍被选中。[取消前](evidence/member-row-unchecked.png) · [重开](evidence/member-row-cancelled.png)。当前头像为本机身份图标，原版角色图像与同条件双端截图仍待核对。登记通过率保持 124/157。

成员选择器钢色光标头像。对照 Avatar.tsx 的 chrome cursor 条件与 steel-body.ts 的像素密度选择。src/appearance.rs 读取恢复的外观或团队颜色；src/desktop/room_members.rs 以 GPUI 加载固定版 src/assets/mausbot-steel 的六个原始 WebP，按绘制尺寸缓存。Windows GPUI 在 144 DPI 下打开隔离 Work 名单，已配置 chrome 的 Writer 显示钢色光标图，普通 Review 仍显示首字母。[实际窗口](evidence/member-steel-cursor.png)。其他配色、身体、裁切照片与列表外入口仍待迁移，登记通过率保持 124/157。

钢色角色跨页面一致性。参照固定版 BotAvatar 身份来源，src/desktop.rs 对私聊任务取所属机器人，panel.rs、room_feed.rs 与 room_members.rs 复用同一组随显示密度选择的原版图像。角色名单在启动与工作区数据变化时读取。Windows 144 DPI，打开 Writer 私聊详情，侧栏、标题、64 逻辑像素详情头像均显示钢色光标；进入 Work 后，成员栏与选择窗口也显示同一 Writer 角色。[私聊三处](evidence/steel-writer-details.png) · [频道成员](evidence/steel-feed-members.png)。其他角色和上传照片仍待实现；登记通过率保持 124/157。

普通彩色光标静态头像。assets/cursor-happy.svg 使用固定版 packages/phone-protocol/src/mascot-bodies.ts 的 cursor 轮廓和 cursor-face-data.ts 的 happy 表情几何；src/desktop/panel.rs 按原版 mascot.ts 调色板生成渐变，同色复用缓存。Windows 144 DPI 回放中，橙色 Review 在侧栏、标题、详情、频道成员栏和选择器中均使用光标头像，钢色 Writer 保留原图。[私聊详情](evidence/color-cursor-detail.png) · [成员窗口](evidence/color-cursor-members.png)。此次验证静态普通配色；动态表情、自定义颜色、其他形体、上传图片及同条件原版视觉对照仍待验收，登记通过率保持 124/157。

自定义光标颜色。固定版 Avatar.tsx 以合法的六位十六进制身体颜色覆盖命名颜色及 chrome。src/appearance.rs 与 desktop/panel.rs 已支持该优先级，至多保留 64 种自定义色的图像缓存。Windows 144 DPI 以 Writer 的 chrome + #27B689 实测，发现 GPUI 0.2.2 的 SVG 路径直接把 RGBA 传入 BGRA 渲染；修复后详情图中实测 37 个像素精确匹配 RGB(39,182,137)。上一条记录中的橙色 Review 是红蓝通道互换造成的显示偏差，旧图仅保留为修复前证据。[颜色复验](evidence/custom-cursor-color.png)。动态表情、自定义面色、其他形体与跨平台实测仍待完成，登记通过率保持 124/157。

十种基础身体与面色。依据固定版 mascot-bodies.ts 中各形体的轮廓、缩放及面部锚点，assets/mascot-bodies 和共用表情模板支持 cursor、blob、circle、squircle、capsule、drop、shield、hexagon、diamond、star。src/appearance.rs 读取 SQLite 身体、面色、配色；GPUI 按三者缓存静态图像。Windows 144 DPI 实测 Writer 青绿星形黑面及 Review 紫色圆形白面，两种形体均在侧栏、标题和详情显示。[星形](evidence/shape-star.png) · [圆形](evidence/shape-circle.png)。其他形体尚未逐一桌面回放，材质、动态表情、雕刻及对象身体、照片仍待验收。登记通过率保持 124/157。
Windows 原生详情形体验收。保持 Writer 会话和详情面板打开，在隔离数据库依次切换十种基础身体；桌面窗口持续运行，逐次截取相同位置。144 DPI、2304 × 1296 客户区的十张详情头像裁片均不同，已逐一检查轮廓和面部可见性。[十种静态形体实测](evidence/shape-matrix.png)。本次验证配置热更新和详情渲染；原版同条件截图、编辑入口与动态表情仍待回放。登记场景维持 124/157。
UI01 四帧再验。复用固定版同尺寸实拍；NexMind 新建 Daylight、cyan、Writer 36 条交替消息的隔离配置，在 2304×1296、150% 窗口依次选择 Writer、打开详情、Escape 关闭、Enter 重开。两侧第 036 条始终可见，关闭后标题按钮显示焦点环且可直接重开。详情右上关闭按钮已改为叉号并保留说明提示。侧栏首行位置、详情选项排列、输入区控件和标题工具仍有差异。功能与交互部分通过，视觉待修复，维持 124/157。[四帧并排实拍](evidence/chat-replay-simple/chat-four-states.png)。
UI01 侧栏收件箱。按固定版 SidebarInboxRow.tsx 的 Simple 模式实现 48 逻辑像素按钮、36 像素圆底、16 像素图标、10 像素文字间距与独立计数徽标（上限 9+）。Windows 150% 对照后将原生收件箱整体下移 8 逻辑像素，复测同一入口可打开并关闭面板。保留原版实拍与最新原生裁片；机器人行缩进、顶栏和有未读计数的视觉状态仍待核实。[原尺寸侧栏对照](evidence/chat-replay-simple/inbox-row-geometry.png) · [打开收件箱](evidence/chat-replay-simple/inbox-row-open.png)。登记场景维持 124/157。
UI01 机器人行。固定版 Sidebar.tsx 的 hasThreadList 会检查非例程子会话、项目和搜索条件，thread-preferences.ts 还按模式控制会话树。NexMind 已移除只有主会话时的空箭头与缩进；右键可创建首个会话或文件夹。Windows 实测 Writer 右键新建会话后自动展开，连续点击箭头可折叠、重开，Review 保持无箭头。[四步回放](evidence/chat-replay-simple/bot-child-states.png)。模式偏好、例程过滤与有文件夹时的菜单视觉仍待对照，登记场景维持 124/157。
UI01 Simple 机器人行几何。依据 Sidebar.tsx 的 BotListItem 设置 54 逻辑像素行高、42 像素头像、14 像素标题与 13 像素预览，列表顶部留白 8 像素、行间距 2 像素。Windows 150% 选择 Writer 后按青色区域测量，Review 头像顶部原版 y=194、原生 y=193，Writer 分别为 276、277；原生横向约偏右 1–2 个物理像素。相同窗口下选中背景、消息预览已并排核对，行尾操作和表情仍有差异。[实际裁片](evidence/chat-replay-simple/bot-row-size.png)。登记场景维持 124/157。
UI01 Simple 行尾操作。参考 SidebarThreadLabels.tsx 的 ThreadFoldChevron，非窄窗单会话行提供加号，存在子会话时在行尾显示展开按钮。src/desktop.rs 使用独立命中区域，避免点击加号同时选中下层主会话。Windows 150% 实测从 Writer 直接新建空会话，再选择主会话，底部仍为 Writer line 036。[新建前](evidence/chat-replay-simple/fold-base.png) · [新会话](evidence/chat-replay-simple/fold-draft.png) · [回到主会话](evidence/chat-replay-simple/fold-history.png)。参考版对归档、例程和稍后处理的过滤及焦点显隐仍待复验；登记场景维持 124/157。
UI01 单个子会话归档与稍后处理。固定版 sidebar-thread-labels.ts 的 ownOpen 依据当前主会话、来源、归档时间及延后状态判断是否可展开。src/tasks.rs 从 SQLite 读取例程及导入的 openedBy 来源，src/desktop.rs 按主会话标志判断。Windows 实测 Writer 唯一子会话归档后，箭头恢复为加号，点击可创建另一会话；独立回放将子会话延后至有新动态，箭头也恢复为加号。[归档](evidence/chat-replay-simple/task-fold-archived.png) · [再次新建](evidence/chat-replay-simple/task-fold-next.png) · [延后](evidence/chat-replay-simple/task-fold-snoozed.png)。真实例程、Bot 派发、唤醒时刻与包含文件夹的组合状态仍待回放。登记场景保持 124/157。
UI01 延后与归档跨重启。分别重开上次桌面回放的两个 SQLite 配置，确认延后至新动态的子会话仍隐藏；另一配置中归档条目仍隐藏、后来创建的子会话可展开。再以延后配置的隔离副本将截止时间设为启动后约 35 秒，Windows 同一窗口记录截止前加号、截止后自动变为箭头，点击后原子会话可见。提前设置时刻用于验证已保存截止时间的恢复；未通过菜单选择该短时刻。[五帧侧栏实拍](evidence/chat-replay-simple/task-deadline-restart.png)。登记场景保持 124/157。
UI01 有新动态时唤醒。复现 GPUI 自身启动回合后 SQLite 已清除 snoozed=0、侧栏仍显示加号的问题；相同 SQLite 连接的内部写入不触发 data_version 更新。src/desktop.rs 在回合取得运行记录后同步当前任务缓存。Windows 隔离环境将 Writer 子会话设为有新动态时，修正测试配置中的提供商模型作用域和导入记忆目录标识后，点击重试，通过 Magpie 的 workbuddy/hy4flash 实际收到 WAKE036；job_runs 记录 task-1 完成，桌面可展开该会话且预览与正文均显示实际回复。[真实回复与展开状态](evidence/chat-replay-simple/activity-wake-model.png)。本次覆盖本地发起回合，外部投递仍待桌面回放。登记场景保持 124/157。
UI01 跨进程回合唤醒。Windows GPUI 保持 Writer 的延后子会话打开，在共享同一隔离 SQLite 的独立 Axum 进程向 /api/bots/2/messages 指定 task-1 投递，返回 202。Magpie 的 workbuddy/hy4flash 回复 CROSS036；联查运行记录、回复消息、延后标记得到 task-1、done、CROSS036、NULL。桌面未重启或切换会话便显示回复，侧栏从加号变成展开按钮，展开后可见原子会话。[投递前](evidence/chat-replay-simple/external-wake-before.png) · [收到回复](evidence/chat-replay-simple/external-wake-reply.png) · [展开](evidence/chat-replay-simple/external-wake-tree.png)。本次覆盖本机 Axum 投递；外部 IM 和 Webhook 渠道另行验收。登记场景维持 124/157。
AUTO04 载荷筛选。参考 server/webhook-payload-filter.test.ts 与 webhooks.ts；src/webhook_filter.rs 和 Rust 用例覆盖点路径、数组搜索和下标、标量匹配、首个失配字段。已检查当前服务入口，尚无独立 Webhook 接收监听器；上一轮普通消息 API 的 202 与回复不能作为 Webhook 投递证据。持久化配置、凭据验证、尝试记录、实际投递与重启去重待接入。登记通过率保持 124/157。
AUTO04 Webhook 凭据存储。对照 webhooks.ts 的 endpointId、newSecret、seal、authorize 与 rotateSecret，src/webhook_credentials.rs 实现随机地址标识、SHA-256 恒时摘要比较、AES-256-GCM 密封及工作区独立密钥文件。SQLite 重开测试实际验证相同入口轮换后旧 secret 拒绝、新 secret 通过，读取当前地址用的 secret 保持一致。本次为存储层验收，HTTP 权限、实际投递及桌面入口仍待接入。登记场景保持 124/157。
AUTO04 配置创建与持久化。src/webhooks.rs 对照 webhooks.ts 的创建与 cleanInput，校验本地机器人、频道成员、运行地及等待数，规范化事件列表与有序载荷过滤条件。SQLite 单事务登记配置和凭据。测试通过触发器注入配置写入失败并检查没有遗留地址；成功创建后重开数据库，核对公开配置和凭据验证。HTTP 管理、独立投递监听器、重试及桌面回放仍待接入。已登记场景维持 124/157。
AUTO04 删除与撤销。对照 routes/webhooks.ts、WebhookManager.remove/restore，SQLite 事务撤下活动入口并保留最多 50 份加密删除记录，七天内可恢复原地址。真实 loopback Axum DELETE /api/webhooks/{id} 测试验证浏览器跨站请求 401、删除 200、重复删除 404，以及独立连接立即拒绝旧凭据。SQLite 重开后测试同 Bot 的另一个入口继续可用、撤销恢复同一凭据、过期撤销失败。投递队列取消、尝试记录清理、桌面撤销和独立接收器仍待联调。登记场景维持 124/157。
AUTO04 编辑入口。对照 WebhookManager.update 和 routes/webhooks.ts，受本地控制服务访问检查保护的 PATCH /api/webhooks/{id} 复用创建时的配置与成员校验，在 SQLite 事务中更新目标 Bot 和公开定义。真实 TCP 测试验证改名保留筛选条件、标识及可用凭据，传入 payloadFilter:null 清除条件，无效等待上限返回 400 且此前的名称不变。关闭后取消等待中的投递、桌面编辑及独立监听器仍待联调。登记通过率保持 124/157。
AUTO04 请求解析。对照 webhook-ingress.ts，在 src/webhook_ingress.rs 实现能力地址匹配、路径与请求头凭据优先级、事件与投递标识取值及有界流读取。Axum Body 测试覆盖 JSON 后缀、无效 JSON、空体、重复表单字段及分块超出 256 KiB；路径用例覆盖编码密钥和额外路径段。此处为协议层证据，独立监听、真实队列、重复投递和桌面仍待验证。登记场景保持 124/157。
AUTO04 忽略回执持久化。对照 webhooks.ts 的 admit、appendAttempt 和 remove。src/webhooks.rs 在同一 SQLite 事务内验证当前凭据、读取配置、优先检查事件类型，再判断首个不符的载荷字段。忽略记录包含 202、原因、投递标识和预览，保留最近 2000 条，随 Webhook 删除级联清理。存储回放验证错误密钥不会进入忽略记录，缺事件与字段失配分别登记，随后相同投递 ID 的匹配事件通过筛选；重开数据库核对原因，删除后记录清空。实际 HTTP 收件、排队执行及重启去重仍待联调。登记场景维持 124/157。
AUTO04 默认本地运行投递。通过 Workspace::receive_webhook_delivery 在 SQLite IMMEDIATE 事务内筛选、按入口及 deliveryId 判断重试，并一并创建 routine_runs、新子会话、队列及回执；重试返回原 runId。存储回放验证失配事件不占用身份，成功后重开数据库重投只保留一个运行，另一入口复用相同 ID 会创建独立运行。独立监听器、模型实际执行、频道与固定会话投递、身份容量边界仍待验收。登记场景保持 124/157。
AUTO04 独立监听与真实模型。控制服务支持创建与列举，独立 127.0.0.1 接收器默认端口 8800，可用 NEXMIND_WEBHOOK_PORT 指定。Windows 独立进程实测新建 Writer Webhook、向接收端访问控制 API 得 404、无密钥 POST 得 401、合法投递得 202，workbuddy/hy4flash 在新子会话实际回复 HOOK036。终止服务并以同一数据目录及端口重启，用原 URL 重试相同 ID 返回相同 runId，尝试记录依次为 accepted、duplicate。[真实回放结果](evidence/webhook-local-restart.json)。频道、固定会话、桌面配置和排队中断仍待验收，登记通过率保持 124/157。
同一接收器的第二次独立回放补测 HTTP 边界：错误 JSON 携带无效凭据返回 401，有效凭据返回 400，合法凭据发送 262145 字节返回 413；随后正常事件仍完成模型回合及重启重试。
AUTO04 地址读取与轮换。对照 routes/webhooks.ts 的 address、rotate，本地管理 API 读取原地址并返回 no-store；轮换在一个 SQLite 事务中修改凭据及配置时间。Windows 真实 HTTP 回放核对首次读取地址一致、轮换后原地址立即返回 401、入口标识保持不变，新地址获得 workbuddy/hy4flash 的 HOOK036 回复。重启后读回同一新地址并重试原投递 ID，仍为同一 runId。[实际回放](evidence/webhook-rotate-restart.json)。频道、固定会话与桌面操作尚待验证；登记场景保持 124/157。
AUTO04 排队取消。对照 server/routines.ts 的 cancelQueuedWebhook 与 WebhookManager.update/remove。暂停或删除在同一 SQLite 事务中仅移除对应入口尚未开始的队列项，并将取消原因保存在运行历史 error。真实 Workspace 队列测试创建两个入口，让同一入口的一条投递实际进入 running 后暂停：待执行项变为 cancelled、运行中项能正常完成、另一入口仍排队。删除另一入口后，历史返回删除原因。此次为队列及历史层实测，GPUI 操作仍待回放。登记通过率保持 124/157。
GPUI 运行记录已显示对应中文取消原因。用预置两种取消记录的隔离数据库，从侧栏进入任务与例程，实拍两条记录均显示已取消并分别解释暂停和删除。[桌面实拍](evidence/webhook-cancel-history.png)。此回放验证历史呈现，配置操作仍待单独实测。
AUTO04 管理者试运行。对照 routes/webhooks.ts、WebhookManager.test 与 enqueueWebhook，POST /api/webhooks/{id}/test 通过本地管理访问检查，取第一个配置事件名或 openmaus.test，给每次试运行分配独立 test- 标识。Windows 真实服务回放：暂停入口附带 door=open 过滤；管理者发送 door=closed 获 202，workbuddy/hy4flash 回复 HOOK036，外部有密钥投递在重启前后均获 409。重启后从 /api/routines 读取并核对 byPerson、webhookId、deliveryId。历史来源独立保存；旧数据库首次迁移从仍保留的 Webhook 回执补录。频道 post 的管理试运行按原版拒绝。桌面入口、固定会话、完整频道投递仍待验收。[真实回放记录](evidence/webhook-manual-paused.json)。登记场景保持 124/157。

AUTO04 外部事件任务选择。对照 reference/server/webhooks.ts 的 eventPrompt，隔离接收器未配置固定指令，同时投递相互冲突的 task 与 message，实际模型 workbuddy/hy4flash 回复 TASK037。核对入库指令及事件元数据，重启后以同一投递 ID 重试仍指向原运行。[HTTP 与模型回放](evidence/webhook-payload-task.json)。本次覆盖接收器至模型的路径；登记通过数保持 124/157。
AUTO04 重试身份与容量。对照 routines.ts webhookRunReceipt 和 routine-event-receipts.ts。隔离 SQLite 删除已完成的运行历史，将回执时间分别设为 6 天、8 天前，各次重启后从真实 HTTP 重投；前者返回原运行，后者创建新运行。填充七天内 20000 条回执，重试已知 ID 仍成功，新 ID 获 429 且未写入回执。一条回执过期后重启，以同一新 ID 投递获 202。使用合成时间和容量夹具，首次模型回复来自 workbuddy/hy4flash。[历史裁剪回放](evidence/webhook-pruned-history-retry.json)；[容量回放](evidence/webhook-retry-capacity.json)。保持 124/157。
AUTO04 逾期未完成及写入失败。隔离库置运行状态为 waiting 并将回执时间置零，重启后真实 HTTP 重投仍返回同一运行。另一次在写入回执时用 SQLite 触发器注入失败，HTTP 返回 500，运行、队列、来源、回执、尝试五表行数均保持原值。撤销故障并重启后，原 ID 成功触发真实模型回复，再次重启重投仍去重。[未完成任务](evidence/webhook-overdue-unfinished.json)、[故障回放](evidence/webhook-receipt-rollback.json)。至此任务 6.14 所列监听器边界已验收；此项并未覆盖 GPUI 的配置操作。
AUTO04 固定会话的队列前提。对照 routine-same-conversation.ts 与 routines.ts 中 sameRoutineWorking，自动化投递在私聊队列中独占回合。在同一任务会话的真实 SQLite 队列追加个人消息后派发，回归测试 webhook_run_and_person_message_get_separate_turns 核对个人消息仍在等待队列。来源实现 src/queue.rs。固定会话整体仍待验收；当前 routine_runs.thread 的唯一约束限制两个运行共享会话，详见任务 6.15。
AUTO04 固定会话。实现 src/webhooks.rs、src/routines.rs、src/queue.rs，对照 reference/server/routine-same-conversation.ts。Windows 隔离服务重启后，第二次投递未提供前一回复内容，workbuddy/hy4flash 在同一任务会话的独立回合复述 TASK037。注入 waiting 状态后并发两次 HTTP 投递，两条均保持 queued；解除等待并重启后，分别得到 RUN42A、RUN42B，两次 job 的运行时间无重叠。旧库副本迁移前后逐行比对运行、步骤和来源，并执行 foreign_key_check。[上下文回放](evidence/webhook-same-conversation.json)、[并发回放](evidence/webhook-shared-overlap.json)、[旧库迁移](evidence/webhook-shared-thread-migration.json)。任务 6.15 的删除后重建及跨机器人隔离尚待独立验收，保留未勾选。登记场景保持 124/157。
AUTO04 固定会话的机器人归属与删除。对照 previousEventThread 和 continuedConversation，通过管理 API 将同一 Webhook 从机器人 2 改派机器人 1，再改回；workbuddy/hy4flash 实际运行分别记录任务 -2、-3、-2。通过 DELETE 删除机器人 2 的任务，核对历史运行的 thread 变为 NULL；重启后两条新投递均在 -4 完成。首次回放发现隔离夹具中机器人 1 的 restored_bots.folder 为空，修正该夹具为当前恢复格式的独立 32 位目录标识后，在启用记忆的条件下重跑通过。任务 6.15 的服务端验收完成；GPUI 配置仍待单独回放。[实测结果](evidence/webhook-switch-delete.json)。登记场景保持 124/157。
CHAT01 详情设为主会话。对照 reference/src/components/bot-panel/DetailsTab.tsx 和 ChatMoreMenu.tsx 的 set-main 顺序及权限条件；本机 GPUI 选择 Writer、点击新建、打开详情，在开始新的上下文下方点击设为主会话。SQLite 中 bot=2 的 choice、kept 均指向新任务 -1，按钮随即禁用。侧栏菜单和详情复用处理逻辑。恢复导入的 private 或 openedBy 任务在界面及存储层均排除。截图为 Windows 原生端，尚待同状态原版截图。[操作前](evidence/chat-replay-simple/details-main-before.png)、[操作后](evidence/chat-replay-simple/details-main-after.png)。登记通过数保持 124/157。
CHAT01 聊天顶部更多菜单补齐设为主会话。对照 ChatMoreMenu.tsx，GPUI 在开始新的上下文之后提供该项，复用详情面板的资格判断与操作函数。Windows 隔离回放通过菜单将 Writer 新会话设为主会话，SQLite choice 与 kept 均为 -1，再次打开菜单检查禁用状态。[操作前](evidence/chat-replay-simple/more-main-before.png)、[操作后](evidence/chat-replay-simple/more-main-after.png)。原版同状态截图仍待补齐，登记通过数保持 124/157。
CHAT01 简单模式私聊更多菜单。对照 ChatMoreMenu.tsx 的 new-thread 和 threads，GPUI 选择 Writer，从更多菜单新建空会话，读取 task_selection=-1；菜单有多个个人会话时显示切换子菜单，主会话置顶带星标、当前会话带勾。点击 Writer 后 SQLite 选择回到 2，原消息重新可见。[单会话](evidence/chat-replay-simple/more-new-writer.png)、[切换子菜单](evidence/chat-replay-simple/more-switch-writer.png)、[切换结果](evidence/chat-replay-simple/more-switch-landed.png)。高级模式、团队侧与原版同状态截图仍待验收。登记场景保持 124/157。
CHAT01 非团队侧的切换列表与设主会话资格。对照 ChatMoreMenu.tsx、SidebarThreadRow.mainThreadFirst、phone-protocol/wire.ts 的 orderedThreadList，切换列表仅排除例程任务。修复已恢复的 openedBy 会话被一并隐藏的问题，仍沿用独立的设主资格。Windows GPUI 混合夹具实拍依次呈现主会话、较旧的置顶项、较新的延后项、归档项、他人开启的任务，例程项未出现。实点置顶项及 openedBy 项，分别核对 SQLite task_selection。[排序回放](evidence/chat-replay-simple/more-switch-order.png)、[切换导入会话](evidence/chat-replay-simple/more-switch-imported-landed.png)。高级及团队模式仍待验收，登记通过数保持 124/157。
CHAT01 自动选择。对照 reference/server/main-thread.ts 的 mainThreadToKeep 与 phone-protocol/src/wire.ts 的 nextOpenThread；src/main_thread.rs 在原主会话归档后优先选择人创建的最早开放会话，仅剩机器人交接会话时允许它成为主会话，SQLite 重新打开后沿用。src/delete_tasks.rs 删除当前会话时，普通开放会话优先于未置顶的交接、已结束、延后会话，置顶的交接会话可正常接替。新增 SQLite 回归覆盖归档、重启、删除以及交接会话置顶前后的选择。这是存储和业务逻辑验证，桌面同状态双端回放待补。登记通过数保持 124/157。
SK02 会话笔记的默认归属。对照 reference/server/main-thread.ts 的 memoryHomeThread，src/thread_notes.rs 在显式选择和最早会话的查询中均排除例程运行，只剩例程时其笔记保持会话私有。Windows 隔离回放由 workbuddy/hy4flash 完成 Webhook 回合，选中该会话作为测试前置条件，经管理 API 删除其他会话，读取笔记接口确认 scoped=true。经 API 新建个人会话并重启，自动化会话仍 scoped=true，新个人会话 scoped=false。SQLite 专项另验证个人会话归档后仍可作为记忆归属。此次验收覆盖归属字段，未测试模型实际写入笔记。[实际回放](evidence/memory-home-after-delete.json)。登记通过数保持 124/157。
SK02 模型实际写入记忆。隔离服务经私聊消息 API 发送用户请求，workbuddy/hy4flash 调用 memory_update append，SQLite 工具回执与线程笔记 API 确认真正写入。重启后原任务先执行 start-fresh 再提问，仍复述随机 Cedar 标签；同 Bot 主会话回答 UNKNOWN。随后显式指定 scope=everywhere 保存不同的 Birch 标签，MEMORY.md 包含 Birch 且无 Cedar，重启后主会话复述 Birch。实现 src/memory_update.rs、src/thread_notes.rs、src/ollama.rs；对照参考版 memoryHomeThread 和会话笔记范围。此项为真实模型与服务端验收，界面维度仍单独登记。[默认范围](evidence/memory-model-private.json)、[清空上下文及跨会话共享](evidence/memory-model-scopes.json)。登记通过数保持 124/157。
SK02 会话笔记桌面回放。复制真实模型记忆回放的 SQLite 库，GPUI 从 Writer 的 Study 详情打开会话笔记，读到相同的 Cedar-3cf2d26a。模拟第二连接在编辑期间提交修改，点保存后保留本地输入并提示冲突；核对 SQLite 保留并发修改。重新载入并编辑后正常保存，再打开同时显示原标签、Concurrent edit、UI-saved。固定版 MemoryPage.dom.test.ts 要求私有与共享编辑区同页自动保存，冲突时显示磁盘版本；本次验证了现有独立编辑对话框，原版页面交互差异登记为 6.16。[模型笔记](evidence/chat-replay-simple/note-ui-open.png)、[冲突](evidence/chat-replay-simple/note-ui-conflict.png)、[重新打开](evidence/chat-replay-simple/note-ui-reopened.png)。登记通过数保持 124/157。
SK02 记忆页同页编辑。对照 MemoryPage.dom.test.ts。Windows GPUI 使用真实模型回放库与工作区记忆文件的隔离副本，个人任务页按此会话、所有会话排列；主会话只呈现共享编辑区。两个输入框各自自动保存，分别核对 SQLite 笔记及 MEMORY.md，另一份内容保持一致。两个编辑区分别注入落盘冲突，自动载入当前持久化版本，再次输入可成功保存。私有笔记在编辑后立即关闭面板仍完成延迟写入。禁用记忆后隐藏编辑区；当前页保留重新启用开关。团队环境和双端视觉对照仍待验收。[双编辑区](evidence/chat-replay-simple/memory-both-scopes.png)、[主会话](evidence/chat-replay-simple/memory-home-page.png)、[私有冲突](evidence/chat-replay-simple/memory-inline-conflict.png)、[共享冲突](evidence/chat-replay-simple/memory-shared-conflict.png)、[关闭记忆](evidence/chat-replay-simple/memory-off-page.png)。登记场景保持 124/157。
SK02 已有笔记与保存反馈：对照 pages.tsx 的 scoped 或非空文本条件及 MemoryText.tsx。主会话已有独立笔记时也提供编辑区，空主会话维持单个共享编辑区。两区输入防抖 700ms、失焦触发保存，并在成功写入后分区显示已保存约 1.2 秒。Windows 以现存笔记夹具打开主会话，编辑后切到共享输入框，核对 SQLite 与状态提示消退；另外重跑两个真实编辑器的并发修改及重载后保存用例。[失焦保存](evidence/chat-replay-simple/memory-main-saved.png)、[提示消退](evidence/chat-replay-simple/memory-main-settled.png)。同步存储写入期间的进行中提示尚未实测；登记场景仍为 124/157。
SK02 连续输入与关闭面板。对照 MemoryText.tsx 在再次输入时取消旧计时器的行为。GPUI 私有及共享编辑器各自保留一个待执行的保存任务。Windows 回放在私有编辑区发送 640 个字符，点击关闭前通过独立 SQLite 连接确认尚无写入，关闭后由测试触发器确认恰好一次更新，全文与原笔记均保留，共享文件逐字节一致。另复测共享区自动保存、并发修改和关闭记忆。[连续输入回放](evidence/memory-typing-burst.json)。登记通过数维持 124/157。
CLI03 任务 6.12 的 ACP 协议回放通过。对照 reference/server/drivers/acp/grok-signals.ts，tests/grok_protocol.rs 的独立 stdio 对端先发送其他会话及 task-completed-other 的错误完成通知，再等待 2250ms（超过客户端完成通知等待 RPC 回复的 2 秒期限），当前回合仍收到目标文本。仅通知结束的回合、前回合迟到的 RPC、随后携带 usage.outputTokens=7 的有效回复分别通过。复用同一 ACP 连接分别回放 503、无详情的限额及临时登录验证错误，核对错误内容后继续执行取消及下一回合。此项属于协议模拟；真实订阅与 GPUI 报错仍待验证。登记场景保持 124/157。
CLI01 Codex 流中异常退出及恢复。tests/codex_protocol.rs 的独立 stdio 子进程发送首个正文增量后以 23 退出；重新打开 SQLite 后核对 Codex 重试提示仍指向原用户消息，失败的部分文本未成为活动回复。以同一消息重试得到完整 AB，重试提示清除。另用本机已登录 Codex gpt-6.1-sol 执行 tests/codex_live.rs，新建隔离库且清除 NexMind 模型端点和密钥环境变量；从 CLI 取得 8 个模型。每次随机生成 48 位挑战值，两轮回复均逐字匹配，各收到 10 次正文增量；第二轮重新打开工作区，核对两次原生 session ID 一致。本轮执行的是协议进程与真实 CLI 层测试，未增加桌面截图。登记通过数保持 124/157。
CLI01 Codex 完成帧补全流式尾部。对照 reference/server/drivers/codex.ts 的 item/completed，src/codex.rs 按 item ID 记录已经发送的文本。独立协议子进程发送 A、B 和完整 AB完成，重投完成帧及迟到的增量；消费者只收到 A、B、完成。中断、流中退出后重试仍通过。隔离本机 Codex gpt-6.1-sol 两轮随机口令各收到 11 个文本增量，重开数据库后复用相同原生会话。非前缀改写及其跨窗口显示另见 6.17。登记通过数保持 124/157。
CLI01 / 6.17。本轮对照 reference/server/drivers/codex.ts 的 item/completed。tests/codex_protocol.rs 实际启动模拟 stdio 子进程，流出 AB 及第二项 ! 后回写第一项为 Corrected，重投完成帧，重新打开 SQLite 读取 Corrected!。src/live_output.rs 测试已打开及晚加入的读取者均收到修正；src/desktop.rs 与 src/headless.rs 消费替换事件。Windows 桌面特性编译通过。无 Magpie 配置的隔离真实 Codex 测试使用 gpt-6.1-sol，两轮各 11 个正文增量，重开数据库后验证同一原生会话。真实 CLI 未触发正文改写；该状态的双窗口桌面回放待验。登记通过数保持 124/157。
CLI01 / 6.17.1 预览存储复验。src/live_output.rs 的独立写连接显式启用外键，在同一事务中先分配替换帧再裁掉当前回合的旧帧。专项测试连续发送两次完整修订，旧读取游标与新读取者均得到 corrected，活动回合仅剩一条预览帧，结束后预览帧和替换标记均为零。Windows desktop 特性编译通过。此记录为 SQLite 和流消费者验证，双窗口画面仍待实测。
SK02 / 6.16。对照 reference/src/components/bot-panel/MemoryText.tsx 的 onBlur 与 persist：桌面记忆页的私有区失焦直接执行带 hash 的写入，键入仍按 700ms 合并；共享区成功保存后用返回的正文刷新输入，确保脱敏后的内容与磁盘一致。src/desktop/memory.rs 通过 desktop 特性编译，memory_files 与 thread_notes 后端专项通过。快速切页与窗口关闭仍须桌面实测，登记通过数保持 124/157。
SK02 / 6.16 条件盘点。use-memory-doc.ts 以 config.team 判定 Team Cloud 个人层；MemoryPage.team.test.ts 覆盖个人主题和本人团队条目的移除。普通本地群聊不触发该分支。src/desktop/memory.rs 现于轮询观察到忙闲切换时读取已打开的文档，按 hash 刷新未编辑的正文，保持未提交草稿。Windows desktop 编译通过。Team Cloud 部署与该切换的桌面回放待实测。
SK02 / 6.16 Windows GPUI 实测，2304×1296、144 DPI。主会话打开时没有私有笔记；隔离 SQLite 中关闭记忆、加入第一条私有笔记后重新启用，已打开的页面出现可编辑私有区。实际输入 Verified. 并在 700ms 防抖结束前点击关闭，独立连接读到修改且去掉插入文字后与原文逐字一致。另一份隔离工作区复验私有笔记自动保存、冲突刷新和关闭面板时的修改，检查共享 MEMORY.md 未变。对照 MemoryText.tsx 的 scoped || text.trim() 与失焦保存行为。[出现前](evidence/memory-main-before-first-note.png) · [出现后](evidence/memory-main-first-note.png)。该回放通过数据库模拟后台状态改变，未执行真实模型回合和关闭整个应用时的保存。
SK02 / 6.16.2 关闭窗口回放。参考 MemoryText.tsx 卸载时调用 persist。修复前实测输入后 120ms 发送 WM_CLOSE，进程退出后私有笔记缺少新文字。src/desktop.rs 在 GPUI 的 on_window_should_close 中调用记忆页 finish_editing。重新构建 Windows 桌面后两份独立工作区分别在私有和共享输入框键入 WindowClose.，确认发送关闭消息前尚未写入，等待应用自行退出，重开 SQLite 或重读 MEMORY.md 验证完整原文及插入内容，另一层保持原样。thread_notes 四项测试通过。此项覆盖正常关闭窗口。
聊天草稿 / Windows 桌面退出与重启实测。对照 reference/src/lib/drafts.ts 的按会话保存。Writer 的 Study 任务中输入 CloseDraft2026，120ms 后确认 SQLite 尚无该文本，关闭窗口并等待进程退出，bot_drafts 中仅任务 -2 存有该值。重新启动同一隔离工作区，回到该任务、移至行末继续键入 -continued，第二次立即关闭后核对正文精确等于 CloseDraft2026-continued。src/desktop.rs 的 on_release 和 src/drafts.rs 已覆盖此路径。两项 draft 相关测试通过。[重启后的输入框](evidence/chat-close-draft-restored.png)。此项只验证未发送文字草稿。
附件草稿 / 6.18 存储层。对照 composer-attachments.ts、drafts.ts 与 phone-protocol 的 upload-limits.ts，普通文件上限 100 MiB，完成导入后随会话持久化。src/attachment_drafts.rs 以 SQLite 增量 BLOB 在事务内复制文件，列表只读取元数据。专项测试移除源文件后重开数据库仍逐字节匹配，其他私聊不能列出或移除，原会话可移除。desktop 特性编译通过。GPUI 选择文件、发送原子性、图片和原版双端回放仍待验证，未新增通过场景。
6.18 Windows 原生文件选择回放。Writer / Study 的 GPUI 输入区点击加号，经系统对话框选择 Project-notes.txt，SQLite 验证 dm=-2、名称和完整字节 Notes；删除源文件后草稿仍显示，点击移除后数据库为空。src/desktop/composer.rs 捕获打开对话框时的会话，后台导入，当前会话按归属显示。发送与消息引用待接通，已有附件时阻止仅提交文字。[实际桌面](evidence/chat-file-picked.png)。
6.18 私聊附件提交。对照 composer-attachments.ts 的 composeMessage，按文件顺序生成 attached-file 引用并转义名称。SQLite 同一事务登记稳定引用、入队及清理匹配的文字草稿。专项测试失效回复目标导致回滚，正文及文件都可重试；成功后重开数据库按原会话读回全部字节，其他会话不能读取。Windows GPUI 在 Writer/Study 选择文件、删除源文件、仅凭附件点击发送，核对 sent_files 和队列或消息正文均有该附件。[实际桌面](evidence/chat-file-submitted.png)。模型读取、消息附件卡和频道发送待验。
6.18 频道任务普通附件：对照 composer-attachments.ts 的 composeMessage，私聊和频道复用同一文件引用格式。src/holds.rs 在频道已有提交事务中支持即时消息和排队；src/queue.rs 按用户输入的正文规划收件人，投递的完整消息保留文件引用。专项测试对频道子任务即时提交仅附件消息，拒绝跨任务引用；带提及、回复和附件的排队提交在无效回复时回滚，重启后派发给 Writer，逐字核对最终消息及回复目标。附件与队列测试、desktop 编译检查通过；频道此次为业务层测试，GPUI 和模型读文件待验。
6.18 普通文件消息卡及另存。对照 composer-attachments.ts 的文件名称、引用及代码围栏规则。src/attachment_drafts.rs 核对 Markdown 顶层尾部标记与当前会话持久化引用，实际名称来自数据库；未闭合代码围栏和其他会话的引用不生成卡片。Windows GPUI 回放从选择 Project-notes.txt 开始，发送前删除源文件，点击已发送气泡中的文件名，经系统另存对话框输出 roundtrip.txt，逐字节确认内容为 Notes。导出以流式临时文件写入，成功后替换目标。附件三项测试及桌面构建通过。[桌面消息卡](evidence/chat-file-save-card.png)。图片预览、模型读取和完整参考版视觉对照待验。
6.18 图片引用。参考 composer-attachments.ts、server/turn-images.ts，原生文件选择以 PNG、JPEG、GIF、WebP 扩展名识别图片，发送生成 attached-image；老版作为普通文件导入的记录保持 attached-file。SQLite 在写事务内核对单图 10 MiB、每条最多 10 张及合计 40 MiB，多选中单个失败后继续处理其余文件。专项验证容量用尽、发送后恢复名额及重开读取。Windows GPUI 实际选择 32×24 PNG，删除源图后发送，经消息中的名称按钮另存并逐字节对照成功。[实测画面](evidence/chat-image-file-roundtrip.png)。当前为文件名按钮，缩略图、放大预览和模型图像输入仍待接通。
6.18 Windows GPUI 图片预览。点击已发送图片的文件名后，在后台按会话读取已保存的字节，再以原生图片组件等比放大；用户切换会话时忽略迟到的预览。对话框提供另存图片。实际发送绿色 PNG、删除源文件并点击消息，截图像素验证绿色图片已显示；按 Escape 后再次截图，核对预览消失。[打开](evidence/chat-image-preview.png) · [关闭](evidence/chat-image-preview-closed.png)。附件专项通过。消息缩略图、其他图像格式实机及模型输入仍待验收。
6.18.1 图片格式桌面复验。对照 composer-attachments.ts 的 isImageFile 白名单，三次独立启动本机构建，分别选择 JPEG、单帧 GIF 和 WebP，核对 SQLite 字节与源文件一致，删除源文件后发送并打开预览。每次在截图中检测到超过 1000 个接近原色的绿色像素，Esc 关闭后均低于阈值。与此前 PNG 回放合计四种格式。未验证动图播放、内联缩略图或模型读取。[JPEG](evidence/chat-image-preview-jpeg.png) · [GIF](evidence/chat-image-preview-gif.png) · [WebP](evidence/chat-image-preview-webp.png)。
6.18 动图播放。两个 450ms 帧的 GIF 在既有预览只显示绿色首帧。GPUI 图片元素现按附件引用保留帧状态，WebP 使用 GPUI 支持多帧的资源加载器，临时文件归预览对话框持有。Windows 实测 GIF 与无损 WebP 各自在同一次打开中观察到红、绿两帧，Esc 关闭返回聊天。[GIF 首帧](evidence/chat-preview-gif-green.png) · [GIF 后续帧](evidence/chat-preview-gif-red.png) · [WebP 首帧](evidence/chat-preview-webp-green.png) · [WebP 后续帧](evidence/chat-preview-webp-red.png)。此回放验证帧切换，未测长动画内存峰值或播放时序精度。
6.18 消息缩略图。对照 AttachmentGallery.tsx 的单图宽高上限，GPUI 可见消息行后台只读加载本会话图片，按原比例生成不超过 544×288 的静态预览。Windows 桌面发送 192×128 PNG 后删除源文件；按气泡绿色像素区域定位并点击，放大预览的同色面积超过缩略图五倍，Escape 后缩略图恢复。多图两列布局和参考版同条件视觉验收仍待完成。[缩略图](evidence/chat-inline-thumbnail.png) · [点击放大](evidence/chat-inline-thumbnail-open.png)。
6.18 GPUI 多图消息。对照 AttachmentGallery.tsx 的单图单列、多图双列及 ChatView.tsx 的媒体在正文之前。Windows 实测原生对话框一次选择红、绿、蓝三图；SQLite 顺序与选择一致，移除源文件后发送。截图中红绿中心同高，红蓝中心同列，末行仅蓝图；点击第二张后预览绿色面积超过原缩略图四倍。[三图消息](evidence/attachment-gallery-three.png) · [第二张预览](evidence/attachment-gallery-second-open.png)。本轮核对源码布局，原版同尺寸并排回放待验。
6.18 普通消息附件折叠。对照 AttachmentGallery.tsx 的默认 limit=4 和图片优先分组，按路径去重并逐条消息展开。Windows GPUI 多选并发送五张不同颜色的 PNG，默认显示四张并提示另有一个附件，点击展开后像素确认第五张洋红图出现，再点收起后消失。[默认](evidence/gallery-four-default.png) · [展开](evidence/gallery-five-expanded.png) · [收起](evidence/gallery-five-collapsed.png)。该回放检查图库操作，未验证模型读图。
6.18.2 Codex 图像输入。参考 server/drivers/codex-images.ts；src/codex.rs 对当前用户消息中已登记、本会话可读的图片去重，以 data URL 传入 turn/start 的 image 项。真实 CLI 测试 tests/codex_live.rs 在无 Magpie 配置的隔离工作区随机生成六色块 PNG，使用普通文件名，导入后删除原图。经私聊附件入队、正式队列派发、prompt_at_leaf、本机已登录 Codex gpt-6.1-sol，模型回答 RED YELLOW GREEN RED BLUE RED，与当次随机图完全相符。此为服务与真实 CLI 级回放；未覆盖 HTTP 提供商、其他本地引擎及从桌面发起的全程。
6.18.3 Codex 桌面端到端。隔离数据库预置 Writer 的 Study 任务使用 cli:codex / gpt-6.1-sol；清除测试进程的 NexMind HTTP 地址和密钥环境变量。从 GPUI 输入读图指令，通过 Windows 文件对话框选择随机六色的 picture.png，删除源文件后点击发送。SQLite 查得该任务的 Codex 原生会话和对应助手回复，桌面同屏显示图片及 GREEN BLUE YELLOW RED YELLOW GREEN，与当次随机排列完全一致。该项实测覆盖实际提交和回复；引擎选择使用预置测试配置。[同屏结果](evidence/codex-gpui-six-panels.png)。
CLI03 / 6.18 Claude Code 图片回合。参考 claude.test.ts 的多图输入，按活动 job 的会话读取 SQLite 已发送图片，Claude 通过 stream-json 标准输入发送图片块及最后的文本块。Windows GPUI 从文件选择器提交 PNG 后删除源图，由真实 claude.exe 调用本地模拟 Anthropic Messages 端点，捕获请求并核对 image/png 和完整解码字节与源图一致，模拟流式答复 IRIS 经原生会话落盘并在原聊天显示。专项测试覆盖双图顺序、MIME 和含换行的文本。此项为真实 CLI 和 GPUI 配合协议模拟，Claude 云端模型识图待实测。[实际窗口](evidence/claude-image-local-messages.png)。
CLI03 / 6.18 Grok 图片回合。对照 server/drivers/acp/grok.ts 和 core.ts 的图像能力握手。src/grok_client.rs 在领取原生会话前读取本回合可访问的 SQLite 图片；支持图片的会话将正文与图片分别作为 ACP 内容块发送。tests/grok_protocol.rs 在已恢复的分支选择 PNG、删除源文件、提交队列，独立 stdio 对端验证 MIME 和完整 Base64 内容。Grok 专项单元测试及协议回放通过，desktop 编译通过。本机 PATH 未发现 grok，真实 Grok 模型及桌面交互待验收，已登记通过率维持 124/157。
CLI04 / 6.18.4 HTTP 图片回合。参考 server/drivers/chat-images.ts；实现 src/ollama.rs、src/responses.rs；回放 tests/codex_live.rs 的 http_provider_reads_only_the_attached_picture。Windows 桌面特性构建，真实 workbuddy/kimi-k3.1-pro 在删除源 PNG 后经 SQLite 队列读取随机六色图；Chat Completions 回复 RED RED RED RED GREEN YELLOW，Responses 回复 RED YELLOW BLUE GREEN RED RED，两次均与各自图案完全相符。此为真实模型及服务层验收，HTTP 桌面回放、重开后的展示和本机 Ollama 实测尚待完成。
CLI04 / HTTP 图片格式错误。参考 server/attachments.ts 按声明类型存储，server/drivers/chat-images.ts 在模型请求前核对文件头和编码预算。src/attachment_drafts.rs 与 src/ollama.rs 以相同阶段处理。专项回放将文本命名为 photo.png，私聊发送后收到含 image/png 的格式提示，本地监听端未收到连接；重开数据库仍可读取用户正文与附件记录。已发送消息保留于历史，GPUI 错误展示及重新选择图片仍待桌面验收。
6.18.5 编辑分支读图。参考 server/turn-images.ts 的独立 HTML 标签识别。src/attachment_drafts.rs 按消息内的出现顺序扫描，排除行内示例与代码块，按当前回合所属会话查询已发送的图片。tests/codex_live.rs 经 start_edited_turn 在图片后追加文字后，真实 workbuddy/kimi-k3.1-pro 从新分支准确读出 RED RED YELLOW GREEN RED GREEN。6 项附件测试与 Windows 桌面编译通过。此项覆盖服务层，编辑后正文中间的图片在 GPUI 的布局尚待对照。
6.18 编辑后的聊天附件展示。对照 src/lib/composer-attachments.ts 的 splitTranscriptAttachments，GPUI 聊天数据按独立标签所在行收集已登记附件，将标签前后的文字保留作正文，再复用原有图库。src/attachment_drafts.rs 的 SQLite 回放在重开数据库后对十张图片追加尾注，核对卡片顺序、正文和尾注；专项测试通过。实际桌面并排截图仍待补齐。
6.18.6 桌面 Markdown 导出。对照 src/lib/export-transcript.ts，src/export.rs 使用捕获活动分支时的同一只读事务，按图片、文件顺序输出附件展示名称。专项回放在发送文件与图片后编辑原消息、插入代码围栏中的标签示例、生成快照再切换分支。导出保留所选版本与代码示例，出现两个附件名，无工作区存储路径。4 项导出测试及 desktop 编译通过。桌面文件选择器操作未在本轮重放。
引用预览。参考 src/lib/replies.ts 与 locales/zh.json，src/replies.rs 在字符截断前处理图片、文件、链接、粗体、行内代码及标题。GPUI 选择回复与 SQLite 恢复引用时使用同一摘要逻辑。三个回复专项测试通过，其中两个会话分别重启后核对引用目标、作者、图片标签及正文。desktop 编译通过。引用选择器的截图及富引用 citation 提取仍待验收。
引用预览中的批注。对照 src/lib/citations.ts 的 citationPreviewText，src/replies.rs 验证保存的引用来源、UTF-16 长度和偏移，以及紧接编码标记的可读文本；合法引用显示引文和批注，字段损坏或可读文本不匹配则保留原文。四项回复专项测试通过，覆盖多行中文、批注、改写的回退文本与负偏移。Windows desktop 编译通过。选区创建、源消息定位及桌面截图仍待验收。
待发列表摘要。对照 ComposerQueuedMessages.tsx，src/queue.rs 在读取 SQLite 队列时由 src/replies.rs 生成标签：普通消息保留换行与 Markdown，含附件或合法批注的消息转为至多 500 个 UTF-16 单元的可读摘要。专项测试重开工作区，验证超过旧截断点的附件路径不会泄露、普通长消息完整、编辑取回原文。六项队列测试及 desktop 编译通过；待发列表的双端视觉及悬停交互待验收。
待发摘要悬停。参考 ComposerQueuedMessages.tsx 的 title={label}。src/desktop/queue.rs 的原生 Tooltip 与待发行共用摘要。Windows 2304×1296、144 DPI 实测，在隔离工作区以占用回合锁保持一条消息排队，真实鼠标移至被截断的摘要行后，提示框完整显示结尾 TAIL-ORCHID [图片]，编辑与取消入口仍可见。[实际窗口](evidence/queued-attachment-hover.png)。此项仅有 NexMind 端画面。
待发消息取回的焦点和光标。对照 Composer.tsx 的 editQueued，GPUI 在删除队列项成功后聚焦输入框，光标定位于取回正文末尾、已有草稿之前。Windows 144 DPI、2304×1296 实机操作：预置含换行和中文的待发消息，在输入框键入 existing draft，点击编辑后直接键入 !；检查 SQLite 草稿为取回正文、!、两个换行及 existing draft，队列项已移除。[编辑结果](evidence/queue-edit-caret.png)。带批注引用取回为独立附件仍待实现。
待发项已移除时编辑。对照 Composer.tsx 的 onCancelled 回调，仅成功移除的消息可以取回。两条 SQLite 连接依次验证后台先派发与编辑先完成的顺序，旧行编辑、删除均不影响下一行；重开后只有一条已发消息，草稿无重复。Windows GPUI 注入队列行已删除的状态再点击编辑，显示“这条消息已离开待发列表，当前草稿已保留”，现有草稿在输入框和数据库中一致。[实测截图](evidence/queue-stale-edit.png)。七项队列测试及桌面构建通过。
CHAT03 输入区上下文读数。对照 ComposerContextMenu.tsx 的 Meter 与 lib/context-usage.ts，GPUI 在读数菜单以百分比、余量底色和占用条展示上下文；50% 与 80% 切换提示色，超过窗口的占用条封顶。Windows 144 DPI 实测，向指定私聊活动路径的已完成任务注入 85000/100000 测试读数，选择 Writer、点击输入区用量按钮，菜单实际显示 85% 与红色占用条。[桌面回放](evidence/chat-replay-simple/composer-context-85.png)。此项验证展示；简洁模式的 token 明细隐藏、压缩动作及同条件双端回放待完成。
CHAT03 上下文菜单的模式偏好。参照 interface-mode.ts、prior-run.ts 与 ComposerContextMenu.tsx，用 SQLite 保存模式并从工作区设置切换；新库默认简洁，迁移已有外观或草稿的库默认高级。实测 Windows 私聊在预置简洁模式下显示 85% 及进度条，隐藏 token 明细。[简洁模式](evidence/chat-replay-simple/composer-context-simple-85.png)。外观偏好重启测试、桌面构建通过。本轮仅接通上下文菜单的模式差异，其余页面和跨窗口即时切换待验收。
CHAT03 模式按钮真实操作与重启。Windows GPUI 在同一 Writer 会话点击工作区菜单中的高级模式，核对 SQLite advanced=1，打开上下文菜单看到 85% 和 85000 / 100000 tokens；关闭应用并以相同数据库重开，菜单仍勾选高级模式；再次点击后 advanced=0，上下文菜单只显示 85% 和占用条。[启用后读数](evidence/chat-replay-simple/context-meter-toggled.png)、[重启后的选项](evidence/chat-replay-simple/mode-menu-reopened.png)、[切回简洁模式](evidence/chat-replay-simple/mode-menu-restored.png)。读数为固定测试数据，尚待原版同条件对照。
CHAT03 收起菜单时的上下文用量环。对照 ComposerContextMenu.tsx 的 ContextRing，src/desktop/composer.rs 在窗口大小已知时用原生 GPUI Component 环图绘制当前百分比，阈值 50% 和 80% 与菜单共用；频道取成员最高百分比。Windows 144 DPI 实际鼠标悬停，验证固定 85000/100000 读数的私聊呈现红环和 85% 提示。[悬停回放](evidence/chat-replay-simple/context-ring-hover.png)。频道选取及原版同状态双端画面待实测。
CHAT03 频道用量环。Windows 2304×1296、144 DPI 隔离工作区：给同一频道两个成员的近期已完成回合预置 Review 90000/200000（45%）和 Writer 17000/20000（85%），进入频道并打开讨论，悬停输入区用量按钮显示 85%；打开菜单分别看到两人的百分比、token 明细和进度条。证明以最高占比选择频道按钮读数。参考 ComposerContextMenu.tsx 的 fullest 和 RoomContext。[悬停](evidence/chat-replay-simple/room-meter-hover.png)、[成员明细](evidence/chat-replay-simple/room-meter-open.png)。读数为测试夹具，原版同条件双端对照仍待补齐。
CHAT03 频道成员用量布局复验。按固定版本 ComposerContextMenu.tsx 的 Meter 将成员名与用量百分比放在一行，高级模式在进度条下方显示 token 明细；参考 lib/usage.ts 以 k、M 缩短数值。Windows 使用同一组固定读数回放，Review 为 45%、90k / 200k，Writer 为 85%、17k / 20k，菜单内两组数字均完整可见。[调整后](evidence/chat-replay-simple/room-meter-formatted.png)。尚待原版同条件实测。
CHAT03 token 数字格式边界。对照 lib/usage.ts 的 toFixed(1)，修复 Rust 在精确半值处采用偶数舍入产生的显示差异；1250 和 1250000 分别显示 1.3k、1.3M。七组阈值在 Node 和桌面专项测试中核对一致。完整库回归 166/166，桌面二进制单元测试 4/4；本轮未新增双端截图，场景验收分子不变。
CHAT03 频道混合读数。对照 ComposerContextMenu.tsx 的 Meter，修复窗口大小未知时高级模式将 token 数折到下一行的差异。Windows 桌面分别在高级与简洁模式预置 Review 90000 tokens、窗口未知，Writer 17000/20000。高级模式 Review 同行显示 90k tokens；简洁模式仅显示名字。两者均只为 Writer 绘制 85% 进度条。[高级](evidence/chat-replay-simple/room-meter-unknown-1.png)、[简洁](evidence/chat-replay-simple/room-meter-unknown-0.png)。两图均为 NexMind 实机。
Windows 跨模块复验。两条私聊各 1200 条历史；180 秒内完成 788 轮并发读取（历史、搜索、健康检查）及 40 次完整导出。强制退出后恢复原队列且仅派发一次。33 次工作进程采样，工作集 19.57–20.57 MiB，私有字节 3.85–4.79 MiB，句柄 158–162，线程 3–6。[原始采样](evidence/windows-service-soak-read-export.json)。仅覆盖三分钟单机负载。workspace 常规库测试 166 项、服务二进制测试 11 项、HTTP 跨进程测试 6 项通过，Codex/Grok 协议回放通过。服务夹具指定临时 Webhook 端口后并发复跑无绑定冲突。独立运行无 Magpie 配置的真实 Codex 两轮恢复测试，模型 gpt-6.1-sol，两轮各收到 10 个正文增量，同一原生会话 ID 持久化。
引用目标与模型摘要。固定版本 index.ts 按 store.messagesFor(threadId) 查询回复目标，store.ts 返回线程消息集合。保留同线程目标查询。修复 Rust 将界面摘要传给模型的差异：src/history.rs 与 replies.rs 按 server/replies.ts 保留模型引用中的 Markdown，将附件换为 [image]/[file]，标明引文为不可信会话内容。重开 SQLite 后对私聊及频道均验证界面中文标签、模型英文标签与 Markdown 原文；4 项专项测试与 desktop 编译通过。隐藏分支目标的桌面跳转仍待实测。
跨分支引用跳转。参考 ChatView.tsx、transcript-derivations.ts 与 ReplyQuote.tsx，从整个线程解析引用目标。Windows GPUI 预置编辑分支 2/2，其末条消息引用旧分支中的 Writer line 036；点击气泡内的引用后切换至 1/2 并高亮原消息。SQLite 确认活动叶为原消息 37，编辑分支的父子关系和 reply_to 均保留。[点击前](evidence/chat-replay-simple/hidden-quote-before.png)、[跳转结果](evidence/chat-replay-simple/hidden-quote-after.png)。仅验证空闲会话，双端视觉复验尚待完成。
跨分支引用的忙态与恢复。隔离工作区由独立测试进程持有 bot-2 的 Windows 文件锁，并登记活动回合；GPUI 点击旧版本引用，显示当前回复结束后即可切换或编辑版本，SQLite 的活动叶仍指向分支 2/2。结束夹具回合并释放锁后，从同一引用再次点击，切换至分支 1/2 并高亮第 36 行。数据库同时验证原回复父节点及引用目标未变。[忙态提示](evidence/chat-replay-simple/hidden-quote-running.png)、[释放锁后重试](evidence/chat-replay-simple/hidden-quote-recovered.png)。本次实测跨进程互斥与桌面交互，回合为测试夹具。
导入私聊的引用署名。对照 reference/src/lib/replies.ts 的 replyAuthor，读取引用目标自身的 from.name，缺失时使用会话机器人名。专项测试在 Writer 会话保存带 Scout 署名的历史行并添加回复，重开 SQLite 后核对原行、引用和模型回合三处均保留 Scout。5 项回复测试与 desktop 编译检查通过；实际 GPUI 导入回放待验收。
团队备份导入回归。对照 reference/src/lib/replies.ts 的 replyAuthor，在导出的团队档案中构造跨分支引用，连续恢复两次，每次重开 SQLite 后验证引用显示历史发送者 Jules、模型上下文保留 Jules，且目标消息的 botId 映射到对应批次新建的机器人。src/backup_restore.rs 的 restore_collision_branches_room_replies_and_recover_memory 已通过；此项覆盖存储与会话读取路径，GPUI 双端回放仍待验收。
PEER01：对照 reference/server/index.ts 的 direct coordination 创建分支，新建一次性任务与常设工作线程分别记录 openedBy.oneShot 和 openedBy.kind，保留发起会话和创建时署名。再次 standing 派工跳过一次性任务，显式回执仍可复用。旧数据库没有创建模式的任务沿用原查找逻辑。src/peer_tasks.rs 与 src/task_wire.rs 已通过 SQLite 专项测试；完成标记、自动归档和真实桌面派工回放仍待验收。
PEER01 常设工作线程完成与重开。对照 reference/server/host/finished-work.ts 及 server/index.ts，成功结果落库时写入派工人 closedBy，保留常设线程供同一来源复用；仍排有其他派工时延后关闭。侧栏任务查询识别本机派工来源。src/peer_tasks.rs 的 standing_work_closes_on_success_and_reopens_when_claimed 通过，覆盖成功后重开数据库、对同一线程再次派工、回合开始移除关闭标记、失败后保持打开。此次覆盖服务层，桌面折叠和一次性任务归档待验收。
团队备份与派工来源。对照 reference/server/team-backup.ts，导出本机派工线程的 openedBy.botId、name、at 和适用的 kind。源会话 ID 及 oneShot 仅属运行时字段，原版归档省略两者。连续恢复两次并逐次重开数据库，task_settings 显示各批次重映射后的发起 Bot ID 和原署名。验证见 src/backup_restore.rs 的 restore_collision_branches_room_replies_and_recover_memory；桌面展示待实测。
PEER01 常设线程真实服务回放。使用隔离 SQLite 和 workbuddy/hy4flash-free，从 Axum 私聊发消息。Coordinator 在 bot-1 派工，Counter 在 task-1 读取自身配置中的 OPAL912 并回传，Coordinator 在 bot-1 输出同值。重启服务后确认一条派工、两条投递记录（任务与结果各一条），且 task-1 的 closedBy 保留 Coordinator。对照 reference/server/host/finished-work.ts。[三回合及重启后的关闭记录](evidence/peer-standing-dispatch.json)。本次入口为 HTTP，GPUI 回放另行登记。
PEER01 Windows GPUI 重开真实 workbuddy 派工数据库（2304×1296，144 DPI）。选择 Counter，打开会话菜单，常设任务显示「已完成」；点开查看派工正文及 OPAL912，返回 Coordinator 后其私聊停在末条 OPAL912，侧栏预览也为 OPAL912。[会话菜单](evidence/peer-desktop-menu.png)、[受托任务](evidence/peer-desktop-work.png)、[返回原私聊](evidence/peer-desktop-return.png)。截图显示站内任务及结果投递均为右侧蓝色文本气泡；与原版派工消息样式的双端对照待验。此回放覆盖重启后的查看流程，原始发送入口为 Axum。
PEER01 发起会话的可点击派工回执。对照 reference/server/direct-coordination.e2e.test.ts 中 Sent to 与 threadRef，用真实派工工作区重启 GPUI，点击 Coordinator 会话的「已发送给 Counter」，直接进入 Counter 的 @Coordinator · work，看到派工内容和 OPAL912。src/history.rs 依据派工回合的完成消息读取可见目标，src/desktop.rs 调用原生会话切换。[点击前](evidence/peer-receipt.png)、[点击后](evidence/peer-receipt-open.png)。当前回执附在完成消息上；派工回合尚在流式输出时及原版活动行的视觉对照待验。
PEER01 Windows GPUI 实际发送并自动回传。在前一轮 OPAL912 的真实工作区副本中仅更新 Counter 私有配置值；Coordinator 输入框发送新任务，保持窗口静止。首次发现接收方完成后结果停在原会话队列超过 120 秒。修复 desktop.rs 回合结束时调度其他有待处理消息的私聊，再次从相同初态实测：bot-1 派工、task-1 返回新值 LILAC847、bot-1 自动显示 LILAC847，全程无需切换会话。真实模型 workbuddy/hy4flash-free。[桌面终态](evidence/peer-gpui-send.png)、[SQLite 三回合与投递记录](evidence/peer-gpui-send.json)。
PEER01 任务 6.5 验收。再次启动同一 GPUI 工作区，Coordinator 私聊保留最终 LILAC847，点击第二条回执打开 Counter 的同一常设线程，可见两次不同的任务与回复。SQLite 验证派工 2 的 caller=4、recipient=2、target=-1、执行回合=5，队列为空，任务与结果各一次，浏览后记录不变。[重启后的原私聊](evidence/peer-gpui-restart.png)、[回执定位工作线程](evidence/peer-gpui-restart-target.png)。权限专项另以第三个可见 Bot 使用真实存在的他人线程 ID，确认拒绝并且没有新增派工；依据 reference/server/host/work-thread.ts。结合此前中断恢复及真实模型回放，勾选 6.5；活动行视觉、一次性任务归档继续在未完成项跟踪。
5.32 一次性派工完成归档。对照 reference/server/host/finished-work.ts、direct-coordination.e2e.test.ts，受托 Bot 的回合回复保留已有未读状态；一次性任务成功后将关闭与自动归档时间写为同值。原发起人按回执可继续自动归档的线程；人工归档时间不同则拒绝。真实 workbuddy 服务回放验证 bot-1 → task-1 → bot-1、重启后关闭和归档时间相同且无重复投递。[运行记录](evidence/peer-oneshot-archive.json)。权限与按回执恢复有 SQLite 回归测试；置顶、项目、用户发言、未读、待回访的组合和归档页视觉仍待单独验收。
5.32 保留一次性派工线程。对照 reference/server/host/finished-work.test.ts 在五个独立任务中分别测试置顶、归入项目、用户加入会话、已有未读和待回访。每次由受托回合实际提交结果并重开 SQLite：前三项保持打开，后两项有 closedBy 且无 archivedAt。用户排队发言执行后再次派工至原线程，仍保持打开。src/peer_tasks.rs 的 kept_one_shot_threads_survive_completion_and_restart 通过。置顶和待回访直接预置库记录；此测试覆盖完成后的服务端行为，未覆盖 GPUI 归档页。
5.32 范围删除验收。在真实 workbuddy 一次性派工数据库的隔离副本上，经 Axum 向接收 Bot 请求 closed 范围删除，同时传入重复的已完成任务、仍打开的主会话和外部 Bot 会话。仅删除已完成任务一次，其余分别返回 not-closed、not-found；重启后两条主会话均保留。[请求及结果](evidence/peer-closed-bulk-delete.json)。对照 shared/wire.ts 的 nextOpenThread 和 server/routes/bulk-delete.ts，修复本机受托线程在删除当前会话后被错误优先选中；主会话回退也优先个人线程。src/delete_tasks.rs 测试覆盖置顶例外及本机派工来源。结合已登记的 closedBy、续派和恢复回放，完成任务 5.32；归档页双端视觉继续在 3.1 跟踪。
UI01 侧栏顶角。对照 SidebarSimpleTop.tsx 的 SIMPLE_TOP_BUTTON，搜索与新建改为 36 逻辑像素圆形按钮，内置 16 像素图标，保留键盘搜索入口。Windows 2304×1296、144 DPI 同数据 Writer 会话实拍，原版在左、GPUI 在右：[原尺寸裁片](evidence/chat-replay-simple/sidebar-corner-pair.png)，[点击搜索](evidence/chat-replay-simple/sidebar-corner-search.png)。新建的位置已接近原版；搜索约向右偏 4 个物理像素，按钮边缘及工作区菜单仍可见差异。UI01 视觉维持待验。
UI01 Simple 侧栏个人菜单。对照 SidebarFooter.tsx 与 SidebarProfileMenu.tsx，个人入口移至左下，任务与例程、团队地图进入菜单。高级模式保留独立导航。复测显式设为 Simple 的 Daylight Writer 工作区，点击底部头像打开菜单，再点击 Midnight：聊天和侧栏切为深色，SQLite appearance.skin 为 midnight。[原版与原生侧栏](evidence/chat-replay-simple/footer-pair.png)、[菜单展开](evidence/chat-replay-simple/footer-menu.png)、[深色结果](evidence/chat-replay-simple/footer-dark.png)。连接应用入口、菜单项顺序与双端暗色对照仍待验收。
UI01 Simple 侧栏连接应用入口。对照 SidebarConnectApps.tsx 和 PluginsPanel.tsx，点击底部按钮进入工作区插件管理。Windows GPUI 中实际输入 inventory 和本机 HTTP 地址、添加服务器，Rust 完成 MCP 初始化及工具发现，SQLite 验证 enabled=1 和 inventory_total，Escape 回到 Writer 原阅读位置。[原版左、GPUI 右](evidence/chat-replay-simple/apps-footer-pair.png)、[管理页面](evidence/chat-replay-simple/apps-footer-dialog.png)、[发现结果](evidence/chat-replay-simple/apps-footer-connected.png)、[关闭后](evidence/chat-replay-simple/apps-footer-closed.png)。此入口现覆盖自定义 MCP；应用市场、已连接服务清单及徽标仍待实现。
自定义 MCP 移除。对照 McpServersPanel.tsx 的 removeConfirm 和 DELETE /api/mcp/servers/{name}，新增 Axum 删除路由与 GPUI 确认框。Windows 隔离工作区连接 inventory 后，Escape 取消保留记录，第二次 Enter 确认后 SQLite 服务器数为零。[确认](evidence/mcp-remove-confirm.png)、[完成](evidence/mcp-remove-final.png)。src/mcp.rs 回归测试覆盖重开、同名不同地址重建、旧探测返回及新工具授权默认关闭。未实测第三方托管应用解绑。
MCP 分页及模型可见性。对照 reference/server/drivers/chat-mcp-tools.ts 和 mcp-app-observer.ts，Rust 识别空或重复 cursor，按参考限制读取最多 100 页、2000 个模型可见工具；显式仅 app 可见的工具从 Bot 可授权列表移除。以本机 HTTP 协议夹具实测两页发现，第二轮循环游标检测失败并保留旧授权，第三轮第二页改为 app-only 后仅 count 授权保留。[Axum 探测与 SQLite 结果](evidence/mcp-paged-probe.json)。本次为协议联调，未覆盖应用卡片自身调用工具。
MCP 回合内工具目录。对照 chat-mcp-tools.ts 的受限工具预算与目录搜索，原生 mcp_list_tools 增加 query 与按服务器/工具排序的续页游标。专项测试建立 260 项、授权 259 项，验证跨 256 项边界续读，按描述搜索并排除同样匹配的未授权工具。真实 workbuddy/hy4flash-free 搭配 FastMCP 和 Bot 技能重放，重启后已授权 Bot 回答 COUNT 52610，另一个 Bot 及撤权后的原 Bot 均返回 UNAVAILABLE，服务器只收到一次工具调用。[真实回放](evidence/skill-mcp-catalog-search.json)。大目录续页当前由库测试覆盖。
MCP 执行失败回执。对照 reference/server/drivers/chat-mcp-tools.ts 校验 content、文本项及 isError，区分协议无效和工具主动报告失败。真实 workbuddy/hy4flash-free 调用授权 FastMCP 工具，工具抛出 STOCK_UNAVAILABLE；模型向用户返回同一错误码，SQLite 保留一条失败回执。Windows GPUI 重开后，活动行以失败色显示工具名和失败状态，正文保留错误码。[模型与回执](evidence/mcp-tool-failure.json)、[桌面重开](evidence/mcp-error-activity.png)。原版错误态并排视觉对照待验。
MCP 重试参数一致性。参考 chat-mcp-tools.ts 对执行结果不确定的处理；本机 SQLite 派发回执增加规范化 JSON 的 SHA-256 摘要。使用实际 loopback HTTP 夹具执行 reserve，重开后同编号同参数读取原结果、改数量返回冲突；将隔离库恢复为旧表结构再迁移，旧回执能读取并明确提示无法核对原参数。远端只收到一次执行。验证位于 src/mcp.rs 的 retries_match_original_arguments_across_reopen。此项目为存储和协议层回归。
MCP02 对外 stdio 首条真实链路。对照 reference/docs/mcp-server.md，外部 MCP SDK 启动 nexmind mcp，使用 NEXMIND_PORT 指定已运行的本机 Axum 端口，完成 initialize、tools/list、get_system_health。核对健康结果 PID 与实际服务 PID 相同；结束服务后同一 SDK 会话再次调用返回 isError。stdio 进程无需打开 SQLite。[SDK 回放](evidence/stdio-mcp-health.json)。目前只登记健康读取，自动发现、团队及转录读取、配对授权和写入工具待实现。
MCP02 list_bots 只读投影。对照 reference/scripts/mcp-server.ts 的 projectTask/projectBot，通过运行中的 Axum 读取可见 Bot、当前线程、任务标题和忙闲状态，stdio 同时返回文本 JSON 与 structuredContent。外部 MCP SDK 在隔离工作区读取 Reader，验证 Archived 被排除、活动线程 ID 对应 active 任务且私聊正文标记未出现在返回内容。[SDK 结果](evidence/stdio-mcp-bots.json)。任务模型选择、等待队友等状态字段仍待补齐。
MCP02 list_channels。按 reference/scripts/mcp-server.ts 的 projectChannel 投影频道成员、公告、默认响应者、选中讨论及运行成员。外部 SDK 测试含两个讨论，活动讨论定位准确，输出不含工作目录或转录正文；库测试另验证非选中讨论运行时的 busyBotId 及完成后恢复空闲。[SDK 返回](evidence/stdio-mcp-channels.json)。仅验证普通本地频道，私有 Bot 对话的频道语义仍待实现。
MCP02 list_available_models。按 reference/scripts/mcp-server.ts 的同名工具读取 Axum /api/instances，仅投影实例标识、驱动、名称、目录、支持时的能力和访问字段，快照只留 state。外部 SDK 在隔离工作区读取 Ollama、Codex、Claude 和 Grok，本机 Codex 可用并列出 8 个模型，其余三实例当时不可用；该场景是清单读取，未发起推理。服务测试验证只读声明及拒绝 fresh 参数。[SDK 返回字段和模型数量](evidence/stdio-mcp-models.json)。

外部 MCP 历史读取。对照 reference/scripts/mcp-server.ts 的 get_bot_messages、get_channel_messages 及 mcp-message-projection.ts，实现在 src/stdio_mcp.rs。官方 Python SDK 通过独立 stdio 子进程连接，以隔离 SQLite 数据验证机器人及频道默认活动任务的消息内容，并验证跨归属读取被拒绝。结果见 evidence/stdio-mcp-history.json。此项为工具协议实测，无独立桌面入口。
MCP02 历史页边界回放。对照 reference/scripts/mcp-server.ts 的 inputSchema 和 validate 参数检查，修复 limit 超界仍成功的差异。205 条私聊消息由真实 SDK 验证默认 30、显式 1 和 200 均返回相应页长与 hasMore，0 和 201 被拒绝；显式读取频道主会话后活动任务仍为 roomtask-1。stdio-mcp-history.json 已更新。Rust 单测另验证卡片状态保留、截图像素及凭据值过滤。
MCP02 search_messages。对照 reference/scripts/mcp-server.ts 的同名工具，通过 src/stdio_mcp.rs 调用原生 /api/search。隔离 SQLite 与真实 stdio SDK 回放检出全局 2 条、指定私聊 1 条、频道任务 1 条、空频道主会话 0 条；空查询、超过 500 个 UTF-16 单元的查询及空任务 ID 被拒绝。见 evidence/stdio-mcp-search.json。
MCP02 rename_task。对照 reference/scripts/mcp-server.ts 的同名工具与 projectTask，在 src/stdio_mcp.rs 接通机器人和频道的原生改名接口。真实 SDK 对频道任务重复改名并检查独立 SQLite 连接读到的标题和活动任务，跨归属请求被拒绝。见 evidence/stdio-mcp-rename.json。机器人端亦经 SDK 回放：创建次任务、切回主会话，再重命名次任务，清单中标题已更新，主会话保持活动。
MCP02 create_task。对照 reference/scripts/mcp-server.ts 的 create_task，在 src/stdio_mcp.rs 接入两类所有者的原生任务创建事务。通过独立 stdio SDK 分别在机器人与频道创建默认标题和指定标题任务，使用清单接口核对新任务立即成为活动会话；空白及超长标题请求均失败且原选择保持。见 evidence/stdio-mcp-create-task.json。
MCP02 switch_task。参考 scripts/mcp-server.ts 中的同名工具，src/stdio_mcp.rs 通过原生任务切换接口请求 messages=0。真实 stdio SDK 分别对机器人和频道新建任务、切回主会话、重复选择主会话、切回次任务；每次核对唯一选中项与默认历史查询的会话 ID，跨类型任务 ID 被拒绝。见 evidence/stdio-mcp-switch-task.json。运行中回合的外部 SDK 验收仍待完成。固定版 scripts/mcp-server.ts 的工具说明写有忙频道禁止切换，但其分发调用 POST，server/routes/channels.ts:236–258 仅在保存手机凭据时拒绝此类切换，普通回合运行状态不构成拒绝条件；server/store.ts:982–988 按目标任务切换。以执行路径为准。原生核心回归 room_threads::tests::mcp_channel_activity_tracks_unselected_work 验证在运行中的频道次任务与主会话之间往返后，原回合继续运行并正常完成。凭据保存期间的专门保护仍待验证。
MCP02 切换回执。对照 reference/scripts/mcp-server.ts 的 projectBot/projectChannel，在选择事务内计算机器人 busy/activity/unread 和频道及各任务 working/busyBotId。复用频道清单的运行状态逻辑。独立 stdio SDK 对两类会话各三次切换验证空闲状态字段与默认历史，见 evidence/stdio-mcp-switch-task.json。
MCP02 运行中切换实测。对照 reference/server/routes/channels.ts 和 scripts/mcp-server.ts。隔离 SQLite、独立原生 start_turn/end_turn 进程以及真实 stdio SDK；机器人、频道分别在次任务持有运行锁时切回主会话，回执仅原任务忙，默认历史为主会话；结束原回合后正文仅在原任务读取，清单转为空闲且选择仍为主会话。见 evidence/stdio-mcp-live-switch.json。本次使用受控原生回合输出，未调用模型。
MCP02 wait_for_conversation。对照 reference/scripts/mcp-server.ts 的 waitForJob 与 conversationTail，src/stdio_wait.rs 和 src/stdio_mcp.rs 通过 Axum 版本长轮询读取指定范围的任务及最近十条消息。独立 SDK 在真实原生机器人、频道回合分别等到超时，再携带 since_ms/after_version 等待；结束回合后收到 settled 和对应任务的最后回复。见 evidence/stdio-mcp-wait.json。进度通知、取消以及等待队友和卡片的 SDK 验收待补。
MCP02 私聊待答卡。对照 reference/scripts/mcp-server.ts 的 messageNeedsInput，修复 src/stdio_wait.rs 将 answered 字符串误判为未答的差异。原生受控回合生成带父消息的提问，外部 SDK 等待返回 needs-user/needs-input；经 Axum 重复提交相同答案后重新等待，确认卡片保留 answered=answer 且结束等待用户状态。见 evidence/stdio-mcp-wait-card.json。
MCP02 并发等待与取消。对照 reference/scripts/mcp-server.ts 的 notifications/cancelled 和 -32800，src/stdio_mcp.rs 在长轮询期间继续读帧并处理其他请求。隔离服务和 Python MCP SDK stdio transport 对机器人及频道各验证 30 秒等待中先 ping 再取消，收到原请求 ID 的 -32800；独立清单核对原回合仍运行且可正常结束。见 evidence/stdio-mcp-cancel.json。
MCP02 双端协议回放。以相同受控 HTTP 任务状态分别启动固定版 scripts/mcp-server.ts 和原生 stdio 进程。携带 progressToken 的等待均仅发最终结果；参考版 waitForJob 的 onProgress 钩子未由 stdio 分发器传入。关闭输入时两端均取消在途等待并在退出前返回原请求 ID 的 -32800。修复原生 EOF 丢失回执和缺参 initialize 仍成功的问题。见 evidence/stdio-mcp-wire-parity.json。
MCP02 健康检查和工具声明。对照 reference/scripts/mcp-server.ts get_system_health 与 READ_ONLY，在 Rust stdio 适配层返回 status/endpoint/app/packaged；NexMind 使用自身服务标识。独立 SDK 连接隔离原生服务核对文本与结构化回执，并连接固定版 stdio 进程对照当前已注册工具的全部 annotations。见 evidence/stdio-mcp-health.json。
MCP02 update_bot_profile。对照 reference/scripts/mcp-server.ts 和 server/routes/bot-patch.ts，src/stdio_mcp.rs 仅接受显示名称、职位、简介和分区；src/http_tasks.rs 与 src/bot.rs 在同一 SQLite 事务内写入。独立 SDK 验证重复修改、清除分区和职位、保留简介空白和换行，超长分区导致整组修改回滚，并从独立 SQLite 连接核查结果。见 evidence/stdio-mcp-update-profile.json。
MCP02 send_bot_message。对照 reference/scripts/mcp-server.ts 的归属检查、channelBusyWith、sendReceipt。真实 SDK 对隔离 SQLite 的非活动次任务发送：同一机器人在频道工作时拒收，私聊任务运行时进入队列，相同 send_id 重试返回相同回执，冲突正文被拒；独立连接核对只入队一条，主会话仍被选中。受控回合未调用模型。见 evidence/stdio-mcp-send-bot.json。
MCP02 send_channel_message。参考 scripts/mcp-server.ts 的实际分发按任务级 working 能力支持向非活动任务发送。src/stdio_mcp.rs 共享消息回执投影，接通频道与 mentions。独立 SDK 向运行中的后台频道任务发送，重复 send_id 回执一致，SQLite 队列一条，活动主会话保持；冲突正文、跨归属任务和空 mentions 被拒。见 evidence/stdio-mcp-send-channel.json。
MCP02 edit_bot_message。对照 reference/scripts/mcp-server.ts，src/stdio_mcp.rs 检查机器人/指定任务忙态和归属，通过 Axum 原生编辑路径创建分支。独立 SDK 验证运行中拒绝、跨归属拒绝、空闲时获得新消息 ID；独立 SQLite 连接核对旧文仍存、active_messages 已切至修订正文。工具历史页可同时包含不同分支消息。见 evidence/stdio-mcp-edit-bot.json；本次未验收模型生成正文。
MCP02 编辑后真实模型重新作答。隔离 SQLite 上通过真实 stdio SDK 和 Magpie Chat Completions（workbuddy/hy4flash），第一轮给出随机前缀，第二轮要求拼接独立随机后缀，再从 MCP 历史获取用户消息 ID，编辑为另一后缀。三次均实际生成回复，修订回复准确复用第一轮前缀并采用新后缀；SQLite 中旧回复保留且不在活动分支。见 evidence/stdio-mcp-edit-live-model.json。本项为模型及协议验收。
MCP02 interrupt_conversation。参考 scripts/mcp-server.ts 的指定任务及默认任务逻辑，Rust stdio 和 Axum 校验归属并按运行 ID 提交停止。独立 SDK 启动配置 workbuddy/hy4flash 的后台回复，指定任务停止后 SQLite 记为 cancelled；同机器人另一受控回合保持运行，重复中断空闲任务成功。未观察到该回合的首个流式帧，不能据此认定供应商端生成已停止。频道实际回合仍待回放。见 evidence/stdio-mcp-interrupt.json。
MCP02 频道流式中断。真实 SDK 向当前频道次任务提及成员并发送消息，等 SQLite run_output 确认已发布流式正文，再按频道默认任务停止。workbuddy/hy4flash 实际回合记为 cancelled；同一流程另接受控 Chat Completions SSE，发送端实际观察到客户端断开。两次证据分别见 evidence/stdio-mcp-interrupt-channel-model.json 和 evidence/stdio-mcp-interrupt-channel.json。真实供应商内部推理是否停止仍不可由客户端证明。
MCP02 create_channel。对照 reference/scripts/mcp-server.ts，src/stdio_mcp.rs、http_room_threads.rs、channel.rs 在单次 SQLite 事务内创建频道、成员、分区与响应策略。真实 SDK 验证默认首位成员、明确指定成员、全员及仅提及四种设置；不存在的成员、重复成员、非成员响应者均未留下频道。见 evidence/stdio-mcp-create-channel.json。
MCP02 update_channel。对照 reference/scripts/mcp-server.ts 和 reference/server/index.ts 的 updateChannel，接通 src/stdio_mcp.rs、http_room_threads.rs、channel.rs 的事务内局部更新。真实 SDK 验证只改公告时保留成员与分区，清除分区并替换成员与响应者后保留公告；无效响应者使重命名一并回滚，空更新被拒。见 evidence/stdio-mcp-update-channel.json。凭据提交、团队目标约束等条件仍待对照验收。
MCP02 频道设置与持久提问。核对 reference/server/index.ts 的 channelTaskBlocked 及 packages/phone-protocol/src/ask-question.ts，修复 src/channel.rs 将已结束回合留下的普通待答提问当作忙态的差异。真实 SDK 在非活动任务运行期间更新公告、成员和响应者分别得到 409，单独改名成功；结束回合并产生提问后可更新公告，更新前后该任务均返回 needs-user。见 evidence/stdio-mcp-channel-card-settings.json。其他类别审批卡仍需分别核验。
待移植 6.19。参考 server/routine-input.ts 与 server/index.ts 的 removedGoalLead 判断；同一原生服务、频道负责人和未来调度的实际 HTTP 对照见 evidence/room-goal-gap.json。普通机器人例程创建成功，频道目标创建被拒；当前成员更新通过率不含负责人保护。
6.19 首次负责人回合。实际 Axum 创建与手动触发 room-goal，独立 SDK 从新增的后台频道任务读到 workbuddy/hy4flash 对随机口令的回复，SQLite 确认私聊无该内容。已启用目标阻止移除负责人，暂停并结束运行后可移除。见 evidence/room-goal-coordinator.json。尚待团队多轮协调、等待与恢复、定时实测及 GPUI 验收。
6.19 到期与重启。隔离服务创建一次性频道目标，到期前退出并重新打开工作区；自动调度在新频道任务中驱动 workbuddy/hy4flash 返回随机口令。修正 routines.sql 结算来源，频道回复写入例程运行 output，旧结算触发器在打开数据库时升级。再次重启，HTTP 历史仍只有一次 schedule 运行，输出保留且例程已停用。见 evidence/room-goal-scheduled-restart.json。
6.19 流式回复中断。src/routines.rs 的时钟现在检查运行中频道目标所属任务的操作系统回合锁。真实 workbuddy/hy4flash 回合写入流式片段后强制结束隔离服务，重启后 HTTP 历史只有一条 failed 运行，SQLite 中唯一的 job 为 interrupted。见 evidence/room-goal-stream-crash.json。此项覆盖后台中断结算，团队协作与桌面回放仍待验收。
6.19 多实例回归。src/routines.rs 的 peer_clock_preserves_live_goal_and_reconciles_released_turn 使用独立 SQLite 连接和真实文件锁。另一实例打开工作区并推进时钟后，持锁负责人的运行保持 running；释放锁后连续推进两次，只有一条 failed 历史。与 reference/server/group-tasks.test.ts 的进程重启场景及此前真实模型中断回放互补。
6.19 中断原因。参照 reference/server/index.ts 的重启结算及 store.ts 的目标详情，src/routines.rs 现从已保存的 job outcome 为中断的频道目标返回明确的 error，已有取消原因优先。workbuddy/hy4flash 实际流式回复中强制退出并重启后，从 /api/routines 读取并断言了中文原因，见 evidence/room-goal-stream-crash.json。该证据覆盖运行历史接口，频道内的目标卡片仍待验收。
6.19 会话范围。例程历史按 thread 查询时，src/routine_history.rs 现识别频道目标的独立任务。peer_clock_preserves_live_goal_and_reconciles_released_turn 核验失败记录在该任务可见，频道主会话和负责人私聊均为零条。GPUI 的运行记录已经读取 error；本次验证覆盖数据库查询，未采集界面截图。
6.19 用户取消频道目标。对照 reference/server/routines.ts cancelRun，src/routine_history.rs 识别频道任务、清除待派发计划并按真实会话停止工作回合。回归测试验证排队取消，真实 workbuddy/hy4flash 在流式输出期间经 Axum cancel 中断，任务结算后运行历史保留 cancelled、goalStatus=stopped 及原取消时间。见 evidence/room-goal-user-stop.json。桌面点击仍待验收。
6.19 暂停与删除。对照 reference/server/routine-stops.ts，src/routine_history.rs 在同一事务内撤销排队的频道目标计划并结算历史。暂停产生原因，删除排队项无错误文案；等待项保留两种不同原因。多实例回归用例核验两种排队操作重新打开数据库后的历史和派发计划。桌面运行记录新增对应中文文案，实际显示仍待回放。
例程聊天卡的跨实例刷新。对照 reference/server/routines.ts 更新例程时 updatedAt 单调递增的约定。src/routine_tools.rs 的 create_receipt_card_branch_fork_and_scoped_undo 通过第二个 SQLite 连接在相同毫秒写入两个不同调度，已打开会话的卡片逐次刷新，第二个版本号恰好增加一，卡片显示第二次写入的调度。验证范围为桌面所用卡片数据，不包含窗口绘制。
UI01 搜索输入框。对照 SidebarSimpleTop.tsx 的 SidebarSearchPill，src/desktop.rs 调整高度为 34 逻辑像素，补入左侧 15 像素搜索图标、24 像素关闭按钮和内边距。Windows 2304×1296、144 DPI、Daylight 隔离工作区，从侧栏打开搜索后直接输入 Writer，实拍可见输入值、机器人和消息命中及原聊天正文，见 evidence/chat-replay-simple/search-pill-filter.png。本轮为原生端实拍，尚缺同状态原版并排截图。
UI01 搜索键盘回放。参照 SidebarSimpleTop.tsx 搜索输入框的 focus-within 与 Escape 入口，GPUI 在输入取得焦点时显示主题焦点边框。Windows 144 DPI 实拍 search-pill-focus.png、search-pill-escape.png、search-pill-reopen.png（位于 evidence/chat-replay-simple）：输入 Writer 后按 Escape 恢复侧栏，直接按 Enter 从原按钮重开空输入。三帧正文末条均为 Writer line 036。此组为原生端键盘实测，尚缺原版同状态回放。
UI01 搜索关闭按钮。Windows GPUI 回放复现从搜索输入按 Tab 后关闭按钮有焦点、整条搜索框焦点边框消失。参照 SidebarSimpleTop.tsx 的 focus-within，src/desktop.rs 将判断改为搜索框内任一子控件持有焦点。重新编译后实拍 search-pill-tab.png 可见内外两层焦点指示；Enter 后 search-pill-enter-close.png 显示原侧栏与 Writer line 036（evidence/chat-replay-simple）。
UI01 消息搜索与定位。参照 SearchResults.tsx 的 MIN_QUERY、DEBOUNCE_MS 与消息结果数，桌面全局消息搜索使用两个 UTF-16 单元门槛和 250 ms 防抖；侧栏名称过滤单独工作。Windows 144 DPI 同一 Writer 会话输入 W，再补全 Writer line 001，列表显示一条消息。点击后侧栏关闭搜索，正文从末条 036 跳到并高亮 001，出现返回最新消息入口。实拍见 evidence/chat-replay-simple/search-one-letter.png、search-one-hit.png、search-first-land.png。
分支搜索。对照 SearchResults.tsx 的 onActivePath，在 src/search.rs 的后台查询中读取已命中消息的活动路径状态，GPUI 侧栏为非活动命中显示“其他版本”。Windows 实拍由隔离 SQLite 预置一对同级消息：当前为 Replacement ending（2/2），搜索显示 Writer line 036 属于其他版本，点击后切至 1/2 并高亮该消息。见 evidence/chat-replay-simple/search-inactive-hit.png 与 search-inactive-land.png。branches 定向测试验证切换活动路径后的再次查询。
搜索结果摘要。对照 SearchResults.tsx 的 mark，GPUI 侧栏按摘要内的 UTF-8 字节范围高亮命中词；Axum 序列化时转换为参考协议的 UTF-16 偏移。search_preserves_literal_unicode_and_cross_thread_order 覆盖截断、空白合并、中文及 emoji。Windows 桌面实拍见 evidence/chat-replay-simple/search-snippet-highlight.png。原版同状态截图仍待补齐。
搜索结果发送者与时间。对照 SearchResults.tsx 的 from ?? name、formatTime(at)，GPUI 侧栏使用消息记录的发言者并在右侧显示本地时分，缺发送者时显示会话名。Windows 隔离 SQLite 预置同频道两位发言者，输入 Review complete 后实拍显示 Writer 23:08、Review 23:07，见 evidence/chat-replay-simple/search-speaker-time.png。Rust 回归另外验证通过 save_room_reply 写入后的频道、发送者与时间。
任务消息搜索。参照 routes/threads.ts 与 SearchResults.tsx，src/search.rs 为消息返回所属机器人或频道名及独立的可选 task 标题。GPUI 用“发送者 · 任务”呈现。Windows 隔离数据的两个 Writer 任务包含相同正文，搜索后可见 Publish 与 Proofread 两条可区分的结果。见 evidence/chat-replay-simple/search-task-title.png。Rust 测试验证正常创建任务与发送消息后主会话和任务的 API 字段。
频道任务搜索定位。对照 reference/src/lib/focus-message.ts 的 groupTask 切换，在 Windows GPUI 从私聊搜索隔离 SQLite 预置的同频道双任务，列表分别标出发言者和 Publish、Draft；点击 Publish 后，频道标题 News、任务标题 Publish、侧栏选中项及高亮正文一致，room_thread_selection 实查为 (1,-2)。见 evidence/chat-replay-simple/search-room-task-hits.png 和 search-room-task-land.png。Rust 回归用正常创建频道任务与回复入口，核验全局查询返回两项、限定 Publish 只返回一项。
侧栏搜索空态。对照 Sidebar.tsx、SearchResults.tsx 与 zh.json，达到消息搜索门槛后独立渲染消息区，查询中显示标题，完成后显示数量，零条时保留原始查询大小写，失败提示限定在搜索区。Windows GPUI 真实输入 WritER，仅命中 Writer 会话时仍显示消息 · 0；追加 Z 后会话消失并展示新查询的消息空态。见 evidence/chat-replay-simple/search-name-empty.png 与 search-fully-empty.png。失败提示未在本次桌面回放触发。
搜索异常桌面回放。隔离 SQLite 中单条频道命中的发言者名置为 blob，GPUI 搜索 Review complete 在侧栏消息区显示红色读取错误，聊天仍显示 Writer line 036；恢复 text 后追加 by，原窗口显示两条匹配，错误消失。见 search-hit-decode-error.png、search-hit-decode-recovered.png（evidence/chat-replay-simple）。另一次测试暂移共享视图 named_room_threads，搜索和工作区刷新均报错；恢复视图后搜索可恢复，底部工作区错误仍保留，见 search-query-error.png、search-query-recovered.png。后者涉及共享刷新错误生命周期，仍待核对。
共享刷新错误恢复。src/desktop/order.rs 为目录刷新记录独立的错误状态，成功同步后清除对应提示。Windows 144 DPI 重复前次隔离工作区视图缺失测试，故障期间侧栏与底部分别报错；恢复 named_room_threads 后同一窗口返回一条消息命中，底部提示也消失，正文末条仍为 Writer line 036。新证据 roster-query-error.png、roster-query-recovered.png 保存在 evidence/chat-replay-simple，前次失败截图保留。
搜索会话标识。对照 reference/src/components/SearchResults.tsx 的 BotAvatar 与频道 # 标记，src/desktop.rs 复用会话机器人头像，并为频道命中显示圆形 #。在隔离 Windows GPUI 同时搜索私聊、频道中相同短语，三条命中分别出现 Writer 头像和两个频道标记，仍可见命中词、发言者及时间。见 evidence/chat-replay-simple/search-result-identities.png。
侧栏消息搜索上限。对照 reference/src/components/SearchResults.tsx 的 limit=40 与 40+，Windows GPUI 使用 45 条预置消息，实际查询显示“消息 · 40+”，首条 Writer line 045，见 evidence/chat-replay-simple/search-forty-results.png。src/search.rs 的 sidebar_limit_keeps_latest_matches_when_timestamps_tie 逐项核验同一毫秒交错写入私聊与频道时仍按全局写入序返回第 45 至第 6 条。
MCP create_bot 持久化前置。按 reference/scripts/mcp-server.ts 的创建参数，在 src/bot.rs 复用既有资料与部门写入路径，一次 SQLite 事务创建机器人、主会话、职位、描述及部门关系。creating_bot_and_assigning_section_commit_together 验证超长部门导致整次回滚，合法写入重启后可读。本项是存储层验证，尚未接入对外工具；工具数维持原登记。
create_bot 的命名创建 HTTP 路径。对照 reference/server/routes/bots-create.ts 和 scripts/mcp-server.ts，在 src/http_tasks.rs 接入 POST /api/bots，合法名称、职位、描述与部门返回 201。隔离真实服务拒绝超长部门（400）；重启同一工作区后 fleet 只有一位 Writer，保留原 id、职位、描述、部门和主任务。见 evidence/create-bot-http-profile.json。指定模型、参考版其他创建选项及 stdio 工具仍待接入。
create_bot 资料路径已接入 stdio MCP。真实 Python MCP SDK 初始化并发现工具、调用创建 Writer（职位、描述、部门），返回带活动主任务的成功结果，随后拒绝空白名称，Axum fleet 实查只有一个机器人。见 evidence/stdio-mcp-create-bot-profile.json。19 个工具入口可发现，其中 create_bot 的可选模型与 effort 尚待接入；完整验收数不因此增加。
create_bot 指定 HTTP 实例模型。参照 checkedModelSelection，stdio 要求 instance_id、model 成对，Axum 获取当前 HTTP 实例目录并核验可用性、模型和推理强度。真实 MCP SDK 指定 openai-compat 的 workbuddy/hy4flash 创建成功，SQLite provider_models 实查一致。遗漏实例、未知模型及 HTTP 实例未提供的 effort 均未新增机器人。见 evidence/stdio-mcp-create-bot-model.json。CLI 实例及其推理强度仍待接入。
MCP 创建后的首个真实回合。独立 Python MCP 客户端调用 create_bot 指定 openai-compat/workbuddy/hy4flash，再用返回的 id 与 activeTaskId 调用 send_bot_message。实际模型原样回复随机口令，SQLite job_runs 联查回复消息为 bot-1、completed；用相同 send_id 重投后仍仅一次运行、一条用户消息。见 evidence/stdio-mcp-created-bot-first-turn.json。
create_bot 本地 CLI。Axum 按请求实例读取 Codex、Claude 或 Grok 的目录，CLI 引擎标记与所选模型在机器人创建事务内一起写入。真实 Python MCP SDK 在隔离工作区选择本机 Codex 目录默认模型并发起回合；模型回显随机口令，SQLite 确认有一条 codex_sessions 记录，重复发送仍只有一次运行。见 evidence/stdio-mcp-created-codex-first-turn.json。Claude、Grok 创建后回合与可选 effort 尚待验收。
create_bot / Claude Code。默认 PATH 中 Claude、Grok 均缺失，真实 SDK 指定任一实例都返回错误且 fleet 仍为空，见 evidence/stdio-mcp-create-cli-unavailable.json。独立配置改用本机官方 Claude Code 可执行文件及隔离配置目录，由本机兼容 Anthropic 的网关提供 workbuddy/hy4flash。真实 SDK 创建 Claude 机器人后调用 send_bot_message，模型返回随机口令，SQLite 确认一条 claude_sessions；同 send_id 重投后只有一次运行。见 evidence/stdio-mcp-created-claude-first-turn.json。Grok 正向回合及 effort 仍待实测。
Codex 推理强度。参照 codex-catalog.ts 与 checkedModelSelection，保留 model/list 各模型的 supportedReasoningEfforts，按原版次序返回 effortLevels；create_bot 校验并随机器人写入 SQLite，所选模型的 turn/start 携带 effort。真实 MCP 客户端从实机目录取可用档位，创建后通过本机 Codex 完成随机口令回合，见 evidence/stdio-mcp-created-codex-effort.json。本项未验证 Claude/Grok 的强度支持。
Claude 推理强度。对照 reference/server/drivers/claude.ts 的实例能力和 --effort 启动参数，实例目录公开 low、medium、high、xhigh、max；Axum 优先校验模型自己的档位，缺少时使用实例档位。SQLite 随创建保存选择，Claude 回合按当前模型传入 CLI。官方 Claude Code 通过本机网关以 workbuddy/hy4flash、low 完成随机口令回复，见 evidence/stdio-mcp-created-claude-effort.json。Grok 驱动未查到相应能力声明，真实回合环境仍缺。
MCP list_bots 模型读回。参照 scripts/mcp-server.ts projectBot.modelSelection，从当前引擎及其 SQLite 范围读取模型；Codex/Claude 仅在匹配所选模型时附上已存 effort。真实 SDK 创建 Codex 机器人，立即 list_bots 及重启服务并重新初始化 SDK 后再次列出，两次结果均与创建返回的 id、实例、模型和 effort 一致。见 evidence/stdio-mcp-list-model-restart.json。
update_bot_profile 回执。参照 reference/scripts/mcp-server.ts 的 projectBot，资料更新接口从 SQLite 读出实际模型选择并随回执返回。真实 SDK 将 Writer 改名 Editor 并移入 Review 部门，返回相同 Codex 模型及 effort；重启后 list_bots 再次验证 id、资料与模型。见 evidence/stdio-mcp-edit-profile-model.json。
MCP 模型发现至创建。按 scripts/mcp-server.ts 的 list_available_models 与 checkedModelSelection，以同一真实 Python SDK 会话全程通过 stdio 读取模型选项。Codex 使用模型级 effortLevels，Claude 使用实例级能力；两者分别用未公布档位创建均失败，再用目录提供的档位创建均成功，最终 list_bots 恰为两个机器人。证据 evidence/stdio-mcp-catalog-to-selection.json 含实际目录档位与创建回执。
set_bot_model 机器人级路径。与 create_bot 共用模型目录校验；同一 SQLite 写事务检查机器人的各私聊任务、切换引擎、替换模型与 effort。真实 SDK 从 HTTP 切到 Codex 再切回 workbuddy/hy4flash，主会话实际回复随机口令，见 evidence/stdio-mcp-set-bot-model.json。Rust 回归确认子任务有活动回合时拒绝，结束后可切换。现有 20 个工具入口均可发现，set_bot_model 的 task_id 作用域仍待实现。
子任务引擎隔离。src/codex.rs 以 SQLite 保存私聊子任务的本地 CLI 或 HTTP 选择，未单独设置的任务继承机器人引擎。Codex 重试列表按任务当前引擎过滤。src/headless.rs 按会话选择驱动。child_engine_can_override_or_inherit_without_changing_its_siblings 通过，全部 179 项库测试通过。此项仅计入存储与路由回归；MCP task_id 写入与桌面实测待验收。
GPUI 模型设置作用域。src/desktop.rs 与 panel.rs 的引擎按钮和模型发现共用面板目标；打开机器人默认模型时读取机器人，当前任务模型读取任务。无 HTTP 配置时，私聊发送检查任务自己的 CLI。Windows 桌面目标 cargo check 通过、已有 4 项桌面目标测试通过；此操作的桌面回放仍待验收。
set_bot_model 子任务路径。对照 reference/scripts/mcp-server.ts 的 task_id 分支，stdio 工具将请求发给任务 PATCH；Axum 共用实例目录校验，SQLite 在写事务中检查归属及 busy，再保存引擎、模型与 effort。真实 SDK 创建非活动子任务，在 Codex 与 HTTP 之间切换，验证回执 taskId、active 和模型，再在同一子任务以 workbuddy/hy4flash 完成随机口令回放。见 evidence/stdio-mcp-set-child-model.json。服务目标 13 项测试通过。主任务独立选择、CLI 消费任务级 effort 和重启读回待验收。
任务级推理强度。对照 reference/scripts/mcp-server.ts 的 checkedModelSelection 与任务 PATCH，src/bot.rs 统一读取任务覆盖或机器人默认档位，Codex turn/start 和 Claude --effort 均按实际会话及模型选择。Rust 重开 SQLite 后验证主会话和兄弟任务 high、子任务 low，以及显式清空子任务强度。真实 MCP SDK 为非活动子任务选择 Codex low，由本机 Codex 完成随机口令并在该任务记录原生 session；证据 evidence/stdio-mcp-child-codex-effort.json。该回放验证真实回合及落库，未独立抓取 CLI 报文；Claude 子任务仍待实测。
MCP list_bots 的任务模型读回。参照 reference/scripts/mcp-server.ts projectTask，src/http_tasks.rs 逐任务返回 SQLite 中的有效模型与档位。隔离 Claude 配置、真实本地 CLI 与网关 workbuddy/hy4flash 下，SDK 对非活动子任务设置 low 并发送随机口令，返回正文匹配，Claude 原生会话落在该子任务。重启服务和 SDK 后，list_bots 读回 low、原 taskId 和未激活状态，同一机器人的默认选择仍无 effort。服务 13 项测试通过。见 evidence/stdio-mcp-child-claude-restart.json；桌面入口未在本轮回放。
Bot 协作状态。对照 reference/server/index.ts 的 wireTask、wireBot 以及 scripts/mcp-server.ts 的 projectBot。task_settings 将等待回执的 queued/running 派发关联到发起任务，本回合仍忙时抑制等待标记；机器人级字段取当前活动任务。Rust SQLite 回归验证派发后等待、接收方异常退出恢复后清除。真实 stdio MCP 在 Claude 回合后重启服务，list_bots 读回机器人和子任务均为 false，见 evidence/stdio-mcp-idle-teammate-status.json。运行中派发的 MCP 桌面并行回放、原版 checkWork 来源仍待核对。
GPUI 派发等待提示。对照 reference/src/components/ChatView.tsx、SidebarBotActivity.tsx 与简体中文 chat.teammatesWorking。src/desktop.rs 在发起任务的侧栏预览及聊天区显示队友正在工作，本会话活跃回合优先；桌面与服务通过 SQLite waiting_peer_origins 读取待回执派发。peer_tasks 回归实际领取队列并重开数据库，断言 DirectTask 等待由真转假；Windows 桌面目标编译并通过 4 项既有测试。提示位置、切换时机及双端截图仍待实测。
收件箱派发等待。参照 InboxActive.tsx 的 inProgress 和 FinishedThreads.tsx 的排除条件，inbox_threads.sql 关联私聊发起任务的待回执派发，GPUI 收件箱显示队友正在工作。peer_tasks SQLite 回归验证任务在 Active 分组、接收方异常退出并由后台恢复后等待状态消失。Windows 桌面目标编译及 4 项测试通过，尚未取得该状态的双端收件箱截图。
收件箱等待筛选。thread-filter.ts 的 threadStatus 将等待队友归入 waiting，并优先于排队。src/inbox_threads.rs 已对齐；peer_tasks 的真实 SQLite 队列回归验证发起会话仍在 Active，按成员与等待筛选可见，工作中筛选排除。对照 InboxPanel.tsx，GPUI 无匹配时添加清除筛选按钮，同时恢复成员与状态；桌面目标编译和 4 项既有测试通过，点击与焦点仍待桌面实测。
收件箱筛选 GPUI 实测。Windows 隔离工作区含一个已读 Review 会话，点击侧栏收件箱、全部状态、等待中，空态出现；点击清除筛选后恢复全部状态和 Review 行，左侧原聊天内容始终可见。对照 InboxPanel.tsx 的 noMatch 和 clear 入口。原生窗口缩略实拍见 [菜单](evidence/inbox-status-filter-menu.png)、[空态](evidence/inbox-status-filter-none.png)、[清除后](evidence/inbox-status-filter-cleared.png)。本轮验证鼠标操作，键盘焦点与原版同条件截图仍待验收。
收件箱筛选生命周期。原版 InboxPanel 内部 useState 初始化空筛选，关闭后卸载。GPUI 从侧栏重新打开时重置成员与状态后刷新列表。2304×1296 Windows 隔离窗口实测，先选择等待中进入无匹配状态，点击面板关闭后再次打开，恢复全部状态与 Review 行。[关闭前](evidence/inbox-filter-before-close.png) · [重开后](evidence/inbox-filter-after-reopen.png)。
收件箱菜单键盘焦点。InboxPanel.tsx 在面板内处理未被子控件消费的 Escape。修复前第二次 Escape 后面板仍开着；GPUI 筛选菜单通过 action_context 将焦点交回面板。2304×1296 实测依次打开状态菜单、Esc、Esc、直接输入 FOCUS721，最后聊天草稿显示相同文本。见 evidence/inbox-escape-menu.png、inbox-escape-first.png、inbox-escape-second.png。原版同条件运行截图尚待取得。
收件箱搜索入口。对照 InboxPanel.tsx 和 inbox-answer.ts matchesSearch，GPUI 有当前事项时显示搜索框。按空白分词、忽略大小写，匹配发件人、会话名、正文与问题建议；搜索期间隐藏会话分组，重新打开清空输入。检索中最后一条事项被处理时保留输入框以便清除查询。桌面目标既有 4 项测试通过，搜索输入、选择项文案与双端画面仍待专项验收。
GPUI 收件箱搜索实测。隔离 SQLite 两张问题卡，2304×1296 Windows 原生窗口中输入 wRiTeR reJect MAPLE，发件人、建议按钮和正文分别命中，只保留 Writer。追加 ZZNOHIT 显示无匹配，关闭并重开恢复 Review 与 Writer，两条未读均保留。对照 inbox-answer.ts matchesSearch 的全词匹配，截图见 evidence/inbox-query-two.png、inbox-query-hit.png、inbox-query-miss.png、inbox-query-reset.png。原版同条件视觉验收仍待补齐。
收件箱宽度。按 InboxPanel.tsx 的 simple 320、advanced 380、加宽 min(640,60vw)，GPUI 在宽窗口提供原生切换按钮，窄窗使用全宽。Windows 2304×1296 桌面列表搜索 MAPLE 后加宽、收窄，保留查询和 Writer 卡片。证据 evidence/inbox-width-normal.png、inbox-width-wide.png、inbox-width-restored.png。高级模式和窄窗仍待实拍。
收件箱跨断点回放。对照 use-media-query.ts PHONE_LAYOUT 与 InboxPanel.tsx，Windows 客户区从 2304×1296 缩至 878×794 物理像素后，收件箱全宽，隐藏宽度按钮。恢复原尺寸后仍为加宽面板，搜索词 MAPLE 和唯一 Writer 卡片保留。列表关闭按钮现与 Escape 共用 leave_inbox，点击关闭后直接输入 RETURN721 出现在原聊天草稿。见 evidence/inbox-narrow-query.png、inbox-resize-query.png、inbox-close-draft.png。
收件箱全部已读与待处理数。对照 InboxPanel.tsx 的 forYouCount 和 rows.some(unread)，标题显示待处理数，只有存在未读行时显示全部标为已读。Windows GPUI 两条未回答问题均标为已读后，批量按钮消失，标题仍为 2；单独将 Writer 标为未读后批量按钮恢复。另用空收件箱执行同一入口。截图 evidence/inbox-readall-before.png、inbox-readall-after.png、inbox-readall-one.png、inbox-readall-empty.png。
收件箱正文阅读入口。对照 InboxRow.tsx 的行主按钮 onOpen。GPUI 问题/消息卡正文可打开阅读详情，复用 read_inbox 的 SQLite 已读写入。Windows 搜索 MAPLE 后点击 Writer 正文进入阅读页，按 Esc 回到同一查询，唯一卡片变为可标为未读，聊天仍为 Review。截图 evidence/inbox-body-reader.png 与 inbox-body-return.png。
普通收件箱消息的阅读与原会话定位。对照 InboxPanel.tsx 的 open 条件，有 replies 的消息可在面板阅读。Windows 隔离 SQLite 使用真实表结构及外键创建 Writer 的 MAPLE report 消息；GPUI 点击正文出现回复框，Esc 返回后标记完成，展开已完成列表，点击查看原会话后切到 Writer 并高亮 MAPLE report。见 evidence/inbox-news-reading.png、inbox-news-done.png、inbox-news-expanded.png、inbox-news-origin.png。本轮验证下游用户交互，测试消息由 SQLite 夹具提供。
搜索后的阅读导航。对照 InboxPanel.tsx 的 rows、ids 和 position，列表、阅读器上下条及事项处理后的候选行共用搜索条件。Windows 隔离工作区有两张待答卡，搜索 MAPLE 仅匹配 Writer，打开后上一条和下一条均禁用，点击下一条仍为 Writer，见 evidence/inbox-reader-filter-next.png。自动处理后的焦点仍待回放。
完成最后一项后的阅读导航与空态。Windows 夹具中搜索 MAPLE、打开 Writer 消息并于详情标记完成，自动回到无待处理事项的列表。按 InboxPanel.tsx 的 listed.length 条件修复此前重复出现的空态和无匹配提示，覆盖早期保留搜索框的实现记录；此时隐藏搜索框，仍可查看已完成。随后按 Esc 直接输入 BACK721，草稿出现在原 Review 聊天。见 evidence/inbox-completed-query.png、inbox-completed-draft.png。
收件箱空态双端对照。证据 inbox-empty-reference-native.png 左侧为固定版原生 React 组件经 Chrome 回放，右侧为 GPUI。两侧 Daylight、简洁模式、1536×864 逻辑像素、1.5 倍缩放、相同机器人和消息文本；原版使用隔离 HTTP 数据夹具，显式返回 rows 为空，任务元数据与 SQLite 自动生成的主任务不同。原版显示收件箱图标、空态文案与圆形关闭按钮，NexMind 的空态文案、关闭按钮及已完成会话分组仍有差异。聊天消息垂直位置亦有差异。此截图用于差异定位，视觉项继续待验收。
收件箱空态与标题按钮修正。保留上一版对照图，新增 evidence/inbox-empty-controls-aligned.png，左侧固定参考、右侧本次 GPUI 复拍。匹配原版空态标题、22 像素图标、说明文字行高、34 像素圆形宽度与关闭按钮。简中参考版本的空态说明回退到英文，本次按实拍保留此表现。仍可见聊天消息纵向位置、按钮底色及测试任务元数据差异。
聊天记录垂直布局。src/desktop.rs 的虚拟列表改为顶部对齐，初始化、切换会话及刷新最新页时显式定位末尾，按实际滚动距离判断是否读到末尾。Windows 2304×1296 实测单条 Review 位于标题下，Writer 的 36 条记录打开时第 036 条位于输入框上方。短会话双端截图 evidence/chat-short-history-top.png，长会话实拍 evidence/chat-long-history-tail.png。日期分隔行、消息颜色仍有差异。
聊天日期分隔。对照 chat-bubble.ts needsStamp、DaySeparator.tsx、transcript-derivations.ts dayLabel，src/desktop.rs 读取历史消息 at_ms，按本地日期显示首条和跨日分隔，简洁模式还在相邻消息间隔至少 15 分钟时显示。Windows 使用相同毫秒时间、Daylight 和 2304×1296 复拍，双端首条均为 6月15日周日 23:06，见 evidence/chat-history-date-reference-native.png。当前截图仅覆盖首条；跨日、阈值及特殊消息仍需专项验证。
聊天时间分隔与分组边界。对照 chat-bubble.ts simpleRowLayout 的 breakBefore，分隔行现在中断两侧同一发送者的气泡连接。Windows 简洁模式四条连续用户消息实拍，间隔 899999ms 的第二条无分隔，恰隔 900000ms 的第三条显示 23:58，跨午夜的第四条显示次日 00:00。桌面测试累计五项，新增回归覆盖简洁与高级模式、午夜和缺少时间戳。见 evidence/chat-stamp-boundaries.png。
高级模式聊天分组。按 ChatView.tsx 的 simple 条件，仅简洁模式启用 simpleRowLayout 的连排间距及 joinedCorners。Windows 用与 chat-stamp-boundaries.png 相同的四条消息和时间切换为高级模式，前三条独立显示、同日 15 分钟间隔不插时间行，午夜仍显示日期，见 evidence/chat-stamp-advanced.png。
聊天分隔双端回放。固定版 ChatView 通过隔离的 API 数据使用与 GPUI 相同的四条用户消息、时间、Daylight、1536×864 逻辑尺寸及 150% 缩放。简洁模式两端均有 23:29、23:58、次日 00:00 三条分隔，高级模式均只有首条和跨日两条；简洁模式前两条同组。并排实拍左原版右 GPUI，见 evidence/chat-stamp-pair-boundaries.png 与 evidence/chat-stamp-pair-advanced.png。两端纵向间距累计差异、气泡色及高级模式侧栏和输入区布局仍可见，页面视觉继续待验收。
纠正简洁模式气泡色对照。前一组截图原版 Writer 配置 cyan，而原生夹具未指定颜色，读取默认 blue。保持消息、时间、主题和尺寸，将隔离 SQLite 中的机器人颜色同步为 cyan 后，原版与 GPUI 在气泡区域的主填充均实测 RGB(0,128,148)。对照图 evidence/chat-cyan-same-settings.png。此结论限简洁模式 cyan 实色，字体抗锯齿、间距与高级模式渐变仍分别核对。
高级模式彩色用户气泡。依据固定版 userBubbleTone 测出 12 种命名颜色的深端值；GPUI 在开启彩色气泡的高级模式绘制原生线性渐变，简洁模式维持实色。Windows 同一 cyan 机器人双端实拍并采样，左下均深于右上；GPUI 水平方向过渡较强，两端尚非逐像素一致。证据 evidence/chat-advanced-cyan-gradient.png。
CLI03 OpenCode 本机协议联调。参考 builtIn.ts 注册 OpenCodeDriver，acp/opencode-go.ts 使用 opencode acp、configId=model。Windows 隔离配置、数据与工作目录，OpenCode 1.19.0 通过 ACP v1 initialize、session/new 和 session/set_config_option 选择本机 Magpie 提供的 workbuddy/hy4flash；真实 session/prompt 收到两个文本分块、end_turn 及准确随机口令。证据 evidence/opencode-real-acp-first-turn.json。此项为外部协议联调，NexMind Rust 驱动、设置入口、会话恢复与停止仍待实现验收。
CLI03 OpenCode Rust 客户端联调。src/grok_client.rs 的 opencode_live::real_turn 在 Windows 隔离配置与临时工作目录中启动真实 opencode acp，以 magpie/workbuddy/hy4flash 发送随机口令，分块合并后的回复与口令完全一致，结束原因为 end_turn。cargo test --lib opencode_live::real_turn -- --ignored 实测 1/1 通过。此次范围仅为客户端首回合；桌面引擎入口、重启恢复和停止继续待验。
CLI03 OpenCode 跨 CLI 进程上下文恢复。Windows 隔离环境运行 opencode_live::real_turn：第一回合回复随机口令，终止并等待原 CLI 进程退出，再启动新的 opencode acp，用原目录和 sessionId 执行 session/load。第二回合只要求复述上轮口令，收到完整原值，两轮均 end_turn。真实用例通过（8.42 秒）。此回放直接传递会话编号，应用 SQLite 绑定、桌面重启恢复仍待验证。
CLI03 OpenCode SQLite 绑定。src/codex.rs 初始化独立 opencode_sessions，src/grok_client.rs 按启动的引擎保存成功回合、选择工作目录，src/jobs.rs 在回退后清除过期绑定。src/native_sessions.rs 的文件数据库测试实测匹配消息锚点恢复、Grok/OpenCode 隔离、切换到旧锚点不复用。真实 CLI 和 SQLite 分别已验证，桌面发起的应用重启链路仍待实测。
CLI03 OpenCode 真实流式取消。对照 reference/server/drivers/acp/core.ts 的 cancelMeta 条件，OpenCode 仅发送 sessionId，Grok 保留自己的取消元数据。Windows 隔离 OpenCode + magpie/workbuddy/hy4flash 长回复在第一个非空文本块后触发停止，真实 session/prompt 返回 cancelled，随后执行后台会话清理成功。src/grok_client.rs 的 opencode_live::cancel_after_first_text 单独运行通过（10.04 秒，含启动和首块等待）。桌面按钮链路仍待验证。
CLI03 OpenCode 模型选择与派发。依据 builtIn.ts 和 opencode-probe.ts 接入 GPUI 引擎选择、后台派发及 SQLite 机器人和子任务引擎选择。模型列表读取真实 session/new 的 model select 嵌套选项。Windows 隔离提供商配置下，discovers_configured_model 经本机 CLI 自动检测发现 magpie/workbuddy/hy4flash。库测试 181 项通过，含父子及同级引擎重启读取；cargo check --features desktop 通过。桌面按钮回放、旧库升级实测、服务端引擎发现及界面差异仍待验。
CLI03 Windows 文件数据库升级回归。src/codex.rs 的 legacy_task_engines_upgrade_preserves_overrides_and_http 在临时工作区重建旧版引擎表，使用 Workspace::open 迁移，验证父机器人 Grok、子任务继承、显式 HTTP 和 Claude 覆盖。随后切换父机器人及指定子任务至 OpenCode，再次打开后保留预期值，foreign_key_check 无违规。实测 1/1 通过；此夹具复现旧版引擎表结构，未使用用户工作区。
CLI03 Axum OpenCode 实例接入。对照 reference/server/instance-fleets.ts DEFAULT_FLEET，以 opencodeGo 对外标识 OpenCode；SQLite 保留已有 cli:opencode。src/http_instances.rs 纳入枚举和刷新，src/http_tasks.rs 使用同一目录校验模型选择，src/service_models.rs 缓存探测 30 秒并合并并发探测。真实 CLI 目录测试 discovers_configured_model 通过，桌面特性编译通过；HTTP 请求与 GPUI 联合实测待验。
CLI03 Windows Axum 实际 HTTP 回放。隔离的 NexMind 数据目录与 OpenCode 配置下，POST /api/bots 经真实 CLI 目录验证 opencodeGo 与 magpie/workbuddy/hy4flash，返回 201。GET /api/mcp/fleet/bots 读取选择，结束服务后用同一目录重新启动，HTTP 再读得到相同实例与模型。见 evidence/opencode-http-restart.json。该链路验证引擎配置落盘；尚未验证桌面重启后的聊天续接。
CLI03 OpenCode GPUI 重启续聊回放。Windows 2304×1296、150% 缩放，在隔离工作区经 Axum 创建已配置 OpenCode 的机器人，实际点击 GPUI 侧栏和输入区并回车发送随机口令。关闭桌面进程，重新启动同一工作区后仅要求复述前一条口令。两次 job_runs 均 done，回复分别与随机值完全相同，opencode_sessions 两次读取同一 sessionId。证据 evidence/opencode-gpui-turn-1.png、evidence/opencode-gpui-turn-2.png。桌面引擎选择操作与停止按钮仍待实测。
CLI03 GPUI 停止实测。Windows 隔离 OpenCode 回合在聊天页显示正在回复时，确认桌面进程 6332 已启动 opencode.exe 子进程 24148；实际点击输入框右侧停止方块，SQLite job_runs 变为 cancelled/stopped，桌面仍运行时复查已无 OpenCode 子进程。见 evidence/opencode-live-stop.png、evidence/opencode-after-stop.png。本次点击发生在等待回复时；首个文本块后的 CLI 取消另有协议实测。
CLI03 OpenCode 模型显示名。按 opencode-probe.ts 核对模型选项，GPUI 与 Axum 目录使用提供商和模型显示名；桌面搜索同时匹配显示名与原始 ID，选中后保存原始 ID。grouped_models_keep_selectable_ids_and_provider_names 验证嵌套分组、Zen 和 OpenRouter 名称、多级 ID、去重及非法空格；桌面特性编译通过。设置页面的实际点击回放待验。
CLI03 OpenCode 桌面引擎与模型选择。Windows 2304×1296，隔离工作区创建未配置模型的机器人，点击侧栏机器人与聊天标题打开详情，在机器人引擎中点击 OpenCode；真实 ACP 目录返回 Magpie · Workbuddy。点击模型后当前模型变为 magpie/workbuddy/hy4flash。SQLite 核对 opencode_bots 中 bot=1，provider_models 中同一 bot 的 endpoint=cli:opencode、model=magpie/workbuddy/hy4flash。见 evidence/opencode-gpui-model-selection.png。
CLI03 GitHub Copilot 首回合。对照 reference/server/drivers/acp/copilot.ts，在临时目录安装 1.0.105，按 --acp --stdio 启动，默认 auto 时不发模型切换请求，清除继承的 COPILOT_ALLOW_ALL、GH_TOKEN、GITHUB_TOKEN。真实协议联调返回 end_turn 和正确文本，session/new 此环境仅列 mode、allow_all；清空临时 HOME 和常用令牌仍可生成，登录失效未得到验证。证据 evidence/copilot-acp-isolated-probe.json。src/grok_client.rs 的 copilot_auto_real_turn 另经 Rust 客户端验证随机口令，1/1 通过。SQLite 引擎独立存储已接入；产品入口、模型刷新、恢复及 MCP 配置待验。
CLI03 Copilot 跨进程两轮回放。固定版 core.ts 对此驱动使用 session/load。Rust 用例 copilot_auto_real_turn 启动真实 1.0.105，第一轮生成随机口令，终止并等待原 CLI 退出，在同一工作目录启动新进程，使用原 sessionId 加载；第二轮未附带历史文本，正确复述口令。两轮均 end_turn，专项用例 1/1 通过，耗时 10.73 秒。应用层持久化到 GPUI 的闭环仍待验。
CLI03 Copilot 目录读取。src/copilot.rs 按 copilot.ts 与 custom-model-catalog.ts 从 session/new 的 model select 读取模型，识别 Auto、用量倍率、无效 ID 与不安全显示名；缺少选择器时返回无更新。copilot::tests 两项通过，其中真实 1.0.105 在临时配置下没有返回模型选择器；0.33x 及 Auto 优先级通过协议数据测试。目录尚待接入设置，发现会话的 CLI 历史清理仍待验。
CLI03 Copilot 空探测会话清理。Windows Copilot 1.0.105 旧行为实测在隔离 COPILOT_HOME 的 session-state 留下 workspace.yaml。src/copilot.rs 与 src/grok_client.rs 为目录探测使用独立 client_name，断开并等待 CLI 退出后，按返回编号、规范路径、workspace.yaml 中的工作目录及客户端身份核对再清理。复测相同 CLI 后没有残留探测 workspace.yaml，预置的另一会话目录标记保留。用户聊天继续使用普通客户端名。
CLI03 GitHub Copilot 默认实例 githubCopilot（reference/server/instance-fleets.ts）。新增 GPUI 模型面板引擎按钮，通过 PATH 检测 CLI 并在选择后读取目录；成功探测但无选项目录时提供 Auto。桌面及后台回合使用该 CLI。SQLite 新旧库支持 cli:copilot，legacy_task_engines_upgrade_preserves_overrides_and_http 通过，覆盖父机器人和子任务显式选择、兄弟任务继承、显式 HTTP、再次打开及外键检查。桌面特性编译通过；点击选择和重启后回合的联合实测待验。
CLI03 Windows Copilot 桌面联合回放。隔离工作区新建未配置模型的机器人，GPUI 详情点击 GitHub Copilot、Auto；SQLite 确认 copilot_bots 与 cli:copilot/auto。真实 1.0.105 回合复述随机口令，退出应用并重新打开原工作区后只要求复述前次口令，第二轮准确回复；两次 job_runs 均 done，copilot_sessions 均为 74bfb196-8e9c-4edb-9837-8a86230d36fd。证据 evidence/copilot-gpui-selection.png、evidence/copilot-gpui-turn-1.png、evidence/copilot-gpui-turn-2.png。临时测试 PATH 提供可执行文件。桌面停止和账号失效仍待实测。
CLI03 Windows GPUI Copilot 停止与继续对话。真实 Copilot CLI 1.0.105 通过临时 PATH 启动。机器人详情选择 GitHub Copilot / Auto 后发送长回复请求；确认桌面进程 63136 的 copilot.exe 子进程 66748 存活，点击停止，SQLite 运行状态 cancelled/stopped、copilot_sessions 无中断绑定，并确认子进程退出。保持同一聊天窗口发送随机口令，第二回合 done 并准确复述。证据 evidence/copilot-live-stop.png、evidence/copilot-after-stop.png、evidence/copilot-stop-recovery.png。此次以子进程存活作为点击时机，未测首块至停止的延迟。
CLI03 Copilot 登录提示。对照 copilot.ts / copilot.test.ts，ACP 建会话及 prompt 的错误处理按 -32000 和明确登录拒绝文本提示运行 copilot login；MCP 服务自身凭据错误、上下文长度和策略拒绝保留各自错误。src/copilot.rs 分类回归通过，桌面特性编译通过。此证据为错误分类单测，真实账号失效及重新登录后的桌面恢复仍待验证。
CLI03 Copilot Axum 实例与模型选择。按 copilot.ts 的 resolveModelsOnCreate=false，普通列表仅检测可执行路径并返回缓存或初始 Auto，显式刷新或选择时探测，成功但无模型选项时保留当前目录。隔离 Windows 服务 GET /api/instances 后 COPILOT_HOME 未创建，POST /api/instances/githubCopilot/refresh-models 后真实 CLI 建立状态目录并返回可用，创建机器人 201 且重启前后读回 githubCopilot/auto。见 evidence/copilot-http-restart.json。
CLI03 ACP 进程异常。src/grok_client.rs 的启动、读写、无效帧、EOF、停止和请求超时诊断现在使用实际引擎显示名。Windows 实测终止已初始化的隔离 Copilot 1.0.105，Rust 客户端读到 GitHub Copilot CLI 已关闭输出，再启动新进程成功建立 Auto 会话；copilot_exit_identifies_the_failed_engine 通过。该回放在协议客户端执行，桌面异常提示仍待复验。
CLI03 GitHub Copilot GPUI 异常恢复。Windows 隔离工作区中给 Auto 发送随机口令，核对桌面 PID 30912 后终止其本次回合的 copilot.exe 子进程 24012。界面显示“GitHub Copilot CLI 已关闭输出”，SQLite 记录 provider_error。点击原聊天页“重试”后准确复述原消息中的随机值，运行记录依次为 provider_error、done。证据 evidence/copilot-crash.png、evidence/copilot-crash-retry.png。该项为进程异常而非账号登录失效。
CLI03 Cursor Agent 检测。核对 reference/server/drivers/acp/cursor.ts、cursor.test.ts、cursor-release.ts：默认命令 cursor-agent，版本为日期构建号；有效环境凭据优先，否则先 status --format json 再 status。src/cursor.rs 实现 PATH 检测、版本核验和登录状态读取。回归验证布尔值、嵌套状态、否定文本及仅有邮件字段的响应。当前 Windows PATH 无 cursor-agent，真实登录、ACP 对话、模型和设置入口均待验。
CLI03 Cursor 文本模型目录。src/cursor.rs 对照 cursor.ts decodeCursorModelText，解析 models / --list-models 的行列表，保留内置显示名与排序，追加新 ID，按 default、current、可用的内置默认、首个有效项选择默认。回归覆盖标题、列表标记、重复 ID、非法 ID、空结果及内置名称优先。cargo test --lib cursor:: 两项通过。此项为文本回退路径；ACP 优先发现、JSON 输出、产品入口与真实 CLI 仍待验。
CLI03 Cursor JSON 目录回退。src/cursor.rs 对照 decodeCursorModelCatalog 支持裸数组以及 models、data、modelIds 字段，按有效显式默认、可用的内置默认、首个有效项取值。与文本目录共用 ID 校验、去重和标签处理。cargo test --lib cursor:: 三项通过，覆盖字段别名、多形态、非法记录及内置显示名保留；此项为参考数据回归，真实 Cursor CLI 和 ACP 优先发现仍待验证。
CLI03 Cursor 目录发现顺序。src/cursor.rs、src/grok_client.rs 对照 cursor.ts，在 ACP initialize 声明 parameterizedModelPicker，隔离临时目录开 session/new，读取 models.availableModels，将 default[] 归到默认项，合并同一基础模型的参数变体，只保留可用基础模型对应的内置 Fast 选项。无结果或超时再读 CLI 文本/JSON，最后使用传入的内置目录。cursor:: 四项参考数据测试通过。真实握手与产品入口仍待验。
CLI03 Cursor 内置目录与离线回退。按 reference/server/model-manifest/model-manifest.json 的 engines.cursor 和 bundled.ts 的 current 过滤规则，src/cursor.rs 内置五个模型，默认 auto，保留 composer-2.5-fast 的名称和固定顺序。用不存在的 CLI 绝对路径实际执行发现流程，ACP 和 CLI 列表均不可用时完整返回内置目录。cargo test --lib cursor:: 五项通过；内置目录不证明当前账号可用。
CLI03 Cursor 模型切换。Rust ACP 新建和加载 Cursor 会话后按提供的模型 ID、基础模型、effort 和 Fast 参数选择；有独立 fast 选项时发送 session/set_config_option 并核对返回 currentValue，不一致则结束配置。cursor:: 六项单测通过，其中 fast=true 排在前面时普通模型仍选标准版。未验证旧 CLI 的 -32601/-32602 降级和近似匹配通知，真实 CLI 与桌面仍待验。
CLI03 Cursor 服务实例。依据 reference/server/instance-fleets.ts 注册 cursor/cursorAgent，src/http_instances.rs、src/service_models.rs 共用实例目录与显式刷新。Windows 本机无 CLI 时，通过隔离 Axum 进程实际 GET /api/instances 和 POST /api/instances/cursor/refresh-models，均返回 200，Cursor 状态 unavailable、原因未找到 CLI，保留 5 个内置选项及默认 auto。证据 evidence/cursor-http-missing-cli.json。未验证已安装账号的真实发现及桌面回合。
CLI03 Cursor 机器人引擎入口。GPUI 详情、SQLite 主机器人/子任务、后台回合和 Axum 选择校验已接入 cli:cursor。Windows 无 CLI 的隔离工作区实测点击 Cursor，显示“Cursor 不可用：未找到 Cursor Agent CLI”，cursor_bots 存有选择、provider_models 无模型，见 evidence/cursor-gpui-missing-cli.png。旧库升级、重启、兄弟继承、显式 HTTP 覆盖测试通过，桌面构建通过。真实登录及回合仍待验。
CLI03 Cursor 流式错误。对照 cursorReplyFailure 和 receiveText，src/grok_client.rs 暂存单独错误分块：若后面又有正常正文则按原顺序释放，若为最终分块则按调用失败结算。src/cursor.rs 覆盖服务重试类错误、正文引用和多行说明。Cursor 模块 7 项通过。共享 ACP 协议回归发现旧断言仍预期子任务引擎修改父机器人，按当前独立覆盖语义分别断言父子状态后，grok_protocol 完整通过。真实 Cursor 仍待验。
Windows 工作区回归（新增 Cursor、Copilot、OpenCode 后）。cargo test --quiet 退出码 0，库 192 通过/6 忽略，服务二进制 13 通过，稳定性集 6 通过/1 忽略，真实 Codex 跨重启测试默认忽略；独立 Codex NDJSON、Grok ACP 协议程序均通过。另以 cargo test --features desktop --bin nexmind-desktop --quiet 实测桌面测试 5/5。此处统计自动化回归，不替代真实账号、跨平台及双端视觉验收。
CLI03 模型发现错误标识。GPUI 机器人详情中的查看按钮与探测失败提示现在使用同一引擎名称。Windows 隔离机器人保持 HTTP 默认 Ollama，PATH 无 copilot.exe；点击 GitHub Copilot 后显示“GitHub Copilot 不可用：未找到 GitHub Copilot CLI，请检查本机路径”，SQLite 已记录 Copilot 选择且无已选模型。截图 evidence/copilot-gpui-missing-cli.png。
CLI03 Claude Code 模型选择。Windows 隔离工作区点击 Claude Code 后，探测不到可执行文件时显示具体安装提示；SQLite 的 claude_bots 有一行，provider_models 为空。实测见 evidence/claude-gpui-missing-cli.png。可用时按参考 ModelPicker.tsx 的目录标签展示名称，保存模型 ID；本次桌面回放仅覆盖缺少 CLI。
CLI03 Claude 登录条件。对照 reference/src/components/ModelPicker.tsx（blocked）及 EngineSetup.tsx（needsSignIn），src/claude.rs 在明确未登录时仅允许选择自定义模型，状态未知时保留官方选项。5 项 Claude 库测试通过。Windows 桌面以临时可执行文件模拟版本成功、auth status 返回 loggedIn=false 和非零退出码，选择 Claude 后显示登录提示、已存引擎且未存模型。截图 evidence/claude-gpui-signin-fixture.png。真实账号过期及重新登录恢复仍待实测。
CLI03 自定义目录显示与持久化。对照 reference/src/components/ModelPicker.tsx 的自定义入口，Windows 桌面使用 loggedIn=false 的协议夹具，滚动详情并点击 Team Reader，实查 provider_models 恰有一行 (1, cli:claude, local-reader)。修复选择后标题从名称退回 ID 的差异，目录存在时标题保持 Team Reader。见 evidence/claude-gpui-custom-selection.png；桌面构建及 5 项桌面回归通过。未运行真实推理。
CLI03 Windows npm 安装与真实推理。src/claude.rs 现在也从 PATH 中 npm 前缀查找官方包 bin 和当前架构的可选二进制。本机找到版本 2.1.220；可读取登录状态，但实际启动不支持 --restricted，回合失败。参考 server/drivers/claude.ts 在禁用 shell 的回合检查该参数，旧版更新提示仍待补齐。另用 PATH 中真实 2.1.332，隔离配置通过 Anthropic Messages 连接 workbuddy/hy4flash，Axum 私聊发送随机码、重启服务、再询问前一轮随机码，两轮均完成且 SQLite 记录同一个原生会话 ID。见 evidence/claude-workbuddy-resume.json。此项通过 HTTP 操作，无桌面输入或官方订阅推理证据。
CLI03 Windows 真实 GPUI。对照 reference/server/drivers/claude.ts 的 --restricted 最低版本 2.1.257，在创建受限回合前检查。使用本机 npm 版 2.1.220 发送消息，聊天页显示当前版本、最低版本及重试按钮，SQLite 记录 provider_error（evidence/claude-old-version.png）。另用真实 2.1.332 和隔离 Claude 配置，通过 Anthropic Messages 调用 workbuddy/hy4flash：从 GPUI 私聊发送随机码，关闭桌面，再打开同一工作区并要求复述，两次回复与随机码一致，两条运行的原生会话 ID 相同。截图 evidence/claude-workbuddy-gpui-turn-1.png、evidence/claude-workbuddy-gpui-turn-2.png。机器人模型在回放前经 Axum 配置。构建与 5 项 Claude 库测试通过。
CLI03 Windows GPUI 升级后重试。沿用同一桌面进程及私聊，2.1.220 因缺少 --restricted 失败后，在隔离 PATH 目录放入真实 2.1.332 并点击“重试”。workbuddy/hy4flash 正确回复原消息随机码；SQLite 两次运行依次为 provider_error 和 done，消息恰为原用户输入及一条助手回复，仅第二次运行存有 Claude 会话。证据 evidence/claude-before-retry.png、evidence/claude-after-retry.png。参考版本门槛见 server/drivers/claude.ts，原版同场景界面对照待验。
6.19.1 对照 reference/server/index.ts 的 removedGoalLead。原检查只在 patch_configured_channel，桌面 save_room_members 和 update_context 可绕过。src/channel.rs 现从共同事务写入入口 replace_members 检查例程及运行快照；频道 SQLite 回归 3/3，含设置修改被拒时公告与成员回滚。实际点击界面和例程全流程仍待验。
6.19.2 对照 reference/server/index.ts 的 goalState 及 routines.ts 的 missingTargetMessage。src/routines.rs 在创建频道任务的事务内重新核对负责人成员身份。SQLite 实测先停用、移除负责人、手动运行，返回 failed 与目标缺失原因，threadId 为空，仅有原频道；重新打开数据库后历史一致。3 项 routines::tests 通过，桌面操作仍待对照。
6.19 例程任务列表标题。对照 reference/server/routines.ts 中 createGoalTask/createTask 使用的本地日期和时间后缀，src/routines.rs 为新建频道及私聊例程任务保存带月份、日、小时和分钟的标题。任务名称按 UTF-16 长度截断，保留完整时间；回归核对 SQLite room_threads.title 及长 emoji 标题，共 14 项例程相关测试通过。时间取 NexMind 创建任务的时刻；排队等待后才启动的场景与原版时间可能不同，实际列表界面对照仍待验。
6.19 排队跨分钟复验。对照 reference/server/routines.ts 的 startedAt，在首次领取任务的事务内，按 job_runs.started 校正新建例程任务的默认标题；手动命名保持原值。频道目标同时写 routine_steps，使运行历史立即返回 startedAt。SQLite 回归覆盖排队时间与执行时间不同、另一数据库连接读取标题/开始时间、已改名标题保护。14 项例程测试通过。桌面排队阶段仍可提前看到任务，与原版创建时机尚有差异。
6.19 频道目标登记与创建任务。对照 reference/server/routines.ts 的 runNow/newRun 与 tick/createGoalTask，登记时保留频道、负责人、提示快照，threadId 为空。调度时在同一 SQLite 写事务内创建任务、写入提示、安排负责人并关联运行。登记后、调度前取消/暂停/删除均无需创建频道任务；回归覆盖点击取消对应的存储入口、再次 tick 后任务列表长度、重启后暂停/删除历史。已生成任务的旧运行仍走原有撤销路径。14 项例程测试通过；繁忙频道的调度等待及双端视觉验收待补齐。
6.19 频道目标繁忙等待。对照 reference/server/index.ts 的 goalState，在分配任务前核对负责人回合、频道主会话及子任务的运行状态；同一负责人或频道已分配但尚未领取的例程也占用名额。SQLite 回归用真实回合锁验证负责人私聊占用、另一成员在频道子任务工作、独立频道先获调度，以及释放锁后恢复且不重复创建任务。15 项例程测试通过。桌面等待状态的视觉对照待实测。
6.19 负责人排队期间归档。参考 server/index.ts 的 goalState 在 coordinator.hidden 时返回 missing。src/routines.rs 在调度事务内检查仍在排队的频道目标，包括已经分配任务而尚未开始回合的运行；失去可见负责人的运行标为失败、解除频道占用并删除待执行计划。SQLite 测试先分配首个任务、再登记第二次运行，归档负责人、重开工作区并调度，恢复机器人后两次运行均有失败原因，第二次没有任务，频道执行队列为空。16 项例程测试通过；此项为存储和调度回归。
6.19.3 Windows Axum 实测，参考 server/routines.ts 的 runNow 与 createGoalTask。隔离工作区经 API 创建机器人、频道与例程，SQLite 预置测试模型。手动运行立即返回 queued 和空 threadId，随后 workbuddy/hy4flash 在 roomtask-1 回复随机码，API 返回 completed、输出和起止时间。重启 NexMind 后完整运行记录一致，SQLite 核对目标任务内一条匹配回复，私聊消息数为零。见 evidence/room-goal-deferred-restart.json。尚未在 GPUI 回放本场景。
6.19.3 Windows GPUI 已实测历史跳转。Axum 运行真实 workbuddy/hy4flash 频道目标并重启服务后，桌面从工作区菜单进入“任务与例程”，运行记录显示已完成与输出 7a3e9a5a70a8；点击“查看会话”进入 Review 的带时间标题的子任务，侧栏选中该任务，聊天正文显示相同随机码及 Reader 回复。SQLite room_thread_selection 为 -1、routine_runs.seen 已写入。证据 evidence/room-goal-history.png、evidence/room-goal-history-task.png。原版同状态的并排视觉对照仍待验收。
6.19 GPUI 编辑已有频道目标。对照 RoutineCalendarPage.tsx 的 selectedRoom/roomMembers，表单标明频道与负责人，下拉候选取可见机器人与频道成员交集。桌面将 Review 改名 Review edited 后保存，SQLite 频道和负责人均保持 1；随后 Axum 手动运行，workbuddy/hy4flash 在 roomtask-2 正确回复，重启后记录一致。见 evidence/room-goal-edit.png 和 evidence/room-goal-edited-restart.json。新建表单选择频道及原版视觉对照仍待完成。
6.19 新建频道目标入口。参考 RoutineCalendarPage.tsx 的 groupId 与 roomMembers。Windows GPUI 从任务与例程点击新建，选“频道目标 · Review”，填写 Desktop review 和 Reply only with RIVER 并保存；SQLite 核对名称、提示、负责人 1、频道 1。目标菜单列出有可见成员的已有频道，切换频道时优先保留仍是成员的负责人。证据 evidence/room-create-target.png、evidence/room-create-filled.png。该次未触发实际运行，原版未指定频道的目标及并排视觉仍待验。
6.19 独立桌面手动运行。实测发现无 Axum 服务时，点击立即运行后已创建 roomtask-3，room_service_plans 有负责人但未被领取。修复 src/desktop/order.rs 的工作区变更处理，按机器人的引擎设置领取 SQLite 中等待的目标，复用 claim_room_work 锁和 GPUI 回合执行。重启后旧运行得到 RIVER，再点击同一例程“立即运行”，workbuddy/hy4flash 在 roomtask-4 回复 RIVER；GPUI 展示两条完成记录与输出。见 evidence/room-goal-desktop-manual-result.png。
6.19 例程失败历史。桌面与 Axum 共用 src/jobs.rs 的回合结算事务，将设置和模型错误写入对应失败运行的 error，最多 1024 字符；取消优先，输出独立保存。隔离 Axum 服务为未选模型的负责人运行频道目标，实测 roomtask-1 返回 failed、error=请先为机器人选择模型、output=null。重启服务后完整运行记录一致。见 evidence/room-goal-missing-model-restart.json。本次实测覆盖 Axum；桌面错误态截图待补。
6.19 Windows 独立桌面失败状态。点击“立即运行”实测发现本地 SQLite 已失败，打开的例程页仍显示排队中。现于桌面本地结算后刷新已打开的例程页，覆盖启动配置错误与流结束。隔离工作区重新回放：Reader 未选模型，运行历史自动变为“Review · 失败”，显示“请先为 Reader 选择模型”和查看会话入口，SQLite status=failed、output=null。见 evidence/room-goal-desktop-missing-model.png。
例程日历运行详情。对照 RoutineCalendarPage.tsx 的运行详情抽屉，点击已登记运行先打开 GPUI Component 右侧 Sheet，显示状态、时间、指令及已有错误或输出；点击查看会话标记已读并进入对应任务。Windows 回放失败运行并核对 SQLite seen 已写入、room_thread_selection=-1。见 evidence/room-calendar-failure-sheet.png。最近运行列表、完整抽屉布局与原版并排视觉仍待验。
日历运行详情的最近运行。对照 RoutineCalendarPage.tsx 与 routine-display.ts，按 routineId 筛选、按 createdAt/startedAt/scheduledFor 回退排序，最多显示三条。Windows GPUI 在有两种例程的工作区点击旧运行 Review，列表仅显示同一例程的两次运行；点击较新的记录后标题变为 Review edited，“查看会话”进入 roomtask-2，SQLite 选中任务为 -2。见 evidence/room-calendar-recent.png 和 evidence/room-calendar-recent-switched.png。抽屉视觉及其他字段仍待原版对照。
日历运行抽屉→全部运行。对照 RoutineCalendarPage.tsx 的 drawer.allRuns，点击入口关闭抽屉并按例程 ID 读取 SQLite 历史。Windows 实测同一工作区内 Review 改名前后两条记录均显示，其他 Desktop review 记录不在列表。截图 evidence/room-calendar-all-runs.png；201 条运行回归核对专属历史可访问全局最近 200 条之外的首条。
运行抽屉最近运行耗时。对照 RoutineCalendarPage.tsx 的 runDurationLabel 和 schedule-label.ts，显示本地月日、时间及从 startedAt 到 finishedAt 的总时长。无起止时间或负时差时省略耗时。桌面回放见 evidence/room-calendar-elapsed.png；6 项桌面测试通过，覆盖秒与分钟的舍入边界、整小时及小时加分钟。
运行详情的负责人、频道和执行位置。对照 RoutineCalendarPage.tsx 的 lead/bot、group、what、runsOn 字段。Windows GPUI 打开已有频道运行，确认输出之后显示 Reader、Review、原指令与本机执行位置。频道名称从工作区目录解析，缺失时使用不可用提示；私聊运行显示机器人字段。截图 evidence/room-calendar-lead-location.png。私聊及缺失目录的视觉分支尚未实测。
Windows 私聊例程详情分支。隔离 Axum 工作区用 workbuddy/hy4flash 回复随机码，重启服务后核对运行历史与消息的 task 外键。GPUI 从日历查看已完成的 Review，显示机器人 Reader、指令、执行位置本机及 2 秒耗时；点查看会话后 task_selection.thread=-1，正文展示同一随机码。模型经 SQLite 预置。证据 evidence/direct-routine-details-restart.json、evidence/direct-calendar-details.png、evidence/direct-calendar-chat.png。此项为 NexMind 桌面回放，原版视觉对照待验。
运行详情执行计划。对照 RoutineCalendarPage.tsx 的 schedule 字段和 schedule-label.ts，抽屉从当前定义读取单次、星期、固定间隔限制、Cron 表达式及其时区。桌面回放见 evidence/room-calendar-schedule.png，手动运行时间与定义计划时间分别可见。单测核对工作日和跨午夜窗口、Cron 时区；Cron 自然语言描述及预览尚待对照。
Cron 运行详情预览。对照 CronScheduleFields.tsx 的 CronSchedulePreview，复用 Rust 调度器计算表达式所在时区的未来三次运行；暂停时提示恢复后预计运行，抽屉重绘复用同一计划的计算结果。Windows GPUI 实测暂停的纽约周一 09:00，依次显示 11 月 30 日、12 月 7 日、12 月 14 日 09:00 EST。证据 evidence/calendar-cron-paused.png。
Cron 计划说明。对照 shared/cron-label.ts 指向的 phone-protocol cronPreset 及 src/lib/cron-text.ts，桌面按日、工作日、周、月日/月末、第几个星期及年度预设展示中文时间和时区，其他表达式显示 Cron 加原文。8 项桌面测试通过，含月末、年度、最后一个星期日、自定义原文。Windows GPUI 核对纽约周一计划的说明与三次预览，见 evidence/calendar-cron-weekly-label.png。原版同数据并排视觉验收仍待验证。
未来计划事件详情。对照 RoutineCalendarPage.tsx 的事件抽屉与 onEdit，GPUI 点击未来日期先打开共用详情，显示选中发生时间、负责人、规则、指令及同例程历史。从详情点编辑再打开原定义表单。Windows 回放见 evidence/calendar-upcoming-details.png、evidence/calendar-upcoming-edit.png。
运行详情底部暂停与恢复。对照 RoutineCalendarPage.tsx 的 invoke(PATCH enabled)，GPUI Sheet 底部与列表共用持久化更新。Windows 实测在同一抽屉恢复纽约周一计划，SQLite enabled=1、next_at=1796047200000，背景日历显示未来发生项；再次暂停后 enabled=0、next_at=NULL。截图 evidence/calendar-cron-footer-enabled.png 和 evidence/calendar-cron-footer-paused.png。
日历详情立即运行。对照 RoutineCalendarPage.tsx 的 runRoutineNow，原生抽屉提交后展示新运行。Windows GPUI 在暂停的纽约周一计划上点击，SQLite routine_runs 增加一条，enabled=0、next_at=NULL，截图显示新运行排队和最近历史。见 evidence/calendar-manual-run.png。本次未实测连续双击和原版并排视觉。
日历手动运行防重及结果刷新。Windows 2304×1296、144 DPI，前台 GPUI 对暂停计划的立即运行按钮间隔 70ms 双击，两次系统鼠标按下/抬起后 routine_runs 只增加一条，计划仍暂停且 next_at=NULL。真实模型完成后，SQLite output 与抽屉自动显示的 d5216376a237 一致。见 evidence/calendar-doubleclick-final.png。
日历详情静态对照。已补 RoutineCalendarPage.tsx 的无历史记录文案和等待中缺少 attention 时的提示。桌面构建和 8 项桌面单测通过，这两个状态仍待桌面回放。核对 automation-destinations.ts 与 automation-reports.ts 后新增任务 6.20。RoutinePatch 尚不接收 resultsThreadId；目标会话选择与实际投递待验收。
6.20 普通例程主会话投递第一条链路。对照 automation-reports.ts/readRunReply。Windows GPUI 触发暂停计划 Review，真实模型返回 d5216376a237，运行完成后 SQLite routine_reports=posted 并指向主对话的机器人消息，正文含 Review 与该回复。重启回归验证待投递记录、最后一行 Markdown 包裹 NOTHING NEW 静默、正文提及 nothing new 仍投递及重复刷新不重复写入。运行详情结果仍保留。自选目标、附件、失败恢复、问题卡及主对话界面并排实测待完成。
6.20 忙碌主会话投递。对照 automation-reports.ts 的 release/flush 行为，目标回合结算在同一事务先写自身回复，再释放已完成的例程报告。双 SQLite 连接持有活动回合，验证后台刷新仍 pending，释放后关闭并重开，消息顺序 My reply → Review / Filed 且报告只出现一次。Windows GPUI 独立触发真实模型并返回 Reader 主对话，显示两次不同运行各自的报告。证据 evidence/main-routine-report.png。忙碌链路实测层级为存储与回合控制，桌面截图覆盖常规投递。
6.20 例程自选投递目标。对照 automation-destinations.ts 及 RoutineCalendarPage.tsx，GPUI 普通例程表单显示主对话与同一 Bot 的普通任务，详情显示投递位置。SQLite 在派发时保存所选目标；PATCH 省略保留，null 清除，跨 Bot 目标拒绝。存储回归 reports_keep_the_destination_selected_at_dispatch 实测清除定义后先前运行仍投递到 Bulletins。10 项例程测试通过。新下拉的 Windows 操作与同数据并排验收待完成。
6.20 日历打开结果对话。对照 RoutineCalendarPage.tsx 的 canOpenResults/openResultsId；Windows GPUI 点击未来发生项 → 打开结果对话 → 抽屉关闭，进入 Reader 主对话。截图 evidence/upcoming-results-link.png、evidence/upcoming-result-chat.png。桌面测试覆盖未来项默认主对话、无目标历史运行、sourceThreadId 回退和已不存在的显式目标。9 项桌面测试通过。
6.20 指定结果任务 Windows 端到端回放。隔离配置中预置 Reader 的普通任务 Bulletins，GPUI 编辑 Review，从结果菜单选择 Bulletins 并保存，打开详情立即运行。真实模型完成，SQLite 投递记录 destination=-2、state=posted。重启后从该运行点击打开结果对话，左侧选中 Bulletins、右上任务名一致、正文显示 Review 和模型回复 94d9cbd7e224。三步截图 evidence/result-menu.png、evidence/bulletins-result-details.png、evidence/bulletins-chat.png。原版同数据并排视觉仍待验证。
6.20 普通例程失败与恢复。对照 automation-reports.ts 的 runFailed、lastSaidFailed 和 recoveredText。已开启执行会话的例程失败时在结果会话写入失败详情；同一例程、同一目标最近投递为失败，下一次静默成功写一次带本地时间的恢复消息。SQLite 与回合结算回归逐次重开工作区，模拟失败（超时）→ Nothing new. → NOTHING NEW，核对两条消息和最后一条 quiet 记录，11 项例程测试通过。本项未进行真实提供商故障或双端桌面回放。
6.20 Windows GPUI 失败与恢复实测。复制隔离工作区，依次三次启动桌面，每次点击同一计划的立即运行。第一次为已选 workbuddy/hy4flash 的连接指定无监听本地端口，真实 HTTP 请求失败，结果任务 Bulletins 出现失败原因；后两次恢复本机 3425 的模型连接并实际收到 NOTHING NEW。SQLite 三次依次 failed/posted、completed/posted、completed/quiet，最后一次 message=NULL。桌面核对一次失败、一次恢复（22:57 +08:00）。截图 evidence/routine-failure-recovery-chat.png。
6.20 Webhook 结果会话。对照 routines.ts 的 enqueueEvent 与 automation-destinations.ts 的 event，接受投递时原子保存结果任务，运行仍在独立执行会话或指定复用的执行会话中工作。测试三次重开 SQLite 接收事件，核对 Door · Results 消息、重复投递不产生新运行，改名 My notes 后下一事件新建结果会话。桌面详情支持打开已有结果快照。验证层级为存储与回合控制，网络入口到桌面显示的实测待完成。
6.20 Webhook HTTP → 真实模型 → GPUI。隔离本机服务创建 Door Webhook，用签发地址连续投递相同 X-Github-Delivery，两次回执指向同一运行，第二次 duplicate=true。workbuddy/hy4flash 返回随机校验串 2ba465af7f；SQLite 执行任务 -5、结果任务 -4、posted。停止服务后独立启动 Windows GPUI，从侧栏打开 Door · Results，页面标题和报告正文匹配，证据 evidence/webhook-http-results-chat.png。
6.20 运行报告协议。对照 packages/phone-protocol/src/routines.ts 的 RoutineRunReport。SQLite 回归验证 pending 与 quiet 仅含 state，posted 同时提供 threadId 和 messageId。真实 Webhook 投递后 HTTP GET /api/routines 返回 posted、task-4、dm-8，通过 /api/threads/task-4/messages 找到 dm-8，为机器人消息，包含本次 workbuddy 模型回复 d0200b457b。
6.20 结果消息来源协议。对照 automation-reports.ts 的 lineOf 和 appendMessage。聊天分页返回独立正文及 automation（routineId、runId、name、trigger、executionThreadId、scheduledFor）；失败和恢复消息分别携带 failed、recovered。真实 HTTP Webhook → workbuddy → 结果任务 task-4 的 dm-8，反查执行任务 task-5 和正确 Webhook ID，正文等于随机串 a6beb9fc1d。重启回归核对失败/恢复标记。
6.20 GPUI 自动化结果标题。对照 RoutineRunCard.tsx 的 AutomationCaption，聊天正文上方显示自动化名称、本地计划时间和查看执行按钮，失败时标记未完成。Windows GPUI 点击 Door · Results 中真实报告的查看执行，侧栏切换至 Door，显示原事件、执行指令与相同回复。截图 evidence/webhook-automation-caption.png、evidence/webhook-caption-open-run.png。此项已验证正常结果交互，提问状态及双端视觉仍待验收。
6.20 结果会话提问卡。对照 automation-reports.ts 的 writeCopy 和 AutomationCaption。原问题与目标消息通过 SQLite 关联；目标忙时延后显示，重启刷新不重复。回归从结果主会话回答 JADE，重复提交未入队，原问题拒绝冲突答案，已答状态从两端可见，原运行恢复并生成 JADE dispatched。分页核对 needsYou、copyOf、executionThreadId；GPUI 对开放问题显示需要你处理。此项已做回合/存储协议验证，真实模型到桌面点答仍待实测。
6.20 Windows GPUI 真实提问卡。HTTP Webhook 经 workbuddy/hy4flash 询问 Which code? 并给出 JADE；关闭服务、启动独立桌面，从 Door · Results 点击建议。首次回放发现答案已入原会话队列，但桌面唤醒了结果会话；修复后在新工作区从头回放，通过同一运行的两次实际模型回合。SQLite answered=JADE、completed/posted，结果会话同时显示已回答和 JADE dispatched。截图 evidence/webhook-open-ask.png、evidence/webhook-answered-ask.png。
6.20.1 HTTP 重启回放。真实 workbuddy 回合询问 Which code?，从 task-4 的 automation.copyOf 定位 task-5 原卡，核对 requestId 后关闭并重启服务。从 task-4 连续两次 POST respond(JADE)，首次 queued=true、executionThreadId=task-5，第二次只回 answered。历史中同一 run 恰有两次 routine_steps，结果会话仅一条 JADE dispatched，副本 answeredText=JADE。另见此前 Windows 桌面截图 webhook-open-ask.png、webhook-answered-ask.png。
6.20 已答问题关闭。对照 card-dismissal.ts、QuestionCard.tsx 的 settledQuestionLine，GPUI 从结果副本关闭，重启后保留已回答 · JADE 并撤去关闭按钮。独立 HTTP 回放在原卡再次关闭得到 409，重启服务核对 task-4/dm-8 和 task-5/dm-7 均 dismissed=true、answeredText=JADE，总执行步数保持 2。见 evidence/webhook-dismissed-ask.png。
6.20.1 回答后的焦点。对照 QuestionCard.tsx 的 returnFocusToComposer，Windows GPUI 点击建议 JADE 后直接键入 focus-replay，当前结果会话输入框显示该草稿；原执行同时完成，返回 JADE dispatched。见 evidence/webhook-answer-focus.png。完整 Rust 库回归 204 通过、6 项忽略、0 失败；此数字仅统计 cargo test --lib。
6.20 已删除投递目标。对照 automation-reports.ts 的无目标清理和 RoutineCalendarPage.tsx 的缺失标题。删除发生在完成前或完成后待投递阶段时，SQLite 不保留无目标 pending 记录；旧工作区首次升级清理原有悬空记录。回归重开数据库后核对执行输出、原目标快照和主会话无误投。在隔离副本经 HTTP DELETE 删除 Bulletins，再启动 GPUI 打开过往运行：显示一个已不存在的对话，保留执行入口，隐藏结果入口。截图 evidence/missing-result-drawer.png。
6.20 附件协议前置。对照 bot-attachment.ts 和 automation-reports.e2e.test.ts，聊天分页把本会话持久化文件返回为 attachments，正文保留说明。复用桌面的 Markdown 解析和所属会话校验。回归在重开 SQLite 后派发含 A&B.txt 的消息，核对 caption、显示名、引用和 text/plain；附件模块 6 项通过。自动化 attach_file 工具及跨会话结果文件仍待实现，单列入 routines/spec.md。
6.20 自动化消息附件渲染。Windows 隔离数据库预置已归属结果任务的 brief.txt 和 Markdown 说明，核对原生附件按钮、加粗说明及自动化标题；点击附件经系统另存对话框写出，字节等于 caption proof。见 evidence/automation-markdown-file.png。此项验证桌面读取与导出，attach_file 工具调用和从源执行会话投递仍待验证。
附件侧栏预览。对照 sidebar-preview.ts 的正文预览，去除结果消息的存储前缀并按当前会话解析附件，将 Markdown 说明转换为纯文本。Windows 同一隔离夹具侧栏显示 Report ready，聊天区保留加粗正文和 brief.txt，系统另存的文件字节核验通过。证据 evidence/attachment-sidebar-preview.png；未计入 attach_file 工具端到端覆盖。
6.20 同会话文件重发。对照 reference/server/bot-attachment.ts，src/tool_calls.rs 和 src/attachment_drafts.rs 支持 Bot 在有效回合将本会话已发送文件作为独立附件消息发出。send_rolls_back_on_invalid_reply_and_keeps_references_after_restart 已验证未知路径拒绝、重复调用不重复发消息，以及分页返回的文件元数据一致。工作区新文件、跨会话自动化投递、真实模型调用与双端视觉回放仍待验收。
6.20 更正与复验：前条所引 send_rolls_back 用例当时没有覆盖 Bot 调用。现以 report_delivers_file_once_to_destination_selected_at_dispatch 为准。对照 automation-reports.ts 的 sentWith，测试在执行会话调用 attach_file，拒绝无效路径、去重同一调用，结束回合并重开 SQLite。刷新两次后，目标任务只有一条报告，正文、附件名与导出字节均已断言。src/attachment_drafts.rs、tool_calls.rs、routines.rs 实现。真实模型工具回合、桌面双端回放和工作区新文件仍待实测。
6.20 显示文件名。对照 reference/server/bot-attachment.ts 的 displayNameFor，工具接受可选 name，移除路径部分后独立保存显示名。report_delivers_file_once_to_destination_selected_at_dispatch 使用含反斜线、空格、& 和无扩展名的别名，重开 SQLite 后核对目标附件显示名、原始 txt 存储扩展及导出字节，原消息仍保留 brief.txt。此项为业务层回归。
6.20 仅附件的结果。对照 automation-reports.ts 的 readRunReply(text, attached)，完成的回合只发送文件也要投递，显式 NOTHING NEW 仍按静默处理。report_delivers_file_once_to_destination_selected_at_dispatch 分别使用有说明、空说明测试重启后目标消息均只出现一次，且没有 recovered 标志；无扩展名的附件显示名仍返回 text/plain。此项覆盖 Rust 业务与分页序列化。
6.20 真实模型附件工具回放。隔离 SQLite 预置本会话已发送的 proof.txt，通过 Axum 私聊发送指令，workbuddy/hy4flash-free 在真实流式工具回合调用 attach_file 一次。聊天分页返回机器人附件 reviewed.txt、text/plain，数据库导出字节等于输入，回合完成。见 evidence/attachment-real-model.json。此回放覆盖私聊，自动化从工作区生成新文件至目标会话的完整桌面回放仍待验证。
6.20 工作区文件至 Webhook 结果。对照 bot-attachment.ts 与 automation-reports.ts，隔离 Bot 工作区由测试写入 reports/brief.txt，真实 Webhook 派发后 workbuddy/hy4flash-free 调用 attach_file；执行任务与结果任务分离，目标分页返回 Delivered、reviewed.txt、text/plain，逐字节比对 32 字节。见 evidence/webhook-workspace-attachment.json。实现位于 attachment_drafts.rs；重开数据库、绝对路径和拒绝越界见 routines.rs 回归。此项验证服务端；桌面对照、VM 路径和 CLI 独立工作目录仍待验收。
6.20 模型生成文件后投递。手动运行隔离例程，workbuddy/hy4flash-free 依次调用 memory_update、attach_file 各一次，创建含随机校验值的 MEMORY.md，再以 report.md 投递到主会话。比对结果文件与工作区原件全部 117 字节。重启为 Windows GPUI 后选择 Reader，截图确认例程标题、查看执行、report.md 与 Delivered.。证据 evidence/routine-model-generated-note.json 及同名 PNG。独立 Webhook 尝试中模型拒绝经外部事件改写共享记忆，未产生附件；不计入成功。原版同时回放待补。
6.20 工作区附件类型与限额。对照 reference/server/message-file.ts 的 mimeFor、attachments.ts 的 FILE_MIMES 和 upload-limits.ts，导入及聊天分页共用附件类型映射。workspace_media_alias_and_import_limits 经 SQLite 回合及分页验证 .OGA 保存为 .ogg 并保留原名、Opus/RAR/TGZ 的协议 MIME，以及图片超过 10 MiB、普通文件超过 100 MiB 均被拒绝且无残留。此项覆盖业务和序列化。
6.20 工作区附件改名的存储开销。对照 bot-attachment.ts 的 displayNameFor 和 store，新导入的文件在同一事务设置显示名。四个带别名的文件在修复前产生八条内容记录，修复后 workspace_media_alias_and_import_limits 断言恰为四条，分页名称和 MIME 仍正确。已有消息的附件改名重发另由 report_delivers_file_once_to_destination_selected_at_dispatch 验证原始名称保留。
6.20.2 执行回合关联。对照 automation-reports.e2e.test.ts 第 473–476 行，src/pages.rs 通过持久化工具调用和 job_runs 生成 sentInTurn、turnId、turnTerminal。回归重开 SQLite 后核对执行任务的附件独立消息只有 sentInTurn，带文字的终结回复返回相同 turnId；纯附件回合仍有发送回合标识。频道新投递也保存消息外键，旧库升级保留既有数据，历史频道的旧工具调用缺少消息编号。
6.20 报告双端回放。将真实回合 routine-model-generated-note.json 的消息注入原版 OSS App 夹具，Reader、中文浅色、1536×864 逻辑像素、150% 缩放；GPUI 重开同一数据库。原版正文 Delivered. 在 report.md 上方，修复前 GPUI 次序相反，修复后复拍确认。并排 evidence/routine-model-generated-note-pair.png，原版与修复后完整图分别为 routine-model-generated-note-reference.png、routine-model-generated-note-revised.png。此项验证展示顺序；参考端使用模拟 API，附件按钮外观、报告容器与点击交互仍需对齐。
6.20 文档附件布局。对照 AttachmentGallery.tsx 的 beneath 文档组和 AttachmentPreview.tsx 的 CompactFileChip，GPUI Bot 回复在正文下方呈现靠左、带文件图标的 28 逻辑像素圆角按钮，多文件允许折行。Windows 150% 重开同一报告实测按钮随名称收缩；对照图 evidence/routine-file-chip-pair.png。原生另存动作保留，报告容器、预览及按钮状态尚待验收。
6.20 报告容器宽度。Windows 同一数据库复拍，原先 Delivered. 的普通句号触发 Markdown 全宽布局。现在普通句号使用内容宽度，数字加句点的有序列表仍使用 Markdown。见 evidence/routine-report-width-pair.png。参考夹具未提供运行任务列表，故未显示查看执行；GPUI 数据库含该任务并显示入口，此差异会影响容器宽度，尚不作等宽验收。
6.20 查看执行入口。参考 RoutineRunCard.tsx、thread-navigation.ts 和 store.tsx：补齐参考夹具的执行任务、切换响应，并使用同一 SQLite 任务标题及 Axum 返回的 task-1 消息。两端 1536×864、150% 缩放，从 Reader 报告点击查看执行，均进入含同一随机校验值的请求、独立 report.md 附件及 Delivered. 回复。见 evidence/routine-execution-navigation-before.png 和 routine-execution-navigation-open.png。原版使用固定源码与本地模拟 API，GPUI 使用原数据库。此项验证报告进入执行会话，其他界面差异继续保留。
6.20 Markdown 附件预览。对照 HtmlFilePreview.tsx 与 MarkdownFilePreview.tsx，点击名称按显示名或实际文件扩展识别 Markdown；GPUI 在后台读取本会话 SQLite 内容，以 25 MiB 为上限，打开可滚动原生对话框，提供另存文件。Windows 从真实执行任务点击 report.md 后见随机校验值，截图 evidence/native-markdown-file-dialog.png。宽窗并排预览、源文切换、Windows-1252 解码和保存状态仍待对照。
6.20 Markdown 文件编码。对照 TableFilePreview.tsx 的 readTableResponse 与 MarkdownFilePreview.tsx 传入的 windows-1252，先拒绝含 NUL 的数据，再严格解码 UTF-8 并移除开头 BOM，最后回退 Windows-1252。markdown_preview_decodes_saved_bytes_in_their_own_thread 从持久化 BLOB 验证中文、BOM、弯引号、欧元符号、二进制及跨会话读取限制。
6.20 Markdown 源码切换。对照 MarkdownFilePreview.tsx 的 showSource，Windows 在 report.md 预览点查看源码，原始连字符以等宽文字显示，点查看渲染恢复列表符号，校验值一致。状态属于当前预览；超过 2 Mi UTF-16 单元的文本直接显示源码。证据 evidence/markdown-source-toggle.png 和 markdown-render-toggle.png。
6.20 预览另存反馈。参考 AttachmentPreview.tsx 的 savedTo 与 failed，GPUI 仅在临时文件同步且持久化成功后提示完整目的路径；用户取消对话框后保留预览。Windows 实测另存 Markdown，逐字节对比原件；在单独 SQLite 副本打开预览后移除文件索引，另存失败时未留下目标文件。截图 markdown-saved-notice.png、markdown-cancel-save.png、markdown-failure-save.png。当前反馈为窗口通知，原版按钮内状态及重试仍待对齐。
6.20 附件失效后的恢复。预览和另存按当前会话查找附件，查不到时显示“当前会话中的附件已不可用”。Windows 复制 SQLite 后打开 report.md、移除附件索引并另存，目标不存在；恢复索引，在同一预览窗口再次另存，文件与原件逐字节一致。证据 markdown-missing-attachment.png、markdown-retry-success.png。此项验证再次另存，原版内联重试按钮仍待对齐。
6.20 Markdown 附件双入口。对照 AttachmentPreview.tsx 的 CompactFileChip 和 SaveIconButton，GPUI 的文件名打开预览，旁边独立下载按钮直接另存。Windows 以同一 report.md 回放两条路径，直接另存时停留在执行任务，目标文件与工作区原件逐字节一致。证据 evidence/markdown-direct-save.png。
6.20 宽窗文件预览。采用 file-preview.ts 与 SIDEBAR_AND_PANEL_FIT 的 1280 逻辑像素阈值；GPUI 复用同一预览组件在宽窗打开右面板、较窄窗口打开对话框。Windows 1536×864 实际点击执行消息中的 report.md，侧栏、原任务消息及右侧校验值同时可见，证据 markdown-beside-chat.png。宽窗关闭后的焦点返回附件、临界宽度实测仍待验证。
6.20 预览边界与焦点。Windows 144 DPI 调整客户区到 1918 与 1920 物理像素，同一附件分别打开对话框与并排面板，吻合原版 1280 逻辑像素门槛。修复前宽窗 Esc 后按 Enter 进入机器人资料；修复后相同键序重新打开原消息中的 report.md。实现 desktop.rs、desktop/panel.rs；证据 markdown-boundary-1918.png、markdown-boundary-1920.png、markdown-boundary-enter-after-close.png。临界宽度截图仍可见聊天标题与任务名拥挤。
6.20 临界宽度标题。修复前并排面板挤窄聊天区域后，居中绝对定位的 Reader 与任务切换按钮发生覆盖。现有面板打开时让身份入口在标题行剩余空间布局。Windows 144 DPI、1920 物理像素（1280 逻辑像素）复拍，两个标题之间有可见空隙，Esc 后按 Enter 仍打开同一文件。证据 markdown-panel-header-fit.png，修复前见 markdown-boundary-1920.png。
6.20 Markdown 卡片保存按钮。按消息、会话与附件区分按钮状态，保存期间禁用重复点击，成功显示勾选与目的路径提示，失败显示重试图标与原因，取消回到空闲。Windows 隔离数据库持有写锁触发另存失败，原卡按钮变为重试；释放写锁后点击同一按钮成功，目标字节与原件一致。截图 chip-failure-save.png、chip-retry-success.png。原版参照 AttachmentPreview.tsx 的 SaveIconButton。当前导出通过 Workspace::open 取得连接，遇写锁会失败，仍可优化为只读连接。
6.20 并发导出。桌面另存、图片读取、Markdown 预览共用 SQLite 只读打开方式。重复上一轮同一 Windows 另存流程，独立 SQLite 连接执行 BEGIN IMMEDIATE 并保持事务开启，点击附件下载后在事务内断言目标字节完全一致，无须释放写锁重试。证据 chip-concurrent-export.png。
6.20 Webhook 结果任务复用。对照 automation-destinations.ts，向同一入口发送两个不同票号并分别重复投递，workbuddy/hy4flash-free 的两次回合分别在 task-2、task-3 执行并投递至同一个 task-1。重启后按顺序核对恰好两条消息、票号、运行与消息标识。证据 webhook-result-task-reuse.json。与 routine-model-generated-note.json 的手动例程默认返回主会话、check-back-five-minutes.json 的到期后回原私聊继续执行分别核对。此条服务端业务验收通过。
6.20 默认结果目标。对照 automation-destinations.ts 的 mainThread 与 RoutineCalendarPage.tsx 的 primary.mainThreadId，发现原实现误把 bot ID 当作可变主会话。现于普通例程创建运行时从 resolved_main_threads 保存目标快照，日历未指定目标的未来事件打开当前主会话。default_report_snapshots_reassigned_main_thread 覆盖先将 Bulletins 设为主会话、创建运行、再切回旧主会话、重开数据库核对报告仍投往 Bulletins；桌面 results_link_resolves_visible_destinations_and_upcoming_main 验证入口解析。旧运行保留既有快照与历史行为。
6.20 例程结果选择器。对照 ResultsDestination.tsx 的 optgroup 顺序，在 src/desktop/routines.rs 按机器人的文件夹顺序展示，隐藏空文件夹，未归档到文件夹的任务列在末尾。destination_groups_follow_folder_order_then_unfiled 通过，本轮桌面 routines:: 测试 5/5。此条已验证菜单数据，视觉与键盘操作待回放。
6.20 不可用投递目标。按 ResultsDestination.tsx 的 selectedMissing 与 mainHelp 更新 src/desktop/routines.rs。GPUI 下拉菜单保留不可选中的失效目标并提示重新选择，控件下方说明独立执行上下文、结果投递位置及运行日志。桌面目标编译及 10 项单测通过。该状态的键盘和双端截图尚待实测。
6.20 删除已选目标后的持久化。对照 ResultsDestination.tsx 的 selectedMissing 和 automation-destinations.ts 的 main 回退，修复原 SQLite 外键级联删除配置导致编辑器无法显示失效目标的问题。初始化时迁移仍存在的配置；此前已被级联清除的选择无法还原。replacing_deleted_destination_preserves_prior_run_after_reopen 经实际任务删除、运行、重选与 SQLite 重开验证原运行快照、目标失效期间回退主会话、后续运行使用新目标。本轮 routines::tests 14/14；键盘与截图待验。
6.20 本地普通例程的旧结果会话。按 automation-destinations.ts 的 legacyResultsThread 和 routine 规则修正 src/routines.rs 的运行快照。legacy_results_titles_resolve_to_current_main_at_dispatch 使用已重新指定主会话的机器人，验证旧后缀、80 个 UTF-16 单元截断的旧标题以及普通标题三个分支。routines::tests 15/15 通过；本条为数据库与调度验证。
6.20 独立执行会话导航。对照 ChatView.tsx 的 routineExecution，src/desktop/routines.rs 在标题下显示运行名称、返回结果对话及运行日志。目标消失时隐藏返回入口，同会话执行隐藏横幅。src/tasks.rs 在任务列表读取本次运行快照，report_delivers_file_once_to_destination_selected_at_dispatch 核对执行与目标任务分别获得正确数据。桌面目标 10/10，例程模块 15/15。按钮点击、日志定位及视觉对照待实测。
6.20 执行聊天导航 Windows 回放。隔离复制 File delivery 已完成运行，并在测试副本补上该次运行的目标快照。GPUI 点击运行日志直接进入所属机器人和例程的日志视图，显示 Delivered.；返回执行聊天后点击返回结果对话，看到报告及 report.md，并断言 task_selection 从执行任务切回主对话。截图 execution-start.png、execution-filtered-logs.png、execution-result.png。原版入口依据 ChatView.tsx 的 showRoutines(section=logs)；此轮仅验证 NexMind 桌面，未作配对截图或焦点验收。
6.20 入口验收更正。上一轮只对照了 ChatView 发出的 showRoutines 动作；核查消费该动作的 TriggersPage.tsx 以及 RoutineCalendarPage.test.ts，section=logs 进入自动化列表，当前版本没有独立日志页。已修正执行聊天和日历抽屉的入口并提供列表/日历切换。在原隔离快照运行 Windows GPUI，点击运行日志见 File delivery 的列表行，返回聊天后验证目标会话的 SQLite 选择。新截图 execution-automation-list.png；原 execution-filtered-logs.png 仅作修复前证据。列表的异常排序、多来源自动化及筛选控件显示条件仍待对齐。桌面测试 10/10。
6.20 自动化列表中计划例程的状态。对照 src/lib/automations.ts 的 automationStatus 与 orderAutomations、RoutineCalendarPage.test.ts 的连续失败和恢复场景，src/desktop/routines.rs 先显示需处理项，再按已启用、暂停、结束排序，同级按下次运行时间和名称排序。测试 list_attention_tracks_settled_runs_and_recovery 覆盖失败后恢复、忽略计数型跳过、等待队友和等待用户、单次 401、暂停和到期。桌面目标 11/11；当前使用已载入的运行历史，名称按 Rust 字符串排序，未验证区域排序、多来源及对应按钮的完整回放。
6.20 已结束的一次性例程。对照 AutomationPanel.tsx 的 done 操作及 RoutineCalendarPage.tsx 保存时的 enabled 规则。Windows GPUI 隔离副本中将已关闭的一次性任务置为过去时间，确认列表只显示立即运行、编辑和删除。实际打开编辑，输入本地时间 2035-06-17 14:30:00 并保存，SQLite 断言 enabled=1 且 next_at 与输入时间戳一致。截图 finished-once-list.png、finished-once-rescheduled.png。桌面构建和 11 项单测通过，原版并排视觉回放待验。
6.20 暂停中的未来一次性例程。与已结束例程分别回放，按原版 RoutineCalendarPage.tsx 的 existingRoutine.enabled / isDone 分支验证。Windows GPUI 中编辑新时间 2035-06-17 14:30:00 后保持已暂停，SQLite 独立连接读到 anchor 为新时间、enabled=0、next_at=NULL；点击恢复后 enabled=1 且 next_at 等于新 anchor。截图 paused-once-rescheduled.png、paused-once-resumed.png。原版源码对照完成，视觉双端回放未验。
6.20 自动化列表接入 SQLite Webhook 定义，只展示可见机器人名下的条目，按 webhookId 关联运行记录，与计划例程统一按状态排序。GPUI 暂停和恢复复用 update_webhook，立即运行复用 test_webhook 并发送参考版本 automations/actions.ts 的测试事件。原版来源 automationsFrom 与 TriggersPage。桌面目标 11/11，Webhook 模块 5/5。GUI 按钮与外部请求的联合回放尚待验收，应用事件来源待接入。
6.20 Windows GPUI Webhook 列表。隔离复制已有 Doorbell 数据库，经桌面进入自动化，点击暂停及恢复，独立 SQLite 连接分别断言 enabled=false/true、同一 Webhook ID；点击立即运行，运行数由 5 增至 6。按 TriggersPage.tsx 的 FILTER_FROM 修正列表：已接入的数据来源合计至少九项且涉及多位机器人时显示机器人筛选器，未达到条件时展示全部。截图 webhook-list-live.png、webhook-list-paused.png。外部请求与按钮联动及双端截图仍待实测。
6.20 Windows GPUI 与 HTTP 接收器联合回放。桌面与独立 Axum 服务打开同一隔离 SQLite 副本，因副本未复制本地凭据密钥而在副本内轮换测试凭据。暂停 Doorbell 后投递返回 409、运行数保持 5。桌面恢复后重发同一 Idempotency-Key 返回 202、新运行 6；再发仍返回运行 6 且 duplicate=true，SQLite 恰有 6 条运行。实测响应见 webhook-desktop-http.json。本条验证暂停、恢复及幂等接收；未等待模型回合完成。
6.20 Webhook 从桌面暂停到服务重启的完整投递回放。同一隔离工作区在 GPUI 暂停后投递得到 409，恢复后第一次受理和重复受理返回同一运行。配置 workbuddy/hy4flash 的机器人回复随机票号，SQLite 断言运行 completed，报告 posted 且正文含该票号。终止并重新启动 Axum 服务，使用保存的凭据向重新绑定的接收端口重发，仍返回同一运行，目标会话恰有一条含票号消息，报告的目标、消息标识及正文均保持一致。证据 webhook-desktop-http-restart.json。桌面进程在此回放中保持运行。
6.20 暂停 Webhook 的投递尝试。对照 server/webhooks.ts 的 receive、rejectAttempt 与 test，修复已认证请求被暂停规则拒绝却没有留下尝试记录的问题；409 及事件元数据与记录在返回前提交，不占用投递键。paused_receiver_records_rejection_but_person_test_runs 经 SQLite 重开核对：外部拒绝没有运行 ID，用户测试采用已配置的首个事件类型、可在暂停中运行，恢复后相同投递键可正常受理。Webhook 测试 6/6；本轮未验桌面尝试明细。
6.20 Webhook 最近调用。按 AutomationPanel.tsx 与 automations.ts 的 webhookCalls，GPUI 点击 Webhook 名称打开右侧面板，SQLite 按该入口与接收时间取最近 30 条；逐次点击展开或收起单条请求预览（240 UTF-16 单元）。Windows 桌面实测 Doorbell 五次调用按时间倒序，点击第一条看到实际 JSON，再点击收起，截图 webhook-call-expanded.png、webhook-call-collapsed.png。目前打开时读取快照；原版 More 层级、实时更新、拒绝原因细分及双端视觉回放待验。
6.20 Webhook 最近调用的中文原因按 automations.ts 的 callReason 和 locales/zh.json 对齐。桌面按 outcome 优先区分接收、测试样本、重复与跳过，拒绝时再区分 HTTP 状态和限流原因。webhook_call_reasons_distinguish_ignored_events_and_refusals 核对事件名、缺少事件名、401 累计次数、两类 429、409 和未知错误；桌面目标 12/12。此轮验证显示逻辑，各原因的实际接收与双端截图另计。
6.20 Webhook 详情默认收起更多，展开后显示最近收到的内容（最多 1000 UTF-16 单元）和最近调用。按 automations.ts 的 lastReceived 实际谓词排除 rejected 和空预览，duplicate 或 ignored 携带的非空样本可更新预览；优先于验证样本。SQLite 测试 last_sample_survives_more_than_thirty_rejections 验证调用列表截断后仍找到较早的样本及验证样本回退。桌面测试目标编译通过。本轮未回放新增展开入口。
6.20 Webhook 更多入口 Windows GPUI 实测。隔离复制 Doorbell 工作区，2304×1296 客户区、144 DPI；从自动化列表打开详情，默认不显示请求内容，点击更多后显示最近收到的 JSON 样本及五次按时间倒序的调用，再点一次收起样本和调用列表。三态截图 webhook-more-initial.png、webhook-more-open.png、webhook-more-closed.png。对照 AutomationPanel.tsx 原生 details/summary 的默认收起与展开顺序。仅完成 NexMind 点击回放，原版同条件视觉对照仍待验收。
6.20 最近调用动态更新。详情复用工作区的变更刷新，仅打开时读取所选 Webhook 最近调用及样本。展开状态按 attempt.id 跟随记录。隔离 Windows GPUI 展开首行，独立 SQLite 连接提交新的测试调用，保持面板打开，观察新样本 LIVE-REFRESH 与第六条记录出现，原首行移到第二行且仍显示自己的正文。截图 webhook-live-before.png 和 webhook-live-after.png。本回放直接注入尝试记录，未走 HTTP。
6.20 Webhook 详情最近运行。按 AutomationPanel.tsx 的 RECENT、unseenRunIds、markRoutineRunSeen，在更多区域之外显示最近五次运行并附加本入口未读异常。打开时原子标记该入口失败/错过的运行为已读，已展示的旧异常保留至关闭，再次打开恢复五项。运行有执行会话才提供点击导航。webhook_panel_keeps_opening_failures_and_reads_only_its_hook 使用九个运行验证排序、保留、再次打开及另一入口的已读隔离；桌面编译通过。桌面点击与原版截图待验。
6.20 Webhook 最近运行 Windows 点击验证。打开 Doorbell 看见五次运行；点无执行线程的第三项仍在详情，点最新项进入 Writer 的 Doorbell 聊天，末尾显示 AGAIN042，SQLite 核对运行 5 指向线程 -4 且 Writer 的 task_selection 为 -4。回放发现完整时间戳挤占输出，按 automations.ts 的 lastWhen 改用本地日历日显示，五条结果在此窗口均可阅读。证据 webhook-recent-runs.png、webhook-recent-chat.png；同条件原版截图待验。
6.20 最近运行摘要按 automations.ts 的 runLine 与 routine-display.ts 的 partlyDone 显示标记、首行输出、静默结果、部分完成、等人或等队友、取消原因。错误分类复用计划列表的规则。automation_run_summary_uses_report_and_attention 阶段验证七种输入；桌面目标 13/13。此轮仅验证显示映射，部分完成等状态的生产与双端界面回放仍需独立验收。
6.20 静默报告真实回放。固定版 automation-reports.ts 的末行判断与 automations.ts 的 quiet 摘要联合验收：隔离工作区 HTTP 事件调用 workbuddy/hy4flash，断言持久化输出为 NOTHING NEW，状态 completed/quiet，报告消息为空且目标会话消息计数为零。重启 Axum 服务后再发同键仍返回原运行，GPUI 最近运行截图显示“✓ 没有新内容”。证据 webhook-quiet-history.json、webhook-quiet-history.png。
6.20 失败报告与未读提示。按 automation-reports.ts 的 post / lastSaidFailed，修复失败报告写入结果会话后未同步未读标记的问题。failure_then_quiet_reports_recovery_only_once_after_reopen 实际执行两个失败结算及两个静默成功结算，每次重开 SQLite 并读取结果会话；两条失败各自标未读，第一次成功发布一条恢复消息且不置未读，第二次成功保持 quiet。断言消息分页的 failed/recovered 元数据。例程模块 16/16，本条为本地结算测试，未注入真实模型故障或验证操作系统通知。
6.20 等待回答卡的未读状态。对照 server/automation-reports.ts 投递副本后的 patchTask(unread)，在 src/routine_waits.rs 的投递事务内设置结果会话未读。answers_resume_the_same_execution_and_pause_clears_only_its_open_card 核对第一次投递后未读、用户读过并重新打开数据库后调度器未重新标记、仅有一个副本，重复回答只恢复一次执行。routines:: 26/26；本轮验证持久化与业务逻辑。
6.20 附件与静默标记的优先顺序。对照 automation-reports.ts 的 readRunReply 与 sentWith，使用 workbuddy/hy4flash-free 在隔离普通例程真实调用 memory_update 和 attach_file，终结回复 NOTHING NEW。经执行会话 API 找到 report.md，验证 SQLite 附件与刚生成文件逐字节一致且含随机标识；报告状态 quiet，目标会话消息数为零。与已有空正文仍投递附件的 report_delivers_file_once_to_destination_selected_at_dispatch 互验。证据 routine-file-quiet.json。
6.20.5 普通例程失败恢复。对照 server/automation-reports.ts，经过 src/routines.rs 的正常执行入口，以隔离 HTTP 503 注入故障，重启后使用 workbuddy/hy4flash-free 真实执行两轮。状态依次为 failed/posted、completed/posted、completed/quiet。再次重启读取结果会话，仅有 failed 和 recovered 两条报告。证据 routine-provider-recovery.json。本项验证 HTTP 和 SQLite，未验证桌面通知。
5.101 私有备份大记忆文件。reference/shared/team-backup.ts 第 78–82 行对索引、主题及日志使用相同字符串上限。src/backup_restore.rs 的 large_memory_round_trip_respects_distinct_archive_editor_and_prompt_budgets 在 Windows 实测三种字段分别接受 1,000,000 个非 BMP 字符，追加一个 ASCII 字符均拒绝。该测试还经真实工作区恢复、重开、重新导出，核对主题完整性、索引编辑大小限制、日志脱敏和模型提示词截断。此项覆盖备份与上下文构造。
UI01 标题资料入口。私聊标题和频道信息流标题将 Tab 停靠点设在持有 panel_opener 的外层，内部按钮退出 Tab 顺序。Windows GPUI 2304×1296、144 DPI 实窗从侧栏选择 Writer，点击标题后按 Escape，标题出现焦点环，再按空格打开详情。两帧末条均为 Writer line 036，与 reference-geometry.json 的 closed/keyboard 阅读位置一致。见 chat-replay-simple/identity-return.png、identity-space.png。频道同路径已编译，尚待实窗核对。
UI01 频道标题键盘往返。将 Tab 停靠属性绑定到 GPUI 实际跟踪的 panel_opener。Windows 2304×1296、144 DPI、Daylight，用系统键盘事件验证 Work 空频道：Escape 关闭详情并回到标题，Tab 到成员按钮，Shift+Tab 回到标题，空格重开频道详情。四帧实拍见 chat-replay-simple/room-kbd-{return,next,back,reopen}.png。本条为 NexMind 实窗结果，频道同状态参考端几何与外观待核对。
频道空态：reference/src/components/room-feed/RoomFeedView.tsx 将空态放在信息流底部，提示从下方输入开始讨论，首次加载期间留白。src/desktop/room_feed.rs 对齐提示位置、13 px 字号与上下 24 px 留白；Windows 2304×1296、144 DPI、Daylight 实测 Work 空频道，见 chat-replay-simple/room-empty-bottom.png。此项为参考源码对照与 GPUI 实窗验证。
频道信息流读取失败和重试。按 use-room-threads.ts、RoomFeedView.tsx 区分首次读取失败和已有摘要时的后台刷新失败，后者保留已读结果，刷新防抖 400 ms。Windows GPUI 隔离 SQLite 中为另一个讨论注入 BLOB 正文，首次进入 Work 可见底部错误及重试按钮；将正文改回文本，点击重试，当前页面显示 Recovered discussion。两帧见 chat-replay-simple/room-first-read-{failed,retried}.png。本轮实窗覆盖首次失败和恢复。
频道已加载后的刷新故障。对照 use-room-threads.ts 的 feedThreads，src/desktop/room_feed.rs 在切换归档过滤时立即按现有摘要重建列表。Windows 144 DPI、Daylight 隔离工作区：开启显示归档时，归档正文为 BLOB 导致读取失败，仍显示 Current discussion；修复正文并重新切换后同时显示 Restored archive；再损坏当前讨论并隐藏归档，仍显示缓存的 Current discussion，已归档行消失。四帧见 chat-replay-simple/room-refresh-{current,failed,recovered,hide-failed}.png。归档入口在 GPUI 标题栏，参考版位于列表上方，视觉仍有差异。
频道归档入口位置已修正。按 RoomFeedView.tsx 将 28 px 高的筛选按钮居中放在第一条讨论之前，仅成功载入且存在归档时出现。按钮和空态均由 src/desktop/room_feed.rs 的虚拟列表排版。Windows 144 DPI 实窗点击展开显示 Current discussion 与 Archive example，再点击收起仅余 Current discussion，见 chat-replay-simple/room-list-toggle-{open,closed}.png。长列表滚动尚待实窗回放。
频道仅有归档讨论和长列表。对照 RoomFeedView.tsx 的空态、归档按钮及 keep() 底部定位，Windows 2304×1296、144 DPI、Daylight，在隔离 SQLite 中准备 40 条归档讨论。关闭筛选显示空态和归档入口；展开后底部可见 40，滚轮向上到达 01 和隐藏入口；点击隐藏后恢复原空态和输入框，SQLite 仍有 40 条归档记录。四帧实拍见 chat-replay-simple/archive-only-{empty,tail,head,closed}.png。此回放为原生端验收。
频道讨论行操作入口。对照 RoomFeedRow.tsx，在 GPUI 行右上方增加悬停省略号，与右键复用 room_menu_actions。首次实测发现点击穿透并同时打开讨论，已隔离按钮命中区域；重新编译，在 Work 信息流点击省略号只展开菜单，选择置顶后 SQLite room_threads.pinned=1。见 chat-replay-simple/discussion-actions-{hover,menu,pinned}.png。键盘菜单入口待实测。
频道讨论行回复摘要。对照 RoomFeedRow.tsx 的 Face、FACES、threadUpdatedLabel，src/desktop/room_feed.rs 使用 32 px 发言人头像、最多三个 18 px 去重回复者头像，并显示回复条数和最近回复的相对时间。Windows 144 DPI 隔离工作区内 Review、Writer 与本人产生四条回复，实窗显示三个头像、4 条回复、最近回复 2 分钟前，首条消息时间位于发言人右侧。见 chat-replay-simple/discussion-reply-faces.png。
频道讨论首条预览。参照 RoomFeedRow.tsx 的 previewText，src/room_feed.rs 对用户消息复用独立行附件标记解析；纯附件显示“附件”，截断正文附省略号，代码围栏内的标签保留。GPUI 将预览正文与整行按钮分别排版，允许 15 px 正文按 22 px 行高换行，最大高度 110 px。Windows 实窗显示长正文三行及纯附件摘要，见 chat-replay-simple/discussion-file-preview.png。room_feed::tests 两项通过。引用元数据、机器人内部通知与 Markdown 呈现仍待核对。
频道机器人预览的运行时通知。对照 reference/shared/system-message-guard.ts 与 RoomFeedRow.tsx，在 src/room_feed.rs 按发言者过滤通知。Windows 隔离工作区给 Review 和本人两条讨论写入同样的合成通知正文，GPUI 实拍 discussion-notification-preview.png 中机器人行显示 Before 与 After，人的行完整保留标签和内容。room_feed::tests 3/3，包括大小写、通知前缀、孤立闭标签以及截断后未闭合通知。
频道机器人首条消息 Markdown。对照 RoomFeedRow.tsx 的 fromBot 分支，src/desktop/room_feed.rs 复用桌面消息原生 Markdown 组件。Windows GPUI 在两条讨论中用相同的粗体和行内代码语法，机器人摘要显示粗体与代码样式，用户摘要保留星号和反引号；见 chat-replay-simple/discussion-markdown-preview.png。此回放仅覆盖上述两种格式。
频道用户引用预览。按 RoomFeedRow.tsx 与 citations.ts 的 splitTranscriptCitations，src/replies.rs 共用来源及回退文本匹配校验，src/room_feed.rs 在附件解析前取剩余正文。Windows 隔离 SQLite 两条短引用均在 400 UTF-16 单元内，实窗显示带说明的 Review request、纯引用的“附件”，见 discussion-citation-preview.png（chat-replay-simple）。原回复摘要的合法引用和损坏标记回归通过。
频道引用截断边界。用 Node 24 直接运行固定参考版 citations.ts 的 serializeCitation 与 splitTranscriptCitations，保存三组输入与预期显示至 tests/fixtures/feed-citation-boundaries.json。用户文本含占两个 UTF-16 单元的字符。完整引用恰在第 400 单元结束时被移除；截在编码标记或随附引文中间均保留未匹配文本并附省略号。src/room_feed.rs 的 citation_previews_match_reference_at_utf16_boundary 将原生结果逐字对照。此项为解析与显示文本验证。
UI01 详情顶栏与名称。按 PanelShell.tsx、PanelHero.tsx 对齐机器人面板顶栏 50 px、关闭按钮 34 px、头像上距 14 px 和名称 17 px/24 px。Windows 144 DPI、2304×1296、Daylight：选择 Writer，点击标题，Escape 关闭后空格重新打开，末条仍为 Writer line 036。keyboard-detail-header-pair.png 左侧沿用 keyboard-aligned.png 的参考实拍，右侧为本轮 GPUI 实拍，均按原始像素拼接。原版分享、设置入口和标签分组仍有差异。
UI01 本地详情面板分享会话。对照 ChatMoreMenu.tsx 的 ShareMenu，在 src/desktop/panel.rs 接入复制和保存 Markdown，与聊天顶栏复用当前线程的 transcript 导出。Windows 144 DPI 选择 Writer，打开详情并点击分享，在真实系统剪贴板断言 Writer line 001–036 各一条，Review 的正文未混入。见 chat-replay-simple/details-share-menu.png。本轮实测复制；模板入口及团队条件分支另待对齐。
UI01 详情分享菜单保存文件。Windows GPUI 从 Writer 的详情中复制 Markdown，再从同一菜单打开系统保存对话框，以含中文的文件名 Writer-回放.md 写入隔离目录。读取实际文件验证 UTF-8 正文与剪贴板逐字符一致、36 条 Writer 消息均仅出现一次且无 Review 消息；文件大小与 SHA-256 见 evidence/details-share-save.json。
UI01 详情分享为模板入口。对照 ChatMoreMenu.tsx、template-share.ts 的 askBot 和 phone-protocol/share-card.ts 的固定请求文本；点击菜单首项将该文本作为当前线程的用户消息入队。Windows 实窗隔离工作区使用已配置 workbuddy/hy4flash-free 的 Writer，SQLite 核对请求恰有一条且归属 Writer，真实模型回复 1882 字符。见 chat-replay-simple/details-template-{menu,reply}.png。本轮验证菜单与真实会话投递，模板卡片生成、发布和团队条件另待验收。
UI01 模板请求缺少模型时的恢复入口。Windows 真实本地 Magpie 端点、Writer 未选当前端点的模型：点击分享为模板，详情保留并开始获取可选模型，显示选择模型提示，SQLite 内原有 36 条消息不变且 bot_queue 为空。见 chat-replay-simple/details-template-no-model.png。
UI01 同窗选模后重试。隔离 Writer 首次请求未选模型时队列为空；在详情搜索并点击 workbuddy/hy4flash-free，SQLite provider_models 核对当前端点绑定后，从同一窗口再请求一次。SQLite 核对恰有一条请求和一条 841 字符的机器人回复。模型明确回复无法创建公开模板，未产生模板卡。见 chat-replay-simple/template-retry-{choose,reply}.png。
6.21 公开模板外观字段。对照 server/share-allow-list.ts 的 appearance 字段，修复 team_template.rs / team_import.rs 导入时遗失 mascotBody 与 mascotExpression 的问题。Windows public_appearance_survives_import_and_reopen 使用既有模板格式，新开 SQLite 后读取 blob 形状并核对颜色、表情，额外 privateNote 未入库。team_import::tests 3/3。本项为模板导入子场景，头像图片、模型工具导出及实际模板卡尚待验证。
6.21 本地公开模板导入的单文件技能。参照 server/package-import.ts、skills.ts 的普通 install 分支，只给引用技能的成员安装，初始关闭。src/team_template.rs 核对技能引用；src/team_import.rs 在团队导入事务内安装。Windows 对 legacy-botmrr.v1.md / legacy-team.v1.json 预览对照后导入，核对 Package Scout 独有 source-check、正文末尾换行保留、Package Editor 无此技能。team_import::tests 3/3。含配套文件的技能仍登记为跳过。
6.21 单文件技能导入失败恢复。对照 server/package-import.ts 的技能安装错误路径，src/team_template.rs 与 bot_skills.rs 共享 SKILL.md 文件头及来源校验。Windows 回归：技能名不匹配在预览前报错；使用 SQLite 临时触发器让技能写入失败，关闭重开后只有原机器人，imported_teams 为零；重试同一有效模板成功添加两名成员。team_import::tests 4/4。
6.21 模板技能清单与未分配技能。对照 TemplateCard.tsx 和 package-import.ts，GPUI 导入预览增加技能数量及可展开的名称与说明。导入结果的 offeredSkills 按模板清单原顺序列出未分配条目。Windows unassigned_skills_are_listed_in_manifest_order 核对三项预览、一项实际安装、两项未分配，并验证顺序。team_import::tests 5/5。折叠控件尚待实窗回放。
6.21 技能清单桌面回放。Windows 2304×1296、144 DPI、Daylight，从侧栏 + → 导入模板，输入 legacy-team.v1.json 的绝对路径并预览。Signal Desk 的技能（1）展开显示 source-check · Check sources before writing.，再次点击后收起，同一模板可直接添加团队。点击添加前 SQLite owned_skills 为空，添加后恰有一条 source-check 且 enabled=0。三帧见 evidence/import-skills-{closed,open,reclosed}.png。
6.21 单 Bot 模板资料导出基础。对照 server/package-export.ts 及 share-allow-list.ts，src/bot_template.rs 将公开资料和外观字段写成 openmaus.package 文档。Windows 单测导出含私人消息的中文名称 Bot 并交给真实团队导入器，通过同名去重、新成员和空历史断言。此项是本地资料包往返；技能、例程、分享工具及卡片投递尚未接入该导出路径。
6.21 单 Bot 模板携带技能。参照 share-allow-list.ts 与 package-export.ts 的 fitSkills，src/bot_template.rs 按 Bot 选择最多 30 项单文件技能，优先启用项，重建只含名称和说明的文件头并排除来源。Windows 单测导出停用技能后重新导入，核对正文末尾、默认关闭、无私有文件头和来源；另以 31 项技能验证上限及启用项优先。两项通过。配套文件和被上限排除项的卡片提示仍待完成。
6.21 单机器人例程导出。按 share.ts 的 owner/room-goal 过滤和 templateDocument 暂停规则，在 src/bot_template.rs 从 SQLite 读取当前 Bot 的个人例程定义，只导出名称、提示词及调度等可移植字段。Windows 将两个 Bot 各自启用的计划导出其中之一，重导入后新的 Bot 仅有原主人的星期一、四 09:30 计划，enabled=false、nextRunAt=null。包内时长采用参考默认 30 分钟。bot_template::tests 3/3；真实会话工具与卡片待验收。
6.21 模板键。对照 reference/server/package-export.ts 的 portableKey，src/bot_template.rs 为公开名称做 NFKD 归一化、48 字符截断、空值回退与同名消歧，个人例程键在同一个包内唯一。Windows cargo test --lib bot_template::tests 4/4，通过 Café、CAFE、中文回退和例程导入回归。此项覆盖新导出包的键生成。
6.21 分享草稿快照。参照 server/share.ts 的 export/get，src/bot_template.rs 与 src/lib.rs 在 SQLite 单事务内保存归属与包内容。shared_draft_survives_restart_and_keeps_the_original_skill_list 验证导出后安装技能、关闭并重开数据库、读取并导入原快照，以及其他 Bot 无法按 ID 读取。Windows 模板模块 5/5。会话工具和 GPUI 卡片入口仍待验收。
6.21 对照 server/routes/share.ts：隔离数据目录启动本机 Axum，通过 POST /api/bots 建立 Share Replay，POST /api/share/export 返回 201 和 16 位草稿 ID；终止并重新启动服务，GET /api/share/{id} 返回 200，核对卡片 ID 与成员名称。见 evidence/share-http-restart.json。实现位于 src/http_teams.rs、src/bot_template.rs。模型会话入口、GPUI 卡片与脱敏统计仍待验收。
6.21 参照 agents-share-tool.ts 的 export 与 routes/share.ts 的 shown，src/tool_calls.rs 注册自分享动作，src/bot_template.rs 从活动回合读取 Bot 和会话，事务内插入草稿、助手消息和工具调用记录。Windows share_call_posts_once_in_the_executing_task 对同一任务重放调用，核对一份草稿、一条任务消息、主会话为空。模板模块 6/6。此为回合处理器测试；真实模型调用及 GPUI 卡片仍待验收。
6.21.1 Windows 独立数据目录中，workbuddy/hy4flash-free 经本地 Magpie 真实调用 share，SQLite 仅有一条工具投递。重启服务后 task-1 中的助手消息携带与 GET /api/share/{id} 一致的草稿 ID，后续终结回复为 Draft ready.。参照 WireMessage.template；实现 src/bot_template.rs，实测 evidence/share-model-restart.json。模板模块 6/6。GPUI 点击及分支阅读位置仍待验收。
6.21.1 分支修复。src/jobs.rs 在回合结算时将同回合的模板消息纳入回复锚点。使用 workbuddy/hy4flash-free 再次实际导出，重启后的 task-1 中 dm-3.parentId=dm-2、activeLeafId=dm-3，消息依次为请求、模板、最终回复。见 share-model-restart.json。
6.21 原生聊天分享卡片入口。对照 reference/src/components/TemplateCard.tsx 的详情按钮，src/desktop.rs 展示模板名称和详情，src/desktop/team_import.rs 根据消息对应的快照打开预览并支持导入；src/bot_template.rs 核验 thread、message 和 owner。Windows 桌面二进制构建通过；模板测试 6/6，含同消息在其他会话中拒绝打开。原版详情为只读面板，当前复用导入预览，按钮布局、页面内容及真实点击仍待对照验收。
6.21 详情面板修正。依据 reference/src/components/TemplateCard.tsx 的 TemplateDetailsBody，src/desktop/team_import.rs 从聊天卡片打开已保存模板的原始名称、职务和摘要，可分别展开指令、技能、例程和应用。关闭详情返回聊天；添加团队操作仅在导入预览中出现。Windows desktop cargo check 及模板模块测试 6/6 通过，双端窗口回放仍待验收。
6.21 Windows 实际桌面回放纠正此前入口判断：首次回放仅显示正文。补齐 src/desktop.rs 的聊天行渲染与 src/history.rs 的 template_card 读取后，以真实分享回合数据库的隔离副本重启 GPUI；2304×1296、144 DPI 下点击「模板详情」，显示草稿名称和摘要，Esc 返回同一任务与阅读位置。截图 evidence/share-desktop-{chat,details,closed}.png。尚未验证键盘焦点与参考版同尺寸并排差异。
6.21 分享卡片摘要。对照 TemplateCardBody 和 template-share.ts countsLine，桌面消息行显示状态、可选简介、按范围和非零数量生成的内容统计及隐私说明。Windows 2304×1296、144 DPI 实际回放同一真实草稿，核对名称、草稿标识、空统计省略与详情按钮。新截图 evidence/share-desktop-draft-summary.png，旧截图保留。原版并排实测与非空统计视觉验收待完成。
6.21.3 通过本地 HTTP 安装 source-check、创建暂停的 Review sources 例程，workbuddy/hy4flash-free 在任务会话实际导出。重启服务核对 counts 与 details；以隔离副本启动 GPUI，卡片展示 1 项技能、1 个例程；分别展开显示技能说明、负责 Bot、例程提示。对照 TemplateCardBody、countsLine、TemplateDetailsBody，证据 share-populated-model.json、share-populated-card.png、share-populated-details.png。原版同尺寸并排视觉验收另计。
6.21 文件夹模板兼容：对照 shared/share-folder.ts 的 folderSkill，src/team_template.rs 从 BotMRR v2 清单读取技能目录列表，解析 skills/<name>/SKILL.md 并匹配文件头名称。Windows folder_skill_manifest_imports_from_disk_and_file_map 走本地文件夹与文件映射两条入口，核对实际导入的正文和默认停用状态，缺失文件报错；模板测试 7/7。ZIP 下载与配套资源文件仍待完成。
6.21.4 参照 server/routes/share.ts download 和 shared/share-folder.ts 文件结构，在 src/bot_template.rs 和 src/http_teams.rs 实现 ZIP 下载。隔离实例里 workbuddy/hy4flash-free 导出、重启、HTTP 下载并用 Python zipfile 校验 CRC，解包提交到 /api/share/import；确认新 Bot、新技能停用、例程暂停。证据 share-zip-import.json。参考版可读 Markdown 正文的全部章节、桌面保存目录及配套文件待补。
6.21.4 单 Bot ZIP 正文对照 shared/share-folder.ts readableBody，补齐 Activation 至 Completion rule 的八节。隔离真实模型回放中读出 ZIP 的 bot.md，断言标题顺序、source-check 技能、Review sources 名称、暂停说明与提示词；用同一份文件重新导入并核对技能及例程状态。证据 share-zip-readable.json，模板模块 7/7。
6.21.5 对照 server/share.ts saveTo 及 TemplateCard 的 fallback 保存入口，ZIP 与目录输出共用模板文件清单。真实模型生成的含技能和例程草稿经 GPUI 原生选择器保存到隔离目录，确认 draft-reviewer/bot.md 与 skills/source-check/SKILL.md 均存在。见 share-desktop-folder-saved.png。回归测试再次保存覆盖模板清单、保留无关文件，并成功重新解析。Windows 桌面构建通过，bot_template::tests 8/8。
6.21.6 对照 server/share.ts delete/get 和 routes/share.ts，通过 DELETE 在 SQLite 事务内释放包内容、更新已投递消息和卡片状态，保留调用记录。真实 workbuddy 模型导出后两次删除均成功；重启后原消息 ID 保留、status=gone，详情与下载均为 404。见 share-delete-restart.json。桌面删除操作入口仍待实现。
6.21.7 对照 TemplateCard.tsx 的 overflow.delete，GPUI 卡片内保存、详情和更多入口同排。Windows 在真实草稿的隔离副本中打开更多，Esc 后断言 SQLite status=draft；再次打开并点击删除，status=gone，同一聊天中撤去操作按钮。截图 share-desktop-delete-menu.png、share-desktop-delete-gone.png。
6.21.8 对照 share.ts creditName/publish、share-publish.ts availability 与 TemplateCard.tsx fallback。真实模型导出的草稿通过 Axum 请求验证：含全角 @ 的署名返回 400，有效署名返回 200 draft/unavailable；重启后卡片一致，ZIP 仍可下载。Windows GPUI 实测入口展示。见 share-publish-unavailable.json、同名 PNG。此场景没有向 GitHub 提交文件；配置发布服务及账号后的路径另计。
6.21.9 对照 routes/share.ts publish 与 share.ts latest，src/tool_calls.rs 和 src/bot_template.rs 接入机器人发布请求的本地不可用路径。workbuddy/hy4flash-free 在任务一导出、任务二调用 publish，重启后两任务分别只有一张同 ID 草稿卡，数据库中只有一份模板。见 share-tool-publish-cross-task.json。处理器回归覆盖同会话再次发布不重复插卡。一次重复请求中模型只复述先前答复，未计作工具成功；后续按工具记录验证。
6.21 自有仓库发布前置校验，对照 routes/share.ts repoTarget/connectionRefusal 与 share-github-repo.ts。在真实模型草稿上实测三个无效仓库或路径返回 400，合法 GitHub HTTPS 仓库、子目录及 direct=true 在本机未连接时返回 409 github_not_connected，随后读取草稿与原卡片一致。证据 share-repo-unconnected.json。已连接账号的 PR/commit、GPUI 仓库对话框仍待完成。
6.21 自有仓库桌面入口。对照 TemplateCard.tsx 的 useRepoPublishOffered 与 TemplateRepoPublishDialog missing 态，本地个人工作区从草稿更多菜单点击发布到自己的 GitHub 仓库，提示先连接并提供取消、打开应用。Windows 实际点击打开应用，进入与侧栏连接应用相同的面板。证据 share-repo-connect-first.png、share-repo-open-apps.png。当前该面板仅支持 MCP 服务器，GitHub 连接、已连接表单及发布链路仍待完成。
6.21 模板更新。对照 template-share.ts askBot 和 share-card.ts TEMPLATE_UPDATE_MESSAGE，GPUI 在私聊与任务卡片菜单中发送固定请求，走当前任务的消息队列。Windows 桌面点击真实模型草稿，核对 task-1 中一条更新请求、两份不同模板与两条独立卡片。证据 share-desktop-update.json、share-desktop-update-menu.png。该轮模型另尝试发布，未配置服务，草稿保留且无对外写入。
6.21.10 对照 routes/share.ts 的 NO_LIBRARY、mayOpen 与 importSource，src/http.rs、src/http_teams.rs 实现本地工作区团队库入口和导入来源互斥校验。在真实模型草稿上回放七条 HTTP 请求，四条返回 404 并说明 Team Cloud 条件，三条非法输入返回 400，草稿卡片保持一致。证据 share-local-library.json。未验证 Team Cloud 已部署状态。
6.21 文件夹保存 HTTP 入口。按 routes/share.ts /save 和 server/index.ts localFolders 条件，绑定本机的 Axum 服务复用 GPUI 导出的同一文件快照，释放数据库锁后写目录。真实模型草稿两次保存到同一目录，保留无关文件并重新导入，例程默认暂停；相对路径、缺失目录及常规文件分别返回 400、404、400。见 share-save-http.json。
6.21 部门模板成员资料。参照 routes/share.ts 的部门范围和 package-export.ts 部门成员键，src/bot_template.rs 在单一 SQLite 读事务内读取当前可见成员、负责人及简报，合并个人技能、例程并重映射成员键。Windows 部门回归从 Café、Cafe 和外部成员组成的工作区导出 Desk，核对外部成员排除、负责人 cafe-2、简报和重新导入后技能归属及停用状态。模板测试 9/9。频道、同名不同内容技能的参考版处理、Chief 工具入口与部门卡片仍待验收。
6.21 部门模板频道。对照 package-export.ts 的部门频道过滤和 packageRoomResponder，src/bot_template.rs 导出频道名、公告、部门内成员与默认响应者，自动模式按回退成员导出。Windows 回归用一名外部成员与两名同键前缀的部门成员建立频道，重新导入后核对两个成员键、公告及默认响应者指向新成员。模板测试 9/9。真实 Chief 会话、部门卡片和频道目标例程另计。
6.21 部门分享工具。对照 reference/server/routes/share.ts 的 Chief 检查与按范围取最新草稿，src/bot_template.rs 和 src/tool_calls.rs 接通 department 参数。Windows SQLite 回合回归验证 Chief 导出部门卡及 team.md、普通成员被拒且会话无新增消息。cargo test --locked --lib bot_template 通过 9/9。本次验证层级为工具调用与持久化，真实模型和桌面回放仍待验收。
6.21 模板导入范围。对照 reference/shared/share-folder.ts 的清单命名及 reference/server/routes/share.ts 的 noDepartment，src/team_template.rs 和 src/team_import.rs 保留文件夹声明的范围。单成员 team.md 在预览中显示为部门，安装后 SQLite 成员归属可查；个人模板导入后留在未分组区。Windows 模板及团队导入回归 14/14。桌面视觉待复验。
6.21.11 部门 Chief 真实回合。隔离 SQLite 预置 Editorial 两名成员和负责人，workbuddy/hy4flash-free 在 task-1 调用 share，服务重启后读取同一部门草稿。对照 TemplateCard.tsx 的 TemplateFaces，在 GPUI 以快照的形象、颜色绘制重叠头像。Windows 144 DPI、2304×1296 实测卡片可见两个头像、两个机器人、一项技能和一个例程；点击模板详情显示 Draft Reviewer 和 Copy Editor。证据 share-chief-model.json、share-chief-card.png、share-chief-details.png。普通成员拒绝与 team.md 文件名已有 SQLite 回归，真实保存目录及原版同条件截图待复验。
6.21.11 Windows 原生目录保存和普通成员权限复验。由 Editorial 草稿卡选择目标目录，固定参考版 readShareFolder 成功读回 team.md 和 skills/source-check/SKILL.md，核实部门范围、两名成员、负责人、技能及例程安装后暂停。workbuddy/hy4flash-free 在普通成员任务中请求部门导出，收到 Chief 专属权限提示，SQLite 卡片记录保持 1 条。证据 share-chief-save-reference.json、share-chief-saved.png、share-member-denied.json。部门卡片双端视觉差异仍单列待查。
6.21 人员主动分享部门。按 reference/server/routes/share.ts 与 ShareDepartmentDialog.tsx，从 GPUI 侧栏 Editorial 部门菜单打开分享窗口，看到两位成员头像、技能与例程计数、保存与手动上传入口。Axum POST /api/share/export 接受 department，去除首尾空白，创建不归属任何 Bot 的独立草稿；空白名返回 400。旧 SQLite 副本升级后保留原 Chief 草稿及其任务卡片记录，外键检查通过。模板回归 9/9。证据 share-department-http.json、share-department-menu.png、share-department-dialog.png。弹窗加载、失败重试、同条件双端视觉仍待复验。
6.21 部门分享的加载、错误及重试。对照 ShareDepartmentDialog.tsx 的 making/error/attempt，GPUI 在 Tokio 阻塞线程导出并在同一弹窗更新结果。隔离库用第二连接持有 SQLite 写锁，Windows 实测弹窗显示生成中、锁超时后显示错误与重试按钮、释放锁点击重试显示 Editorial 成功卡；查询确认只有一份人员草稿。见 share-department-loading.png、share-department-error.png、share-department-recovered.png。参考端同尺寸视觉回放仍待验收。
6.21 部门技能版本冲突。按 package-export.ts 的 sameSkill、fit 和 package-export.test.ts 的 pricing 场景，对可见成员的本地技能先比较内容、来源与描述，再应用成员数量上限。冲突技能从全部成员移除，独立技能仍能导出和重新安装。SQLite 模板回归 9/9。GPUI 实测从 Editorial 部门菜单生成模板，显示跳过 pricing 的原因并保留 1 项技能、2 名成员。证据 share-department-skill-conflict.png。全包 120 项上限的优先级仍待覆盖。
6.21 部门技能总量。对照 package-export.ts 的 fitted 与 names 排序，src/bot_template.rs 在排除版本冲突及执行成员 30 项上限后，按任一保留该技能的成员是否启用、名称顺序取全包 120 项。SQLite 五成员回归核实共享技能在两名成员中重建、超额项不被导入；模板回归 10/10。Windows GPUI 回放使用五成员、122 个不同技能，分享窗口显示 120 项及两项跳过原因，见 share-department-skill-limit.png。
6.21 部门频道目标例程。对照 package-export.ts 的 room-goal 与成员约束，src/bot_template.rs 导出频道及负责人键，src/team_template.rs 校验成员关系，src/team_import.rs 在同一事务将两者映射到新实体并暂停例程。Windows 经 Axum 创建目标、导出到目录、重新导入；原版 readShareFolder 读回频道键 review 与成员键 draft-reviewer。修复了无技能成员意外生成 skills:null 造成原版无法导入的问题。证据 share-room-goal.json。导入后手动运行的桌面回放另计。
6.21 导入频道目标的手动运行。使用上一轮实际导入库的隔离副本，给新负责人配置 workbuddy/hy4flash-free 并打开高级侧栏。GPUI 从任务与例程点击已暂停的 Room check 的立即运行。SQLite 只产生一条 manual/completed 记录，负责人是新 Bot 3，提示和真实模型回复均写入新频道 2 的同一任务，旧频道未新增消息，例程仍暂停。见 share-room-goal-manual.json、share-room-goal-manual.png。
6.21 部门分享弹窗对照。原版 ShareDepartmentDialog 组件与固定源码哈希一致，在隔离渲染器使用同一 Editorial 卡片、中文语言设置、浅色主题和 1536×864 逻辑视口（150%）回放。原版读到草稿、隐私提示、三种操作、不可发布提示、页脚关闭；Escape 后焦点回到触发按钮。GPUI 补齐缺失操作和页脚，在实际侧栏菜单打开后 Escape 返回任务页。见 share-department-dialog-pair.png；左侧为独立原组件，背景没有渲染原版侧栏。垂直位置、内容高度、原版部分翻译回退和原生端关闭后的具体焦点仍有差异待核实。
6.21 部门与聊天分享卡摘要。按 reference/src/lib/template-share.ts 的 countsLine 与 TemplateCardBody，src/desktop/panel.rs 统一头像列、名称和状态、计数与隐私说明的布局。Windows GPUI 使用一个无技能、例程及应用的部门与一个两成员已配置部门实测，前者仅显示 1 个机器人，后者显示成员、技能和暂停例程数。证据 share-department-no-extras.png、share-department-summary.png。此项只核对卡片摘要，弹窗垂直位置仍待验收。
6.21 分享弹窗位置。对照 TemplateModal 的居中 flex 布局，GPUI 根据实际内容高度和窗口尺寸计算顶部位置，正文在高度不足时可滚动。Windows 150% 缩放，成功卡片在 2304×1296 客户区实测内容边缘 y=395..901，缩至 878×619 后 y=55..562，两者垂直中点与视口中点相差不到 1 个物理像素。证据 share-department-centered-pair.png、share-department-centered-resize.png。原版独立组件与 GPUI 的内容高度及关闭后的焦点仍单列。
6.21 部门分享焦点。对照 reference/src/hooks/use-modal-dialog.ts 的 previousFocus 恢复，src/desktop/team_import.rs 为每个侧栏部门菜单保留独立焦点句柄。Windows GPUI 通过 Escape 及页脚关闭两种路径返回 Editorial，菜单按钮显示焦点环；每次退出后只按 Enter 均重新打开同一部门菜单。证据 share-department-restored-escape.png、share-department-restored-close.png、share-department-close-enter.png。此证据覆盖返回入口，未计入弹窗内 Tab 循环。
6.21 分享弹窗两端键盘循环。在同一 Editorial 草稿上，原组件记录 activeElement，GPUI 在 150% 缩放下用焦点环像素核对四个按钮。原生端修复前第 5 次 Tab 进入背景工具栏。修复后从初始焦点按五次 Tab、五次 Shift+Tab，十步均与原版一致，末尾回到关闭，未触发保存或上传。见 share-department-tab-cycle.json、share-department-tab-cycle.png。本项为成功草稿状态的键盘验收。
6.21 加载和失败状态键盘实测。原版固定组件以延迟响应和 HTTP 409 驱动，GPUI 隔离库以写锁超时驱动。加载时反向和正向 Tab 三次均聚焦关闭；收到错误后五步在重试与关闭间循环，双端八步相同。Enter 激活重试后只保存一份草稿，下一次 Tab 聚焦保存到文件夹。修复了重试按钮消失时的焦点归属，并在下一帧刷新弹窗布局。证据 share-department-error-tab-cycle.json、share-department-retry-focus.png。
6.17 双 GPUI 窗口回放。两个桌面进程共享隔离 SQLite，同一任务由第一个窗口发送，第二个窗口观察。无 HTTP 提供商配置；本地 Codex app-server 协议子进程分别在两个 item 发出 Original draft 和 - tail，再以第一项完成帧改写为 Corrected。两个阶段均在 turn/completed 前截屏；两个窗口同时保留第二项，结束后独立数据库连接读回 Corrected - tail。证据 codex-two-window-rewrite.png、codex-two-window-rewrite.json。此可控改写来自协议模拟；真实已登录 CLI 联调见前列记录。
6.18 附件草稿任务隔离及失败恢复。Windows GPUI 在 Writer 的 Study 任务原生多选三张 PNG，删除三个源文件；切到同 Bot 主会话无附件，切回后移除中间绿图。正常退出重启，再打开 Writer，Study 恢复红蓝两项。隔离 SQLite 触发器拒绝 sent_files 写入，发送显示错误且无已发送引用，两个草稿仍在；解除故障后点击发送，只提交两个引用，消息显示红蓝图、输入区清空。修复成功后仍显示上次错误。证据 attachment-draft-other-task.png、attachment-draft-reopened.png、attachment-draft-send-failure.png、attachment-draft-send-retry.png。图片点击预览另见 6.18.1。
6.16 Windows GPUI 侧栏切换。Writer 主会话私有笔记输入 Verified.，约 350ms 后点击 Review。聊天区显示 Review，SQLite 中 Writer 原笔记保留全部内容及本次插入，同 Bot 的另一任务未写入标记。src/desktop.rs 的 select_view 在切换会话之前提交编辑，写入失败时保留当前页面。证据 memory-sidebar-switch.png。Team Cloud 的 MemoryPage.team.test.ts 另以 config.team 为入口，读取个人 mine 文件和 team 条目；此桌面回放仅覆盖个人工作区。
6.16.4 Windows GPUI，2304×1296、150%。隔离 SQLite 触发器拒绝 Writer 私有笔记更新。输入后点击 Review，聊天标题仍为 Writer，笔记编辑器保留输入并显示 Note write unavailable；独立连接确认数据库仍是原文。移除触发器，再点 Review，已切换，Writer 原笔记仅插入一次，另一任务未带入输入。实际截图 memory-switch-write-error.png 和 memory-switch-retried.png。参考 MemoryPage.dom.test.ts 的按会话保存；本项写入错误与重试仅在原生端注入验证。
6.16.5 私有笔记写入冲突。对照 reference/src/components/bot-panel/MemoryPage.dom.test.ts 的磁盘版本优先场景，Windows GPUI 打开 Writer 笔记后由独立 SQLite 连接更新正文，再向仍持有旧版本的编辑器输入 Signing on Friday.。自动保存后数据库和编辑器均为 Counterparty is Supermouse Ltd.；继续键入 Signed. 后成功保存到同一笔记。src/desktop/memory.rs 的 save_notes 更新编辑器正文及版本哈希。证据 memory-conflict-disk-wins.png。
6.16 禁用状态。原版 pages.tsx 的 MemoryPage 在关闭时只显示带 Bot 名称的一行说明，开关位于 BotSettingsDialog 的 memory 分区。GPUI 已将开关移到机器人详情的“记忆设置…”对话框。Windows 隔离库切换 Writer 的开关记录，打开中的页面仅显示“Writer 的记忆已关闭。”，恢复后显示共享编辑区及原文。证据 memory-off-writer.png、memory-on-writer.png。此回放通过独立 SQLite 连接改变状态；设置对话框的点击路径另验。
6.16.6 Writer 详情 → 记忆设置。首次桌面实测点击入口导致进程退出；修正 panel.rs，改由对话框独立持有工作区连接。修复后实际点击关闭开关、Esc、重开对话框，仍为未选；再次点击启用，打开记忆页看到原共享笔记。两次点击均由独立 SQLite 连接核对 disabled_bot_memory。见 settings-writer-disabled.png、settings-writer-restored.png。此项覆盖同一应用进程内重开。
6.16.6 补充跨进程桌面回放。隔离工作区实际禁用 Writer 记忆，正常退出（退出码 0），以同一数据目录启动新进程。打开机器人记忆，只有带 Writer 名称的关闭提示；打开设置，开关未选中。再次点击启用，独立 SQLite 查询确认 disabled_bot_memory 已移除 Writer 记录。证据 memory-restart-disabled.png、memory-restart-setting.png。
6.16.6 忙碌提示。对照原版 MemorySection 的 disabled={bot.busy} 和 memory.busyHelp，panel.rs 在回合进行中显示停止回合的提示。Windows GPUI 隔离库注入 running 记录并持有该会话的文件锁，点击灰色开关后 SQLite 配置未变；结束记录并释放锁后，在同一对话框点击即可写入。见 memory-settings-busy.png。运行状态为受控注入。
6.16 部署条件。本地 Axum 对已存在及未知 Bot 的 mine、mine/file、team 和 team/{entry} 执行 14 个 HTTP 请求，状态及 JSON 均与参考本地条件一致，共享文件仍可读取且内容相同。见 memory-local-team-gate.json。参考 server/index.ts 的 CLOUD_TEAM、session、visibleTo 检查及 routes/conversation-share.ts 的 signedIn 检查；团队部署的成功路径仍待实测。
6.22.1 参考 memory-upkeep.ts 的 memoryUpkeep 默认启用及 MemorySection 的独立设置。隔离工作区通过 PATCH /api/bots/2 连续两次关闭维护，新服务进程修改 memoryEnabled 后仍读到 memoryUpkeep=false；另一 Bot 保持 true，原 Bot 可重新开启。实现 memory_enabled.rs、task_wire.rs、http_tasks.rs。此项仅验收偏好，维护执行与桌面入口仍待接通。
6.22.2 参考 MemorySection.tsx 的 MemoryUpkeepCard 显示条件。Writer 详情打开记忆设置，点击原生维护开关关闭，在独立连接读到 disabled_memory_upkeep 仅有 Writer。关闭总开关，维护行消失；启用记忆并重开设置后维护仍关闭，再次点击恢复默认。Windows GPUI 证据 memory-upkeep-hidden.png、memory-upkeep-remembered.png。实现 src/desktop/panel.rs。本项覆盖设置交互，整理执行另验。
6.22.3 对照 memory-entries.ts、memory-tidy.ts：存储层回归 tidy_duplicates_keeps_newest_live_fact_and_handwritten_lines 使用真实 MEMORY.md，验证 NFC、尾句号、同日保留靠后的行、不同日期保留新行、C 与 C++ 分开，保留手写、已划除和过期条目。重新连接后文件逐字一致，二次整理零重复。此项为整理过程的去重步骤，尚未接入完整手动整理回放。
6.22.4 对照 memory-tidy.ts 的 applyTidy 和 memory-entries.ts 的日期边界。实际文件回归：索引去重与过期归档同次提交，归档首行带处理日期并保留缩进续行，当天到期的正文仍在索引；重开后二次整理计数均为零。src/memory_entries.rs、memory_files.rs、memory_archive.rs 复用原有归档中断恢复机制，两个修改记录标记 upkeep/tidy。此证据为存储层测试。
6.22.5 对照 server/routes/bot-memory.ts。实际 Axum 服务 POST tidy 对三条记录返回重复一项、过期一项；重启后 GET upkeep 恢复完全相同的 lastTidy，检查索引及归档，第二次调用均为零。维护关闭返回 409，未知机器人 404。见 memory-tidy-api.json。模型辅助检查当前未执行，响应明确标记 contradictionsChecked=false。
6.22.6 对照 MemorySection.tsx 的 MemoryUpkeepCard。Windows GPUI 在 Writer 详情的记忆设置点击立即整理。隔离工作区三条记录留下较新的重复项，过期项进入 archive.md；独立读取 SQLite 报告两项计数各为一。Esc 后重开设置，仍显示相同结果。实现 panel.rs，截图 memory-tidy-reopened.png。模型检查及定时任务待验。
6.22.7 对照 reference/server/memory-upkeep.ts 的 due、tick 和启动计时器。Windows 服务实际等待 60.65 秒，未调用 tidy，Writer 自动归档一条、去重一条，见 memory-clock-first-tick.json。同一夹具中机器人 1 返回路径错误，Writer 仍完成。Rust 时间边界及双连接并发回归通过，涵盖凌晨三点、忙碌延迟、次日重做、禁用跳过及每 Bot 仅写一份当日报告。桌面和服务均已编译并挂接同一循环；真实分钟级回放使用服务端。非默认整理小时的配置入口待实现。
6.22.8 独立 Windows GPUI，打开设置后等待 57.55 秒，期间没有点击整理。SQLite 和 MEMORY.md 确认自动归档、去重各一条。设置一直打开时未自动回显，重开后显示两项计数，与参考 use-memory-upkeep-status.ts 的打开时加载对应。见 memory-clock-desktop-reopened.png。另按 reference/server/config.ts 的 memory.tidyHour 在每次检查读取配置，边界与非法值由 tidy_hour_reloads_the_workspace_config 验证。跳过未到期或禁用 Bot 时免取文件锁。
6.22.9 对照 memory-upkeep.ts 中 listMemoryTopics 和 applyTidy。隔离 Axum 进程实测主题与索引共享同一事实，两处均保留一条；主题中过期段落及缩进续行进入归档，原归档记录和日志保持原文。再次执行零修改。见 memory-topic-tidy-api.json。恢复回归覆盖索引及主题各自遇到外部修改与未修改两种情况。
6.22 维护模型配置。参考 bot-patch.ts 的 OpenRouter 专属模型选择及 MemoryModelSetting.tsx 的高级模式入口。Axum 独立配置 memoryModel，检查模型目录，写事务内复核当前连接及 CLI 范围。真实本地服务在 Magpie 环境拒绝非 OpenRouter 选择及 CLI 实例（400），拒绝 companion 请求（403）；以夹具预置选择并重启后读取，PATCH null 清除成功。OpenRouter 成功选择、GPUI 高级选择器及实际模型执行仍待验收。
6.22.10 对照 side-jobs.ts 的 own.openRouter 及 selectedMemory.instanceId 条件。隔离服务 GET /memory/upkeep 测试本地 HTTP、OpenRouter 自动、已保存、Codex、切回 HTTP、相似域名六种状态。实际读取 Axum，实例与已保存选项通过 SQLite 夹具准备，未向外部端点请求模型。见 memory-model-status-api.json。实际模型调用及高级桌面选择器待验收。
6.22.11 对照 MemoryModelSetting.tsx。隔离库预置 OpenRouter 连接及 vendor/saved；Windows GPUI 简单模式隐藏维护模型行，高级模式打开下拉，显示自动及目录外已存选项。实际点击自动后独立查询确认 SQLite 删除选择。截图 memory-picker-simple.png、memory-picker-menu.png、memory-picker-auto.png。该回放未连接外部目录；在线选择及执行另验。
6.22.12 Windows GPUI、隔离工作区、OpenRouter 公开目录。Writer 详情 → 记忆设置 → 维护模型，列表显示在线模型，点击 inclusionai/lingsante-3.1-air-vl。SQLite 读回 openai-compat 和所选 ID，点击关闭并重开设置显示相同 ID。见 memory-online-menu.png、memory-online-reopened.png。此项为目录和持久化适配验证，没有发起推理请求。
6.22.13 对照 memory-tidy.ts，存储回归 contradiction_pairs_preserve_remainders_and_reject_stale_indices 使用五条笔记及受控模型回包。验证候选顺序、保留方向、无效编号、重复对、20% 预算、补充事实和旧版本拒绝写入。实现 memory_entries.rs。本项仅覆盖协议及文件更新，后台调用真实模型尚未接通。
6.22.13 主题笔记并发和多语言回归。独立 Workspace 连接在候选生成与写回之间编辑 travel.md，旧结果触发冲突并完整保留外部正文；重新生成候选后，两条主题记录按原版最少一组的预算完成修改。修正 remainder 原先按 UTF-8 字节截断的问题；实测 298 个汉字加一个表情完整保留，超过 300 个 UTF-16 单元的后缀裁掉。见 memory_entries::tests::topic_check_preserves_external_changes_and_multilingual_remainders。
6.22.14 五条合成笔记经 POST memory/tidy 调用本机 workbuddy/hy4flash。返回 checked=true、superseded=1，原红色涂装划除，更新的蓝色涂装及三条独立事实保留；GET 状态读回相同报告。见 memory-workbuddy-contradiction.json。实现 memory_enabled.rs、http_memory.rs。本次覆盖服务端手动整理索引；桌面和定时模型调用、主题预算和选定模型失败回退仍待接通。
6.22.15 Windows 原生桌面 Writer 详情 → 记忆设置 → 立即整理，当前 HTTP 模型 workbuddy/hy4flash。五条合成笔记保留新蓝色涂装、划除旧红色，报告显示更新事实一条；截图及真实文件回读 memory-workbuddy-desktop.png、memory-workbuddy-desktop.json。桌面连接在对话框打开后若已切换，整理不复用旧连接。此项覆盖手动整理共享索引。
6.22.16 对照 memory-upkeep.ts 的 MAX_TOPIC_CHECKS、deadline 和 topicCursor。隔离 Axum 及真实 workbuddy/hy4flash 处理五个合成主题，首轮检查四项、延后一项，确认第五份文件原样保留；重启后第二轮检查一项，五份文件均划除过时颜色。见 memory-workbuddy-topic-budget.json。模型正常响应，六十秒超时路径本轮未注入。
6.22.17 真实 Axum 连接受控 SSE 提供商，五个合成主题共享 60 秒。对端只收到一个请求，观测到客户端关闭连接；五份主题文件逐字未改变，报告尝试一次、延后五项。GPUI 打开隔离库中同一报告，显示五个主题延后检查。见 memory-topic-timeout.json、memory-five-deferred.png。另以 WorkBuddy 重跑正常预算和重启续查。
6.22.18 对照 reference/server/memory-upkeep.ts 的首次检查及共用整理路径。服务与 GPUI 各使用独立测试工作区，仅等待后台时钟。workbuddy/hy4flash 在两端均标记一条过时涂装事实，四条有效事实保留。实现见 src/memory_enabled.rs、main.rs、desktop.rs 和 desktop/connections.rs；证据见 memory-workbuddy-clock.json、memory-workbuddy-desktop-clock.json 与桌面截图。此次补充 SK02 既有场景的后台执行证据，未新增独立页面视觉验收。
6.22.19 对照 server/drivers/openai-compat.ts、openrouter-free.ts 的 OpenRouter 检测。在隔离 Axum 进程中分别使用测试凭据和匿名配置，切换三个地址并调用 upkeep；仅带匹配凭据的 HTTPS 原点返回 memoryModel。详见 memory-openrouter-origin.json、memory-openrouter-origin-anonymous.json。src/connections.rs 的单测另覆盖显式 443、HTTP、相似域名及回环地址。桌面已编译，此项未做新截图；未使用真实 OpenRouter 账户。
6.22.20 对照 side-jobs.ts、openrouter-free.ts、MemoryModelSetting.tsx。src/ollama.rs 单测核对九组上游拒绝；src/memory_enabled.rs 的 explicit_memory_model_retains_auth_failure_until_selection_changes 经回环 HTTP 401 验证五条笔记原文保留、重开数据库后读取 authentication、切换模型后隐藏旧结果。GPUI 已接入失败提示并通过编译。协议模拟通过；真实 OpenRouter 账户及桌面截图待验。自动回退见 6.22.21。
6.22.20 桌面补验：向隔离工作区写入合成的鉴权失败结果，实际打开 Writer → 详情 → 记忆设置，确认维护模型 test/selected 以及 OpenRouter 拒绝 API Key 的提示同时可见。Windows 截图 memory-selected-authentication.png。此回放验证显示路径，401 协议和重开存储由上述自动化测试独立验证。
6.22.21 协议及桌面回放。对照 server/side-jobs.ts 的 writeMemory、drivers/openrouter-free.ts、MemoryModelSetting.tsx。回环回放验证 401 保留原文、404 model_not_found 后查询目录并调用不同的默认模型、重开数据库后 used 为回包中的 vendor/served。免费账户目录单测验证工具能力过滤、免费模型排序与独立默认值。GPUI 使用隔离库中合成的 fallback 记录显示选定与实际使用模型，见 memory-selected-fallback.png。实现 src/ollama.rs、memory_enabled.rs、service_models.rs、desktop/panel.rs。真实 OpenRouter 免费及付费账户仍待实测。
6.22.21 补充流内错误。依据 openai-chat-refusals.ts 的 ChatCompletionError，在 HTTP 成功响应中的错误帧仍区分限流、余额不足和普通请求错误；流内 404 不触发模型下架回退。streamed_refusal_reports_rate_limit_without_retrying_model 检查三类错误和保留给用户的原始错误文本。
UI01 当前差异复核：keyboard-detail-header-pair.png、PanelHero.tsx 与 src/desktop/panel.rs 对照，参考端名称和职务可原位编辑，当前原生详情使用独立的编辑资料入口。将键盘、失焦及输入法验收登记至 6.1.1，保持待验。
6.1.1 名称、职务原位编辑。对照 reference/src/components/bot-panel/PanelHero.tsx 的 useInlineEdit。在 Writer 的 GPUI 详情里，点击名称，Enter 提交，从返回的焦点按 Space 重开、Escape 取消，再按 Enter 重开；点击机器人记忆提交，左栏和聊天标题同步显示 ZXWriter。职务 Editor 改为 CopyEditor，清空提交后重开详情，空名称提交仍保留 Writer。SQLite 回读见 hero-name-replay.json、hero-title-replay.json；截图见 chat-replay-simple/hero-name-draft.png、hero-name-blurred.png、hero-title-cleared.png。实现 desktop/panel.rs、desktop.rs。中文输入法候选窗口与同夹具双端像素仍待实测。
6.1.1 双端名称草稿回放。固定版本 App 的回环 API 夹具与 GPUI 使用 Review、Writer、相同的 36 条 Writer 消息、cyan 配色、Daylight、1536×864 逻辑尺寸及 150% 缩放。两端依次打开 Writer 详情并输入 XWriter，末条均为 Writer line 036，原版 Esc 后焦点返回名称。并排图 chat-replay-simple/hero-name-matched.png；参考几何及焦点 hero-name-reference.json。将 GPUI 名称输入框改为标准高度。输入文字的水平对齐、字号及底色仍有差异。
6.1.1 跨机器人及完整资料编辑。Writer 草稿失焦切换 Review 后仅 Writer 更新，再在未提交时打开完整编辑器，确认旧草稿先存入库，表单显示新名称。修复同一窗口输入区收件人和主会话标题仍显示旧名称的问题。见 hero-switch-replay.json、chat-replay-simple/hero-switch-editor.png。
6.1.1 Windows 完成原位编辑回放。原生输入框使用实际字形宽度居中，长名称保留滚动编辑空间。Daylight 双端 2304×1296 回放中输入区底色均为 RGB(233,233,233)，XWriter 字形中心横向相差 2 个物理像素；系统字体栅格化产生细微笔画差异。见 hero-name-styled.json 与 chat-replay-simple/hero-name-styled.png。通过真实系统拼音键入 NIHAO：空格确认「你好」后 SQLite 仍为 Writer，下一次 Enter 保存；Escape 撤销候选后保持编辑，另一次组合中的 Enter 结束拼音，独立 Enter 才写回。修复 Windows 输入法先清除标记范围、再派发相同按键导致的提前退出。见 hero-ime-replay.json、chat-replay-simple/hero-ime-{pinyin,choice,cancel,enter}.png。此验收覆盖名称与职务编辑，整体详情页布局仍待验收。
6.1.2 对照 ChatMoreMenu.tsx 的 ShareMenu、exportItems 以及简中资源缺少模板标签时的英文回退。使用相同 Writer 的 36 条消息、Daylight、1536×864 逻辑尺寸及 150% 缩放，实测 GPUI 与固定版均依序显示 Share as template、复制对话、下载对话。原生按钮改为上箭头托盘图标，提示为共享。点击复制后逐条核验 36 条 Writer 消息均恰有一次且无 Review 正文。空私聊另行实拍，两项导出均禁用，模板入口保留。见 chat-replay-simple/share-menu-matched.png、share-menu-empty.png。GPUI 的菜单行高、弹出后提示消失时机以及顶栏按钮位置仍有差异。
6.1.3 对照 PanelShell.tsx、SettingsPage.tsx。原生详情顶栏按共享、设置、关闭排列。Windows 用同一 Writer、36 条消息、1536×864、150% Daylight 双端打开齿轮；见 chat-replay-simple/settings-gear-matched.png。GPUI 职务输入 Discard 后 Esc，数据库仍为空；输入 Editor 后 Enter 提交，Esc 返回详情；再编辑到 Editor II 点击返回并重新打开，输入框显示 SQLite 中的 Editor II。见 details-gear-job.json、chat-replay-simple/settings-job-reopened.png。设置页其余行及间距仍未达到原版，见 6.1.4。
6.1.4a 指示编辑。对照 SoulField.tsx、lib/soul.ts 与 SettingsPage.tsx。Windows 同条件双端打开 Writer 设置并输入相同正文，见 chat-replay-simple/settings-instructions-pair.png。隔离 GPUI 写入 8000 个甲（24000 字节），换成 8001 个乙后显示超限，SQLite 保留甲；恢复有效正文后自动保存，重开显示首句。另实测输入后立即关闭桌面，SQLite 保留 Flush on close。实现 desktop/panel.rs、desktop.rs；证据 settings-instructions.json、chat-replay-simple/settings-instructions-limit.png。外部文件冲突处理待 6.1.4b，整体设置页仍待验。
6.1.4b 服务复验。对照 reference/server/index.ts 的 soul 路由与 SoulField.tsx。实际启动 Rust 服务，外部连续编辑及资料修订冲突均返回 409；采用文件后数据库正文更新，保留已存版本后文件写回；24001 字节返回 400，删除文件后恢复，未知机器人返回 404。见 evidence/soul-service.json。桌面接线已编译，视觉与交互回放待验。
本次新增指示文件审阅场景后，共登记 166 个场景；按此前逐项确认的 124 项计算，下限为 74.7%。全项目盘点仍在进行。
Windows GPUI 实机复验：Writer 设置页自动展开，显示外部文件位置与 Reviewed external instructions；点击使用该文件后直接查询 SQLite 核对正文，外部再次修改并重开设置后点击保留已保存的版本，直接读取文件确认正文恢复。见 chat-replay-simple/soul-drift-native.png。该状态的固定版同条件截图尚待补齐。
6.1.4b 双端回放见 chat-replay-simple/soul-drift-pair.png（左为固定版 UI，通过夹具注入 drift/fileText，右为 GPUI 读取真实文件）。同一 Writer、36 条消息、Daylight、1536×864、150% 缩放。已将警告置于指示标签下、正文输入前，补齐警示底色、输入提示，收紧按钮以避免窄面板裁切。两种选择再次通过 GPUI 点击及 SQLite/文件读回。剩余视觉差异包括预览字体、按钮颜色及纵向间距；此对照仅涵盖审阅卡，参考侧通过点击编辑展开。
6.1.4b 自动展开回放。固定版 SettingsPage.tsx 根据 editingInstructions 或 soulDrift 展开，只有手动编辑才提供完成按钮。GPUI 现在在文件冲突解决后恢复摘要，预览使用等宽字体。Windows 真实点击采用文件与保留版本，验证 SQLite 和磁盘内容，并保存两条路径处理后的界面，见 chat-replay-simple/soul-resolved-{apply,discard}.png。整体设置页及审阅卡配色仍需对照。
6.1.4c 已核对设置组件与原版跨任务服务测试，登记独立审批范围验收；实现、视觉及真实回合均待验。当前 167 个登记场景，按已确认的 124 项计算通过率下限 74.3%；整项目盘点分母仍未确定。
6.1.4c 请求校验。固定版 server/routes/bot-patch.ts 有三项全任务参数校验；对 custom 还会先判断提供商能力及打包桌面私有通道，可能先返回 400 或 403。NexMind 已在写入前校验全任务参数，隔离服务对这三种 PATCH 返回对应错误，直接读 SQLite 核实机器人名称保持原值。见 evidence/approval-scope-errors.json 与 src/http_tasks.rs。有效模式切换、任务继承、桌面及引擎仍待验。
6.1.4c SQLite 与 Axum。对照 server/index.test.ts、server/routes/bot-patch.ts、packages/phone-protocol/src/approval-mode.ts。实际 PATCH 将已有三个任务设为 ask、单独改一项为 full，重启服务后新任务继承 ask；单改机器人默认后只有选中任务同步。夹具加入 restored_tasks 中的 custom，批量操作返回 403，五个任务逐项读回。见 evidence/approval-scopes.json、src/task_state.rs、src/task_wire.rs、src/http_tasks.rs。验证范围为设置存取；GPUI 与 CLI 实际执行权限仍待验。
6.1.4c Windows GPUI 设置回放。固定版 SettingsPage.tsx 的行动之前选项位于指示卡下方。相同 Writer、Daylight、2304×1296 物理像素回放见 chat-replay-simple/settings-approval-pair.png（左为固定版，右为 GPUI）。原版 DOM 读回 ask 未选、full 已选。原生端连续两次点击请求批准，再点完全访问，各次均读回该机器人和任务的 SQLite 模式；另一机器人未受影响。见 chat-replay-simple/settings-approval-ask.png。该行图标与字号仍有差异。此记录验证选择器与存储，真实 CLI 的权限行为仍待验。
6.1.4c Codex 请求批准模式。src/codex.rs 按私聊任务覆盖、恢复元数据、机器人设置的顺序读取 ask；频道使用发言机器人设置。对照 codex-approval-config.ts，在 thread/start 与 thread/resume 指定 workspace-write、on-request、user，在 turn/start 传回 CLI 实际确认的 sandbox 对象。tests/codex_protocol.rs 验证降为 readOnly 后继续遵守限制，单测另覆盖缺失、未知与意外扩大权限。tests/codex_live.rs 在无 Magpie 环境用本机已登录 CLI 获取 8 项模型，gpt-6.1-terra 两轮各 10 个流式片段，重开 SQLite 后恢复相同原生会话并复述完整随机码。首次回放的第二轮询问 word 导致仅回复前缀，改为明确要求完整代码后通过。此真实回放未触发命令审批；卡片响应及 full 执行仍待验。
6.1.4c Codex 单次拒绝协议。对照 reference/server/drivers/codex.ts 的 permissionResult。协议子进程向 Rust 发送六种服务端请求，验证现行命令及文件审批返回 decline、旧版返回 denied、额外权限返回空授权、MCP elicitation 返回 decline，并逐次核对原请求 ID。新增 SQLite 单次决定与 respond 接口；测试验证错会话、超时、重复点击和停止中回合均不能改写决定。当前请求记录由测试注入，CLI 等待与 GPUI 卡片端到端仍待联通。
6.1.4c Codex 单次命令审批接线。对照 reference/server/drivers/codex.ts 的 request.opened、15 分钟超时和 permissionResult。tests/codex_protocol.rs 使用真实子进程模拟两个具有不同 ID 的命令请求（首个提前于 turn/start 确认），Rust 绑定当前原生会话、回合和 SQLite job，分别从待审批列表拒绝及允许一次；模拟端实际收到对应 ID 的 decline 和 accept，继续完成原回合。GPUI 在当前聊天输入区上方读取同一列表，显示命令及随请求提供的目录、原因和附加权限；仅列出未超时且仍活跃的请求。桌面已编译；本轮未实拍 GPUI、未用真实 Codex 触发命令，故不勾选整项。
6.1.4c Windows GPUI 命令卡。隔离 SQLite 夹具持有 Writer 的回合锁，依次注入两个不同请求；外部写入后不点击即可出现卡片。实机点击拒绝、允许一次，分别读回 deny、allow，两项处理后卡片消失。见 chat-replay-simple/codex-command-pending.png、codex-command-resolved.png。未持有锁的对照回合被桌面恢复机制标记 interrupted，未显示可操作卡。另以已登录 Codex gpt-6.1-terra 在隔离 GPUI 私聊尝试 Write-Output NEXMIND_REPLAY，模型报告本回合没有 shell 工具，零条审批请求；该真实链路尚未通过。已定位 codex_rpc.rs 无条件关闭 shell 与 unified_exec、codex.rs 传空 environments；原版 shell-off.ts 按 guestConfined 或 linkLimited 关闭，后续需按消息来源贯通条件。
6.1.4c Windows 桌面会话切换及自然过期。注入持有实际回合锁的 Writer 待审批请求，12 秒后到期。GPUI 依次显示 Writer 命令卡、切到 Review 隐藏、返回 Writer 恢复、停留不操作后自动移除；SQLite decision 保持 NULL。四帧按行见 chat-replay-simple/codex-approval-switch-expire.png。界面读取选中会话的缓存，监听外部数据变化，并仅按最早到期时间安排一次刷新。协议正常期限仍为参考驱动的 15 分钟。此项为 GPUI 实测，未触发真实 shell。
6.1.4c 真实命令审批。Windows GPUI 两次从隔离 Writer 私聊直接发送，未配置 Magpie，使用已登录的本机 Codex gpt-6.1-terra。两次均收到不同真实 CLI request，卡片列出 Write-Output NEXMIND_REPLAY、cwd 和申请原因。实点拒绝，SQLite 为 deny，CLI 回合报告用户拒绝；实点允许一次，SQLite 为 allow，CLI 回传 NEXMIND_REPLAY。两次 job 都为 done。证据 evidence/codex-command-windows.json、chat-replay-simple/codex-real-command{,-denied,-allowed}.png。新增来源测试覆盖服务、桌面、服务三项交错排队后重开数据库，只有桌面锚点携带本机发送标记。已验范围为“请求批准”的本机桌面私聊，full 与访客/受限链接的双端实测仍待完成。
6.1.4c 受限 Codex 会话复验。对照 reference/server/drivers/codex.ts：受限 thread/start 与 turn/start 都显式提供空 environments，thread/resume 按参考省略该字段。协议子进程先处理桌面来源的一次拒绝和一次同意，再在同一原生线程恢复为非桌面来源；模拟 CLI 发出命令审批，Rust 回传 decline，SQLite 可操作列表为空，回合仍可停止。另以无 Magpie 的已登录 CLI 运行 tests/codex_live.rs，取得 8 项模型，以 gpt-6.1-terra 完成两轮，各 11 个内容片段，重开库后原生线程与完整随机码均一致。真实回合验证文本及恢复；访客/受限链接入口的实际投递仍待验。
6.1.4c 双窗口设置同步。Windows 上同时启动两个 GPUI 进程，共用隔离 SQLite，均打开 Writer 设置。第二窗选 ask，第一窗保持设置页打开并观察外部写入，再从第一窗选 full，第二窗直接改回 ask；三次读回机器人及任务值分别为 ask、full、ask。实现 desktop/order.rs、desktop/panel.rs。截图 chat-replay-simple/approval-settings-two-windows.png 分别取自接收外部修改的窗口。这一回放覆盖设置页观察与再次操作，不计入 CLI full 执行验收。
CARD01 并发决定补验。两个独立 SQLite 连接用同步屏障对同一活动请求分别提交 allow 和 deny，只有一次成功；重开工作区核对保存值属于获胜连接。另在 Windows 实际 GPUI 卡片上点击允许一次时，由夹具连接先提交拒绝，观察右上角「该审批请求已处理或已失效。」、卡片消失，并读回 deny。见 src/codex_approvals.rs 的 separate_connections_racing_to_decide_keep_the_winning_decision_after_reopen 和 chat-replay-simple/codex-approval-stale-click.png。该回放使用受控请求与并发写入，未覆盖问题卡。
CARD01 私聊提问并发提交。两条独立 SQLite 连接对同一个实际生成的问题卡并发回答 Q1 与 Q2。仅一个结果返回 queued=true，另一个为 unavailable；重开工作区后，卡片已保存的回答与唯一一条 bot_queue 正文相同，再提交相同回答未追加投递。桌面响应仅在新回答已入队时调度后续回合。见 src/questions.rs 的 concurrent_question_answers_enqueue_only_the_persisted_reply 与 src/desktop/questions.rs。此次覆盖持久化、并发与重试；双窗口 GPUI 问题卡点击仍待实测。
CARD01 Windows 双窗口私聊问题卡。两个独立 GPUI 进程同时打开同一个 Writer 私聊，对夹具生成的 Which quarter? 卡片并发点击 Q4。两边均显示「已回答 · Q4」与一条引用原问题的 Q4；SQLite 核对 question.state=answered、answer=Q4、排队数 0、关联原卡的已投递消息数 1。见 chat-replay-simple/question-dual-submit.png。此回放验证相同选项的重复点击；不同答案竞争另有独立连接回归测试。
CARD01 不同自定义回答与恢复。两个 Windows GPUI 进程对同一测试卡分别填写 Q1、Q2，并发点击发送。两次独立回放各有一方先写入；最终构建回放中 Q1 获胜，两个窗口都显示已回答 Q1，SQLite 中原卡仅对应一条答复、零条待投递记录。未获采纳的一窗提示「这个问题已有回答，本次回答未发送。」两进程关闭后启动第三个 GPUI 进程，同一卡仍显示 Q1。见 chat-replay-simple/question-conflicting-answers.png；上排为两份草稿，下排为未获采纳窗口和重启后的窗口。
CARD01 关闭已回答私聊问题后重开。Windows 复制先前双窗口回放数据库，点击「关闭问题卡」，SQLite 从 answered 变为 dismissed，保留 Q1 与唯一引用原卡的答复。关闭桌面、再次启动并选择 Writer，仍显示 Q1，关闭按钮消失。证据 chat-replay-simple/question-dismissed-reopened.png。对照 reference/src/components/QuestionCard.tsx 的 SettledQuestion，有正文的已关闭问题保留回答摘要。GPUI 单问题摘要现将连续空白压成一个空格，仅改变显示，原文仍保留。多问题摘要与细节展开待验。
CARD01 单问题已答摘要。对照 QuestionCard.tsx 的 settledQuestionLine 和 phone-protocol/src/ask-question.ts 的协议前言、问答块与 JSON 对。聊天与收件箱共用 Rust 摘要逻辑。测试按题选出对应答案，验证跨行文本内的 Q: 作为正文、普通自由输入保持可读。Windows 载入含结构化答复的隔离 SQLite 夹具，卡片摘要显示 Q1 Q: literal text，读回仍保留完整 JSON 与协议前言。见 chat-replay-simple/question-structured-summary.png。多题作答、详情展开与真实提供商结构化提问仍待验。
CARD01 自定义回答长度。对照 QuestionCard.tsx、AskCard.tsx 与 phone-protocol 的 MAX_CUSTOM_ANSWER。Windows GPUI 粘贴 1996 个 ASCII 字符、一个补充平面 emoji 和甲乙，随后键入 X 并点击发送。SQLite 保留完整的 2000 个 UTF-16 单元，未写入 X。实现 src/desktop/questions.rs，证据 evidence/chat-replay-simple/question-custom-answer-limit.png。一次粘贴超限内容时当前验证器整次拒绝，原版 textarea 可截断；大量 emoji 的桌面回放尚未确认。
CARD01 超限粘贴差异复验。原版 AskReply 使用 textarea maxLength。Windows GPUI 拦截输入框 Paste，按当前选区替换后剩余的 UTF-16 单元数截取完整字符。2304×1296、144 DPI 的隔离工作区一次粘贴 2002 单元（1996 个 A、一个 emoji、甲乙超限），追加 X 后点击发送；SQLite 实际回答逐字等于前 2000 单元，尾部为 emoji 与甲乙。见 src/desktop/questions.rs、evidence/chat-replay-simple/question-paste-limit.png。该回放覆盖空选区粘贴；多行输入、选区替换及大量 emoji 仍待桌面复验。
CARD01 Windows 多行输入及选区替换。对照 AskCard.tsx 的 AskReply，原生回答框现支持 Shift+Enter 换行、Enter 发送；GPUI 夹具中先输入 first line，换行输入 second line，提交前 SQLite 仍无回答，Enter 后读回完整两行。另一回放中以键盘选中 2000 单元草稿中间的 abcd，粘贴 emoji、甲乙超限，追加 X 并按 Enter。SQLite 保留 1994 个 A、完整 emoji、甲乙与原后缀 YZ，正好 2000 单元。证据 evidence/chat-replay-simple/question-multiline-entry.png、question-paste-selection.png。桌面仍采用弹窗，原版卡内编辑布局及输入法组合态尚待验收。
CARD01 单题自由回答改为卡内编辑。对照 QuestionCard.tsx 的 AskChoices、AskReply 顺序与 AskCard.tsx 的焦点返回。Windows 2304×1296、144 DPI 上直接在 Writer 的 Q4 选项下方输入两行，提交前 SQLite answer 为空，Enter 后读回含换行的原文；随即直接键入 focusprobe，文字出现在主聊天输入框。实现 src/desktop/questions.rs 与 src/desktop.rs，证据 evidence/chat-replay-simple/question-inline-before.png、question-inline-focus.png。该夹具的下游 Ollama 请求失败，验证范围到本地发送、持久化与焦点。截图显示靠近列表底部时增长后的输入框下缘被裁切，多题和输入法组合仍待验。
CARD01 聊天列表末条问题卡增高。当前位于所选聊天底部时，编辑末条问题卡保持底部可见。Windows 2304×1296、144 DPI 重放两行和五行输入：五行文本、输入框下沿及发送按钮完整可见，点击卡内发送后读回 SQLite 的五行原文（41 个 UTF-16 单元）。见 src/desktop/questions.rs、evidence/chat-replay-simple/question-inline-five-lines.png，对照上一轮 question-inline-before.png 的裁切。非底部阅读位置与窄窗仍待单独回放。
CARD01 已答单题摘要分类。对照 QuestionCard.tsx SettledQuestion 与 AskCard.tsx settledAnswer，按摘要是否等于已有选项呈现「你选择了：」或「你回答了：」。Windows 两份独立夹具分别点击 Q4 与键入两行自由文本；SQLite 核对 Q4 和含换行原文，聊天分别显示选择与回答摘要。证据 evidence/chat-replay-simple/question-settled-choice.png、question-settled-freeform.png。原版仅对多题且有完整回答时提供展开，当前 Rust 问题表仍只表达单题及一个建议选项，多题展开待实现。
CARD01 多题协议对照。Node 24 直接运行固定参考 packages/phone-protocol/src/ask-question.ts：Where? 选择 one 和 two、When? 输入含空行及字面 Q: 的回答、Who? 留空，参考输出 JSON 对列表并跳过空题。Rust src/questions.rs 对相同输入逐题解码并覆盖重排、重复题干、未匹配问题和普通文本块；单题桌面摘要已共用解码逻辑。cargo test --lib questions::tests 六项通过。协议级证据，尚未验收提供商创建多题、数据库保存题目及 GPUI 多题提交。
CARD01 提供商结构化题目解析。核对 reference/server/drivers/openai-chat.ts、claude.ts 与 packages/phone-protocol/src/ask-question.ts 的实际调用，运行参考 parseAskQuestions 及 Rust parse_ask_questions，输入含空行、重复选项、字符串和对象选项、多选标志、禁用自由回答和超量题目。双方返回相同的六个有效题目，首题保留两个去重选项与说明，无选项题可自由回答。Rust 文本上限按 UTF-16 计数，若边界落在 emoji 中间，则在该字符前截断以保持有效 Unicode。实现 src/questions.rs；问题模块七项测试通过。当前仅验收解析，提供商投递与多题桌面仍未勾选。
CARD01 结构化提问持久化。对照 reference/server/request-card.ts 与 phone-protocol 的 questionChoices，私聊工具卡在同一 SQLite 事务写入助手消息和规范化 questionRequest；相同请求重试返回原消息。dm_questions、room_questions 兼容旧表增加可空字段。回归测试先创建带选项限制的双题卡并重试、复制任务、关闭数据库，再从历史和收件箱读回原始题序、选项及限制，副本保留结构且不可作答。见 src/questions.rs 的 tool_question_round_trips_inbox_history_and_fork、src/history.rs、src/inbox.rs。这一项是工作区存储与读取实测；真实提供商投递及 GPUI 多题交互待验。
CARD01 已答多题的摘要和展开。对照 QuestionCard.tsx SettledQuestion、settledQuestionLine，在 Windows 2304×1296、144 DPI 打开含已答双题的隔离 SQLite。摘要按题序显示 Quarter: Q1 与 问题 2: Monday；点击详情后滚动可见完整两组 Q/A、保留空行，点击隐藏详情恢复摘要。SQLite 再读仍为 answered 且完整回答含原协议前言。见 src/desktop/questions.rs 和 evidence/chat-replay-simple/question-multi-settled-open.png、question-multi-settled-again.png。此次验证已答夹具，待答逐题导航和真实提供商投递仍待验。
CARD01 长结构化答复。以六道题各填写 2000 个 UTF-16 单元（含换行）为输入，固定版 phone-protocol 的 formatQuestionAnswers 输出 12172 单元，capAnswerEcho 完整保留。NexMind 过去会在 8000 单元拒收整个卡片。现在工作区按保存的题干匹配长答复并检查长度、题目完整性和协议格式。SQLite 回归验证追加垃圾字符被拒，完整答复提交后重开库，原卡及待派发队列正文逐字一致。见 src/questions.rs 的 long_tool_reply_queues_every_answer_and_rejects_extra_blocks。证据覆盖工作区提交与入队，未覆盖 GPUI 六题填写和提供商实际消费。
CARD01 结构化单选。对照 QuestionCard.tsx answersInOneTap 与 AskCard.tsx AskChoices 的纵向选项和行内说明。Windows GPUI 从隔离 SQLite 加载含 Q1、Q4 的单题且 custom=false；屏幕显示两行可选项及 Fourth quarter 说明，隐藏自由回答框，点击 Q4 一次后 SQLite 原卡保存完整协议前言及 Q: Which quarter?、A: Q4。实现 src/desktop/questions.rs，证据 evidence/chat-replay-simple/tool-single-ready.png、tool-single-result.png。桌面实测使用已生成卡片；提供商创建、多题导航与方向键选项焦点仍待验。
CARD01 键盘选项焦点。对照 AskCard.tsx moveChoiceFocus，Windows 中文界面从主输入框用 Shift+Tab 进入已保存的 Q1/Q4 单选卡，在末项按 Down 回到首项，End 到末项，再依次 Home、Left、Right、Up。截图可见焦点边框分别位于首末选项，导航后 SQLite answer 仍为空；Enter 后读回协议答复 Q4。实现 src/desktop/questions.rs，证据 evidence/chat-replay-simple/choice-focus-first.png 与 choice-focus-last.png。此次覆盖从左至右的双选项界面。
CARD01 待答多题桌面提交。对照 QuestionCard.tsx 的 choose、answered、complete 与 send，Windows 2304×1296 载入已保存的双题卡：首题选择 Q4 后自动进入未答第二题；点击禁用的提交按钮后 SQLite 回答仍为空。第二题依次选 Monday、Friday，往返 Quarter/Days 标签后提交。SQLite 保存恰好一份包含两个 Q/A 块的协议回答，选项顺序为 Monday, Friday。实现 src/desktop/questions.rs 的 QuestionSet，截图 evidence/chat-replay-simple/question-set-second.png、question-set-complete.png、question-set-result.png。本次实测为私聊已有卡；组合自由文本、收件箱与提供商真实回传待验。
CARD01 混合作答。对照 QuestionCard.tsx typed 与 answersOf，当前题允许自由回答时 GPUI 提供输入框旁的发送按钮；提交时读取各题草稿并编码。Windows 私聊双题卡首题选 Q4，第二题选 Monday 并填写 after lunch，切回首题再返回后点击输入框旁发送。SQLite 在点击前仍未作答，点击后完整协议正文含 Q4 和 Monday, after lunch。证据 evidence/chat-replay-simple/question-mixed-ready.png、question-mixed-submitted.png。本次为已保存卡片的桌面实测；收件箱及真实提供商回传待验。
CARD01 收件箱侧栏。对照 reference/src/components/inbox/InboxAnswer.tsx 与 InboxQuestionAnswer.tsx，多题复用问题卡；单题先勾选再确认。Windows 当前聊天为 Review 时从收件箱处理 Writer 双题，提交后 inbox_asks 中原条目消失，Writer 原消息仅关联一条完整答复（Q4 和 Monday, Friday）。修正结构化单选误用聊天的一键提交；再实测点 Q1 两次取消、点无效确认、重选 Q1 后改 Q4，SQLite 在确认前始终为空，确认后写入 Q4。证据 evidence/chat-replay-simple/inbox-single-picked.png、inbox-set-ready.png、inbox-set-after.png。单题推荐标志、数字快捷键及真实提供商回传仍待验。
CARD01 收件箱推荐选项。对照 inbox-answer.ts recommendedOf 与 InboxQuestionAnswer.tsx，原始标签末尾括号或方括号内的 Recommended 在中文收件箱单题卡单独显示为推荐。Windows 实测 Q4 [Recommended] 显示 Q4、推荐及 Fourth quarter 说明，点击确认后 SQLite 的协议答案仍为 Q4 [Recommended]。见 src/desktop/questions.rs 与 evidence/chat-replay-simple/inbox-recommended-choice.png。
CARD01 单题数字快捷键。对照 InboxQuestionAnswer.tsx 的前九项编号和 editable 排除条件。Windows 在收件箱选中 Q1 后按 2，选项变为 Q4；点击备注输入框按 1，提交前 SQLite 仍待答，点击发送后实际协议答案为 Q4 [Recommended], 1。见 src/desktop/questions.rs、evidence/chat-replay-simple/inbox-numeric-choice-note.png。目前监听当前获得焦点的卡片；原版的文档级监听范围尚未对齐。
CARD01 收件箱旧格式单题。对照 InboxQuestionAnswer.tsx 的 questionResponse：没有 questionRequest 的旧卡，选择建议后允许补充备注，以空行连接选项和原文。Windows 隔离库使用仅有 suggestion=Q4 的卡，选 Q4、输入 after lunch，提交前数据库仍待答，确认后读回 answered 与 Q4、空行、after lunch。见 src/desktop/questions.rs、evidence/chat-replay-simple/inbox-legacy-choice-note.png。
CARD01 收件箱关闭待答单题。核对 InboxQuestionAnswer.tsx 的关闭按钮与 server/card-dismissal.ts：持久问题只有已回答且未关闭时可关闭，待答状态返回冲突。Windows 点击未答 Writer 卡的 × 后看到发送失败提示，SQLite 仍为 open、答案为空、收件箱仍有一条且队列为零；随后仅选择 Q4 并点击备注旁发送，原卡成功变为 answered/Q4。已统一备注和选项的发送按钮、备注占位文字。见 src/desktop/questions.rs、evidence/chat-replay-simple/inbox-pending-close.png。提示现为窗口通知，原版卡内显示。
CARD01 收件箱关闭失败提示位置复验。对照 InboxQuestionAnswer.tsx 与 AskCard.tsx AskError，错误现在随当前问题卡显示在备注输入框下方。Windows GPUI 点击未答卡的 × 后截图见 evidence/chat-replay-simple/inbox-close-inline-error.png；SQLite 仍为 open、收件箱一条、队列为空，接着选择 Q4 并点击发送，原卡变为 answered/Q4。旧版通知截图保留作修复前对照。
CARD01 HTTP 提供商真实往返。对照 reference/server/drivers/openai-chat.ts 的 ask_user 调用先创建提问、等待人答、以 tool result 回传。Rust Chat Completions / Responses 共用工具分派。运行中写入卡片并绑定 run/call，同一调用幂等；活跃回合的人答写入原会话，直接交给工具，不追加第二个模型回合。隔离 Axum 服务从已登录网关列表选 workbuddy/hy4flash-free，实际模型创建 What code? 卡后才生成随机码。通过 /api/threads/bot-1/respond 发送，模型在同一 job 回显正确随机码，queued=false。见 evidence/http-ask-live.json，src/tool_calls.rs 协议回归亦逐字验证 role/tool_call_id/content 与历史顺序。本次真实回答入口为 Axum，完整桌面到模型及独立 Responses 端点仍待实测。
CARD01 独立 Responses 端点真实回放。指定 /v1/responses 与 workbuddy/hy4flash-free，两次独立运行中模型实际发起 ask_user；提问后才生成随机码。第一轮通过 Axum respond 提交，第二轮由服务发起回合、GPUI 打开同一工作区，在 Garden 的 What code? 卡片内输入新码并按 Enter；模型在同一 job 原样回显，数据库仅一个回合，待派发队列为空。证据 evidence/responses-ask-live.json、evidence/responses-desktop-ask-live.json 和 evidence/chat-replay-simple/responses-real-question-{draft,result}.png。实际覆盖单题自由回答；多题仍只有夹具回放。
CARD01 真实双题卡从模型到 GPUI 再回模型。独立 /v1/responses、workbuddy/hy4flash-free 实际以同一 ask_user 提出 Which color?（Amber、Teal）及 What code?（自由输入）。Windows 原生桌面选 Teal 后自动转第二题，输入提问之后才生成的随机码，按 Enter。SQLite 保存两个有序 Q/A 块，模型在原回合返回 Teal 及完整随机码，job_runs 一条且队列为空。见 evidence/responses-desktop-multi-live.json 和 evidence/chat-replay-simple/responses-multi-{ready,draft,result}.png。
CARD01 聊天输入框回答活跃工具卡。对照原版 question-card-typed-line 场景，修复桌面普通答复排队等待、工具同时等待该答复的问题。工具仅领取与本请求关联且仍在活动分支的桌面答复，事务内写入引用、保存答案并移除该队列行。Windows 实测 workbuddy/hy4flash-free 通过独立 Responses 端点提问，待卡片出现后在主输入框输入随机码按 Enter，原回合回显完整随机码，运行数一条、队列为空。见 evidence/responses-composer-ask-live.json、evidence/chat-replay-simple/real-question-composer-{draft,result}.png，src/questions.rs 与 src/tool_calls.rs。
CARD01 普通私聊 API 回答与重试。对照 question-card-typed-line，在隔离工作区由真实 Responses 模型提问，提交随机码后原回合正确回显。相同 sendId 重试取回 dm-3，引用 dm-2，仅一条引用答案、一个 job，队列为空。对应 src/questions.rs、src/direct_sends.rs，见 evidence/responses-api-composer-retry.json。此项补充现有场景的功能证据。
UI01 设置页 SOUL.md 外部修改，Windows 明色原生回放。对照 reference/src/components/SoulField.tsx 调整说明文字间距、颜色、按钮圆角与高度，并恢复使用文件按钮的蓝底白字。相同 2304×1296 客户区双端截图见 evidence/chat-replay-simple/soul-drift-spacing-pair.png。先点击使用文件并读回 SQLite，再制造第二次修改、点击保留已保存版本并读回文件。功能和交互通过；视觉仍有路径折行、设置标题及卡片顶边位置差异，6.1.4b 继续保留。
UI01 机器人设置返回入口与标题。对照 bot-panel/rows.tsx 的 PageHeader，为返回按钮采用原生 ChevronLeft、紧凑高度和圆角，标题设置 18px 半粗体、横向内缩和独立上间距。Windows 144 DPI 桌面重放两次文件冲突解决并读回 SQLite/文件。见 evidence/chat-replay-simple/settings-header-pair.png。磁盘路径折行和预览区垂直位置仍有差异；保留 6.1.4b 待验。
UI01 指示编辑框高度。对照 SoulField.tsx 的 min-h-[140px] resize-y，GPUI 多行输入框初始高度 140 逻辑像素，可拖动右下角垂直调节，缩小时保留原版最小高度。Windows 144 DPI 实际拖动后，输入区底边从物理 y=866 移到 966；随后点击采用文件、再次修改后点击保留版本，SQLite 与文件读回通过。见 evidence/chat-replay-simple/soul-editor-before-resize.png、soul-editor-resized.png 和 src/desktop/panel.rs。路径折行仍有差异。
设置页回复风格。对照 SettingsPage.tsx、ReplyStyleField.tsx 和服务器 replyStylePrompt，src/desktop/panel.rs 实现按机器人选择，src/bot.rs、ollama.rs、room.rs 提供 SQLite 读写和私聊/频道提示构造。Windows 144 DPI 实测 Writer 选择对话式、重开设置、恢复默认，每次读回数据库；证据 evidence/chat-replay-simple/reply-style-selected.png。conversational_setting_scopes_prompt_and_survives_restart 复验重启、其他机器人隔离、恢复默认后提示与初始值相同。尚待验证实际引擎收到的提示、快速路由与气泡分段；本场景未计通过。
回复风格 API 与真实模型。对照 parseBotProfilePatch replyStyle 用例，src/http_tasks.rs、bot.rs、task_wire.rs 支持创建及资料 PATCH，在同一事务保存选择并回传 replyStyle。隔离服务创建 Writer 为 conversational，重启后仅改职务，非法值及 null 与改名一起提交均返回 400，名称未变。透明回环转发到已授权网关，workbuddy/hy4flash-free 两轮均返回 ready；第一轮实际请求包含对话式提示，切回 default 后第二轮提示消失。见 evidence/reply-style-wire.json。分段气泡与简单请求路由仍待验收。
6.1.4e 对话式回复的已保存正文。对照 reference/packages/phone-protocol/src/reply-style.ts 和 ConversationalReply.tsx，在 src/desktop.rs 的私聊消息行内显示分段，保留原消息 ID。src/markdown_view.rs 回归覆盖松散列表、表格、完整与未闭合围栏。Windows 实际打开 SQLite 样例，一条机器人回复显示为四个气泡，列表两项可读，代码块保留空行及复制入口。见 evidence/chat-replay-simple/reply-segments.png。当前截图为已保存消息的 GPUI 单端回放；实时流式、动画及双端几何仍待验。
6.1.4e Windows GPUI 流式分段。对照 state/live-reply.ts、ChatView.tsx 与 ConversationalReply.tsx，将正在生成的对话式段落放回历史列表尾行下方。协议夹具在第一段及第二段开头送达后暂停，桌面截图可见两个气泡；释放终帧后第二段补全，SQLite 核验整段正文只存一条。见 src/desktop.rs、evidence/chat-replay-simple/reply-stream-partial.png 及 reply-stream-finished.png。本轮为受控 SSE 协议及真实桌面，动画、长输出滚动和快速模型路由仍需实测。
快速模型路由：src/turn_route.rs 对照 turn-route.ts 和 turn-route.test.ts。两个 Rust 单元测试覆盖输入分类、工具操作后致谢、多语言继续指令、附件、UTF-16 长度、任务覆盖、同供应方目录顺序、拒绝集合和上下文上限。仅在策略层验证，尚无本项实际引擎和界面证据。
快速模型拒绝与标记，对照 quick-model-fallback.ts 和 QuickModelNote。src/turn_route.rs 以 SQLite 事务核对回合仍活跃且未停止、拒绝错误明确指向选中模型后，按实例记录拒绝并清除消息标记。quick_refusal_is_scoped_and_claimed_once 经真实建库、队列领取及重开库验证无关 400、停止、重复领取、实例隔离与 API 读回。src/history.rs、pages.rs、desktop.rs 共用消息上的模型标签；Windows 用夹具记录实测用户气泡下方显示“用 Fixture Mini 快速回复”，见 evidence/chat-replay-simple/quick-model-note.png。自动引擎选择及二次发送仍待接通，不计为真实拒绝重试验收。
6.1.4j 实际 HTTP 分派，src/ollama.rs 与 src/turn_route.rs。隔离 Axum 服务对接本机透明转发，目录取自真实 workbuddy 列表并限定两个模型。第一轮实际使用 glm-5.3-flash；第二轮代理注入指名该模型的 404，原 job 改用配置模型 hy4flash-free 成功；重启第三轮直接使用配置模型。三轮均返回 Ready.，数据库保留一个成功的快速模型标记、一个实例级拒绝记录。原始模型 ID 与请求顺序见 evidence/http-quick-model-replay.json。目录缓存 30 秒。尚需接通实际上下文计数、本地 CLI、努力等级及重试时停止的桌面回放。
6.1.4k 快速模型上下文门槛，参考 server/turn-route.ts 和 openai-compat 的 token-usage 更新。在 src/ollama.rs、responses.rs、turn_route.rs 读取每次完成的引擎请求的输入与输出 token 数，并按私聊/任务写入 SQLite。分别对真实 Chat Completions 与 Responses 运行三个回合。测试代理把候选目录窗口设为 100，保留真实服务回传的用量；首轮 quick 模型作答并超过 60，重启后连续两轮均直接使用配置模型。见 evidence/chat-quick-context-replay.json、evidence/http-quick-context-replay.json。当前覆盖 HTTP；独立 CLI 用量仍待验收。
6.1.4l 快速模型回退期间点击停止。对照 quick-model-fallback.ts 的 interrupted/stopped 分支，Windows 144 DPI、隔离 SQLite、实际 GPUI 点击停止，Chat Completions 受控引擎监听连接断开。等待快速模型响应时点击停止，只收到 fixture-mini 请求，未记拒绝。第二次回放注入指名 fixture-mini 的 404，配置模型 fixture-chat 发出首段后点击停止，实际关闭配置模型连接，只产生一个 stopped 回合且快速模型标记已移除，桌面保留已收到的正文并显示停止和重试入口。见 evidence/quick-before-refusal-stop.json、quick-fallback-stop.json 及 evidence/chat-replay-simple/quick-fallback-{active,stopped}.png。实际模型成功回退另见 http-quick-model-replay.json。
6.1.4m Codex 到 HTTP 的同私聊上下文门槛。src/codex.rs 读取本机 app-server 的 thread/tokenUsage/updated；src/turn_route.rs 在选模时读取当前活动分支上已完成回合的用量。HTTP 用量也写入同一回合表。隔离配置不设 HTTP 端点，已登录 Codex 经 Axum 配置并真实回复 CODEX417；重启后通过正常设置接口切换到 workbuddy/hy4flash-free。测试目录将快速候选窗口设为 100，保留 Codex 原始用量；第二次私聊只请求配置模型。见 evidence/codex-http-context.json。本次覆盖跨引擎用量传递，Codex 自身的快速模型选择仍待验。
6.1.4n Codex 对话式短消息的临时推理等级。按 reference/server/turn-route.ts 的 low→none 优先级与 drivers/codex.ts 小模型启用条件，在当前 app-server 连接读取模型目录，保留配置模型时只为合格简单回合降低显式 effort。Windows 无 HTTP 端点的隔离服务使用已登录 codex；只记录 turn/start.effort 的本地转发器实测同一机器人两次调用分别为 low、high，SQLite 中配置仍为 high。见 src/codex.rs、src/codex_rpc.rs 与 evidence/codex-conversational-effort.json。独立账号可用快速模型时的 Codex 换模/回退仍待验。
6.1.4o Codex 回合换模，对照 server/turn-route.ts 和 quick-model-fallback.ts。src/codex.rs 在 turn/start 覆盖模型，快速候选采用自身默认 effort；指名候选的拒绝领取一次回退，同会话改用原参数。tests/codex_protocol.rs 实际启动协议子进程，三个个人私聊回合捕获 example-mini / example-mini→example / example，重开工作区后拒绝记录仍生效。检验接口中首条用户消息带 Example Mini 标签、回退及后续消息无标签。本机真实 Codex 验证保留配置模型时 low/high 两轮仍通过，见 evidence/codex-conversational-effort.json。成功换模和拒绝来自协议夹具，另需符合条件的真实账号验收。
6.1.4p 对照 server/turn-route.ts、quick-model-fallback.ts，src/claude_turn.rs 保留配置模型并为个人简单回合临时选择目录候选，拒绝后在同一 NexMind job 继续使用配置模型。Windows 真实 Claude CLI 和本地 Anthropic Messages 协议夹具实测：第一回合 Haiku 5.5；第二回合该模型收到具名 404（CLI 自身两次请求），随后 Sonnet 5 一次成功；重启后第三回合选择未拒绝的 Haiku 4.5。三个 job 都完成，保留两个成功选模标记。证据 evidence/claude-quick-model.json。该测试未使用真实 Anthropic 账户推理。

6.1.4q 对照 server/turn-route.ts 的个人回合筛选。src/branches.rs 将桌面编辑来源与回合同事务持久化，src/turn_route.rs 据此重新筛选。edited_turn_claims_once_and_rejects_a_stale_dialog 已验证标记关联新消息、未获得桌面草稿权限及重复提交保护。实际引擎参数和切回分支后的桌面显示待测。

6.1.4q HTTP 实机补验。隔离 SQLite 工作区通过 Axum 提交短消息和两次分支编辑，转发至真实 WorkBuddy Responses 接口，依次使用 glm-5.3-flash、hy4flash-free、glm-5.3-flash。三次提交后的快速标记数分别为 1、1、2，原消息标记保留；分别重复两次编辑请求后仍仅有三个 job。见 evidence/edit-quick-wire.json。GPUI 切换版本后的可见标记仍待桌面复验。

6.1.4q Windows GPUI 版本切换。重开真实 HTTP 回放数据库的隔离副本，在 2304×1296、144 DPI 的聊天窗口连续点击上一版本。3/3 与 1/3 显示 workbuddy/glm-5.3-flash 快速回复标记，2/3 无标记；正文与回复同步切换。SQLite 活动消息起点依次恢复为 3 和 1。原尺寸截图 evidence/chat-replay-simple/edited-branch-{live,middle,original}.png。桌面编辑提交至真实引擎仍待联测。

6.1.4q 桌面编辑提交已复验。右键选中用户消息、编辑并重新发送，GPUI 显示版本 4/4。SQLite 登记一条桌面编辑，消息 7 的模型标签与本回合两次成功 Responses 请求一致，job 状态 completed。证据 evidence/desktop-edit-quick-wire.json 及 evidence/chat-replay-simple/edit-quick-{dialog,sent}.png。

6.1.4b 对照 SoulField.tsx，将指示标签与冲突卡间距调为 6px，冲突说明使用 18px 行高。Windows 2304×1296、144 DPI 双端截图 evidence/chat-replay-simple/soul-review-line-height.png。两个解决入口均重新点击并核验 SQLite 或 SOUL.md。840px 缩略图中蓝按钮顶部从 y=212 移到 206，原版为 193；路径折行仍有差异，本项保持待验。

6.1.4b 对照 SoulField.tsx 的超限 ring 和字节提示，GPUI 输入框采用危险色边框、11px 中等字重提示，编辑器与存储共用 soul::LIMIT。Windows 实贴 8000 个三字节字符后 SQLite 保存 24000 字节，再贴 8001 个时仍保留上次合法值；修正后恢复保存。另行实测关闭设置立即落盘。见 evidence/chat-replay-simple/settings-instructions-invalid.png 及 evidence/settings-instructions.json。

6.1.4b Windows 明色外部文件冲突卡。对照 SoulField.tsx，为只读路径说明按字素换行，按钮文案使用 12px。相同 2304×1296、144 DPI、同长隔离路径，原版与原生预览前的说明行数相同。蓝色按钮色块边界分别为 (1891,530)–(2017,573)、(1890,536)–(2018,580)，剩余 6 个物理像素纵向偏差（4 个逻辑像素）。回放两种冲突解决并核对文件及 SQLite；服务拒绝过期修订返回 409。并排截图 evidence/chat-replay-simple/soul-file-path-wrap.png。截图中的隔离目录名不同；本验收限于冲突卡。

6.16 Windows 记忆页向收件箱导航。Writer 已有主会话笔记，输入后立即点击侧栏收件箱；351ms 时独立 SQLite 连接已读到 thread=2 的修改，早于 700ms 自动保存延迟，其余会话笔记逐条相同。见 evidence/memory-inbox-flush.json 与 evidence/chat-replay-simple/memory-inbox-flush.png。src/desktop/memory.rs 的离页保存同时接入详情关闭、任务与例程、团队地图；本轮桌面实测入口为收件箱。

6.16 Writer 记忆页连续输入后立即关闭详情、进入任务与例程、进入团队地图，分别使用独立工作区与进程。三个回放在 350–351ms 查询到 thread=2 的新笔记，其他笔记均逐条相同；截图确认到达聊天、自动化和地图。见 evidence/memory-flush-{close,routines,map}.json 与 evidence/chat-replay-simple/ 同名截图。打开详情、频道动态和从例程卡进入详情也已接入离页保存，待分别复验。

6.16 私有笔记离页。Writer 已有主会话笔记输入后，从其侧栏菜单打开编辑资料，或直接点击 Notes review 频道，分别在 431ms、350ms 由独立连接读到 thread=2 的新值。其他会话笔记及共享 MEMORY.md 字节均保持原值。截图确认资料名输入框获焦与频道动态出现，见 evidence/memory-flush-{profile,room}.json 和 evidence/chat-replay-simple/ 同名截图。修正资料入口，仅在选中目标且成功打开详情后进入编辑。保存失败阻止导航的桌面路径仍待实测。

6.16 私有笔记保存失败时打开资料。在隔离工作区对 Writer 的笔记插入受控 SQLite 写入错误，实际点击侧栏编辑资料，GPUI 留在记忆页显示原草稿和错误，SQLite 保留旧值。解除故障后再次点击，进入资料编辑页，草稿仅写入一次，另一会话与共享文件相同。见 evidence/memory-navigation-write-recovery.json 和 evidence/chat-replay-simple/memory-navigation-write-{failed,recovered}.png。

6.16 两个编辑区独立保存。私有笔记 SQLite 写入持续失败期间，实际在共享编辑区输入并自动保存；核对 MEMORY.md 只新增输入字节，SQLite 私有值仍为旧版。GPUI 在私有编辑区显示错误，同时在共享区显示已保存；解除故障后原草稿成功重试，其他会话及已更新的共享文件均保持原值。见 evidence/memory-independent-save.json、evidence/chat-replay-simple/memory-independent-file-save.png。src/desktop/memory.rs 分别保存两个编辑器，任一失败继续留页。

6.16 Windows 共享文件换版。编辑所有会话笔记后于自动保存前从独立文件句柄写入新版本；编辑器重新加载该版本，继续输入后，文件只包含新版本与后续输入，所属私聊笔记保持原值。src/desktop/memory.rs 对照 bot-panel/MemoryText.tsx 将 12px 标签和保存状态并列。见 evidence/memory-shared-after-conflict.json、evidence/chat-replay-simple/memory-shared-{reloaded,after-conflict}.png。简单记忆页仍混有高级文件管理控件，待按原版入口拆分。

6.16 对照 bot-panel/pages.tsx 的 MemoryPage 与 BotSettingsDialog.tsx 的 MemorySection，详情的机器人记忆页保留适用的自动保存笔记；容量、主题/日志、系统文件夹和操作历史从记忆设置中的管理记忆文件进入。简洁页跳过历史查询和文件管理控件构建。Windows 实测简洁页共享文件冲突恢复并继续保存，从设置进入文件管理页并核对控件。见 evidence/chat-replay-simple/memory-simple-after-conflict.png、memory-management-entry.png、memory-file-management.png。高级管理采用原生独立面板，设置对话框多一次点击。

6.16 对照 BotSettingsDialog.tsx 的 MemorySection，高级共享文件编辑与管理直接呈现在记忆设置内，移除上次记录的额外点击。Windows 实测设置中编辑 MEMORY.md 后立即关闭，验证仅插入输入字节。使用独立 Win32 只读共享句柄阻止写入，再次关闭设置后原编辑器在侧栏保留草稿，显示 OS error 5；文件旧内容逐字节相同，释放句柄后重试成功且仅写入一次。证据 evidence/chat-replay-simple/memory-settings-inline.png 和 memory-settings-inline-write-failure.png。

6.16 高级记忆设置打开时关闭应用主窗口。对话框编辑器参与 GPUI 窗口关闭前保存检查。Windows 两次独立进程实测，在输入后 80ms 核对文件仍是旧值并关闭窗口；正常路径退出码 0，读取文件只新增一次输入。以 Win32 共享句柄阻止写入时，窗口保留设置和草稿并显示访问被拒绝；释放后再次关闭成功，文件同样只新增一次输入。见 evidence/memory-settings-exit.json、evidence/chat-replay-simple/memory-settings-window-write-failure.png。

6.16 对照 MemoryPage.dom.test.ts 的禁用状态。初次打开已停用的机器人时跳过记忆文件概览、编辑内容和历史查询。隔离工作区将 MEMORY.md 临时替换为目录，桌面仍只显示 Writer 的记忆已关闭；在设置内恢复有效文件并写入新版，再次启用后读到新版，接着编辑、立即关闭并按字节核对保存。额外回放在相同对话框内禁用、外部写入、重新启用。见 evidence/memory-disabled-unreadable-recovery.json、memory-settings-reenable.json 和 evidence/chat-replay-simple/memory-disabled-unreadable.png、memory-inline-enabled.png。

6.16 对照 bot-panel/use-memory-doc.ts 与 pages.tsx，本地简洁记忆页打开时仅读取共享索引和当前会话笔记。Windows 故障回放：MEMORY.md 为目录时页内显示读取错误；恢复原文件，关闭并重新进入，追加内容成功。SQLite 中注入当前会话笔记解码错误时仍可在共享区编辑，核对 MEMORY.md 新增字节及损坏的私有记录仍为 FF。见 evidence/chat-replay-simple/memory-enabled-index-error.png、memory-enabled-index-recovered.png 和 memory-private-unreadable.png。

6.16 对照 MemoryText.tsx、MemorySection.tsx 的 ThreadMemoryCard 和 zh.json。简洁页普通主会话空索引仅显示所有对话及占位提示，输入框从一行开始；Windows 实际输入四行，核对 MEMORY.md 四行内容完全一致。高级设置显示适用的此对话笔记；在 Study 会话的设置中输入并关闭，独立 SQLite 连接核对 thread=-2 的修改，共享文件逐字节未变。见 evidence/chat-replay-simple/memory-simple-empty.png、memory-simple-grown.png、memory-inline-thread.png。当前窄面板空提示末尾仍被原生输入框裁切。

6.16 对照 bot-panel/MemoryText.tsx 空提示和自适应编辑行为。Windows 窄详情面板显示完整两行占位文案；点击第二行直接输入四行，校验 MEMORY.md 精确分行；Ctrl+A、Backspace 后文件内容为空，完整提示恢复。见 evidence/chat-replay-simple/memory-placeholder-wrap.png 和 memory-placeholder-cleared.png。

6.6 OpenCode 模型探测会话。对照 server/drivers/acp/opencode-probe.ts、session-delete.ts，src/opencode.rs 在 CLI 声明 delete 能力后只对本次 session/new 返回的 ID 发出 session/delete。Windows ACP 子进程夹具已收到 probe-only 的删除请求；真实 OpenCode 1.19.0 仅声明 close/fork/list/resume。隔离库实测读取配置目录成功，预置会话保留，最终有两条记录。见 evidence/opencode-probe-delete-request.json、opencode-catalog-cleanup.json。较新真实 CLI、旧版本独立 Git 项目隔离和中断恢复台账仍待补齐。

6.6 旧版 OpenCode 模型探测的项目隔离。对照 opencode-probe.ts 的 discoveryDirectory，src/opencode.rs 在工作区 providers/opencode/discovery 复用独立 Git 项目；首次初始化在临时目录生成提交，再发布 .git，避免并发探测读取半初始化项目。本机 OpenCode 1.19.0 实际先创建普通会话，再从两个独立 NexMind 测试进程读取配置目录。OpenCode SQLite 中普通会话保留 global 项目标识，两个探测会话均属于同一个独立项目。见 evidence/opencode-discovery-project.json。无 Git 环境沿用目录回退；该条件下的项目隔离、异常中断后的探测 ID 恢复仍未实测。

6.6 OpenCode 探测中断恢复。对照 opencode-probe.ts 的 deleteProbeSessions，支持删除的 ACP 实例在专用目录的 SQLite 库登记探测 ID，获得成功响应才清除。下一次探测重试超过两倍超时的记录。两个独立 NexMind 测试进程加 ACP 夹具，首次子进程在删除响应前退出，人为将记录老化 61 秒；第二次删除自己的 ID 及遗留 ID，同时保留时间窗口内另一条记录。见 evidence/opencode-interrupted-probe.json。真实 OpenCode 1.19.0 双进程目录隔离已复验；支持删除的真实新版仍待测。

6.6 OpenCode 2.2.6 实机。隔离安装官方 @opencode/cli-windows-x64-baseline@2.2.6，真实 initialize 声明 delete。通过 NexMind 检测目录后，ACP session/list 验证探测项目为空。用真实 session/new 建立两条会话，仅将一条登记为 61 秒前遗留；第二次检测删除登记项并清空 SQLite 台账，同项目未登记会话和项目外普通会话仍存在。该老化为受控预置，子进程中断另见协议回放。见 evidence/opencode-v2-real-cleanup.json。另以 workbuddy/hy4flash-free 在 Windows GPUI 完成随机标记对话，重启后在同一原生会话准确复述；两轮截图 evidence/opencode-v2-gpui-turn-{1,2}.png。

6.6 Windows OpenCode npm 安装检测。src/opencode.rs 按 PATH 目录顺序查找原生 exe，遇 npm 命令入口时读取其已知包名，直接启动包内 exe。隔离 npm 全局前缀真实安装 @opencode/cli@2.2.6，仅将含 opencode.cmd 的前缀加入 PATH，后方保留本机 1.19.0；新版真实探测和 session/delete、过期 ID 恢复通过，未登记会话仍在。移除该前缀后复验旧版 opencode-ai 的探测项目隔离。见 evidence/opencode-v2-npm-prefix.json 与 opencode-discovery-project.json。

6.6 GitHub Copilot CLI Windows npm 安装检测。对照固定版 ACP GitHub Copilot 注册和本机启动行为，src/copilot.rs 逐 PATH 项识别原生 exe 或官方 npm-loader.js 命令入口，直接运行当前架构的平台包可执行文件。隔离 npm 全局前缀实际安装 @github/copilot@1.0.117，仅将前缀加入 PATH。通过 Axum 首次列实例未创建 Copilot HOME，显式刷新返回 available、默认 Auto；创建机器人返回 201，重启后仍为 githubCopilot/auto。见 evidence/copilot-npm-prefix.json。本次验收模型发现和配置恢复，未验证真实账号授权。

6.6 Copilot 显式刷新后的状态缓存。对照 reference/server/drivers/acp/copilot.ts，src/service_models.rs 按 CLI、用户目录、GH_HOST 和引擎令牌摘要区分缓存。成功、登录拒绝和其他错误分别在 300、60、15 秒后重新检测。Windows 隔离 npm CLI 1.0.117 和 Axum 重跑模型刷新、建 Bot 和重启配置读回通过。缓存到期后的桌面提示、冷启动登录探测及账号恢复仍待实测，本项未新增通过数。

6.6 Copilot 冷启动登录探测。对照 reference/server/drivers/acp/copilot.ts 的 copilotSignedIn，src/service_models.rs 在首次实例列表查询时启动空 ACP 会话；列表最多等待该探测 3 秒，后台仍可完成并缓存。只有引擎报告登录拒绝才标记登录不可用，其余探测错误 15 秒后可重查。Windows 隔离真实 CLI 1.0.117 经 Axum 首次列实例后产生 CLI HOME，刷新得到 Auto，建 Bot 并重启后配置一致，见 evidence/copilot-cold-probe.json。以上取代此前冷查询不启动 CLI 的行为。真实凭据失效、重新登录和 GPUI 提示仍待验收。

6.6 Copilot 登录恢复协议回放。对照 reference/server/drivers/acp/copilot.ts 的登录拒绝分类及刷新语义，evidence/copilot-auth-replay.py 通过 Axum 启动隔离的 ACP stdio 对端。在 session/new 返回 -32000 和 Not signed in 时，首次查询提示 copilot login；夹具切换登录状态后，普通列表沿用拒绝记录，显式刷新恢复 available，再次列举沿用成功记录。四次 API 操作合计两次 session/new，见 evidence/copilot-auth-replay.json。src/desktop.rs 的模型刷新独立调用 copilot::model_choices，桌面及真实账号恢复仍待测。

6.6 Copilot 桌面模型刷新。对照 reference/server/startup-model-catalog.ts 及 ACP 驱动的 Auto 初值，src/desktop.rs 在同一模型面板再次探测失败时显示错误并保留原列表；src/copilot.rs 在成功握手但没有模型选项时保留此前选项，首次探测使用 Auto。Windows 隔离 CLI 1.0.117 运行 real_refresh_preserves_previous_picker_options 通过（两次真实探测），桌面目标编译通过。未执行窗口回放，本记录不增加视觉或交互通过数。

6.6 Copilot 桌面模型目录跨机器人和重启。原版 server/startup-model-catalog.ts 以实例保存模型目录。NexMind 的 src/desktop.rs 在打开 Copilot 模型面板且列表为空时先从当前工作区 SQLite 读取，再异步探测；成功后按实例保存模型 ID、标签与顺序。src/copilot.rs 的 picker_survives_restart_and_stays_in_its_workspace 已验证重新开库恢复及不同工作区隔离，桌面目标编译通过。原版按构建及六小时新鲜度调度、GPUI 切换机器人操作回放仍待验收。

6.6 桌面入口复核修正。此前持久缓存读取发生在 discover，进入详情本身未触发读取。本轮在 src/desktop/panel.rs 的 open_details 和 src/desktop/team_map.rs 的默认模型入口接入 SQLite 列表恢复，查看模型按钮仍可重新探测。对照原版 openStartupModelCatalog 先 use(cached) 的行为，desktop 编译、SQLite 重开及工作区隔离回归通过。六小时有效期、构建失效策略及窗口回放待验收。

6.6 Copilot 桌面缓存时效。依据 reference/server/startup-model-catalog.ts 和 environment.ts，src/copilot.rs 用应用包版本及成功获得非空模型列表的时间判断缓存；同版本且未满六小时可直接使用，旧数组仍可显示。桌面打开时对缺失或陈旧缓存异步探测；手动按钮强制探测，未获得列表时沿用原选项或 Auto，不更新确认时间。SQLite 单测覆盖旧数组、不同版本、恰好六小时、未来时间、重开及隔离。desktop 编译通过；实际窗口回放待测。

6.6 Windows 桌面回放：隔离工作区经 Axum 创建 Copilot Bot，预置同版本新鲜 SQLite 目录（Auto、Cached desktop model），启动新编译的 GPUI，以 2304×1296、144 DPI 打开聊天详情并滚动至模型列表。点击查看模型前两个选项均可见，桌面专用 COPILOT_HOME 未生成。截图 evidence/copilot-fresh-cache-desktop.png。此证据覆盖聊天详情的缓存显示，团队地图、失效后的刷新与原版同态视觉对照仍待实测。

6.6 Copilot 实际桌面刷新复验。对照 reference/server/startup-model-catalog.ts 的六小时条件与显式刷新，两个隔离 Windows 工作区分别预置 6 小时 1 分钟前和当前的模型目录。前者打开聊天详情即产生桌面专用 CLI HOME；后者打开并滚动到列表仍无 CLI HOME，点击查看 GitHub Copilot 模型后产生。实际 CLI 1.0.117 探测后，两组 SQLite checked 字段保持原值，窗口均保留 Auto、Cached desktop model，见 evidence/copilot-expired-cache-desktop.png 和 copilot-manual-cache-desktop.png。2304×1296、144 DPI。此记录限 NexMind 聊天详情；团队地图和双端视觉差异仍待验收。

6.6 Copilot 登录错误桌面回放。真实 Windows GPUI 对接 evidence/copilot-auth-replay.py 的独立 ACP 协议夹具，两次点击查看模型分别触发一次 session/new。首次明确拒绝后显示 copilot login 操作提示；修正 src/desktop.rs 重复的引擎名称前缀，重新构建并复验。夹具恢复后重新检测，提示清除、旧模型选项保留、SQLite 确认时间保持原值。见 evidence/copilot-auth-refused-desktop.png 与 copilot-auth-recovered-desktop.png。账号状态为模拟，真实 GitHub 凭据重新登录仍待验收。

6.19.1 频道目标负责人冲突。对照 reference/server/index.ts 的 removedGoalLead 返回 409 及可操作说明。修正 src/http_tasks.rs 对该业务冲突的错误映射，保留其他数据库忙冲突的原有消息。独立 Axum 进程创建两个成员、频道及已启用的一次性目标例程；同一 PATCH 同时改名并移除负责人，返回 409，响应说明须先暂停或改派例程，SQLite 核对原频道名与成员均保留。见 evidence/room-goal-lead-conflict.json。SQLite 活动运行状态保护回归通过。

6.19.1 对外 MCP 实测。参考 server/index.ts 的频道目标冲突说明，src/stdio_mcp.rs 现将 update_channel 的本地 API 错误正文传给 MCP 调用方。隔离 Axum + 独立 stdio MCP 进程，initialize 后调用 tools/call 移除负责人，收到 isError=true 及完整暂停/改派提示；通过 API 暂停例程后在同一 MCP 连接重试相同参数成功，SQLite 成员仅剩 Peer。见 evidence/room-goal-mcp-lead-conflict.json。

6.19.1 负责人改派。对照 reference/server/index.ts 的 removedGoalLead 同时检查例程和未终结运行。隔离 Axum 经 PATCH 将保持启用的频道目标从 Lead 改派给 Peer；同一 stdio MCP 连接拒绝移除 Peer，允许移除 Lead。服务重启后例程仍启用，频道与负责人一致，再移除 Peer 仍返回 409。见 evidence/room-goal-reassigned-restart.json。另在 src/channel.rs 的 SQLite 回归中保留停用例程三种运行状态的断言，并验证旧负责人有 waiting 运行时两人都受保护、运行完成后可移除旧负责人。

6.19.4 盘点新增一对一目标例程。固定版 RoutineCalendarPage.tsx 提供一对一选项，routine-input.ts 保留无频道目标，routines.ts、index.ts 分配机器人任务并启动目标执行。隔离 Axum 向现有机器人提交相同 room-goal、groupId=null，返回 400，SQLite 无例程行。见 evidence/solo-goal-gap.json。功能、视觉、交互均待验收。

6.19.4 一对一目标基础执行。src/routines.rs、routines.sql 以独立 SQLite 行标识一对一目标定义与运行快照；PATCH 区分缺省频道和显式清空，单人目标分配负责人自己的独立任务。src/desktop/routines.rs 增加一对一目标选择项。Axum 实测创建返回 201，手动执行由 workbuddy/hy4flash 在 task-1 回答随机码，服务重启后运行记录一致。见 evidence/solo-goal-task-restart.json。16 项例程单测及 desktop 编译通过。当前回合沿用私聊执行，原版目标决策循环、目标卡、定时及 GPUI 操作尚未实际验收，任务保持未完成。

6.19.4 一对一目标定时回放。对照 reference/server/routines.ts 的 runsOnce 与取消时的 goalStatus。隔离 Axum 在未来四秒创建一次性目标，截止前重启，由调度器分配 task-1，workbuddy/hy4flash 回复随机码。再次重启后历史仍仅一条，triggerSource=schedule，scheduledFor 与设定相同，例程停用且 nextRunAt 为空。见 evidence/solo-goal-scheduled-restart.json。另修正一对一目标取消后的 goalStatus=stopped，SQLite 回归验证修改定义为普通任务再重开库仍保留原运行状态。目标卡、目标决策循环及 GPUI 回放待验。

6.19.4 Windows 独立 GPUI 回放，对照 RoutineCalendarPage.tsx 的 goalOneOnOne 和 openRunTask。隔离 SQLite 工作区从新建例程选择一对一目标，填写 Desktop solo goal 并保存，核对 routine_solo_goals 关联负责人 1、无频道。点击立即运行，经 workbuddy/hy4flash 实际回复 RIVER；切换日历看到已完成与输出，点击查看会话进入 Reader 独立任务，核对聊天正文和 SQLite seen。证据 evidence/solo-create-target.png、solo-create-filled.png、solo-desktop-manual.png、solo-desktop-task.png。此步确认桌面创建与历史跳转；参考版目标决策循环、目标卡和并排视觉仍待完成。

6.19.4 执行任务状态。src/tasks.rs 读运行快照，GPUI 执行详情显示一对一目标及例程运行状态。隔离 Windows 工作区实际运行 workbuddy/hy4flash 后从日历打开任务，标题栏显示 Desktop solo goal · 一对一目标 · 已完成，正文有 RIVER 回复。见 evidence/solo-task-completed-status.png。回归测试涵盖取消、修改定义和重开库后的任务状态。对照 group-goal-run-one-on-one.e2e.test.ts，独立 goal.run 消息、目标步骤及决策仍待实现。

6.19.4 目标回合协议解析及显式完成。对照 reference/server/group-goal-run.ts，src/goal_decision.rs 解析完成、需要输入、阻塞与继续，分离可见正文，覆盖转义结束标签、多个完整决定及截断歧义。src/jobs.rs 在一对一目标回合的 SQLite 结算事务中保存可见回复，并将显式 completed 的 detail 保存为运行输出。实际 workbuddy/hy4flash 按测试提示回复正文及控制段，数据库回复仅 Review finished.，例程输出为独立随机码，重启读回一致，见 evidence/solo-decision-completed.json。两个解析单测与 desktop 编译通过。此次只联调显式完成；其他决策状态流转、自动协议提示、流式隐藏及卡片待验。

6.19.4 目标阻塞决定。对照 reference/server/routines.ts 的 finishGoalRun，src/jobs.rs 将显式 blocked 在同一 SQLite 事务中结算为例程 failed、goalStatus=blocked、error=决定详情，保留可见模型回复；显式 completed 同时保存 goalStatus。隔离工作区实际 workbuddy/hy4flash 按测试提示返回阻塞决定，验证运行输出为空、原因与随机码一致、任务正文仅 Review blocked.，重启后完整历史一致。见 evidence/solo-decision-blocked.json。自动生成协调提示、等待与继续、卡片仍待完成。

6.19.4 一对一目标明确请求输入。对照 reference/server/routines.ts 的 finishGoalRun 与 waiting/attention，src/jobs.rs 将 needs-input 的 detail 写为当前任务内的可答问题，复用 SQLite routine_waits、收件箱与原任务恢复。src/routine_waits.rs 回归以无可见正文的控制段触发等待，重开工作区后读取同一问题与空 finishedAt，经服务回答后在同一 run 得到 completed 及详情输出。本轮为存储及队列协议测试，真实模型、窗口回放与独立目标卡待验。

6.19.4 一对一目标真实模型跨重启答复。隔离 Axum 调用 workbuddy/hy4flash；第一回合显式 needs-input 后运行等待，重启再从原 task 的 messages 读取同一问题卡，通过 respond 连续提交相同答案两次。第二回合返回要求的随机码；SQLite routine_steps 总计两条，运行与任务 ID 均一致。见 evidence/solo-goal-answer-restart.json。第二回合是普通文本结算；尝试让模型连续自行给出协议决定时出现缺少 goalStatus 的 completed，另一次在观察窗口内仍 running。本记录仅验证问题答复与幂等恢复；自动协调提示、无效决定阻塞及目标卡仍待补齐。

6.19.4 自动协调提示与无决定阻塞。参考 group-goal-run.ts 的无决定处理，src/ollama.rs 在活动一对一目标的模型上下文加入协调提示；src/jobs.rs 对完成回合缺失或解析失败的决定记录 failed/blocked 和负责人姓名。隔离 Axum 用普通自然语言要求报告随机校验码，真实 workbuddy/hy4flash 自行产生显式 completed，重启读回同一结果，见 evidence/solo-goal-auto-decision.json。SQLite 回归覆盖无决定正文、错误原因及空运行输出。continue 的多步调度、独立卡片及视觉对照仍待完成。

6.19.4 一对一目标执行者限制。对照 group-goal-run.ts 的 resolveGroupGoalMember，src/goal_decision.rs 支持按 ID、忽略大小写的名字和单个 @ 匹配协调者。src/jobs.rs 将选择其他成员的 continue 判为 blocked。真实 workbuddy/hy4flash 在隔离工作区通过显式测试指令选择已存在的 @Peer，运行 failed/blocked，Peer 的 job_runs 为零，重启读回同一历史。见 evidence/solo-goal-outside-member.json。合法自派的后续调度与目标卡仍待完成。

6.19.4 合法自派续跑。对照 group-goal-run.ts 的 solo、assignmentCounts 和 13 回合上限，src/jobs.rs 在完成当前步骤的 SQLite 事务内领取同一运行的续跑队列，保留原任务。workbuddy/hy4flash 实测按测试提示自派给 @Lead，两个真实回合、一次赋派、一次运行，最终完成并重启读回，见 evidence/solo-goal-self-continue.json。回归每步关闭并重新打开 SQLite，第三次重复指令阻塞，第十三步仍请求继续则 limit-reached。桌面目标卡和多步过程的双端 UI 对照待验。

6.19.4 桌面多回合进度。对照 GoalRunCard.tsx 的工作中下一回合 / 上限与结束后的已执行回合数，src/tasks.rs 仅汇总该运行已结算的 routine_steps，GPUI 执行栏与调度共用 13 回合上限。隔离 Windows GPUI 经 workbuddy/hy4flash 两次实际回合，SQLite 验证两步、输出 RIVER；点击查看会话，执行栏显示已完成 · 2 回合，见 evidence/solo-two-turn-task.png。首次回放在短观察窗口内仍运行，第二次完整验收。每次重开库验证步骤计数的上限回归通过。独立目标消息卡及原版并排视觉仍待完成。

6.19.4 目标终态显示。对照 GoalRunCard.tsx 的分状态文案，运行历史和任务执行栏共享 SQLite 目标终态。隔离 Windows GPUI 新建一对一目标，真实 workbuddy/hy4flash 因缺少审阅文件给出 blocked，日历展示目标受阻及原因 Missing review file，打开会话仍显示目标受阻、1 回合。见 evidence/solo-blocked-calendar.png 与 solo-blocked-task.png。逐步重开数据库验证重复指派阻塞与第 13 回合达到上限在历史和桌面模型中一致；上限状态尚未做窗口回放。

6.19.4 任务执行栏停止入口。对照 GoalRunCard.tsx 仅 working 时开放停止动作，src/desktop/routines.rs 为排队/运行中的一对一目标提供停止，按 SQLite run_id 取消当前运行并刷新列表。src/routine_waits.rs 回归覆盖首步完成后取消待领取的续跑、重开库后无队列、运行中取消后迟到的 continue 不再产生下一步。desktop 编译检查通过；本轮未实测该按钮的窗口点击与真实模型断流。

6.19.4 GPUI 执行栏停止实测。初次点击后 SQLite 例程已取消，但本地 job 在检查时尚未结算。修正 src/desktop/routines.rs：核对当前本地回合的 stop_requested 后复用桌面停止逻辑。重新编译，以 workbuddy/hy4flash 提交长文本目标，日历进入正在回复的任务后点击执行栏停止；窗口立即显示已取消、已由你停止，SQLite 核对 routine_runs=cancelled、job_runs.outcome=stopped 且 bot_queue 无后续步骤。见 evidence/solo-running-stop-task.png 与 solo-running-stop-result.png。此回放未测量模型提供方是否停止计算或上游连接断开时刻。
6.19.4 一对一目标流式预览。对照 server/group-goal-run.ts 的 visibleCoordinatorText，src/desktop.rs 在目标任务的本地和后台回合预览中调用 src/goal_decision.rs 隐藏决策块。逐字节分帧覆盖普通与转义闭标签，保留块外中文正文。goal_decision 单测 4/4，桌面 cargo check 通过。本项窗口回放待测，父项保持未勾选。
6.19.4 补充：预览只收到控制帧时继续显示“正在回复…”，有正文后切换为正文。桌面编译通过；待实际窗口核对该过渡。
6.19.4 目标执行栏对照 reference/src/components/GoalRunCard.tsx：读取运行创建时保存的 prompt，折叠空白并限制标题至 180 个 UTF-16 单元。首行展示目标和状态，次行展示负责人和回合数。src/tasks.rs、src/goal_decision.rs、src/desktop/routines.rs 已接入，桌面编译通过。位置、状态图标、详情摘要及窄窗截图仍待对照。
6.19.4 目标卡详情对照 GoalRunCard.tsx。src/tasks.rs 读取 SQLite 终止原因或结果，src/desktop/routines.rs 在标题与负责人之间显示至多两行，摘要上限 280 个 UTF-16 单元。solo_continuations_survive_reopen_and_stop_at_both_limits 回归通过：每回合重开数据库，续跑无旧摘要，三次重复与十三回合终止各显示对应原因。桌面编译通过；视觉截断及运行中进度摘要待验收。
6.19.4 等待用户输入的任务摘要读取当前未结束的 routine_waits 所关联的问题正文。对照 group-goal-run.ts 以 needs-input 的 detail 结束本步；普通 solo continue 分支只更新下一步指令。solo_goal_answer_resumes_after_restart 通过，重开 SQLite 后验证执行栏和收件箱指向同一问题，再回答续跑。该次验证覆盖数据与执行，未回放窗口。
6.19.4 历史跳转。对照 ChatView.tsx 的执行栏 logs 与 RoutineCalendarPage.tsx 的 allRuns，两处均传 botId 和 routineId。src/desktop/routines.rs 修复丢失例程筛选与列表提前返回的问题；聚焦列表展示所选例程的运行记录。focused_history_includes_runs_older_than_the_workspace_window 通过，验证可查第 201 条记录。桌面编译通过；两处点击及返回路径待窗口回放。
6.19.4 删除例程后的聚焦历史：src/desktop/routines.rs 在指定例程的历史页面隐藏首次创建空态。src/routines.rs 的 focused_history_includes_runs_older_than_the_workspace_window 增验删除并重开数据库，201 条运行记录逐条一致且定义不可见。桌面编译通过，实际窗口返回路径待验。
6.19.4 Windows GPUI 实测（2304×1296，144 DPI）。隔离数据库，以 workbuddy/hy4flash 手动运行目标至 blocked；任务页点击运行日志，列表出现对应例程、状态和 Missing review file.；点击该行查看会话，返回同一 Reader 目标及回复。SQLite 核对 blocked 决策及已读时间。截图 evidence/solo-goal-history-{task,logs,return}.png。此链路覆盖 NexMind 实际点击；未做原版同数据并排视觉验收。
6.19.4 状态标识。对照 GoalRunCard.tsx 的 StatusIcon 和 COPY，任务执行栏新增 32px 图标底座，完成、警告、失败、停止各用对应主题色，状态文字同色。等待输入使用 GPUI Component 的 Info 图标，运行中使用静态 LoaderCircle；仍与原版举手和动画存在差异。桌面编译和等待回答重启回归通过，本项尚待窗口视觉复验。
6.19.4 运行状态动画修复。src/desktop/routines.rs 使用 GPUI Component Spinner 渲染 LoaderCircle。Windows 隔离工作区以 workbuddy/hy4flash 发起回合，截图 goal-spinner-a/b 的同一图标区域出现 22×23 像素差异。点击停止后 SQLite 状态 cancelled/stopped、无续跑队列，见 evidence/goal-spinner-stopped.png。桌面构建及跨重开库续跑边界回归通过。等待输入图标及原版并排复核仍待验。
6.19.4 停止终态一致性。参考 GoalRunCard.tsx 的 stopped，在 src/tasks.rs 将一对一目标的底层 cancelled 映射为与运行日志相同的 stopped。solo_ 四项回归通过，包括修改例程定义后仍保留停止状态。Windows 重新构建后实测工作回合点击停止，截图 evidence/solo-goal-stopped-label.png 显示已停止；SQLite 为 cancelled/stopped 且无续跑任务。
6.19.4 卡片位置。对照 ChatView.tsx、GoalRunRow 与 GoalRunCard.tsx，执行详情及运行日志保留在顶部，目标状态、摘要、负责人、停止操作移入消息滚动区。Windows 实测 workbuddy/hy4flash 的 blocked 回合，打开任务截图 evidence/solo-goal-inline-blocked.png 显示目标输入、卡片、助手回复依序呈现。桌面构建、solo_ 四项测试通过。当前卡片依附私有执行任务首条消息行；搜索定位、原版并排视觉与新位置停止点击仍待复验。
6.19.4 消息区目标卡停止。初次点击发现已停止但半截流式文本进入对话；对照 reference/server/group-goal-run-one-on-one.e2e.test.ts 的 Halfway 断言，在 src/jobs.rs 修复。Windows 隔离实测 workbuddy/hy4flash，观察 run_output 已有非空帧后点击卡片停止，job_runs.dm 为空、outcome=stopped，例程 cancelled，队列无续跑。截图 evidence/solo-goal-inline-stopped.png。routines::waits 四项回归通过，包括取消后迟到的完整回复不增加消息。
6.19.4 目标卡消息定位。参照 GoalRunRow 在聊天记录对应行渲染的行为，src/routines.rs 在首次领取回合时保存发起消息 ID，src/desktop.rs 使用该 ID 匹配消息，取消页首及搜索定位模式限制。src/routines.sql 为旧私有执行任务从实际投递记录回填。回归模拟缺少新表的旧库，检查三回合及十三回合中每次重启仍定位到初始消息。桌面编译通过，搜索命中与切换分支的窗口实测待验。
6.19.4 Windows GPUI 搜索定位实测。隔离数据库，workbuddy/hy4flash 完成受阻目标回合后，在该任务按 Ctrl+F 输入 Report blocked with detail。窗口显示 1/1、输入消息中对应短语高亮、其下同一目标卡显示受阻原因 Missing review file.；SQL 核对卡片关联消息正文等于例程启动 prompt。见 evidence/solo-goal-inline-search.png。分支切换及原版并排仍待实测。
6.19.4 分支定位回归。完成需要回答的目标后编辑发起消息，验证替代分支历史排除原锚点；重开库后仍处于替代分支，切回原版本时历史恢复锚点。src/tasks.rs 和 desktop.rs 为流式预览核对实际 job，避免已结束目标的控制块过滤影响后续普通对话。solo_goal_answer_resumes_after_restart 及桌面编译通过；本轮分支测试为 SQLite 层，未做窗口切换回放。
6.19.4 执行进程退出。对照 reference/server/group-tasks.test.ts 的重启失败卡场景，src/jobs.rs 在回收失去所有者的一对一目标回合时事务内保存原因。abandoned_goal_explains_failure_in_task_and_history 实测第二个数据库连接识别活跃持锁者，释放所有者后回收，再次重开数据库，任务卡与运行日志均读出失败和同一原因。桌面编译通过；进程被强制终止后的窗口回放待验。
6.19.4 Windows 异常退出回放。使用隔离数据库与 workbuddy/hy4flash，在目标回合为 running 时强制终止该测试桌面进程，以同一数据库重新启动。SQLite 核对 routine_runs.status=failed、job_runs.outcome=interrupted。日历打开原任务，目标卡显示失败、进程已退出与 1 回合；点击运行日志核对同一失败原因。截图 evidence/solo-goal-crash-task.png、solo-goal-crash-logs.png。
6.19.4 目标卡外观对照 reference/src/components/GoalRunCard.tsx：原生卡片使用 16px 圆角、14px 水平内边距、12px 图文间距、顶部对齐、主题色边框与浅阴影；图标底座 32px、12px 圆角。桌面编译通过，失败恢复数据回归通过。该项为源码尺寸对照，双端同条件截图仍待验收。
6.19.4 首组失败卡并排图 evidence/solo-goal-failed-reference-native.png，左原版右 GPUI，均为 1536×864 逻辑像素、150%、浅色。原版使用固定源组件（GoalRunCard.tsx SHA256 已比对）与 API 夹具，GPUI 使用真实中断后的执行任务；两侧目标、负责人、回合数、原因一致。根据对照调整标题字重、换行与上下间距。原版为私聊夹具，GPUI 有执行栏，侧栏数据、气泡颜色、卡片背景等仍不同，整页视觉未通过。桌面构建、重启窗口实测及失败恢复回归通过。
6.19.4 失败卡背景及中文轮次复验。按 styles.css 的卡片、inset 与 locales/zh.json 更新。比较原版固定夹具与 GPUI 中断重启回放，两张原始图的卡片空白区域均采样为 RGB(239,239,239)，两侧显示 Reader · 1 个轮次。见 evidence/solo-goal-failed-surface-pair.png。桌面构建及中断恢复测试通过；暗色与普通运行状态仍待同条件窗口比对。
6.19.4 Midnight 失败卡双端回放。固定组件用相同目标、原因、负责人、回合数的私聊夹具，DOM 核对 midnight；GPUI 的隔离数据库指定 midnight，真实 workbuddy/hy4flash 运行中强制退出后重启，SQLite 核对 failed/interrupted。两张截图均为 2304×1296（150%），卡片空白处采样均为 #1f1f1f。见 evidence/solo-goal-midnight-pair.png。范围为失败卡，私聊与执行任务的页面数据仍有差异。
6.19.4 修正此前对任务顶部执行栏的判断。固定版 state/older-routine-runs.ts 的 useThreadRoutineRun 只匹配 target=bot。以 target=room-goal 的执行任务及蓝色 Reader 数据进入原版任务，确认目标卡存在、顶部运行记录栏不出现。GPUI 仅为普通执行任务显示该栏，目标历史从自动化页面访问。重新构建及异常退出复验通过。见 evidence/solo-goal-execution-failed-pair.png（左原版夹具、右真实任务）；标题、消息气泡宽度、时间及侧栏数据仍有差异。此前顶部跳日志截图只保留为修正前记录。
聊天默认宽度及 6.19.4 执行任务：对照 styles.css 的 35rem、80% 和 SIMPLE_BUBBLE_MAX，修复 src/desktop.rs 用户消息在宽窗口少换行的问题。在同一长文本、蓝色 Reader、150% 缩放的双端截图中，扫描纯蓝气泡的最大横向跨度均为 840 物理像素（560 逻辑像素）。见 evidence/solo-goal-user-bubble-width.png。桌面构建、异常退出回放和恢复回归通过；窄窗简洁模式的 82px 操作空间及可选聊天宽度仍待核对。
聊天宽度：对照 AppearanceSelectRows.tsx、lib/chat-width.ts 与 styles.css。原生工作区外观菜单提供标准、宽、全宽；src/appearance.rs 将选择保存至 SQLite，src/desktop.rs 调整聊天列宽和用户气泡比例及上限。标准/宽/全宽读写并重开数据库的回归通过，桌面编译通过。助手富文本、流式预览、卡片及窗口点击和各档双端尺寸仍待验证。
聊天宽度续项。对照 ChatView、聊天气泡组件的 SIMPLE_BUBBLE_MAX 和表格例外，src/desktop.rs 将三档宽度用于普通助手文本及对话式分段流式气泡；简洁模式的 Markdown 表格按 GFM 语法树识别，保留独立布局。桌面编译、外观设置恢复与 Markdown 模块回归通过。各档设置的实际窗口切换、富文本表格和窄窗仍待回放。
聊天宽度菜单 Windows 实测。构建当前桌面程序，以隔离数据库载入同一长文本，实际点击宽、全宽、标准；每次选择后 SQLite 均为对应值。2304×1296、150% 窗口中，固定 y=115 处蓝色跨度依次为标准 832、宽 1528、全宽 1756 物理像素（单行采样，非布局框宽度）。截图 evidence/chat-width-menu-windows.png 自上而下为标准、宽、全宽。原版三档同条件回放仍待补。
聊天宽度双端复验。1536×864 逻辑像素、150%、Daylight、蓝色 Review 与相同长文本，原版调用 applyChatWidth，NexMind 实际点击菜单。首次全宽气泡多出 51 物理像素；按 SIMPLE_BUBBLE_MAX 为简洁模式用户消息预留 82 逻辑像素操作区，重新编译和回放后三档蓝色区域横向总跨度均与原版一致，分别为 840、1536、1713 物理像素。evidence/chat-width-three-modes-pair.png 左原版右 GPUI，自上而下标准、宽、全宽。该项覆盖宽窗口的用户消息；窄窗、助手消息仍待双端验证。
助手长文本宽度，Windows 150%、Daylight、同文同时间戳。原版正文右侧除操作按钮还预留悬停时间，GPUI 已补本地 HH:mm 时间及间距。重建并通过菜单切换三档，截图 evidence/chat-width-assistant-pair.png 左原版右 GPUI。配置恢复回归通过；窄窗口和流式回复仍待比对。
窄窗标准宽度：同一长消息、时间戳、浅色主题及 640×700 逻辑像素窗口，双端均收起侧栏。按原版将 NexMind 左上会话文字按钮改为圆形返回箭头，保留返回列表和聚焦搜索动作。Windows 重新构建并回放，截图 evidence/chat-narrow-width-pair.png 左原版右 GPUI；气泡横向跨度仍存在像素级差异，页头右侧和输入栏控件仍待对照。
简洁模式单会话页头。对照 HeaderThreadTabs.tsx、NewThreadHeaderButton.tsx 与窄窗截图，src/desktop.rs 在没有其他可切换会话时隐藏会话选择器。640×700 逻辑像素重放，右侧保留新建及更多按钮。截图 evidence/chat-single-thread-narrow-header.png；桌面构建、任务相关九项库测试通过。多会话切换入口的具体位置仍待对照。
多会话页头与简洁选择器。按 reference/src/components/thread-tabs.ts 的 tabbed/stillOpen，当前、主会话、置顶始终保留；其余排除例程、burst、归档、未到期或无限暂缓及关闭项。src/tasks.rs、desktop.rs、desktop/task_picker.rs 共用判定，菜单键盘候选随筛选变化。桌面编译和 switcher_keeps_main_pinned_and_open_tasks_visible 回归通过；空白新聊天及多会话入口位置尚待窗口验收。
简洁页头多会话排序。ThreadSwitcherPill.tsx 直接遍历 threadTabs，不按项目分组。GPUI 简洁菜单现直接使用跨文件夹的置顶及最近使用顺序，高级菜单保留项目分组。桌面 cargo check、格式检查及任务库测试 10 项通过。原版横向展开、当前项获焦、左右键/Home/End 与收起后焦点仍待实现和双端实测；本项未计入通过数。
简洁页头切换器已从高级搜索菜单拆出，位于身份按钮旁。对照 ThreadSwitcherPill.tsx 实现横向选项、打开时定位当前项、左右键有界移动、Home/End、Escape 及点击选择后恢复触发按钮焦点。桌面 cargo check 及任务筛选 10 项测试通过。键盘与窄窗实际窗口回放待验，未增加验收通过数。
简洁模式横向会话选项桌面回放。Windows 150%、2304×1296 物理像素、Daylight、独立 SQLite。初次点击展开后 Home、Enter 未切换任务，修正选项焦点容器、下一帧聚焦和按键提交。重建后重放相同操作，Review 私聊从主会话 1 切换至首项 Review notes（-22），从 task_selection 读回；另一机器人仍为 2。截图 chat-replay-simple/thread-switch-open.png、thread-switch-home-enter.png。此证据覆盖桌面端实际选择，不包含原版同场景截图及关闭后再次键盘打开。
简洁页头连续键盘回放。修复前 Escape 后 Enter 无法重新展开，Home、Enter 后 SQLite 仍选中主会话。为折叠入口增加独立焦点容器，在收起后的下一帧恢复焦点。重建后同一 Windows 窗口按 Escape、Enter、Home、Enter 选中 Review notes，接着 Space、End、Left、Space 切至 Planning，数据库读回 (1,-21)、(2,2)。四步截图见 chat-replay-simple/thread-switch-{escaped,key-reopened,key-picked,space-picked}.png。原版同数据并排图与窄窗滚动仍待验。
窄窗会话切换器，640×700 逻辑像素、150%、15 个会话。按原版 ThreadSwitcherPill.tsx 的目标项可见行为接入 GPUI 横向 ScrollHandle。修复前按 End 后首屏仍显示 Thread 11；修复后 Home 显示首项 Thread 11，End 将末项 Review 完整滚入视区，Left、Enter 选择 Planning 后 SQLite 读回 -21。首次展开时当前主会话位于末尾但截图仍在首屏，初始滚动尚待修复。见 chat-replay-simple/thread-overflow-{open,home,end}.png。桌面构建与任务专项 10 项通过。
窄窗首次展开复验。GPUI 第一次 prepaint 建立水平视口后再请求滚动；同一 15 会话夹具、640×700 逻辑像素、150%，首次展开无需键盘即完整显示末项 Review。按 Home、Enter 切到首项 Thread 11，SQLite 读回 (1,-111)。新证据 chat-replay-simple/thread-overflow-settled-open.png，保留前次截图以对照修复。原版同场景并排截图待验。
15 会话窄窗双端回放。参考 App 使用隔离 API 数据夹具，ThreadSwitcherPill.tsx 与 reference 文件 SHA-256 相同；两端均为 Review/Writer、相同消息与会话顺序、640×700、150%、Daylight。原版打开时 DOM 焦点为末项 Review，双端均滚到末项，Home 后均显示 Thread 11。evidence/thread-strip-open-pair.png、evidence/thread-strip-home-pair.png 左原版右 GPUI。视觉差异仍可见：原版在同一圆角容器内显示身份、标签和新建入口；GPUI 标签区域较窄，新建按钮在容器外，消息上方缺日期行。暂不计入视觉通过数。
展开的新建入口与标签宽度。GPUI 将同一个新建按钮随展开状态移入横向选择器末端。640×700、150%、15 个会话重新回放，双端均能看到 Review notes、Planning、Review 及紧随其后的加号；见 evidence/thread-strip-inline-new-pair.png。圆角外框、日期行及首次发送前的草稿生命周期仍有差异。桌面构建、10 个任务模块测试通过。
更正上一组并排截图的日期行判断。原版 Review 首条消息使用 1750000000000，原 GPUI 切换器夹具缺少 message_order.at_ms。将隔离 SQLite 首条记录设置为相同时间戳，重建并回放后双方均显示 6月15日周日 23:06，见 evidence/thread-strip-timestamp-pair.png。现有 transcript_stamp 桌面测试通过，覆盖跨午夜及 15 分钟边界；该证据复核日期文本，不覆盖整体像素布局。
多会话简洁页头改用共同的 39 逻辑像素高圆角外框，将身份、切换器和展开的新建入口合并显示。对照 ThreadSwitcherPill.tsx / elevated.ts，重新构建、打开 15 会话窄窗并按 Home、Enter 后 SQLite 选中 -111。evidence/thread-strip-frame-pair.png 同数据同时间戳，左原版右原生。标签形状、溢出边缘渐隐及空白会话生命周期尚待验收。
会话长标题：对照 ThreadSwitcherPill.tsx 的 CHIP 与折叠态标题宽度，GPUI 展开标签圆角、高 28、宽上限 168、正文上限 144 逻辑像素，折叠标题上限 180。首次回放发现正文跨标签重叠，限制正文宽度后重新构建。640×700、150% 真实窗口可悬停查看完整英文长标题，方向键与 Enter 选中后 SQLite 读回 -21。见 chat-replay-simple/long-title-open.png、long-title-closed.png。长标题同数据原版截图及边缘渐隐仍待验。
长标题双端回放，640×700、150%、Daylight、15 个会话及相同时间戳。参考版实际 DOM 测量 Planning 长标题标签宽 168、文字区宽 144、完整文本宽 424 CSS 像素，首次展开焦点为 Review。GPUI 同长度上限并保留悬停全文。evidence/thread-strip-long-pair.png 左原版右 GPUI；放大可见原版显示省略号，GPUI 文字在边界裁切，滚动边缘也尚无渐隐，未计入视觉通过数。
长标题省略号复验。展开列表使用 GPUI line_wrapper 以 13px 字体和 144px 正文宽度截断，保留完整 tooltip。相同长标题、640×700、150%，真实窗口可见 Planning for the next…，Left、Enter 后 SQLite 选中 -21。对照 evidence/thread-strip-ellipsis-pair.png；列表边缘渐隐仍待验，未计入页面整体验收。
横向标签滚动渐隐。对照 ThreadSwitcherPill.tsx 的 LIST_FADE 与 HeaderThreadTabs.tsx 的 edgeFade，在 GPUI 绘制阶段读取真实水平偏移；越界内容超过 1 逻辑像素的一侧渐隐 40 像素，极窄时限制为视口一半。640×700、150%、15 会话：打开到 Review 时左边渐隐；Home 后右边渐隐，Enter 选中 Thread 11，SQLite 为 -111。两端并排图 evidence/thread-strip-fade-end-pair.png 和 thread-strip-fade-home-pair.png。桌面构建、任务专项 10 项测试通过。
首次发送前空白会话基线。原版真实 App 搭配隔离 API 夹具，展开 Review 切换器点击加号后标题变为「新建对话」，document.activeElement 为 TEXTAREA，拦截到的非 GET fetch 写请求数为 0。截图 evidence/blank-before-first-send-reference.png。NexMind 的 quick_task 当前直接调用 create_project_task，既有桌面回放读回新会话 -1。两个新增 conversations 验收场景均待实现。
首次创建失败的持久化边界。src/projects.rs 新回归在新任务及项目绑定已写入、切换选中项时，用 SQLite 临时触发器拒绝更新。关闭并重开数据库后验证任务数、项目绑定数、原选中项；重试仅增加一个任务且项目与选中项均正确。cargo test --lib projects::tests 三项通过。此项仅验证 create_project_task 事务，GPUI 的延迟创建及首次发送尚待接入。
GPUI 文本私聊延迟创建。quick_task 暂存 Bot、项目和独立输入框；首次非空提交才调用 create_project_task 并进入既有 send_draft。与 blank-before-first-send-reference.png 对照，真实 Windows 加号、输入及 Enter 回放：输入后 direct_threads 仍 16，task_selection 仍 (1,1),(2,2)；提交后 17 条，选中 (1,-1)，消息精确读回 (-1,blank-replay-text)。首轮发现 Enter 混入尾换行，改为独立键盘动作后复验通过。证据 blank-first-draft-native.png、blank-first-sent-native.png。项目事务测试 3 项通过。暂存引擎设置、附件、Live 和草稿页视觉交互仍待验。
首次发送创建失败再试，桌面实测。隔离 SQLite 触发器拒绝创建，Windows GPUI 保留正文与输入焦点，提示创建失败、草稿已保留及可重新发送；任务数仍为 16，选中项仍 (1,1),(2,2)。解除故障后仅再按 Enter 一次，任务数为 17，选中 (1,-1)，同一正文只在 -1 下读回一条。证据 evidence/blank-create-failure.png、blank-create-recovered.png。桌面构建和项目模块 3 项测试通过。
空白会话离开及进程重启的 GPUI 回放。在 Review 主会话输入 original-private-draft，进入新建对话输入 transient-only，点击返回立即恢复原草稿。再次新建、输入另一段正文并正常关闭，使用同一 SQLite 目录启动新桌面进程；界面回到 Review，bot_drafts 仅有 (1,original-private-draft)，两次打开空白页前后 direct_threads 仍为 16，task_selection 均为 (1,1),(2,2)。另一次无原草稿回放重启后 bot_drafts 为空。截图 evidence/blank-original-held.png、blank-return-original.png、blank-restart-original.png。暂存设置、附件、Live 的剩余验收独立保留。
空白私聊身份与输入区。对照 ChatEmptyState.tsx，在 GPUI 使用该 Bot 的头像、名字、简介或默认提示，输入框显示收件机器人，输入非空正文后出现发送按钮。640×700、150%、Daylight 双端见 evidence/blank-identity-pair.png。输入后 Enter 真实提交只新增一个会话、消息精确读回，见 blank-identity-typed.png。空白页顶栏、附件和 Live 入口仍待对照。
空白会话附件初步接入。GPUI 原生多选文件对话框、待发送路径列表和移除按钮支持纯附件首发，取消或离开后以输入框实体区分会话。真正发送时同一 SQLite 事务创建任务、项目绑定、选中项及附件内容。projects::tests 验证第二个文件缺失时整个任务与首个 BLOB 回滚，补回后重试一次，删除源文件后仍能将两个附件以空正文入队；4 项通过，桌面编译通过。当前按发送时的源文件内容导入，选择时快照及真实文件对话框到引擎的回放待验。
空白会话附件快照。参考 composer-attachments.ts 在选择后保留上传结果路径。GPUI 在后台线程限量流式复制至草稿专用临时文件，文件选择尚未结束时提示等待；移除、离开或提交后释放相应快照。新回归在选择后覆盖并删除原文件，创建会话并从 SQLite 验证原始文件名及字节，释放快照后临时文件消失。5 项项目模块测试通过。真实系统对话框到引擎读取仍待实测。
空白会话纯附件首发，Windows 原生文件对话框实测。打开 Review 空白页，实际点击加号并在 #32770 文件选择器选中 Project-notes.txt，回到输入区后确认 16 个会话及原选中项未变、draft_files 为零。删除源文件并直接 Enter，数据库增加一个会话，活动项为 -1，draft_files 精确读回原始文件名与 Original snapshot 5821，sent_files 有一条附件路径。见 evidence/blank-file-picked.png、blank-file-sent.png。已验证桌面到发送记录；真实引擎读取文件字节尚待验。
首发附件真实模型双路径。Windows 原生对话框选定后删除源文件，首发到 workbuddy/hy4flash-free。PNG 文件名 Card.png，随机六位字符只画在图中：真实回复 1F4603 与随机标记一致，job_runs completed/done，证据 evidence/blank-image-model-read.json。相同操作发送 Project-notes.txt，随机串仅存文件内；SQLite 已保存正确字节，但真实模型回复当前工具无法读取附件，未返回标记。普通文本附件引擎读取未通过，不计入通过数。
HTTP 普通文本附件修复。参考 host-file-tools.ts 的 read_file 名称，当前仅开放本回合所属会话已发送附件的 SQLite 内容，UTF-8 单次返回上限 64 KiB。Windows 对话框选 Project-notes.txt、删除源文件后首次发送，workbuddy/hy4flash-free 正确回复仅在附件内的 TEST-c993757d6a53，completed/done，证据 evidence/blank-file-model-read.json。附件模块 9 项测试通过，含外会话附件及相对路径拒绝。原版更大文件与 encoding 参数仍待核对。
对照 host-file-tools.ts 的 HOST_FILE_READ_LIMIT 与 wanted，当前会话附件 read_file 支持省略 encoding 或 utf8，以及标准 base64。SQLite 在返回 BLOB 前按字节数拒绝超过 10 MiB 的文件。附件专项 9 项通过，含二进制 00 FF 编码 AP8=、非法 UTF-8 提示、恰好 10 MiB 成功、超一字节失败及外会话拒绝。此处为工具实现回归，未用真实模型传输 10 MiB。
二进制附件真实模型回放。Windows 文件选择器在空白私聊选入 sample.bin（18 字节，含 FF、00 及随机 UUID），确认未提前建会话后删除源文件。首发请求仅指定 read_file 的 base64 编码，workbuddy/hy4flash-free 回复 /wDT055RTUdAo73JjlBPM4Wb，与本地对完整原始字节编码的结果逐字符相同，job_runs completed/done。证据 evidence/blank-binary-model-read.json。本项验证小文件真实传输；10 MiB 上限仅为工具层实测。
空白私聊图片批量选择。按参考 composer-attachments.ts 的 fitImagesToSlots，在合并选择结果时按顺序保留可用图片，按 10 张、40 MiB 总量限制列出被排除的文件名，非图片仍可添加。附件回归覆盖第 11 张、移除释放名额、满额仍可附文本、恰好 40 MiB 后再加 1 字节。附件专项 10 项通过，桌面编译检查通过；系统多选窗口超限提示尚待回放。
Windows 原生多选实际选择 slide-00 至 slide-10 共 11 张 PNG 及 Project-notes.txt。超限提示列出 slide-10.png，选择后 SQLite 尚未创建新任务。首次回放暴露窄窗附件列表挤出输入框，改为可换行且限高滚动的列表，重新构建并实测输入框可见。删除全部源文件、Enter 首发后 SQLite 读回前 10 张及文本共 11 个发送路径，新会话数增加 1。截图 evidence/blank-limit-picked.png。本项验收数量限制；总字节边界另有库测试。
图片名额释放与二次选择的 Windows GPUI 回放。满额时从草稿移除 slide-00.png，重新打开文件对话框补选刚被拒绝的 slide-10.png，首次发送前会话数与选中项不变。删除全部源文件并发送，SQLite 按顺序读回 slide-01 至 slide-09、Project-notes.txt、slide-10.png，恰好 11 条发送路径，一个新会话。截图 evidence/blank-replace-image.png。
空白私聊审批草稿。对照 new-chat.ts 的 held.updateTask，新增 GPUI 会话审批选择，支持继承、请求批准及完全访问。只有首次提交才在建任务和附件导入的同一事务应用单会话设置，沿用既有审批校验。回归验证附件导入失败后审批记录数为零，重试写入 ask 并重开数据库，机器人仍为 full；项目模块 6 项通过。真实引擎权限效果、入口条件和原版高级模式仍待验收。
空白会话审批入口复核。ComposerPlusMenu.tsx 和 Composer.tsx 将审批放在加号菜单，仅在会话模式偏离 Bot 默认值时额外显示当前模式标签。GPUI 空白输入区现由加号进入添加附件或审批子菜单，例外标签可直接重新选择；持有旧菜单再切换会话不会修改新草稿的审批。桌面编译检查通过。原版不同驱动的选项集、真实菜单回放及引擎权限结果仍待验。
简洁空白私聊审批菜单 Windows 回放，640×700、150%。实际从加号悬停审批方式、点击请求批准；此时显示例外标签，SQLite 的 task_approval_modes、bot_approval_modes 均为空，16 个会话不变。直接输入并 Enter，读回 (-1,ask)、机器人表仍空，消息在新会话 -1 下仅一条。见 evidence/blank-approval-sub.png 及 blank-held-ask.png。验证到桌面选择与首次提交写库，实际引擎请求审批另验。
空白私聊首次发送的 Codex 审批真实回放。隔离 SQLite 未配置 Magpie，已登录本机 Codex CLI。先从加号选择请求批准，再首次发送测试输出命令请求。新会话 -1 的审批为 ask、Bot 审批表为空，真实 CLI 请求命令审批，GPUI 展示命令、目录、原因、拒绝与允许一次。实际点击拒绝，数据库 decision=deny，CLI 回合 outcome=done，助手仅回复 DENIED。证据 evidence/blank-codex-request.png、blank-codex-decision.png。本项为 Codex 首发拒绝路径。
空白私聊首发模型。参考 new-chat.ts 的 held.setModel，桌面 projects.rs 按目标 Bot 引擎发现模型，选择后焦点回到输入框。src/projects.rs 在首次发送建会话的事务中保存会话模型；项目测试 6/6 通过，覆盖附件失败回滚模型、重试重开及 Bot 默认值隔离。桌面编译通过。本条仅登记实现和 SQLite 结果，模型菜单双端布局、实际请求所用模型及引擎切换仍待回放。
空白私聊模型列表刷新。对照 ModelPicker.tsx 的 refreshModels、loadingInstances、refreshingRef，在 GPUI 菜单中展示发现状态及引擎错误，支持对当前 Bot 重新发现；发现进行中禁止重复刷新，未配置服务时给出提示。项目测试 6/6、桌面编译检查通过。首轮 launch_reply 已核对按会话和引擎范围读取模型；此次为源码核对，菜单及首轮实际请求仍待桌面回放。
空白私聊首发模型 Windows 实测。640×700、150%、daylight，Review 默认 workbuddy/hy4flash-free，在菜单点击 workbuddy/hy4flash 后 16 个会话和 SQLite 当前选择均未改变；直接键入并按 Enter，新会话 -1 持久化 workbuddy/hy4flash。测试用回环转发器仅筛选两个真实 workbuddy 模型，记录首个 POST /v1/chat/completions 的 model=workbuddy/hy4flash，转发真实 Magpie 并收到 HTTP 200，桌面会话写入回复 PICKED。证据 evidence/held-model-menu.png 和 evidence/held-model-reply.png。此回放覆盖原生菜单、焦点及真实 HTTP 请求；双端视觉比较及 CLI 模型选择另验。
空白私聊 Codex 模型及重启续聊实测。隔离 Windows 数据库无 Magpie 配置，Bot 默认 gpt-6.1-terra，从真实 Codex 模型菜单点击 gpt-6.1-sol，首发前仍为 16 个会话。直接键入并 Enter 后 task_models 为 (-1,cli:codex,gpt-6.1-sol)，CLI 完成并回复 PEACH。关闭后重开，自动恢复任务 -1，第二轮只要求复述上一轮的词，回复 PEACH；codex_sessions 中同一 UUID 的轮数由 1 变为 2。两轮模型均直接读取 Codex rollout 的 turn_context，见 evidence/codex-held-turns.json。界面证据 codex-held-model-menu.png、codex-held-model-result.png、codex-held-restart-second.png。引擎和 Bot 默认模型预置于隔离库，此回放覆盖会话级选择。
空白私聊模型入口布局。核对 ChatView.tsx、ModelPickerTrigger.tsx 及 PHONE_LAYOUT，简洁模式宽度达到 768 逻辑像素时，会话模型入口移至聊天页头并展示继承的模型名称。Windows 150% 实际将同一空白会话从 640×700 调至 960×700，再点击页头，菜单展开且输入区保留在底部；截图 evidence/blank-wide-model-menu.png。尚有差异：原版窄窗由 ChatMoreMenu 的模型项打开 Bot 设置，当前窄窗仍有会话模型入口；高级模式工具行、原版图标及视觉并排回放待复验。
窄窗简洁空白私聊改用页头更多 → 模型，按参考 ChatMoreMenu.tsx 打开 Bot 默认模型设置。Windows 640×700、150% 实测输入 DRAFT-742，打开菜单、由 gpt-6.1-terra 改选 gpt-6.1-sol，SQLite 的 Bot 1 默认模型随即更新。Esc 返回同一草稿并恢复输入焦点，会话数保持 16、原有任务选择不变。证据 evidence/blank-more-model.png、blank-more-default.png、blank-more-return.png。此项修正此前记录的窄窗入口差异，整页视觉对照另验。
跨 Bot 打开默认模型设置。detail_content 原先读取后台选中会话的名称和头像，现与模型控件共用 DefaultModel 的目标机器人。实测后台停留 Review，通过 Writer 的侧栏右键新建空白私聊，缩到 640×700，输入草稿并从更多菜单打开模型。面板标题 Writer，改选 gpt-6.1-sol 后 SQLite provider_models 仅有 Bot 2 的 Codex 行；Esc 返回，仍有 16 个会话，两个任务选择不变。截图 evidence/cross-bot-menu.png、cross-owner-default.png、cross-owner-return.png。此回放为两个私聊之间的切换；从频道进入另验。
频道讨论列表 → Writer 空白私聊 → 窄窗模型设置 → 返回频道。首次回放发现频道列表遮挡空白页，缩窄时频道自动切换还会清掉草稿。src/desktop.rs 现仅在离开空白页后切换频道宽窄布局，空白页显示期间暂停后台会话已读更新。修复后 Windows 从 Replay room 右键 Writer 新建私聊、缩窄到 640×700、输入 DRAFT-742、更改 Codex 模型为 gpt-6.1-sol，Esc 回草稿再返回原频道。SQLite 仅 Bot 2 的模型更改，频道 91 指令和目录保持原值，会话数仍为 16。截图 evidence/room-bot-wide.png、room-owner-default.png、room-owner-return.png、room-after-return.png。
简洁模式空白私聊页头。对照 ChatHeadPill.tsx、ThreadSwitcherPill.tsx 及已存固定版本截图，标题改为头像、Bot 名和可展开的会话切换器，空白项使用独立的未持久化状态。Windows 640×700、150% 点击“新建对话”展开，按 Home、Enter 选入真实任务 -111，SQLite 会话数仍为 16。两端 960×1050 原始像素并排图 evidence/blank-head-switcher-pair.png、展开态 blank-head-switcher-open.png。头像区的详情入口、箭头顺序及输入区外观仍有差异。桌面构建通过，项目模块测试 6/6。
页头下拉箭头与原版 ThreadSwitcherPill 顺序对齐：分隔点、截断标题、12 像素箭头。两端等宽 36 逻辑像素的按钮使窄窗标题保持居中。Windows 640×700、150% 再次点击展开并用 Home、Enter 切换任务 -111，持久会话仍为 16。原版和本轮截图见 evidence/blank-header-order-pair.png。头像详情入口及输入区视觉仍待验收。
空白私聊窄窗输入区。对照 Composer.tsx 的 singleRow 与 PhonePlus，在小于 768 逻辑像素的窗口把 44 像素加号移到输入框左侧独立显示，保留附件和审批菜单。Windows 640×700、150% 实际打开菜单、Esc 关闭后点入输入框，输入并按 Enter，真实 Codex 回复 DOCK；16 个会话变为 17 个，首次发送绑定 -1。原版与本次窗口并排图 evidence/blank-phone-dock-pair.png，菜单 blank-phone-dock-tools.png。原版输入区的上下文用量和 Live 控件另验。
空白私聊的上下文用量。参照 ComposerContextMenu.tsx 的 ChatContext 和 idle 条件，复用 Rust 会话上下文菜单，在新会话无消息时显示为什么暂无读数、禁用压缩和开始新的上下文。Windows GPUI 实测打开后 SQLite 仍有 16 个会话及相同选择，Esc 后点击输入并 Enter，真实 Codex 回复 DOCK，增加一个任务 -1。证据 evidence/blank-context-empty.png。本次验证首发前空态，Live 另验。
Live 开源范围复核。新增 VOC02–04，分别登记空白会话启动、提供商凭据和跨设备通话生命周期。参考 new-chat.ts、CallView.tsx、server/routes/live.ts、live-settings.ts、live-call-record.ts。当前本机语音合成与流式文本已有实现；真实双向 Live 传输、设备权限及新场景仍待验。核对 new-chat.ts 的 LEAVING 时发现例程和团队地图打开后会保留后台空白草稿；已在页面成功打开时释放草稿并使过期模型发现回调失效。桌面编译检查通过，库测试 276 通过、7 忽略，导航桌面回放待验。
Windows 高级模式导航回放。参照 new-chat.ts 的 showRoutines 与 showTeamMap，带有 DRAFT-NAV 草稿的空白私聊分别进入例程与团队地图；返回原聊天可见原消息，再次新建私聊输入框为空。隔离库仍有 16 个会话，消息历史没有测试草稿。证据 evidence/blank-nav-routine-return.png、blank-nav-map-return.png、blank-nav-after-map-new.png。回放发现地图卡片总按 HTTP 范围显示模型，现按 Bot 当前引擎查询。实测 Review 显示已选 Codex gpt-6.1-terra，Writer 保留原模型 gpt-5.4，截图 blank-nav-map-model-fixed.png；地图专项 3 项通过。
团队地图修改 Bot 默认模型。GPUI 的地图及窄窗入口统一按目标 Bot 读取数据库默认值、清空上次搜索词并加载引擎列表；跨引擎打开或关闭面板时丢弃过期发现结果。Windows 实点 Review 卡片上的模型，自动列出本机 Codex 模型，选择 gpt-6.1-sol 后重开团队地图，Review 显示新模型、Writer 仍为 gpt-5.4。SQLite provider_models 读回 (1,cli:codex,gpt-6.1-sol)，16 个会话不变。证据 evidence/map-auto-options.png、map-auto-reopened.png。桌面构建及地图专项 3 项通过。
6.19.4 与模板继承边界。固定版 server/package-export.ts 的个人模板过滤全部 room-goal，部门模板只保留属于导出频道的目标。修复前 Rust 仅排除有频道目标，回归实测个人模板错误导出 2 个例程而预期为 1。src/bot_template.rs 改为检查已解码目标类型，部门导出继续通过单独的频道映射处理频道目标。个人与部门模板导出、重新导入回归均通过，模板模块 10/10，桌面编译检查通过。本项为 SQLite 与模板格式验证，未新增桌面通过计数。
模板例程计划往返。参考 server/package-export.ts 的 portableSchedule 与 package-import.ts，修复预计时长此前被固定为 30 分钟的问题。例程定义、模板导出与导入共享 SQLite 时长；兼容已有预计时长和无时长的旧库，普通保存按原版舍入并限制在 5–240 分钟。回归经实际库导出与重新导入，验证 85 分钟及暂停状态、America/New_York 的 cron、间隔的星期/时间窗/截止时间，缺省时长为 30。桌面全目标编译检查通过。timeoutMinutes 及重叠执行策略仍待实现，模板预计时长不代表运行超时。
工作区备份中的目标例程。对照 reference/server/team-backup.ts，src/team_backup.rs 保留 room-goal 类型及可选 groupId，目标频道或负责人关联已失效时跳过并写入警告。src/backup_file.rs 校验频道与负责人归属，src/backup_restore.rs 将频道和 Bot 键分别映射到本次恢复的新 ID。SQLite 回归向已有工作区连续恢复两次，核对个人目标没有 groupId、频道目标指向各自的新频道、均暂停及再次导出可读。注入最后一个频道目标写入失败，确认已插入的机器人、频道及例程全部回滚。该验证覆盖备份文件与真实数据库，未涉及桌面文件选择器。
工作区备份 v1 间隔调度。reference/server/team-backup.ts 将例程经过 shared/team-backup.ts 的 parseTeamBackup，interval 对象仅输出 everyMinutes、anchorAt 和 type，cron 不是 v1 可表示的类型。修正此前遇到星期/时间窗/截止日会中断整份导出的差异，并统一 JSON 和文件导入的解析。源 SQLite 中保留限制，备份导入独立库后得到已暂停的基础间隔计划。backup_restore 的数据库往返和 cron 拒绝用例已验证。此处格式限制仅适用于工作区备份 v1，模板的可移植计划另验。
Windows 桌面团队导入回放。隔离库从 2 个机器人起步，经侧栏添加入口和系统文件选择器读取包含一条导出警告的测试备份。确认页显示 4 个机器人、2 个频道、2 个例程及原警告，确认前数据库仍为 2 个机器人。点击添加团队后，SQLite 中 Private audit 与 Room audit 均归属新 Bot 3，均暂停，分别恢复个人目标和频道 1 目标。见 evidence/backup-warning-preview.png 与 evidence/backup-warning-imported.png。固定版 server/team-backup.ts 在导出文件保存 warnings；此次确认页展示是 NexMind 的交互，未取得原版同屏对照。backup_restore 专项 3/3 通过。
UI01 指示超限。对照 SoulField.tsx 和简中 bytesOver 文案，修复 GPUI 字节计数的千位分组、右对齐和未保存状态说明。Windows 隔离库预置 23,999 个 ASCII 字节，真实输入“测试”后呈现红色边框及“24,005 / 24,000 字节 — 未保存”，SQLite 读回仍为原长度。桌面构建通过，见 evidence/chat-replay-simple/soul-over-limit.png。本次仅覆盖超限状态，整体页面视觉仍待验。
UI01 指示从超限恢复。沿用同一 GPUI 输入框，在 24,005 字节状态按两次退格再键入 ASCII 感叹号。实测红框及超限计数消失，SQLite 恢复保存，读回 24,000 字节并包含本次感叹号。对照 SoulField.tsx 的 change/soulPatchFor 分支，见 evidence/chat-replay-simple/soul-limit-recovered.png。另运行 bot::tests::profile_limits_copy_and_recovery 验证 8,000 个三字节汉字、超限拒绝和重开数据库后的资料恢复，1/1 通过。
SK02 复制边界。固定版 src/state/store.tsx 的 duplicateBot 经 restrictedCopyRequest 创建后仅 PATCH src/lib/bot-duplicate.ts 的 duplicateBotProfile。语音选择及记忆启用标记均未传给副本。修正 src/bot.rs 的重复继承，保留源记录。两个 Rust 回归通过，覆盖副本使用默认语音、默认启用记忆、空私聊及源设置保持。此处仅验 SQLite，模板、备份及 GPUI 整体验收保持独立。
SK02 侧栏复制实测。固定版 duplicateBotProfile 保留 modelSelection（含 instanceId）。修复 Rust 复制了端点模型却遗漏当前 CLI 引擎的问题，在复制事务内设置副本引擎。Windows 高级模式实际右击 Writer 并选择复制，自动选中 Writer copy，输入框指向副本。隔离 SQLite 读回副本 3 的 scope 为 cli:codex，源有 36 条消息、副本为 0，源的自选语音和禁用记忆标志仍只属于源。桌面构建及重开数据库的复制回归通过。见 evidence/writer-copy-menu.png、evidence/writer-copy-empty.png。原版同条件截图仍待验。
SK02 双端回放。原版真实 App 和侧栏组件配合隔离 HTTP fixture（模拟创建和 PATCH 响应），NexMind 使用 GPUI 和真实 SQLite。两边均在 2304×1296 明色窗口右击 Writer 并复制，均打开 Writer copy。原版菜单标签为“复制”，已修正原生文案。并排截图左原版、右 NexMind，见 evidence/writer-copy-pair.png 和原版菜单 writer-copy-original-menu.png。原版副本位于列表顶部，空聊展示头像、名称和开始对话提示；原生副本在列表底部且消息区空白。两边源 Review 首条消息长度不同，原版未验证真实服务写入。视觉验收保留。
SK02 复制后私聊空态修复。根据 ChatEmptyState.tsx，在空闲且无消息的私聊绘制 64px 身份图、名称和资料描述，描述为空时使用开始对话提示。草稿和已有私聊共用原生布局。Windows 重新从 Writer 侧栏复制，标题、提示的位置与原版对照见 evidence/writer-copy-empty-fixed-pair.png。源 36 条消息、副本 0 条及 Codex 引擎读回通过。原生副本的字母头像、排序以及高级模式名称原位编辑仍有差异。
SK02 副本顺序。参考 server/store.ts 创建时 unshift 并持久化，src/state/store.tsx 的 botAdded 同样前插。GPUI 创建与复制即时更新到首个未置顶位置，SQLite 触发器同步前插，旧库升级保留已排好的 slot。Windows 实点复制后侧栏顺序为 Writer copy、Review、Writer，与原版副本首位一致，见 evidence/writer-copy-order-pair.png。库测试 277 通过、7 忽略，另补旧触发器迁移回归 1 项通过。头像和高级模式名称编辑仍待验。
SK02 新机器人身份图。复制或新建后，GPUI 在选择私聊前同时读取已提交的侧栏顺序和吉祥物资料。实测 Writer copy 第一次显示时侧栏、标题与空态三处均显示鼠标形吉祥物，源 36 条消息、副本 0 条及 Codex 引擎读回通过。见 evidence/writer-copy-mascot-pair.png。原版截图使用固定青色数据，实际开源 bots-create.ts 新建入口按 freshLook 选择尚未使用的颜色；本次未验收随机配色。
SK02 初始配色。参照 server/bot-look.ts，以十种开源起始颜色为候选；SQLite 插入事务优先选未穿戴颜色，用尽后从全部候选随机选取。旧机器人保留原配色；外观导入、模板、备份和 GPUI 均读取有效颜色。测试创建与复制共 11 个机器人并重开库，前十种互异，最后一种来自同一候选集且重启保留。Windows 实点复制两个蓝色机器人中的 Writer，副本实测为红色，见 evidence/writer-copy-starter-color.png。库测试 279 通过、7 忽略，桌面构建通过。显式新建外观入口仍须单独复验。
SK02 显式初始颜色。参照 bots-create.ts 的 askedSettings，创建 HTTP 请求支持 settings.color，顶层 color 优先。实测 silver 与 chrome 两项随机池外合法颜色，201 响应立即返回所选颜色；无效颜色 400 且无新记录。终止并重启独立 Axum 进程后读取 /api/mcp/fleet/bots 与 SQLite 相符。证据 evidence/color-create-restart.json，随机配色回归通过，服务和桌面构建通过。显式 mascotBody 等其他外观字段仍需验收。
SK02 显式吉祥物形状。对照 phone-protocol/src/mascot-bodies.ts、bots-create.ts 和 store.ts。实际创建十种合法 mascotBody，未指定颜色时读回原版创建序号轮换色；非法 octagon 返回 400。重启服务后 fleet 接口逐项读回形状和颜色。另创建指定紫色的 star，停止服务再从 GPUI 打开，侧栏、标题与空态均显示紫色星形。见 evidence/mascot-body-create-restart.json 和 evidence/explicit-star-desktop.png。服务和桌面构建通过，备份专项 3/3 通过。其他九种形状尚未逐一进行双端视觉回放。
SK02 显式形状和颜色的可移植性。固定版 server/package-export.ts 与 package-import.ts 成对传递 appearance.color 和 mascotBody。新增 explicit_look_survives_template_install_and_backup_restore，从本地资料创建紫色 star，将个人模板和团队备份分别导入两个空库，重新打开两库，均读回 star/purple。专项 1/1 通过。结合十色用尽、真实 API 重启、GPUI 复制与星形截图，勾选默认外观子任务；此项仅覆盖颜色与形状。
UI01 高级模式已创建私聊的空态名称。参照 ChatEmptyState.tsx 和 RenameTitle.tsx，原生名称可双击或键盘激活，输入框挂载后选中原文。Windows 中双击 Star 输入 Nova 后 Enter，SQLite 读回 Nova；取消草稿后仍为 Nova。再次双击改为 Vega，点击消息输入框后读回 Vega。截图 evidence/empty-rename-commit.png、empty-rename-blur.png。点击不可聚焦空白区域未触发失焦，仍有差异；空白新建草稿及完整键盘焦点回放另验。
UI01 空态名称点击外部与键盘复验。对照 RenameTitle.tsx 的 onBlur、Enter 与 Space：Windows GPUI 双击后 Enter 保存 Nova，再按 Space 输入 Orion 并 Enter，SQLite 读回 Orion；按 Enter 再次进入编辑，输入 Discard 后 Escape，库中仍为 Orion。双击改为 Vega，点击编辑器内部时数据库仍保留 Orion，随后点击不可聚焦的聊天空白处立即读回 Vega。见 evidence/empty-rename-keyboard-draft.png、empty-rename-background.png。已修复此前不可聚焦区域未提交的差异，未创建的会话草稿仍单独登记。
UI01 高级模式新建私聊草稿。App.tsx 的 newChatBot 保留真实 bot.id，ChatView 经 EmptyChat 使用同一 RenameTitle。GPUI 草稿现复用该名称编辑入口并更新消息输入框收件人。Windows 实点新建对话，预填 Unsaved draft，双击名称、Enter 保存、Space 再次编辑、Escape 取消、点击空白提交；最终数据库名称 Vega，侧栏与新建对话标题同步，输入框仍保留原草稿，direct_threads 总数不变。见 evidence/blank-rename-before.png、blank-rename-result.png。未发送模型请求。
空白私聊创建失败及重试。对照 new-chat.test.ts 的 onError 和建会话重试，在隔离 SQLite 设置仅阻止 direct_threads 插入的测试触发器。Windows 窄窗 GPUI 首发失败后保留完整草稿并显示可重发提示，仍为 16 个会话、原选择不变、该请求消息数为零。撤去触发器并原样重发，已登录本机 Codex 回复 PEAR；再次仅询问上一轮水果，仍回复 PEAR。两次用户输入与两次回复均在任务 -1，最终只有 17 个会话。见 evidence/blank-create-failure.png、blank-create-retry.png、blank-create-retry-context.png。Live 启动仍另验。
VOC03 Live 设置首段。依照 server/routes/live.ts 的严格 PATCH 及 live-settings.ts 的默认值，Axum 和 SQLite 实现 provider、voice、readTypedReplies、idleMinutes 的部分更新。隔离服务实测默认回读、裁去语音名前后空格、1 和 60 分钟边界、无效混合更新整笔拒绝、服务重启后保留，以及切回默认提供商；无凭据时 configured=false。见 evidence/live-settings-restart.json。Azure/自定义端点、Gemini 音色、凭据绑定、桌面设置与真实音频通话仍待验。
VOC03 Live 非秘密端点参数。按 server/routes/live.ts、server/live-call.ts 及 GEMINI_LIVE_VOICE_OPTIONS 实现 Azure 主机范围与部署名、自定义端点与模型名、八种 Gemini 音色及空串清除。真实本地 Axum PATCH 回放涵盖 Azure 中国域名、IPv6/localhost 回环、远程 HTTPS；8 个非法值返回 400。关闭服务重启后核对端点、部署、模型和音色，清空自定义端点、模型与音色后响应省略这些字段。见 evidence/live-endpoints-restart.json。本次仅验证设置，未向提供商发送请求；凭据来源及通话待验。
VOC03 Live 设置读取。对照 routes/config.ts 的 GET /api/config 和 index.ts 的 configStatus，在原有 rooms、profile 旁返回 live，GET 与 PATCH 复用同一字段投影。空库实测首次 GET 返回 5 分钟、自动朗读开启及空语音名，SQLite 设置行数仍为零。PATCH 拒绝 1.5 分钟，接受数值 1.0，并归一化为整数。服务重启后仅用 GET 即读回已保存的自定义端点、Azure 部署和 Gemini 音色，与重启前 PATCH 响应相同。见 evidence/live-config-read-restart.json。本地服务设置读取已测，远程客户端裁剪及真实凭据状态另验。
VOC03 Live 专用凭据。对照 liveSavePatch / usableLiveKey，支持 PUT /api/config 的单字段 live.key。使用独立工作区加密密钥与带目标关联数据的 AEAD，在 SQLite 事务内更新绑定。隔离服务使用随机测试值，设置、同主机换路径、重启后状态读回通过；同主机换端口清除旧绑定，切回原地址仍需重新保存，显式清空成功。响应和证据不含凭据。见 evidence/live-key-binding.json。未建立真实提供商连接，系统凭据源和多字段配置更新仍待验。Webhook 轮换回归通过。
VOC03 同请求切换 Live 端点与专用凭据。对照 routes/config.ts 的 PUT/PATCH 和 liveSavePatch，在一个 SQLite 写事务中合并字段、计算最终目标、撤销旧绑定并写入新密文。隔离 Axum 服务分别经 PUT 和 PATCH 验证从 Azure 切换到 custom；缺少目标与非法超时均整笔失败，原 Azure 设置和可用凭据状态保留。有效请求重启后仍绑定新主机，公共设置 JSON 无 key 字段，专用 /api/live/settings 继续拒绝 key。证据 evidence/live-atomic-update.json。本轮只覆盖 live 配置分节，跨分节组合另验。
VOC03 配置响应与跨分节原子更新。参考 routes/config.ts 返回保存后的配置快照；GET、PUT 和 PATCH 对当前支持的 profile、rooms、live 返回同一结构，专用 Live 设置路由仍返回 live。隔离 Axum 实测同请求设置个人资料、房间超时和绑定凭据；下一次混合请求在最后的 Live 绑定步骤失败，事务回滚，GET 三节与之前逐项相同。只修改空闲时间并重启，前两节保持，所有字段与成功响应一致。证据 evidence/config-combined-restart.json。
VOC03 通话偏好 GPUI。对照 LiveCallSettings.tsx 的 readTypedReplies 及 IDLE_CHOICES，原生对话框提供朗读开关和空闲超时选择；保存过的非预设分钟数也加入菜单。Windows 从工作区菜单打开，取消朗读、选择 15 分钟，关闭再打开，SQLite 和控件值一致。见 evidence/live-prefs-options.png、live-prefs-reopen.png。当前入口在工作区菜单；原版的本机活动通话栏设置入口及偏好在真实通话中的效果仍待验。
VOC03 GPUI 默认音色。对照 LiveCallSettings.tsx 和 phone-protocol/src/live-call.ts，通用列表使用 Marin 默认项并保留未知已存音色，Gemini 独立列表默认 Puck。Fish、ElevenLabs 按原版由代理决定音色，隐藏此行。Windows 桌面先点击 Cedar 并读回 voice=cedar；独立 Gemini 配置预置 cedar 后点击 Kore，SQLite 同时保有 voice=cedar 与 geminiVoice=Kore。截图 evidence/live-default-voices.png、live-gemini-voices.png。桌面构建通过，未建立通话，未听测音质。
VOC03 GPUI 提供商切换。对照 LiveProviderSettings.tsx 的六项提供商及顺序，工作区实时通话设置中可直接选择。Windows 在同一弹窗依次切换 Gemini、Fish、ElevenLabs、自定义、Azure、OpenAI，每一步读回 SQLite provider；Gemini 显示 Puck，Fish 隐藏工作区音色但保留朗读与空闲选项。截图 evidence/nav-provider-menu.png、live-provider-gemini.png、live-provider-fish.png。Azure 与自定义端点的桌面输入表单及真实通话仍待验。
VOC03 GPUI 端点表单。按 LiveProviderSettings.tsx 的 EndpointForm，在 Azure 与 custom 下显示相应地址与部署/模型输入框，改动时显示保存。GPUI 与 Axum 共用地址、模型和部署校验。Windows 实点两个提供商，输入不完整 https:// 与有效模型后提交，SQLite 未写入任一字段；补全地址后两字段同时保存。见 evidence/live-target-invalid.png、live-target-saved.png、azure-target-saved.png。服务与桌面构建通过，并重新运行端点及凭据原子切换 HTTP 回归；未在桌面表单进行真实提供商通话。
UI01 首组回放的分隔线复核。在已归档的 writer-anchor、detail-anchor、closed-anchor 并排原图上逐半帧测量（每端 2304×1296，物理 y=550）。侧栏底色均延伸至 x=417，聊天主体从约 x=420 开始；打开详情时两端聊天背景均延伸至 x=1823，详情占右侧约 480 物理像素，原版边界过渡至 x=1826，原生至 x=1825。关闭后该处恢复连续聊天背景。固定采样点及 RGB 见 evidence/chat-replay-simple/anchor-divider-samples.json。此复核只证明已存三帧的几何位置，键盘焦点沿用单独回放记录。
VOC03 键盘提交。对照 LiveProviderSettings.tsx 的 EndpointForm.onSubmit，原生 Azure 与自定义端点的两个输入框均订阅 PressEnter，读取当前两个字段并复用保存按钮的校验和持久化入口。desktop 编译检查通过；Enter 的桌面回放待验，未增加通过计数。
VOC03 Enter 桌面复验。Windows 144 DPI、2304×1296，Azure 和 custom 各用独立 SQLite 工作区。先输入 https:// 和有效部署名或模型，在名称框按 Enter 后读库确认名称仍未写入；补全 URL，在地址框按 Enter 后读回两项，与输入完全相同。每次均从工作区菜单打开原生弹窗，回放过程中没有点击保存。截图 evidence/azure-enter-invalid.png、azure-enter-saved.png、live-enter-invalid.png、live-enter-saved.png。此项补充现有场景的键盘证据，真实通话仍待验。
VOC03 端点说明。参考 LiveProviderSettings.tsx 的 EndpointForm 和语言资源，Azure 与 custom 在名称输入框下显示默认部署或模型、更换服务或主机后的密钥要求；custom 另列协议路径与本机明文 HTTP 限制。Windows 隔离配置分别打开两个表单并留存 evidence/azure-endpoint-help.png、live-endpoint-help.png。desktop 构建、speech 两项测试通过。
6.1.4e 高级模式分段回复。对照 ConversationalReply.tsx 与 styles.css 的 .reply-bubble，流式预览与历史段落共用原生样式，高级模式采用 20px 圆角、16×10px 内边距、16/24 排版、576px 宽度上限及前景色 8% 底色。Windows 在高级模式打开 Writer 的持久化回复，截图显示开头、列表、带空行代码块及结尾四个气泡。见 evidence/reply-segments-advanced.png。desktop 构建及 markdown_view 两项测试通过；高级模式流式动画与原版同帧视觉核验待补。
6.1.4e 流式 Markdown。按 ChatView 与 ConversationalReply 的 ChatMarkdown 路径，GPUI 预览按段复用历史消息正文渲染，已解析的段在后续增量到达时保留；多行代码块预留可读宽度。Windows 桌面使用隔离的 SSE 协议回放，在未结束的流内渲染两项列表及未闭合的代码块，放行第二个增量后核对 SQLite 全文及最终画面。证据 evidence/reply-markdown-partial.png、reply-markdown-finished.png。真实提供商流式时序及双端动画仍待验。
6.1.4e 真实 HTTP 模型桌面回放。隔离工作区的 Writer 启用分段回复，指定本机服务实际列出的 workbuddy/hy4flash；GPUI 发起回合并在 SQLite 最终消息出现前取得 12 帧，保留的中途帧可见两段尚未完成的回复和停止按钮。读回最终机器人正文含请求标记 MAPLE76。见 evidence/workbuddy-stream-5.png、workbuddy-reply-final.png、real-reply-workbuddy.json。此回放补充真实服务与原生桌面的证据，原版同时序入场动画对照仍待验。
6.1.4e Unicode 分段边界。直接执行固定版 packages/phone-protocol/src/reply-style.ts，并在 src/markdown_view.rs 用相同输入断言四段完整正文。单独的 U+FEFF 分隔段落，列表标记和围栏后的 U+FEFF 作为空白，引用内的 U+0085 保留。Node 原版断言、Rust markdown_view 测试及桌面编译检查通过。此项只涉及解析，不改变动画验收状态。
6.1.4e 单段到多段的流式切换。参考 ChatView.tsx 的 split 条件和 formatted-reply.ts。原生高级模式在收到第一段普通文本时沿用普通消息气泡，第二段有正文后才进入分段布局。Windows GPUI 使用隔离 SSE 分两次暂停同一回合，保存 evidence/stream-one-plain.png 和 stream-two-segments.png，并在结束后检查 SQLite 全文。桌面构建及 markdown_view 测试通过；此回放未测入场动画。
6.1.4e 高级单段块级 Markdown。固定版 formatted-reply.ts、styles.css 对普通正文及表格应用不同宽度。GPUI 流式和历史消息现在共用文档宽度选择，普通模式 704px/88%，宽模式 1024px/94%，全宽 96%，表格仅受比例限制。Windows 隔离 SSE 回放中单段列表在生成、完成及切换到其他机器人再返回后保持文档底色和列表格式，SQLite 正文已核对。见 evidence/advanced-list-stream.png、advanced-list-final.png、advanced-list-reopened.png。该回放仅覆盖标准宽度的列表。
6.1.4e 高级表格三档宽度回放。Windows 2304×1296，同一 Writer 数据，各自在 Maple 行暂停流式响应，再追加 Oak 行并核对最终 SQLite 正文。六帧 evidence/table-{standard,wide,full}-{stream,final}.png，边线像素采样见 advanced-table-width-samples.json。标准档采样宽度均为 1251px，宽档由 1711px 变为 1652px，全宽档由 1748px 变为 1652px；后两档在保存后有收窄，仍待校正并与原版同帧对照。
6.1.4e 表格完成时横向跳变复验。ChatView.tsx 的正文、操作区和时间处于同一行；GPUI 高级文档的流式行现在也预留反应、朗读和时间宽度。相同 Windows 窗口重跑三档，Maple 中途帧至追加 Oak 的完成帧，边线起点和长度均不变：标准 x650 宽1251，宽与全宽均 x452 宽1652。证据 row-{standard,wide,full}-{stream,final}.png、advanced-table-row-widths.json（长度、起点 x、采样 y）。三档 SQLite 最终正文断言、桌面构建及 Markdown 模块测试通过。固定版同帧宽度仍待实测。
6.1.4e 固定版高级表格宽度对照。通过参考 App 的隔离数据入口加载与 NexMind 相同的 Tree/Count、Maple/12、Oak/24 表格，Daylight、1536×864、DPR 1.5，逐档应用参考版 chat-width.ts。DOM 表格宽度分别为 702、1022、1042.03125 逻辑像素，即 1053、1533、约 1563 物理像素；原生最终帧边线长度为 1251、1652、1652，仍分别宽约 198、119、89px。三张并排截图 evidence/table-reference-pair-{standard,wide,full}.png。参考版用独立单条历史消息测宽，两端历史上下文和垂直位置不同，仅用于表格横向几何对照。
6.1.4e 已测参考 rich-table 容器三档宽度为 704、1024、1044 逻辑像素，内部 table 双侧各少 1px。GPUI 在标准与宽档对短表应用正文阅读宽度，保持卡片可用宽度约束。相同 Tree/Count 的修正后三档并排图见 table-fit-pair-{standard,wide,full}.png，流式和最终实际边线见 table-fit-samples.json。全宽档的操作区布局及内容超宽表格的自适应仍需对照。
6.1.4e 高级私聊回复操作区。参考 ChatView.tsx botActions 与 MessageActions.tsx 的 size-7，机器人消息提供 28px 回复和复制入口，与右键菜单共用处理函数。全宽档重跑相同表格，流式与保存后边线均 1568 物理像素；与固定版约 1563px 相差约 5px（此前约 89px）。证据 evidence/table-actions-full-stream.png、table-actions-full-final.png。桌面构建、Markdown 模块测试通过；本轮仅测布局，新入口的点击与键盘焦点待实测。
6.1.4e 高级私聊行内回复和复制已实点。Windows 隔离工作区，在 Writer 历史消息上悬停显示四个操作，点击复制后逐字比较系统剪贴板与 SQLite 消息（含换行、列表及代码围栏，统一系统换行符）；点击回复后未经再次点击直接输入 ReplyFocus76，输入框显示对应文字，引用栏显示 Writer 和所选消息摘要，并提供取消引用。截图 evidence/inline-actions-locate.png、inline-actions-reply-focused.png。未发送测试草稿。
6.1.4e 高级私聊用户消息行内操作。对照固定 ChatView.tsx 的 user MessageActions，原生在用户气泡左侧提供回复和复制，沿用已有引用与剪贴板处理。Windows 隔离工作区实点复制，系统剪贴板与样本正文 Show the review. 一致；点击回复后出现“回复 你”，摘要为同一消息，直接键入 SelfQuote76 进入输入框。见 evidence/inline-self-locate.png、inline-self-reply-focused.png。桌面构建通过，尚待双端纯键盘回放。
6.1.4e 键盘初查。鼠标移出消息区后从输入框逐次按 Tab，回放尚未看到行内回复和复制按钮随键盘焦点显现。恢复已通过鼠标回放的实现，键盘焦点样式仍待修复和双端验收。Windows 库测试 280 通过、7 跳过。
6.1.4e 高级私聊键盘验收。原版 MessageActions 按悬停或焦点呈现回复和复制。当前原生高级模式采用常显的 ghost 按钮，避免 Tab 落在透明控件上，键盘焦点框可见。Windows 隔离工作区在指针移出消息区后，Tab 到自己发送消息的复制按钮，按 Enter 并从系统剪贴板断言 Show the review.；Shift+Tab 到回复，按 Enter 后无需点击输入框即可键入 KeyboardReply76，引用仍指向原消息。见 evidence/inline-keyboard-copy.png、inline-keyboard-reply.png、inline-keyboard-composer.png。桌面构建通过；原版按焦点出现的视觉差异及双端键序对照仍待验。
6.1.4e 高级私聊行内操作显示。对照 MessageActions.tsx，鼠标悬停可显示按钮；原生将焦点进出后的刷新推迟到绘制结束，移出指针后按 Tab 时当前操作及焦点框仍立即显示。Windows 实测空闲隐藏、鼠标悬停显示、Tab 聚焦回复及复制、Enter 复制正文、Shift+Tab 后按 Enter 引用并直接输入，焦点离开操作区后像素恢复为空闲。见 evidence/inline-scope-{idle,hover,reply,copy,composer}.png。桌面构建通过。原版与原生的完整 Tab 顺序和分段入场动画仍待对照。
6.1.4e 固定版分段动画实测。隔离 Chrome 直接渲染参考 ConversationalReply.tsx、useReplySegments 和 styles.css，记录三个相同段落的计算样式。会话打开后收到的普通三段回复采用 0/120/240ms 延迟、每段 220ms、cubic-bezier(0.22,1,0.36,1)。早于打开时刻的历史回复、经 noteLiveReplyEvent 和 noteLiveReplyMessage 标记的流式落盘回复、系统减少动态效果三种样本均无入场动画。见 evidence/reference-reply-motion.json。此证据覆盖原版组件，原生实现及同步对照仍待完成。
6.1.4e GPUI 分段入场。对照 reference-reply-motion.json，非流式新消息每段间隔 120ms 开始，在 220ms 内由垂直偏移 6 逻辑像素及透明过渡至最终样式。只在当前会话检测到新 SQLite 消息时建立动画，切回历史时初始化为已展示，前后帧看到流式文字时跳过入场。Windows 隔离回放在 Writer 已打开时从独立 SQLite 连接追加三段；按提交起算约 239、358、473ms 的帧依次可见一、二、三段。切出和重新进入后截图三段均存在。截图 reply-motion-{0121,0239,0358,0473,settled,reopened}.png。Windows 已读取系统动画偏好，关闭偏好时的应用实测、macOS/Linux 偏好接入、精确双端同步时序与流式落盘动画复验仍待完成。
6.1.4e 流式落盘视觉回归。对照固定版 live-reply.ts 对已显示流的标记，Windows 用隔离 SSE 先显示两个完整段落，再单独放行结束信号。修正预览在用户消息后遗漏历史行的间距，旧帧组 reply-motion-stream-sequence.png 保留了 12 个物理像素的下移。复验中一个落盘前裁剪和 SQLite 确认保存后的九次采样在气泡区域逐像素相同，覆盖约 0 至 948ms，未观察到消失、重播或位移。见 reply-motion-stream-aligned.png 及同名 JSON。采样间隔约 100ms，证据范围为隔离 SSE、高级模式和 Windows。
私聊空白会话重复打开。两端以 Daylight、640×700 逻辑窗口、150% 缩放打开 Review，输入 RepeatedDraft76，再经同一机器人会话切换器的加号重新进入。无需点输入框，直接输入 FocusedAgain76，正文连续保留。原版 App 隔离夹具核对 activeElement 为 TEXTAREA、API 写请求为零；Windows GPUI 回放查得会话数 16、选中项 (1,1),(2,2) 不变，关闭重开后 bot_drafts 为空。第二次 GPUI 回放预设请求批准，重复打开后待用标签和草稿均保留，审批表未写入。见 blank-repeat-pair.png、blank-repeat-reference.json、blank-repeat-held-{first,second}.png、blank-repeat-restarted.png。截图匹配输入与窗口，空白页排版与提示仍有差异；异步创建与 Live 仍由另一场景覆盖。
私聊空白会话首发事务。参考 new-chat.ts 先建立线程再应用待用设置、将发送分发至该线程，原生本地将建会话、选中、项目、模型和审批、附件与首条队列消息放进同一 SQLite 事务，成功后唤醒队列。Windows 在隔离库拒绝 bot_queue 插入时，首发保留原草稿，仍为 16 个会话及原选中项，查询确认该正文未写入；撤销触发器后重发一次得到 Codex 的 PEAR，下一轮仍回答 PEAR。四条消息位于同一新任务 -1，最终只有 17 个会话。证据 blank-queue-{failure,retry,retry-context}.png。项目模块 7 项通过，含队列故障时项目绑定回滚的回归。Live 创建与并发设置更新仍待验。
私聊空白会话首发后连续操作。Windows 窄窗隔离 SSE 在首条消息启动后暂缓结束，重复一次 Enter 未产生副本，输入第二条并按 Enter 后，读到唯一排队条目 (-1, Blank second 76)，此时服务只收到首请求。放行后共两次请求，新任务 -1 的四行按顺序为两条消息和两次回复，第二请求携带首轮上下文。会话数 16→17，原版 new-chat.ts 独立延迟创建回放验证两次发送共用一次创建，期间审批应用到相同线程，Live 回调等设置完成才触发。见 blank-double-send-{queued,settled}.png、blank-double-send.json 和 blank-double-reference.json。原生 SQLite 创建提交是同步的，桌面回放覆盖重复 Enter 和首个模型回合忙碌期间后续发送；原生 Live 与等待创建时的设置更新仍待验。
私聊空白会话待用设置首发。对照 new-chat.ts 的 setModel 和 updateTask，Windows 宽窗在空白页通过 GPUI 页头从 fixture-chat 选择 fixture-picked，首发前 SQLite task_models 无记录，选择及会话数仍为基线。按 Enter 后仅创建 -1，模型覆盖随首条消息写入，真实桌面发出的隔离 HTTP 请求 model 为 fixture-picked。见 blank-held-model-{selected,sent}.png 与 blank-held-model-request.json。项目回归同时携带附件、项目、审批与模型，注入入队失败时全回滚，重试后逐项绑定新线程并验证附件可从队列正文解析。7 项项目测试通过。原生 Live 启动等待设置的验收仍开放。
VOC02–04 WebRTC 提议交换。按固定 server/live-call.ts 添加原生 Rust 协议层，为 OpenAI、自定义端点和 Azure 规范化请求地址，使用当前端点绑定密钥提交 SDP、模型及音色，校验应答并拒绝凭据重定向。Windows 本机 Axum 夹具实收自定义路径、请求体及 Bearer 头，返回 SDP；同主机路径切换后的重定向被拒，换主机得到缺密钥结果。Azure 路径规范化单测通过。协议目前由库测试调用，Axum Live 会话控制器、侧带、原生音频和空白会话通话入口还未接入。
VOC02–04 Axum 本地通话信令。对照 routes/live.ts、live-call-controller.ts、index.ts resolveTarget，新增 session、call、call/end；会话必须属于请求机器人，默认使用当前选中的私聊，连接期间拒绝第二个请求，错误或取消释放本地占用。隔离 Axum 与本机自定义提供商回放覆盖缺密钥 409、外部机器人会话 404、提供商失败 502、占线 409、握手 201、当前状态和本地结束、取消待完成握手 503、再次连接 201、默认选中的任务及会话历史。见 evidence/live-call-signaling.json。当前状态记录到 signaling 阶段，真实媒体连接、服务商侧挂断、侧带事件和桌面入口仍待接通。
VOC02–04 GPT-Live 服务商侧带。对照 live-call-controller.ts 的 attach、session.started、session.closed 和 hangUp，Axum SDP 返回后通过 Tokio WebSocket 连接同一绑定端点，使用该端点专用认证头。收到 session.started 才置为 live；本地挂断发送 session.close 并等待提供商结束或超时，断线清理本地占用；取消待完成的 SDP 仍支持。Windows 本机 HTTP+WebSocket 夹具验证两次真实 session.close 帧、服务商启动事件、断开后重开，见 evidence/live-call-sideband.json。服务构建和 4 项语音测试通过。该回放使用隔离提供商；原生媒体、桌面入口、通话记录及工作委派仍待实现和联调。
VOC04 通话空闲计时。对照 live-call-controller.ts 每 15 秒读取工作区空闲设置和所属代理回合状态；收到输入或输出转录事件、有回合运行时更新最近活动。超时沿用服务商 session.close 与确认/超时释放路径。Windows 服务以隔离 HTTP/WebSocket 提供商真实计时：启动后 20 秒收到转录，25 秒时把当前设置由 5 分钟改为 1 分钟，65 秒检查仍为 live，约 90.01 秒接收挂断命令并释放占用。见 evidence/live-call-idle.json。通话期间代理正在工作的定时场景、真实媒体与服务商仍待实测。
VOC04 通话记录。对照 live-call-record.ts、CallRecordRow.tsx，已建立服务商侧带的通话结束后向所属私聊写入 kind=call 的记录，含开始、结束、提供商计费时长和结束原因；握手期间取消不产生记录。Windows 本机 HTTP+WebSocket 夹具返回 42.4 秒，服务重启后读取同一条 0:42 挂断记录，另一机器人私聊为空。证据 live-call-history.json。GPUI 重新打开隔离库，点击居中记录展开开始与结束时间，按 Escape 关闭，见 live-record-{desktop,details,closed}.png。桌面构建、4 项语音测试和严格校验通过。通话转录明细、自动标题、浏览定位及双端视觉对照仍待验收。
VOC04 通话记录朗读转录。对照参考 SpokenLines，服务商输出增量按 1000ms 间隔分组和拼词，处理后写入 call.spoken；输入转录刷新活动但不复制到记录。内存设每通话 128KiB 与 2000 段限额，写入前遮盖已绑定的端点密钥（包括跨停顿拆分）及共用文本脱敏识别的凭据。Windows 本机侧带夹具发出输入样本和两种输出，重启服务验证历史中只保留代理两行正常转录，另一条已遮盖密码，并用 GPUI 点击两条记录查看。见 evidence/live-spoken-transcript.json、live-spoken-details.png、live-spoken-redacted.png。服务和桌面构建、4 项语音测试及严格校验通过。语音输入委派、自动标题和双端视觉对照仍待验收。
VOC04 委派语句时间线。参考 phone-protocol/src/live-call.ts 的 LiveTranscript 和 server/thread-title.ts 的 callTitleExcerpt。Rust 模块按委派时刻加 1500ms 的窗口消费输入，保持增量顺序，保留完整稿及去掉与代理发声重叠片段的版本。后续请求保留窗口外片段，迟到的已消费增量不重入队；累计输入超过 128KiB 或 2000 片时停止生成委派语句，避免丢失句首后解释残句。相同两次委派样本直接执行固定版并在 Rust 单测逐字比对，见 evidence/live-delegation-reference.json。6 项语音测试、桌面编译检查通过。此模块尚未绑定服务商委派事件，也未进行代理回合或自动标题联调。
VOC04 Live 用户语句委派。对照 live-call-controller.ts 的 client 委派与 700ms 等待，侧带把请求转录提交给同一私聊的现有队列，持久去重并在领取时标注 via=call 和 callId。原生对仅有回声的委派不入队。Windows 隔离 HTTP/WebSocket/SSE 回放发出两次相同委派、一次仅回声的委派及晚到的词尾，SQLite 与历史 API 仅有一条完整的用户语句，模型只收到一个回合并回复，另一私聊无记录。见 evidence/live-voice-delegation.json。桌面编译及 6 项语音测试通过。语音中的审批与问答、语音回读及自动标题仍待接通。
Windows x64 0.1.0 预览包。target/dist/NexMind-0.1.0-preview-windows-x64.zip 含桌面、可选 Axum 本地服务、使用说明及许可。解压后从包内启动两程序，/api/health 返回 200，Windows 原生客户端在隔离 SQLite 中完成两轮会话及排队，模型请求使用本机 SSE 夹具。见 preview-windows-smoke.json、preview-windows-smoke-settled.png。预览包 SHA-256 为 C3236487D011D9E5B4B7EE1D0F938A7822C29BAC236191CCE74296215841D5B6。完整移植尚有未完成场景。
