## ADDED Requirements

### Requirement: 语音交互
NexMind SHALL 支持语音交互。参考入口为 server/tts, server/routes/call-route.ts。

#### Scenario: 在频道中播放不同机器人的回答并停止
- **WHEN** 在频道中播放不同机器人的回答并停止
- **THEN** 采用各自的语音设置，停止后释放播放设备。

#### Scenario: 通过本机服务准备和合成语音
- **WHEN** 本机客户端请求可用声音、准备含 Markdown 的回复并使用选定声音合成一个片段
- **THEN** 返回可读文本、短首段、音频类型及有效 WAV；拒绝过长片段或不可用声音，取消请求后释放后台合成和临时文件。

### Requirement: 语音权限拒绝与打断
NexMind SHALL 按真实设备及授权情况显示状态并回收输入输出资源。

#### Scenario: VOC01 麦克风权限与打断
- **WHEN** 拒绝录音权限，再授权重试；在录音或播放期间打断并切换会话
- **THEN** 明确显示权限错误、停止、可再次开始；语音属于原会话。重开后不恢复已结束的录音；停止释放设备和后台任务。
- **验证** 分别记录设备层错误、实机录音与回放；波形模拟另列。参考入口为 src/lib/tts、server/tts、src/components/VoiceNoteBubble.tsx。

### Requirement: 私聊 Live 通话
NexMind SHALL 按固定开源版本区分轮流语音和实时 Live 通话，使用原生音频设备、明确的目标会话和提供商专属凭据。

#### Scenario: VOC02 从空白私聊重复启动 Live
- **WHEN** 用户在支持 Live 的 Bot 空白私聊选定模型、审批方式并连续点击启动
- **THEN** 界面等待一次建会话；提交待用设置后才以真实 threadId 请求通话。创建失败可重试；过期启动请求不得打开第二通电话。
- **验证** 对照 CallView.tsx、new-chat.ts，记录桌面点击、SQLite 会话和设置、服务收到的启动次数及 threadId。

#### Scenario: VOC03 提供商未配置及设置变更
- **WHEN** 私聊启动 Live 时缺少所选提供商的凭据，或用户改选 Azure 或自定义端点
- **THEN** 配置缺失的启动请求返回 409 和 needsKey，界面给出配置入口。Live 密钥按提供商及主机绑定；目标改变后原密钥失效。重新保存有效配置后可以重试。
- **验证** 对照 routes/live.ts、live-config.ts、live-settings.ts，在隔离配置分别检查 OpenAI、Azure、自定义、Fish、Gemini 与 ElevenLabs 的密钥来源和重启效果；核对目标主机收到的请求。

#### Scenario: VOC04 通话占线、挂断与记录
- **WHEN** 已在一个设备通话，另一设备尝试启动；随后原设备挂断并再次提交同一结束请求
- **THEN** 启动冲突返回 409 和活动通话；首次结束后通话查询为空，重复结束返回 404。原私聊显示相应通话记录；重启后可读历史且释放设备。
- **验证** 对照 live-call-controller.ts、live-call-record.ts 和 routes/live.ts，关联两个客户端响应、桌面记录、SQLite 和系统音频设备占用。
