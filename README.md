# NexMind

NexMind 是 OpenMausBot 开源版的 Rust 原生移植，使用 GPUI Component、Axum、Tokio 和 SQLite。当前可在桌面创建机器人和频道、选择模型并进行流式对话，在收件箱内回答问题或回复机器人，也可编辑会话笔记及共享记忆。收件箱列出活跃、置顶和最近已读的会话，可按成员、频道及状态筛选。私聊会话可以独立标为未读。“关于我”可查看个人偏好的来源并移除偏好；机器人的记忆面板可查看修改历史、归档及容量。左下角“任务与例程”支持一次性、按星期、固定间隔及按指定时区运行的五字段 cron 计划，间隔计划可限定星期、时段与截止时间，可暂停、立即执行，并从运行记录打开结果讨论。完整功能迁移仍在进行。

## 启动桌面

```sh
cargo run --locked --features desktop --bin nexmind-desktop
```

首次打开时，在左侧会话列表点加号创建机器人。默认连接本机 Ollama。要使用 Chat Completions 服务，在左上角 **NexMind → 模型连接** 中填写服务地址和可选 API 密钥。端点和模型选择保存到工作区，密钥保存在操作系统凭据库中。点击聊天顶部的机器人名称，打开详情，读取模型列表并选择模型，然后在输入栏按 Enter 发送。标题栏的会话菜单可在同一机器人下创建、切换和重命名会话，每个会话单独保存历史和草稿。展开左侧机器人可按文件夹整理会话，右键可置顶、延后、归档或删除；在消息菜单中可以从该处建立独立副本。频道也支持多个讨论，共用成员和指令。宽窗打开频道时显示讨论信息流，从底部输入框发起新讨论，点击首帖可在旁边阅读和回复；窄窗标题栏加号可直接新建讨论。右键侧栏讨论可标记完成或重新打开。

支持 HTTPS 服务及使用 HTTP 的本机回环服务。也可在进程环境中提供 `NEXMIND_MODEL_BASE_URL` 和 `NEXMIND_MODEL_API_KEY`。已保存的桌面连接优先；在模型连接对话框清空地址并保存，可恢复启动时的环境配置或本机 Ollama。每个端点分别保存模型选择。

Windows 和 Ubuntu 24.04 x86_64 已验证构建与原生窗口。Linux 需要可用的图形会话、Vulkan 驱动，以及 libxcb、libxkbcommon 和 libxkbcommon-x11 的开发库。较旧的 WSLg 若同时提供 X11，应用会在 Wayland 协议不足时自动选用 X11。

## 本地团队模板

从侧栏加号选择“导入模板”，打开包含 BotMRR 清单的文件夹或 openmaus.package 文件。预览会显示同名成员的新名称、频道、暂停的计划和待连接应用。可展开“工作手册”核对触发词及正文。确认后，在新部门的菜单中打开详情或编辑团队简报；工作区菜单可编辑通用部门的简报。简报按成员所属部门应用于私聊和频道。

## 本地服务

```sh
cargo run --locked --bin nexmind
```

服务启动后会打印本机回环地址。桌面和服务默认使用当前用户的数据目录；设置 `NEXMIND_DATA_DIR` 可以指定独立工作区。两者使用相同目录时，服务能读取桌面刚提交的会话。服务可用的入口包括 `/api/health`、`/api/edition`、`/api/search` 和会话的 `messages`、`export`、`job`。

本地服务可以独立处理私聊。先在桌面为机器人选择模型。使用环境变量认证的 Chat Completions 服务时，给服务进程设置同一组 `NEXMIND_MODEL_BASE_URL` 和 `NEXMIND_MODEL_API_KEY`。向 `POST /api/bots/{bot}/messages` 发送 JSON，例如 `{"text":"你好","sendId":"example_send_0001"}`。可用 `threadId` 指定会话，省略时使用该机器人的当前会话。通过 `GET /api/threads/{thread}/messages` 读取回复。待发状态下可以用回执里的 `queueId` 调用 `DELETE /api/bots/{bot}/queue/{queueId}`。同一会话重发相同编号和载荷只产生一次用户消息。

频道使用 `POST /api/groups/{room}/messages`。指定 `threadId` 可将消息送到某个频道任务；`replyToId` 引用该任务内的消息，`mentions` 可在成员重名时指定其编号。空闲时回执包含已保存的消息，正在运行时返回 `queueId`，可以通过 `DELETE /api/groups/{room}/queue/{queueId}` 撤回。服务重启会继续已接受轮次中的后续成员。

## 源码分发

在开发工作区运行 `cargo run --locked --example package_source` 可生成 `target/dist/nexmind-0.1.0-source.tar.gz`。命令使用系统的 tar，保留本机项目的 Cargo 锁文件和 Unix 兼容依赖。解压后可按上方命令构建或启动。OpenSpec 验收记录位于开发工作区。

## 验证与许可

```sh
cargo test --locked --features desktop
openspec validate native-oss-port --strict
```

实现范围、实测截图和未完成项在 [OpenSpec 任务](openspec/changes/native-oss-port/tasks.md) 和 [验收记录](openspec/changes/native-oss-port/coverage.md) 中逐项登记。参考来源、开源边界和许可见 [参考索引](openspec/changes/native-oss-port/reference-map.md)、[LICENSE](LICENSE) 和 [NOTICE](NOTICE)。

开发时用 [OpenMausBot](https://github.com/milind-soni/OpenMausBot) 的 `83d18e3af` 提交作对照，可另行检出到本地 `reference/`。验收记录引用的原始桌面截图和实测数据保留在开发工作区。

模型连接接受兼容服务的基础地址，使用 Responses 协议时填写完整的 /v1/responses 地址。服务端可通过 GET /api/instances 查看当前引擎及模型，GET /api/health/engines 查看可用数量，POST /api/instances/{id}/refresh-models 可立即刷新目录。
