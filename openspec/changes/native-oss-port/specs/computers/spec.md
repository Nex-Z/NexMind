## ADDED Requirements

### Requirement: 设备与实时预览
NexMind SHALL 支持设备与实时预览。参考入口为 server/routes/computer-frames.ts, src/components/devices。

#### Scenario: 打开电脑面板后断开设备
- **WHEN** 打开电脑面板后断开设备
- **THEN** 显示设备离线状态并停止消费帧。

### Requirement: 配对、掉线与关闭
NexMind SHALL 保持设备身份、预览状态及后台资源生命周期。

#### Scenario: DEV01 设备恢复与预览释放
- **WHEN** 本人配对可用设备，打开实时预览，断开网络、恢复连接、关闭窗口
- **THEN** 显示连接、等待、失败及恢复后的新帧；关闭后停止显示和采集。按配对设备和会话授权，重开保留配对，过期会话重新验证；关闭释放流订阅和采集资源。
- **验证** 实机或协议故障注入分别登记，核对帧计数、连接和后台句柄。参考入口为 server/phone-screen、src/components/ComputerPanel.tsx、companion/src。
