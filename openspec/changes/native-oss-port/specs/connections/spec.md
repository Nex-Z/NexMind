## ADDED Requirements

### Requirement: 密钥与连接
NexMind SHALL 支持密钥与连接。参考入口为 server/app-settings, server/vault。

#### Scenario: 保存凭据并重新读取配置
- **WHEN** 保存凭据并重新读取配置
- **THEN** 仅展示配置状态，模型可用性即时刷新。

#### Scenario: 从已保存凭据回答卡片
- **WHEN** 会话所有者从凭据卡选择自己的已保存条目，并重新打开消息及凭据列表
- **THEN** 按条目标识完成请求，卡片、历史、列表和诊断均不包含密钥明文；其他用户不可代填。

### Requirement: 双向 MCP 和部署限定的外部 IM
NexMind SHALL 在配置、权限、协议会话及验收证据中区分 Bot 调工具与外部客户端访问团队。

#### Scenario: MCP01 Bot 调已授权 MCP 工具
- **WHEN** 用户在 Plugins → MCP servers 配置服务器，在指定 Bot 启用允许的工具并让该 Bot 从真实会话调用
- **THEN** 聊天显示工具活动、结果或审批；没有授权的 Bot 无法使用该工具。在发起 Bot 的会话按服务器和工具授权，重启仅从持久授权重建连接，清理脱离回合的进程。
- **验证** 使用可核对实际调用次数的无副作用工具，重开后复核、撤销后再请求。参考入口为 docs/custom-mcp-servers.md、server/routes/mcp-servers.ts。

#### Scenario: MCP02 对外提供本机 MCP
- **WHEN** 已配置的外部 MCP 客户端启动桌面所提供的本机 stdio 入口并连接运行中的 harness，选择 Bot 或频道
- **THEN** 调用方读到有界结果；发送的消息与任务状态在对应桌面会话可见。只开放 v1 工具清单，审批、凭据、销毁操作遵从原版权限；客户端断开回收会话，重启重新握手并只读回已接受的工作。
- **验证** 真实 MCP 客户端执行 initialize、列工具、读取或发送及重连，核对拒绝越权。参考入口为 docs/mcp-server.md、server/routes/internal-mcp.ts。

#### Scenario: IM01 Slack 部署边界和收件会话
- **WHEN** Slack 用户点名或私信，已配对的 Admin 按 Team 或 Home Cloud 成员身份投递到被授权的 Bot 或频道
- **THEN** 成员在 Slack 及对应会话看到结果；桌面和普通自托管保留原版 404。遵循 Cloud 角色、成员身份和外部 Admin 条件；恢复后保留会话映射，按来源事件检查重复；部署方持有 Slack 令牌。
- **验证** 验证本地关闭、有效部署的逐次路由、重投和重启；真实外部部署缺失单列待实测。参考入口为 docs/team-slack.md、server/routes/team-slack.ts、host/team-slack-host.ts、routes/hosted-slack.ts。
