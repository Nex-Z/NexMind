## Why

NexMind 将 OpenMausBot 的个人工作区移植到原生桌面，降低长期驻留的资源开销。参考提交为 83d18e3af95960a9791aacd662c0d6e38a929934。

## What Changes

采用 Rust 原生 UI 和本地服务。产品使用 NexMind 名称，排除 enterprise/ 及上游商标素材。逐模块登记行为与测试差异。

## Capabilities

### New Capabilities

- `workspace` 本地服务
- `conversations` 会话与频道
- `bot-management` 机器人管理
- `model-routing` 模型与消息路由
- `approvals` 审批与提问
- `connections` 密钥与连接
- `teams` 团队交换
- `computers` 设备与实时预览
- `routines` 自动化与收件箱
- `voice` 语音交互
- `desktop` 原生交互

### Modified Capabilities

当前主规范为空。

## Impact

影响桌面、无头服务、持久化数据与平台适配。

本期验收追加固定版本的双端 UI 回放、本地 Agent CLI、多角色任务投递和双向 MCP。既有功能保留原证据，逐页复核视觉、交互和条件开放性。
