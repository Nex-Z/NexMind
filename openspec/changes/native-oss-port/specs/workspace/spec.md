## ADDED Requirements

### Requirement: 本地服务
NexMind SHALL 支持本地服务。参考入口为 server/routes/status.ts。

#### Scenario: 读取 /api/health
- **WHEN** 读取 /api/health
- **THEN** 返回当前进程 PID、版本、静态资源状态及实际可用能力。

#### Scenario: 读取原生桌面产生的私聊与频道历史
- **WHEN** 在同一数据目录启动服务与桌面，通过 GET /api/threads/{thread}/messages 读取最新、早期或目标附近的消息
- **THEN** 返回对应会话已提交的文本、角色、引用、发言者及当前末条标识。默认页长 50，最多 200；冲突游标和非法页长返回 400，未知会话或游标返回 404。

#### Scenario: 开源版别与本机读取边界
- **WHEN** 未加载专有适配器的本机服务收到原生客户端的版别查询、来自未登录浏览器的历史查询
- **THEN** 版别报告 oss 和空 features 数组，带浏览器来源标记的匿名历史查询返回 401。

#### Scenario: 实时连接服从工作区鉴权
- **WHEN** 客户端升级预览连接时会话已过期或工作区处于维护状态
- **THEN** 握手前应用与普通 HTTP 一致的身份和维护条件，关闭服务时清理未完成的升级。

#### Scenario: 分发源码排除参考仓库和专有代码
- **WHEN** 从包含参考树的开发目录生成本机项目的源码归档
- **THEN** 归档收录 Rust 实现、兼容层、构建清单、锁文件和许可证声明。逐项检查归档路径并在独立目录解压编译验证。

### Requirement: 首次使用、通知与应用入口
NexMind SHALL 按原版部署条件验收新工作区及应用生命周期。

#### Scenario: APP01 首启、引擎设置与通知
- **WHEN** 新工作区首启，完成或取消引擎设置，在后台收到启用通知的 Bot 回复并点击通知
- **THEN** 引导、引擎页及通知定位原任务；关闭系统通知后显示相应状态。按本机凭据、OS 通知权限和成员设置保存，重启恢复且避免重复通知。
- **验证** 隔离数据目录、已配置目录、拒绝权限和长会话通知各回放。参考入口为 src/components/EngineSetup.tsx、EnginesSettings.tsx、electron。

#### Scenario: APP02 应用卡与发布
- **WHEN** 在受支持会话创建应用卡，打开、更新、按部署权限发布后再撤回
- **THEN** 原会话显示卡片状态、可见范围与结果，未配发布环境显示原版关闭或不可用入口。卡片属于会话与版本，发布需原版托管和所有者权限，重开保留有效版本与撤回状态。
- **验证** 本地入口与真实有权部署分别验收；GPUI 原生实现宿主页面交互。参考入口为 server/routes/chat-apps.ts、published-apps.ts、published-pages.ts、app-hosting。
