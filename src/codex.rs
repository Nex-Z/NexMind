use crate::{
    Workspace,
    history::Thread,
    ollama::{Provider, ReplyEvent},
    person_messages::ToolRun,
};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{runtime::Handle, sync::mpsc, time::timeout};
#[path = "codex_rpc.rs"]
mod rpc;
pub use rpc::executable;

#[path = "codex_approvals.rs"]
mod approvals;

pub(crate) fn initialize(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    approvals::initialize(tx)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS desktop_draft_lines(line INTEGER PRIMARY KEY REFERENCES bot_queue(id) ON DELETE CASCADE);
    CREATE TABLE IF NOT EXISTS desktop_draft_messages(message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE);
    CREATE TABLE IF NOT EXISTS codex_settings(id INTEGER PRIMARY KEY CHECK(id=1),path TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS engine_picker_cache(instance TEXT PRIMARY KEY, choices TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS context_readings(run INTEGER PRIMARY KEY REFERENCES job_runs(id) ON DELETE CASCADE,tokens INTEGER NOT NULL CHECK(tokens>0),window INTEGER CHECK(window>0));
    CREATE TABLE IF NOT EXISTS codex_failures(run INTEGER PRIMARY KEY REFERENCES job_runs(id) ON DELETE CASCADE,anchor INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,reason TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS codex_bots(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE);
    CREATE TABLE IF NOT EXISTS task_engines(thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,scope TEXT CHECK(scope IN ('cli:codex','cli:claude','cli:grok','cli:opencode','cli:copilot','cli:cursor')));
    CREATE TABLE IF NOT EXISTS task_model_efforts(thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,scope TEXT NOT NULL,model TEXT NOT NULL,effort TEXT);
    CREATE TABLE IF NOT EXISTS codex_bot_efforts(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,model TEXT NOT NULL,effort TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS claude_bot_efforts(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,model TEXT NOT NULL,effort TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS claude_sessions(thread TEXT NOT NULL,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,session TEXT NOT NULL,run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,PRIMARY KEY(thread,bot));
    CREATE TABLE IF NOT EXISTS grok_sessions(thread TEXT NOT NULL,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,session TEXT NOT NULL,run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,PRIMARY KEY(thread,bot));
    CREATE TABLE IF NOT EXISTS opencode_sessions(thread TEXT NOT NULL,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,session TEXT NOT NULL,run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,PRIMARY KEY(thread,bot));
    CREATE TABLE IF NOT EXISTS copilot_sessions(thread TEXT NOT NULL,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,session TEXT NOT NULL,run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,PRIMARY KEY(thread,bot));
    CREATE TABLE IF NOT EXISTS cursor_sessions(thread TEXT NOT NULL,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,session TEXT NOT NULL,run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,PRIMARY KEY(thread,bot));
    CREATE TABLE IF NOT EXISTS opencode_bots(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE);
    CREATE TABLE IF NOT EXISTS copilot_bots(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE);
    CREATE TABLE IF NOT EXISTS cursor_bots(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE);
    CREATE TABLE IF NOT EXISTS grok_bots(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE);
    CREATE TABLE IF NOT EXISTS claude_bots(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE);
    CREATE VIEW IF NOT EXISTS bot_engine_scopes AS
        SELECT id AS bot, CASE
            WHEN EXISTS (SELECT 1 FROM codex_bots WHERE bot=b.id) THEN 'cli:codex'
            WHEN EXISTS (SELECT 1 FROM grok_bots WHERE bot=b.id) THEN 'cli:grok'
            WHEN EXISTS (SELECT 1 FROM copilot_bots WHERE bot=b.id) THEN 'cli:copilot'
            WHEN EXISTS (SELECT 1 FROM cursor_bots WHERE bot=b.id) THEN 'cli:cursor'
            WHEN EXISTS (SELECT 1 FROM opencode_bots WHERE bot=b.id) THEN 'cli:opencode'
            WHEN EXISTS (SELECT 1 FROM claude_bots WHERE bot=b.id) THEN 'cli:claude'
        END AS scope FROM bots b;
    CREATE TABLE IF NOT EXISTS codex_sessions(thread TEXT NOT NULL,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,session TEXT NOT NULL,run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,PRIMARY KEY(thread,bot));")?;
    let sql: String = tx.query_row(
        "SELECT sql FROM sqlite_master WHERE name='task_engines'",
        [],
        |r| r.get(0),
    )?;
    if !sql.contains("'cli:cursor'") {
        tx.execute_batch("CREATE TABLE task_engines_v2(thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,scope TEXT CHECK(scope IN ('cli:codex','cli:claude','cli:grok','cli:opencode','cli:copilot','cli:cursor')));
            INSERT INTO task_engines_v2 SELECT thread,scope FROM task_engines;
            DROP TABLE task_engines;
            ALTER TABLE task_engines_v2 RENAME TO task_engines;")?;
    }
    Ok(())
}

impl Workspace {
    pub fn context_reading(&self, id: i64) -> rusqlite::Result<Option<(i64, Option<i64>)>> {
        self.0.query_row(
            "SELECT r.tokens,r.window FROM job_runs j JOIN dm_active a ON a.bot=?1 AND a.id=j.dm
             LEFT JOIN context_readings r ON r.run=j.id
             WHERE j.thread=?2 AND j.outcome='done' AND NOT EXISTS(
                 SELECT 1 FROM dm_active later JOIN restored_messages m ON m.dm=later.id
                 WHERE later.bot=?1 AND later.id>a.id AND json_extract(m.metadata,'$.kind')='compaction')
             ORDER BY j.id DESC LIMIT 1",
            params![id,Thread::Bot(id).wire_id()],
            |row| { let window = row.get(1)?; Ok(row.get::<_,Option<i64>>(0)?.map(|tokens| (tokens,window))) },
        ).optional().map(Option::flatten)
    }
    pub fn room_context_readings(
        &self,
        thread: i64,
    ) -> rusqlite::Result<Vec<(String, i64, Option<i64>)>> {
        let room = self.room_owner(thread)?;
        self.0
            .prepare_cached(
                "SELECT b.name,r.tokens,r.window FROM channel_members member
             JOIN visible_bots b ON b.id=member.bot
             JOIN job_runs j ON j.id=(SELECT max(last.id) FROM job_runs last
                 WHERE last.thread=?1 AND last.bot=member.bot)
             JOIN context_readings r ON r.run=j.id
             WHERE member.channel=?2 AND j.outcome='done'
               AND j.finished>CAST(unixepoch('subsec')*1000 AS INTEGER)-600000
             ORDER BY member.rowid",
            )?
            .query_map(params![Thread::Channel(thread).wire_id(), room], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect()
    }
    pub fn codex_retries(&self) -> rusqlite::Result<Vec<(Thread, i64, String)>> {
        self.0.prepare("SELECT j.thread,j.bot,f.reason FROM codex_failures f JOIN job_runs j ON f.run=j.id JOIN dm_edges e ON e.message=f.anchor JOIN visible_direct_threads d ON d.id=e.bot LEFT JOIN codex_bots b ON b.bot=j.bot LEFT JOIN task_engines t ON t.thread=e.bot WHERE (t.scope='cli:codex' OR (t.thread IS NULL AND b.bot IS NOT NULL)) AND j.outcome='provider_error' AND f.anchor=(SELECT max(id) FROM dm_active WHERE bot=e.bot) AND j.id=(SELECT max(id) FROM job_runs WHERE thread=j.thread)")?.query_map([],|r|{
            let wire:String=r.get(0)?;
            Ok((Thread::from_wire(&wire).ok_or(rusqlite::Error::InvalidQuery)?,r.get(1)?,r.get(2)?))
        })?.collect()
    }
    pub fn codex_path(&self) -> rusqlite::Result<String> {
        Ok(self
            .0
            .query_row("SELECT path FROM codex_settings WHERE id=1", [], |r| {
                r.get(0)
            })
            .optional()?
            .unwrap_or_default())
    }
    pub fn set_codex_path(&self, path: &str) -> rusqlite::Result<()> {
        self.0.execute("INSERT INTO codex_settings VALUES(1,?) ON CONFLICT(id) DO UPDATE SET path=excluded.path",[path])?;
        Ok(())
    }
    pub fn uses_codex(&self, id: i64) -> rusqlite::Result<bool> {
        Ok(self.local_cli_scope(id)? == Some(SCOPE))
    }
    pub fn select_codex(&self, id: i64, enabled: bool) -> rusqlite::Result<()> {
        self.select_local_cli(id, enabled.then_some(SCOPE))
    }
    pub fn uses_grok(&self, id: i64) -> rusqlite::Result<bool> {
        Ok(self.local_cli_scope(id)? == Some(crate::grok::SCOPE))
    }
    pub fn uses_claude(&self, id: i64) -> rusqlite::Result<bool> {
        Ok(self.local_cli_scope(id)? == Some(crate::claude::SCOPE))
    }
    pub fn select_local_cli(&self, id: i64, scope: Option<&str>) -> rusqlite::Result<()> {
        let bot = self.direct_owner(id)?;
        let tx = Transaction::new_unchecked(&self.0, rusqlite::TransactionBehavior::Immediate)?;
        if id < 0 {
            tx.execute("INSERT INTO task_engines(thread,scope) VALUES(?,?) ON CONFLICT(thread) DO UPDATE SET scope=excluded.scope",params![id,scope])?;
        } else {
            Self::write_cli_scope(&tx, bot, scope)?;
        }
        tx.commit()
    }
    pub(crate) fn write_cli_scope(
        tx: &Transaction<'_>,
        bot: i64,
        scope: Option<&str>,
    ) -> rusqlite::Result<()> {
        tx.execute("DELETE FROM codex_bots WHERE bot=?", [bot])?;
        tx.execute("DELETE FROM claude_bots WHERE bot=?", [bot])?;
        tx.execute("DELETE FROM grok_bots WHERE bot=?", [bot])?;
        tx.execute("DELETE FROM opencode_bots WHERE bot=?", [bot])?;
        tx.execute("DELETE FROM copilot_bots WHERE bot=?", [bot])?;
        tx.execute("DELETE FROM cursor_bots WHERE bot=?", [bot])?;
        match scope {
            Some(crate::cursor::SCOPE) => {
                tx.execute("INSERT INTO cursor_bots VALUES(?)", [bot])?;
            }
            Some(crate::copilot::SCOPE) => {
                tx.execute("INSERT INTO copilot_bots VALUES(?)", [bot])?;
            }
            Some(crate::opencode::SCOPE) => {
                tx.execute("INSERT INTO opencode_bots VALUES(?)", [bot])?;
            }
            Some(crate::grok::SCOPE) => {
                tx.execute("INSERT INTO grok_bots VALUES(?)", [bot])?;
            }
            Some(SCOPE) => {
                tx.execute("INSERT INTO codex_bots VALUES(?)", [bot])?;
            }
            Some(crate::claude::SCOPE) => {
                tx.execute("INSERT INTO claude_bots VALUES(?)", [bot])?;
            }
            None => {}
            _ => return Err(rusqlite::Error::InvalidQuery),
        }
        Ok(())
    }
    pub fn local_cli_scope(&self, id: i64) -> rusqlite::Result<Option<&'static str>> {
        let scope = if id < 0
            && let Some(scope) = self
                .0
                .query_row("SELECT scope FROM task_engines WHERE thread=?", [id], |r| {
                    r.get::<_, Option<String>>(0)
                })
                .optional()?
        {
            scope
        } else {
            self.0
                .query_row(
                    "SELECT scope FROM bot_engine_scopes WHERE bot=?",
                    [self.direct_owner(id)?],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten()
        };
        match scope.as_deref() {
            Some(SCOPE) => Ok(Some(SCOPE)),
            Some(crate::grok::SCOPE) => Ok(Some(crate::grok::SCOPE)),
            Some(crate::copilot::SCOPE) => Ok(Some(crate::copilot::SCOPE)),
            Some(crate::cursor::SCOPE) => Ok(Some(crate::cursor::SCOPE)),
            Some(crate::opencode::SCOPE) => Ok(Some(crate::opencode::SCOPE)),
            Some(crate::claude::SCOPE) => Ok(Some(crate::claude::SCOPE)),
            None => Ok(None),
            _ => Err(rusqlite::Error::InvalidQuery),
        }
    }
    pub fn model_scope<'a>(&self, id: i64, http: &'a Provider) -> rusqlite::Result<&'a str> {
        Ok(self.local_cli_scope(id)?.unwrap_or_else(|| http.scope()))
    }
    pub fn codex_turn(
        &self,
        thread: Thread,
        bot: i64,
        anchor: Option<i64>,
    ) -> rusqlite::Result<Option<CodexTurn>> {
        if !self.uses_codex(match thread {
            Thread::Bot(id) => id,
            Thread::Channel(_) => bot,
        })? {
            return Ok(None);
        }
        let wire = thread.wire_id();
        // Resume only when the native cursor ends on the exact active parent.
        // A branch edit or intervening turn from another engine starts from visible history.
        let session=match thread {
            Thread::Bot(_)=>self.0.query_row("SELECT c.session FROM codex_sessions c JOIN job_runs j ON j.id=c.run LEFT JOIN cancelled_lines stop ON stop.run=j.id JOIN dm_edges e ON e.parent=COALESCE(j.dm,stop.display) WHERE c.thread=? AND c.bot=? AND j.outcome IN ('done','stopped') AND e.message=?",params![wire,bot,anchor],|r|r.get(0)).optional()?,
            Thread::Channel(_)=>None
        };
        let ask: bool = match thread {
            Thread::Bot(id) => self.0.query_row(
                "SELECT coalesce(a.mode,json_extract(rt.metadata,'$.approvalMode'),b.mode,'')='ask'
                 FROM visible_direct_threads t LEFT JOIN task_approval_modes a ON a.thread=t.id
                 LEFT JOIN restored_tasks rt ON rt.dm=t.id LEFT JOIN bot_approval_modes b ON b.bot=t.bot
                 WHERE t.id=? AND t.bot=?", params![id,bot], |row|row.get(0))?,
            Thread::Channel(_) => self.bot_approval_preference(bot)? == "ask",
        };
        let desktop_shell = ask
            && matches!(thread, Thread::Bot(_))
            && self.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM desktop_draft_messages WHERE message=?)",
                [anchor],
                |r| r.get::<_, bool>(0),
            )?;
        Ok(Some(CodexTurn {
            desktop_shell,
            ask,
            effort: crate::bot::model_effort(&self.0, thread, bot, SCOPE)?,
            executable: self.codex_path()?,
            wire,
            bot,
            session,
            anchor,
        }))
    }
}

pub const SCOPE: &str = "cli:codex";
pub struct CodexTurn {
    desktop_shell: bool,
    ask: bool,
    effort: Option<(String, String)>,
    executable: String,
    wire: String,
    bot: i64,
    session: Option<String>,
    anchor: Option<i64>,
}

pub async fn models(path: String) -> Result<Vec<String>, String> {
    Ok(model_options(path)
        .await?
        .iter()
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .collect())
}
pub async fn model_options(path: String) -> Result<Vec<Value>, String> {
    let cwd = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut rpc = rpc::Rpc::open(&executable(&path)?, cwd.path(), false).await?;
    let result = read_model_options(&mut rpc).await;
    rpc.close().await;
    result
}
async fn read_model_options(rpc: &mut rpc::Rpc) -> Result<Vec<Value>, String> {
    let mut models = Vec::new();
    let mut cursor = Value::Null;
    for _ in 0..32 {
        let page = rpc
            .call("model/list", json!({"cursor":cursor,"limit":100}))
            .await?;
        for model in page["data"].as_array().ok_or("Codex 模型列表无效")? {
            if let Some(id) = model["model"].as_str().or_else(|| model["id"].as_str())
                && !id.is_empty()
            {
                let mut option =
                    json!({"id":id,"label":model["displayName"].as_str().unwrap_or(id)});
                if let Some(window) = model["contextWindow"].as_u64() {
                    option["contextWindow"] = json!(window);
                }
                if let Some(raw) = model["supportedReasoningEfforts"].as_array() {
                    let levels: Vec<_> = ["none", "low", "medium", "high", "xhigh", "max", "ultra"]
                        .into_iter()
                        .filter(|level| {
                            raw.iter().any(|v| {
                                v.as_str()
                                    .or(v["reasoningEffort"].as_str())
                                    .or(v["effort"].as_str())
                                    == Some(*level)
                            })
                        })
                        .collect();
                    if !levels.is_empty() {
                        option["effortLevels"] = json!(levels);
                    }
                }
                models.push(option);
            }
        }
        cursor = page["nextCursor"].clone();
        if cursor.is_null() {
            return Ok(models);
        }
    }
    Err("Codex 模型列表超出分页限制".into())
}

impl CodexTurn {
    pub fn start(
        self,
        runtime: &Handle,
        model: String,
        messages: Vec<Value>,
        run: Option<ToolRun>,
        minutes: Option<u16>,
    ) -> mpsc::Receiver<ReplyEvent> {
        let (out, rx) = mpsc::channel(16);
        runtime.spawn(async move {
            let failure = run.clone().zip(self.anchor);
            let result = match run {
                Some(run) => self.run(model, messages, run, &out, minutes).await,
                None => Err("Codex 会话需要本地 SQLite 工作区".into()),
            };
            if let (Err(reason), Some((run, anchor))) = (&result, failure) {
                let reason = reason.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let db = rusqlite::Connection::open_with_flags(
                        run.path,
                        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
                    )?;
                    db.execute(
                        "INSERT OR REPLACE INTO codex_failures(run,anchor,reason) VALUES(?,?,?)",
                        params![run.run, anchor, reason],
                    )
                })
                .await;
            }
            let _ = out.send(ReplyEvent::End(result.map_err(Into::into))).await;
        });
        rx
    }

    async fn run(
        self,
        model: String,
        messages: Vec<Value>,
        run: ToolRun,
        out: &mpsc::Sender<ReplyEvent>,
        minutes: Option<u16>,
    ) -> Result<(), String> {
        let cwd = run
            .path
            .parent()
            .ok_or("无效的工作区目录")?
            .join("codex-chats")
            .join(format!("bot-{}", self.bot));
        tokio::fs::create_dir_all(&cwd)
            .await
            .map_err(|e| e.to_string())?;
        let path = executable(&self.executable)?;
        let mut rpc = tokio::select! {biased;_=out.closed()=>return Ok(()),r=rpc::Rpc::open(&path,&cwd,self.desktop_shell)=>r?};
        let mut effort = self
            .effort
            .as_ref()
            .filter(|(chosen, _)| chosen == &model)
            .map(|(_, level)| level.clone());
        let mut quick = None;
        if let Some(text) = messages.last().and_then(|m| m["content"].as_str()) {
            let worker = run.clone();
            let text = text.to_owned();
            let candidate =
                tokio::task::spawn_blocking(move || worker.quick_candidate(SCOPE, &text))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
            if let Some((message, refused, context)) = candidate
                && let Ok(options) = read_model_options(&mut rpc).await
            {
                let own = options.iter().find(|o| o["id"] == model);
                if !rpc.chatgpt_account
                    && let Some(option) =
                        crate::turn_route::alternate_model(&model, &options, &refused, context)
                {
                    let selected = option["id"].as_str().unwrap_or_default().to_owned();
                    let label = option["label"].as_str().unwrap_or(&selected).to_owned();
                    let worker = run.clone();
                    let selected_copy = selected.clone();
                    if tokio::task::spawn_blocking(move || {
                        worker.arm_quick(message, SCOPE, &selected_copy, &label)
                    })
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?
                    {
                        quick = Some(selected);
                    }
                }
                if effort.is_some()
                    && (rpc.chatgpt_account
                        || crate::turn_route::alternate_model(&model, &options, &refused, 0)
                            .is_none())
                {
                    if let Some(levels) = own.and_then(|o| o["effortLevels"].as_array())
                        && let Some(level) = ["low", "none"]
                            .into_iter()
                            .find(|level| levels.iter().any(|v| v == level))
                    {
                        effort = Some(level.to_owned());
                    }
                }
            }
        }
        let system = messages
            .iter()
            .filter(|m| m["role"] == "system")
            .filter_map(|m| m["content"].as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        let input = if self.session.is_some()
            || messages.iter().filter(|m| m["role"] != "system").count() == 1
        {
            messages
                .last()
                .and_then(|m| m["content"].as_str())
                .ok_or("会话没有用户消息")?
                .to_owned()
        } else {
            serde_json::to_string(
                &messages
                    .iter()
                    .filter(|m| m["role"] != "system")
                    .collect::<Vec<_>>(),
            )
            .map_err(|e| e.to_string())?
        };
        let mut inputs = vec![json!({"type":"text","text":input})];
        for (mime, data) in run.input_images(messages.last()).await? {
            inputs.push(json!({"type":"image","url":format!("data:{mime};base64,{data}")}));
        }
        let mut setup = json!({"cwd":cwd,"model":model,"sandbox":"read-only","approvalPolicy":"never","developerInstructions":system,"config":{"mcp_servers":{}}});
        if self.ask {
            setup["sandbox"] = json!("workspace-write");
            setup["approvalPolicy"] = json!("on-request");
            setup["approvalsReviewer"] = json!("user");
        }
        let method = if let Some(session) = self.session {
            setup["threadId"] = json!(session);
            "thread/resume"
        } else {
            if !self.desktop_shell {
                setup["environments"] = json!([]);
            }
            "thread/start"
        };
        let thread =
            tokio::select! {biased;_=out.closed()=>return Ok(()),r=rpc.call(method,setup)=>r?};
        let approved_sandbox = if self.ask {
            Some(resolved_ask_sandbox(&thread)?)
        } else {
            None
        };
        let session = thread
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .ok_or("Codex 未返回会话 ID")?
            .to_owned();
        let ticket = run.clone();
        let saved = session.clone();
        tokio::task::spawn_blocking(move||{
            let db=rusqlite::Connection::open_with_flags(run.path,rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            db.execute("INSERT INTO codex_sessions(thread,bot,session,run) SELECT ?1,?2,?3,id FROM job_runs WHERE id=?4 AND finished IS NULL ON CONFLICT(thread,bot) DO UPDATE SET session=excluded.session,run=excluded.run",params![self.wire,self.bot,saved,run.run])
        }).await.map_err(|e|e.to_string())?.map_err(|e|e.to_string())?.eq(&1).then_some(()).ok_or("会话已结束")?;
        if out.is_closed() {
            return Ok(());
        }
        let mut turn = json!({"threadId":session,"input":inputs});
        if !self.desktop_shell {
            turn["environments"] = json!([]);
        }
        if let Some(sandbox) = approved_sandbox {
            turn["sandboxPolicy"] = sandbox;
            turn["approvalPolicy"] = json!("on-request");
            turn["approvalsReviewer"] = json!("user");
        }
        if let Some(effort) = effort {
            turn["effort"] = json!(effort);
        }
        let mut reading = None;
        let result = loop {
            let mut params = turn.clone();
            if let Some(selected) = &quick {
                params["model"] = json!(selected);
                params.as_object_mut().unwrap().remove("effort");
            }
            let request = rpc.request("turn/start", params).await?;
            let result = read_turn(
                &mut rpc,
                &session,
                request,
                out,
                minutes,
                &mut reading,
                self.desktop_shell.then_some(&ticket),
                quick.as_deref(),
            )
            .await;
            if let (Some(_), Err(reason)) = (quick.take(), &result)
                && !out.is_closed()
            {
                let worker = ticket.clone();
                let reason = reason.clone();
                if tokio::task::spawn_blocking(move || worker.fallback_quick(&reason))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?
                    && !out.is_closed()
                {
                    reading = None;
                    continue;
                }
            }
            break result;
        };
        rpc.close().await;
        if result.is_ok()
            && let Some((tokens, window)) = reading
        {
            tokio::task::spawn_blocking(move || {
                let db = rusqlite::Connection::open_with_flags(
                    ticket.path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
                )?;
                db.execute(
                    "INSERT INTO context_readings(run,tokens,window) VALUES(?,?,?)",
                    params![ticket.run, tokens, window],
                )
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        }
        result
    }
}

fn resolved_ask_sandbox(thread: &Value) -> Result<Value, String> {
    let sandbox = &thread["sandbox"];
    match sandbox["type"].as_str() {
        Some("workspaceWrite" | "readOnly") => Ok(sandbox.clone()),
        _ => Err("Codex 未确认请求批准模式的沙箱限制，回合未启动。请检查 CLI 版本后重试。".into()),
    }
}

#[cfg(test)]
mod approval_tests {
    use super::*;

    #[test]
    fn ask_turn_preserves_the_resolved_policy_and_rejects_unexpected_access() {
        for kind in ["workspaceWrite", "readOnly"] {
            let policy = json!({"type":kind,"networkAccess":false});
            assert_eq!(
                resolved_ask_sandbox(&json!({"sandbox":policy})).unwrap(),
                policy
            );
        }
        for thread in [
            json!({}),
            json!({"sandbox":{"type":"dangerFullAccess"}}),
            json!({"sandbox":{"type":"unknown"}}),
        ] {
            assert!(resolved_ask_sandbox(&thread).is_err());
        }
    }
}
async fn read_turn(
    rpc: &mut rpc::Rpc,
    thread: &str,
    request: u64,
    out: &mpsc::Sender<ReplyEvent>,
    minutes: Option<u16>,
    reading: &mut Option<(i64, Option<i64>)>,
    approval_run: Option<&ToolRun>,
    quick_model: Option<&str>,
) -> Result<(), String> {
    use std::collections::{HashMap, HashSet, VecDeque};
    let mut early = VecDeque::new();
    let turn=timeout(Duration::from_secs(90),async {
        loop{
            let event=tokio::select!{biased;_=out.closed()=>return Err("Codex 回合已停止".to_owned()),r=rpc.next()=>r?};
            if event["id"]==request && event.get("method").is_none(){
                if let Some(model)=quick_model && let Some(error)=event.get("error") && crate::turn_route::refusal_names_model(&error.to_string(),model){return Err(format!("unsupported model {model}"));}
                let result=rpc::result(event,"turn/start")?;
                return result.pointer("/turn/id").and_then(Value::as_str).map(str::to_owned).ok_or("Codex 未返回回合 ID".into());
            }
            let deferred_command = approval_run.is_some() && event["method"] == "item/commandExecution/requestApproval";
            if event.pointer("/params/threadId")==Some(&json!(thread)) && (event.get("id").is_none() || deferred_command){
                if early.len()>=256{return Err("Codex 在确认前返回了过多事件".into());}
                early.push_back(event);
            } else {rpc.decline(&event).await?;}
        }
    }).await.map_err(|_|"Codex 启动回合超时")??;
    let mut pending = HashMap::<String, Value>::new();
    let mut positions = HashMap::<String, usize>::new();
    let mut items = Vec::<String>::new();
    let mut completed = HashSet::new();
    let mut bytes = 0usize;
    loop {
        let idle = Duration::from_secs(u64::from(minutes.unwrap_or(30)) * 60);
        let event = if let Some(event) = early.pop_front() {
            event
        } else {
            tokio::select! {
                biased;
                _=out.closed()=>{
                    let _=timeout(Duration::from_secs(2),rpc.call("turn/interrupt",json!({"threadId":thread,"turnId":turn}))).await;
                    return Ok(());
                },
                _=tokio::time::sleep(Duration::from_millis(350)), if !pending.is_empty()=>{
                    if let Some(run)=approval_run {
                        for (key,allow) in approvals::resolved(run).await? {
                            if let Some(id)=pending.remove(&key) {
                                rpc.command_decision(id,allow).await?;
                            }
                        }
                    }
                    continue;
                }
                event=timeout(idle,rpc.next())=>event.map_err(|_|"Codex 长时间没有新进展，请重试")??,
            }
        };
        let p = &event["params"];
        if let Some(run) = approval_run
            && event["method"] == "item/commandExecution/requestApproval"
            && p["threadId"] == thread
            && p["turnId"] == turn
            && let Some(id) = event
                .get("id")
                .filter(|id| id.is_string() || id.is_number())
            && let Some(command) = p["command"].as_str().filter(|c| !c.trim().is_empty())
        {
            let mut details = command.to_owned();
            for field in ["cwd", "reason", "additionalPermissions"] {
                if let Some(value) = p.get(field).filter(|v| !v.is_null()) {
                    details.push_str(&format!(
                        "\n{field}: {}",
                        value
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| value.to_string())
                    ));
                }
            }
            let key = approvals::register(run, id.to_string(), details).await?;
            pending.insert(key, id.clone());
            continue;
        }
        rpc.decline(&event).await?;
        if event["method"] == "thread/tokenUsage/updated"
            && p["threadId"] == thread
            && (p["turnId"].is_null() || p["turnId"] == turn)
            && p["tokenUsage"]["total"].is_object()
            && let Some(tokens) = p["tokenUsage"]["last"]["inputTokens"]
                .as_i64()
                .filter(|n| *n > 0)
        {
            *reading = Some((
                tokens,
                p["tokenUsage"]["modelContextWindow"]
                    .as_i64()
                    .filter(|n| *n > 0),
            ));
            continue;
        }
        if p["threadId"] != thread
            || (p["turnId"] != turn && p.pointer("/turn/id") != Some(&json!(turn)))
        {
            continue;
        }
        let delta = match event["method"].as_str() {
            Some("item/agentMessage/delta") => {
                let chunk = p["delta"].as_str().unwrap_or("");
                if chunk.is_empty() {
                    continue;
                }
                let id = p["itemId"].as_str().unwrap_or("");
                if completed.contains(id) {
                    continue;
                }
                let index = *positions.entry(id.to_owned()).or_insert_with(|| {
                    items.push(String::new());
                    items.len() - 1
                });
                items[index].push_str(chunk);
                if index + 1 != items.len() {
                    bytes = bytes.saturating_add(chunk.len());
                    if bytes > 8 * 1024 * 1024 {
                        return Err("Codex reply exceeds size limit".into());
                    }
                    let _ = out.send(ReplyEvent::ReplaceText(items.concat())).await;
                    continue;
                }
                Some(chunk)
            }
            Some("item/completed") if p["item"]["type"] == "agentMessage" => {
                let Some(text) = p["item"]["text"].as_str() else {
                    continue;
                };
                let id = p["item"]["id"].as_str().unwrap_or("");
                if !completed.insert(id.to_owned()) {
                    continue;
                }
                let index = *positions.entry(id.to_owned()).or_insert_with(|| {
                    items.push(String::new());
                    items.len() - 1
                });
                let previous = std::mem::replace(&mut items[index], text.to_owned());
                if text == previous {
                    continue;
                }
                if index + 1 == items.len()
                    && let Some(extra) = text.strip_prefix(&previous)
                {
                    Some(extra)
                } else {
                    bytes = bytes
                        .saturating_sub(previous.len())
                        .saturating_add(text.len());
                    if bytes > 8 * 1024 * 1024 {
                        return Err("Codex reply exceeds size limit".into());
                    }
                    let _ = out.send(ReplyEvent::ReplaceText(items.concat())).await;
                    continue;
                }
            }
            Some("turn/completed") => {
                return match p["turn"]["status"].as_str() {
                    Some("completed") => Ok(()),
                    Some("interrupted") => Err("Codex 回合已停止".into()),
                    _ => {
                        let detail = p["turn"]["error"].to_string();
                        if let Some(model) = quick_model
                            && crate::turn_route::refusal_names_model(&detail, model)
                        {
                            return Err(format!("unsupported model {model}"));
                        }
                        let error = detail.to_lowercase();
                        Err(
                            if ["401", "unauthorized", "token_expired", "authentication"]
                                .iter()
                                .any(|s| error.contains(s))
                            {
                                "Codex 登录已失效，请运行 codex login 后重试"
                            } else {
                                "Codex 无法完成回复，请检查模型、网络或 CLI 登录状态后重试"
                            }
                            .into(),
                        )
                    }
                };
            }
            _ => None,
        };
        if let Some(text) = delta.filter(|s| !s.is_empty()) {
            bytes = bytes.saturating_add(text.len());
            if bytes > 8 * 1024 * 1024 {
                return Err("Codex 回复超出长度上限".into());
            }
            let _ = out.send(ReplyEvent::Text(text.to_owned())).await;
        }
    }
}

#[cfg(test)]
mod room_usage_tests {
    use crate::{Workspace, channel::Channel, history::Thread, jobs::End, room::Turn};
    use rusqlite::params;

    #[test]
    fn child_engine_can_override_or_inherit_without_changing_its_siblings()
    -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("engines.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Editor")?;
        let child = db.create_task(bot, "Proofread", false)?;
        let sibling = db.create_task(bot, "Publish", false)?;
        db.select_local_cli(bot, Some(super::SCOPE))?;
        db.select_local_cli(child, None)?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert!(db.uses_codex(bot)? && db.uses_codex(sibling)?);
        assert!(db.codex_turn(Thread::Bot(child), bot, None)?.is_none());
        db.select_local_cli(child, Some(crate::claude::SCOPE))?;
        assert!(db.uses_claude(child)? && db.uses_codex(sibling)?);
        db.select_local_cli(bot, Some(crate::grok::SCOPE))?;
        assert!(db.uses_grok(sibling)? && db.uses_claude(child)?);
        db.select_local_cli(bot, Some(crate::opencode::SCOPE))?;
        db.select_local_cli(child, Some(crate::opencode::SCOPE))?;
        drop(db);
        let db = Workspace::open(&path)?;
        for id in [bot, child, sibling] {
            assert_eq!(db.local_cli_scope(id)?, Some(crate::opencode::SCOPE));
        }
        Ok(())
    }
    #[test]
    fn legacy_task_engines_upgrade_preserves_overrides_and_http() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("legacy.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let inherited = db.create_task(bot, "Inherited", false)?;
        let http = db.create_task(bot, "HTTP override", false)?;
        let claude = db.create_task(bot, "Claude override", false)?;
        db.select_local_cli(bot, Some(crate::grok::SCOPE))?;
        let tx = db.0.transaction()?;
        tx.execute_batch("DROP TABLE task_engines;
            DROP TABLE opencode_bots;
            DROP TABLE opencode_sessions;
            CREATE TABLE task_engines(thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,
                scope TEXT CHECK(scope IN ('cli:codex','cli:claude','cli:grok')));")?;
        tx.execute(
            "INSERT INTO task_engines VALUES(?,NULL),(?,?)",
            params![http, claude, crate::claude::SCOPE],
        )?;
        tx.commit()?;
        drop(db);

        let db = Workspace::open(&path)?;
        assert!(db.uses_grok(bot)? && db.uses_grok(inherited)?);
        assert_eq!(db.local_cli_scope(http)?, None);
        assert!(db.uses_claude(claude)?);
        db.select_local_cli(bot, Some(crate::opencode::SCOPE))?;
        db.select_local_cli(claude, Some(crate::opencode::SCOPE))?;
        drop(db);
        let db = Workspace::open(&path)?;
        for id in [bot, inherited, claude] {
            assert_eq!(db.local_cli_scope(id)?, Some(crate::opencode::SCOPE));
        }
        db.select_local_cli(bot, Some(crate::copilot::SCOPE))?;
        db.select_local_cli(claude, Some(crate::copilot::SCOPE))?;
        drop(db);
        let db = Workspace::open(&path)?;
        for id in [bot, inherited, claude] {
            assert_eq!(db.local_cli_scope(id)?, Some(crate::copilot::SCOPE));
        }
        db.select_local_cli(bot, Some(crate::cursor::SCOPE))?;
        db.select_local_cli(claude, Some(crate::cursor::SCOPE))?;
        drop(db);
        let db = Workspace::open(&path)?;
        for id in [bot, inherited, claude] {
            assert_eq!(db.local_cli_scope(id)?, Some(crate::cursor::SCOPE));
        }
        assert_eq!(db.local_cli_scope(http)?, None);
        assert!(!db.0.prepare("PRAGMA foreign_key_check")?.exists([])?);
        Ok(())
    }
    #[test]
    fn child_effort_survives_restart_and_can_clear_inherited_level() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("efforts.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Editor")?;
        let child = db.create_task(bot, "Proofread", false)?;
        let sibling = db.create_task(bot, "Publish", false)?;
        db.change_bot_model(bot, super::SCOPE, "example", Some("high"))?;
        db.change_child_model(bot, child, super::SCOPE, "example", Some("low"))?;
        drop(db);
        let db = Workspace::open(&path)?;
        for (id, level) in [(child, "low"), (sibling, "high"), (bot, "high")] {
            let turn = db.codex_turn(Thread::Bot(id), bot, None)?.unwrap();
            assert_eq!(turn.effort, Some(("example".into(), level.into())));
            assert_eq!(db.bot_model_selection(id, None)?.unwrap()["effort"], level);
        }
        db.change_child_model(bot, child, super::SCOPE, "example", None)?;
        assert!(
            db.codex_turn(Thread::Bot(child), bot, None)?
                .unwrap()
                .effort
                .is_none()
        );
        Ok(())
    }
    #[test]
    fn room_readings_follow_membership_order_and_conversation() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("room.db"))?;
        let writer = db.create_bot("Writer")?;
        let critic = db.create_bot("Critic")?;
        let members = vec![critic, writer];
        let mut room = |name: &str| {
            db.create_channel(&Channel {
                name: name.into(),
                instructions: String::new(),
                folder: String::new(),
                members: members.clone(),
            })
        };
        let team = room("Team")?;
        let other = room("Other")?;
        for (thread, bot, tokens) in [(team, writer, 12), (other, writer, 73), (team, critic, 44)] {
            let run = db.start_turn(Thread::Channel(thread), Turn::single(bot))?;
            db.0.execute(
                "INSERT INTO context_readings VALUES(?,?,100)",
                params![run.id(), tokens],
            )?;
            db.end_turn(run, None, End::Completed, "reply")?;
        }
        assert_eq!(
            db.room_context_readings(team)?,
            vec![
                ("Critic".into(), 44, Some(100)),
                ("Writer".into(), 12, Some(100))
            ]
        );
        assert_eq!(
            db.room_context_readings(other)?,
            vec![("Writer".into(), 73, Some(100))]
        );
        db.0.execute(
            "UPDATE job_runs SET started=0,finished=1 WHERE thread=?",
            [Thread::Channel(other).wire_id()],
        )?;
        assert!(db.room_context_readings(other)?.is_empty());
        Ok(())
    }
}
