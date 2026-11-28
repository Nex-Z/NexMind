use crate::{Workspace, person_messages::ToolRun};
use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS local_mcp_servers(name TEXT PRIMARY KEY,url TEXT NOT NULL,enabled INTEGER NOT NULL DEFAULT 0,revision INTEGER NOT NULL DEFAULT 0);
      CREATE TABLE IF NOT EXISTS mcp_probe_clock(id INTEGER PRIMARY KEY CHECK(id=1),revision INTEGER NOT NULL);
      INSERT INTO mcp_probe_clock SELECT 1,(SELECT coalesce(max(revision),0) FROM local_mcp_servers) WHERE NOT EXISTS(SELECT 1 FROM mcp_probe_clock);
      CREATE TABLE IF NOT EXISTS local_mcp_tools(server TEXT NOT NULL REFERENCES local_mcp_servers(name) ON DELETE CASCADE,name TEXT NOT NULL,definition TEXT NOT NULL,PRIMARY KEY(server,name));
      CREATE TABLE IF NOT EXISTS local_mcp_grants(bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,server TEXT NOT NULL,tool TEXT NOT NULL,PRIMARY KEY(bot,server,tool),FOREIGN KEY(server,tool) REFERENCES local_mcp_tools(server,name) ON DELETE CASCADE);
      CREATE INDEX IF NOT EXISTS jobs_by_dm ON job_runs(dm) WHERE dm IS NOT NULL;
      CREATE INDEX IF NOT EXISTS jobs_by_room ON job_runs(room) WHERE room IS NOT NULL;
      CREATE TABLE IF NOT EXISTS local_mcp_calls(run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,call_id TEXT NOT NULL,server TEXT NOT NULL,tool TEXT NOT NULL,result TEXT,argument_digest BLOB,PRIMARY KEY(run,call_id));")?;
    let migrated: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('local_mcp_calls') WHERE name='argument_digest')", [], |r| r.get(0))?;
    if !migrated {
        tx.execute_batch("ALTER TABLE local_mcp_calls ADD COLUMN argument_digest BLOB")?;
    }
    Ok(())
}
fn invalid(s: &str) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(s.into())
}
impl Workspace {
    pub fn add_mcp_server(&self, name: &str, url: &str) -> Result<()> {
        if name.is_empty()
            || name.len() > 32
            || !name.as_bytes()[0].is_ascii_lowercase()
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
        {
            return Err(invalid("服务器名称格式无效"));
        }
        crate::mcp_http::address(url).map_err(|s| invalid(&s))?;
        self.0.execute(
            "INSERT INTO local_mcp_servers(name,url) VALUES(?,?)",
            params![name, url],
        )?;
        Ok(())
    }
    pub fn remove_mcp_server(&self, name: &str) -> Result<()> {
        if self
            .0
            .execute("DELETE FROM local_mcp_servers WHERE name=?", [name])?
            == 0
        {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }
    pub fn start_mcp_probe(&self, name: &str) -> Result<(String, i64)> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        tx.execute("UPDATE mcp_probe_clock SET revision=revision+1", [])?;
        let probe = tx.query_row(
            "UPDATE local_mcp_servers SET revision=(SELECT revision FROM mcp_probe_clock) WHERE name=? RETURNING url,revision",
            [name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        tx.commit()?;
        Ok(probe)
    }
    pub fn finish_mcp_probe(
        &mut self,
        name: &str,
        revision: i64,
        tools: Option<&[Value]>,
    ) -> Result<bool> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute(
            "UPDATE local_mcp_servers SET enabled=? WHERE name=? AND revision=?",
            params![tools.is_some(), name, revision],
        )? == 0
        {
            return Ok(false);
        }
        if let Some(tools) = tools {
            for t in tools {
                let n = t["name"]
                    .as_str()
                    .ok_or_else(|| invalid("MCP 工具名称无效"))?;
                tx.execute("INSERT INTO local_mcp_tools(server,name,definition) VALUES(?,?,?) ON CONFLICT(server,name) DO UPDATE SET definition=excluded.definition",params![name,n,t.to_string()])?;
            }
            tx.execute("DELETE FROM local_mcp_tools WHERE server=? AND name NOT IN(SELECT value->>'name' FROM json_each(?))",params![name,json!(tools).to_string()])?;
        }
        tx.commit()?;
        Ok(true)
    }
    pub fn mcp_servers(&self, bot: Option<i64>) -> Result<Vec<Value>> {
        if let Some(bot) = bot {
            self.0
                .query_row("SELECT id FROM visible_bots WHERE id=?", [bot], |_| Ok(()))?;
        }
        let mut servers = Vec::new();
        let mut query = self
            .0
            .prepare_cached("SELECT name,url,enabled FROM local_mcp_servers ORDER BY name")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            let tools=self.0.prepare_cached("SELECT t.name,EXISTS(SELECT 1 FROM local_mcp_grants g WHERE g.bot=? AND g.server=t.server AND g.tool=t.name) FROM local_mcp_tools t WHERE t.server=? ORDER BY t.name")?
                .query_map(params![bot,name],|r|Ok(json!({"name":r.get::<_,String>(0)?,"granted":r.get::<_,bool>(1)?})))?.collect::<Result<Vec<_>>>()?;
            servers.push(json!({"name":name,"url":row.get::<_,String>(1)?,"enabled":row.get::<_,bool>(2)?,"tools":tools}));
        }
        Ok(servers)
    }
    pub fn allow_mcp_tool(&self, bot: i64, server: &str, name: &str, allow: bool) -> Result<()> {
        self.0.query_row("SELECT 1 FROM visible_bots b,local_mcp_tools t WHERE b.id=? AND t.server=? AND t.name=?",params![bot,server,name],|_|Ok(()))?;
        if allow {
            self.0.execute(
                "INSERT OR IGNORE INTO local_mcp_grants VALUES(?,?,?)",
                params![bot, server, name],
            )?;
        } else {
            self.0.execute(
                "DELETE FROM local_mcp_grants WHERE bot=? AND server=? AND tool=?",
                params![bot, server, name],
            )?;
        }
        Ok(())
    }
    pub(crate) fn list_run_mcp(&self, run: i64, args: &Value) -> Result<String> {
        let query = match args.get("query") {
            None => "",
            Some(Value::String(s)) => s.trim(),
            _ => return Ok("Provide query as text.".into()),
        };
        let (server, tool) = match args.get("after") {
            None => ("", ""),
            Some(cursor) => match (cursor["server"].as_str(), cursor["tool"].as_str()) {
                (Some(server), Some(tool)) => (server, tool),
                _ => return Ok("Use the after cursor returned by the preceding page.".into()),
            },
        };
        let mut stmt = self.0.prepare_cached(
            "SELECT g.server,t.name,t.definition FROM job_runs j JOIN local_mcp_grants g ON g.bot=j.bot
             JOIN local_mcp_tools t ON t.server=g.server AND t.name=g.tool JOIN local_mcp_servers s ON s.name=g.server
             WHERE j.id=?1 AND j.finished IS NULL AND s.enabled AND NOT EXISTS(SELECT 1 FROM run_stops WHERE run=j.id)
             AND (g.server,t.name)>(?2,?3) AND (?4='' OR instr(lower(g.server||' '||t.name||' '||
             coalesce(json_extract(t.definition,'$.description'),'')),lower(?4))>0)
             ORDER BY g.server,t.name LIMIT 257")?;
        let mut rows = stmt.query(params![run, server, tool, query])?;
        let mut list = Vec::new();
        let mut bytes = 0;
        let mut last = Value::Null;
        while let Some(row) = rows.next()? {
            let server: String = row.get(0)?;
            let name: String = row.get(1)?;
            let raw: String = row.get(2)?;
            if !list.is_empty() && (list.len() == 256 || bytes + raw.len() > 65536) {
                return Ok(json!({"tools":list,"after":last}).to_string());
            }
            let definition: Value =
                serde_json::from_str(&raw).map_err(|_| rusqlite::Error::InvalidQuery)?;
            bytes += raw.len();
            last = json!({"server":server,"tool":name});
            list.push(json!({"server":server,"tool":definition}));
        }
        Ok(json!(list).to_string())
    }
}
enum Dispatch {
    Send(String),
    Previous(String),
}
fn db(run: &ToolRun) -> Result<rusqlite::Connection> {
    let db = rusqlite::Connection::open_with_flags(
        &run.path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    db.pragma_update(None, "foreign_keys", true)?;
    Ok(db)
}
const AUTHORIZED: &str = "SELECT s.url FROM local_mcp_servers s JOIN local_mcp_grants g ON g.server=s.name JOIN job_runs j ON j.bot=g.bot WHERE s.enabled AND g.server=?1 AND g.tool=?2 AND j.id=?3 AND j.finished IS NULL AND NOT EXISTS(SELECT 1 FROM run_stops WHERE run=j.id)";
pub(crate) async fn call(
    run: ToolRun,
    id: String,
    args: Value,
) -> std::result::Result<String, String> {
    let (Some(server), Some(tool), Some(input)) = (
        args["server"].as_str(),
        args["tool"].as_str(),
        args["arguments"].as_object(),
    ) else {
        return Ok("MCP 调用需要服务器、工具名称和参数对象".into());
    };
    let (server, tool) = (server.to_owned(), tool.to_owned());
    let mut input = json!(input);
    input.sort_all_objects();
    let digest = ring::digest::digest(&ring::digest::SHA256, input.to_string().as_bytes());
    let dispatch = {
        let (run, id, server, tool) = (run.clone(), id.clone(), server.clone(), tool.clone());
        tokio::task::spawn_blocking(move || -> Result<Dispatch> {
            let mut db = db(&run)?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let url = tx
                .query_row(AUTHORIZED, params![server, tool, run.run], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?;
            let Some(url) = url else {
                return Ok(Dispatch::Previous(
                    "此 Bot 未获准在本回合调用该 MCP 工具".into(),
                ));
            };
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO local_mcp_calls(run,call_id,server,tool,argument_digest) VALUES(?,?,?,?,?)",
                params![run.run, id, server, tool, digest.as_ref()],
            )?;
            if inserted == 0 {
                let (s, t, body, prior): (String, String, Option<String>, Option<Vec<u8>>) = tx.query_row(
                    "SELECT server,tool,result,argument_digest FROM local_mcp_calls WHERE run=? AND call_id=?",
                    params![run.run, id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )?;
                return Ok(Dispatch::Previous(if s != server || t != tool || prior.as_deref().is_some_and(|p| p != digest.as_ref()) {
                    "工具调用编号冲突".into()
                } else if prior.is_none() {
                    "历史调用已派发，无法核对原参数".into()
                } else {
                    body.unwrap_or_else(|| "之前的调用已派发，结果尚未确认".into())
                }));
            }
            tx.commit()?;
            Ok(Dispatch::Send(url))
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?
    };
    let url = match dispatch {
        Dispatch::Send(url) => url,
        Dispatch::Previous(result) => return Ok(result),
    };
    let check = || -> bool {
        db(&run)
            .and_then(|db| {
                db.query_row(AUTHORIZED, params![server, tool, run.run], |r| {
                    r.get::<_, String>(0)
                })
            })
            .is_ok_and(|s| s == url)
    };
    let result = match crate::mcp_http::invoke(&url, &tool, input, check).await {
        Ok(body) => {
            let text = body.to_string();
            if body["isError"] == true {
                let mut detail = body["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|part| part["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                if let Some(structured) = body.get("structuredContent") {
                    detail.push('\n');
                    detail.push_str(&structured.to_string());
                }
                detail.truncate(detail.floor_char_boundary(32000));
                format!(
                    "MCP 工具执行失败：{}",
                    if detail.is_empty() {
                        "服务器返回 isError=true"
                    } else {
                        &detail
                    }
                )
            } else if text.len() > 32768 {
                "MCP 工具已返回，结果超过 32 KiB".into()
            } else {
                text
            }
        }
        Err(why) => format!("MCP 调用失败：{why}"),
    };
    tokio::task::spawn_blocking(move || -> Result<String> {
        let db = db(&run)?;
        db.execute(
            "UPDATE local_mcp_calls SET result=? WHERE run=? AND call_id=?",
            params![result, run.run, id],
        )?;
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}
pub(crate) fn schemas() -> [Value; 2] {
    [
        json!({"type":"function","function":{"name":"mcp_list_tools","description":"Find authorized MCP tools and input schemas. Filter by query. If the result includes after, pass it unchanged with the same query for the next page.","parameters":{"type":"object","properties":{"query":{"type":"string"},"after":{"type":"object","required":["server","tool"],"properties":{"server":{"type":"string"},"tool":{"type":"string"}}}}}}}),
        json!({"type":"function","function":{"name":"mcp_call_tool","description":"Call one MCP tool authorized for this bot. Use the exact server and tool returned by mcp_list_tools.","parameters":{"type":"object","required":["server","tool","arguments"],"properties":{"server":{"type":"string"},"tool":{"type":"string"},"arguments":{"type":"object","additionalProperties":true}}}}}),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn retries_match_original_arguments_across_reopen() -> crate::jobs::JobResult<()> {
        use axum::{Json, Router, routing::post};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let count = Arc::new(AtomicUsize::new(0));
        let received = count.clone();
        let service = Router::new().route(
            "/",
            post(move |Json(req): Json<Value>| {
                let received = received.clone();
                async move {
                    let result = match req["method"].as_str() {
                        Some("initialize") => {
                            json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}}})
                        }
                        Some("tools/call") => {
                            received.fetch_add(1, Ordering::SeqCst);
                            json!({"content":[{"type":"text","text":"accepted"}]})
                        }
                        _ => json!({}),
                    };
                    Json(json!({"jsonrpc":"2.0","id":req["id"],"result":result}))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let server = tokio::spawn(async move { axum::serve(listener, service).await });
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("calls.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        db.add_mcp_server("stock", &url)?;
        let (_, rev) = db.start_mcp_probe("stock")?;
        db.finish_mcp_probe("stock", rev, Some(&[json!({"name":"reserve"})]))?;
        db.allow_mcp_tool(bot, "stock", "reserve", true)?;
        db.enqueue_text(crate::history::Thread::Bot(bot), "Reserve", None, &[])?;
        let crate::jobs::QueueClaim::Started(turn) = db.claim_direct_queue(bot)? else {
            panic!("missing turn")
        };
        let run = turn.tools(Some(path.clone())).unwrap();
        let args =
            |n| json!({"server":"stock","tool":"reserve","arguments":{"units":n,"item":"book"}});
        let first = call(run.clone(), "one".into(), args(1)).await?;
        assert!(first.contains("accepted"));
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(call(run.clone(), "one".into(), args(1)).await?, first);
        assert_eq!(
            call(run.clone(), "one".into(), args(2)).await?,
            "工具调用编号冲突"
        );
        db.0.execute_batch("ALTER TABLE local_mcp_calls DROP COLUMN argument_digest")?;
        drop(db);
        let migrated = Workspace::open(&path)?;
        assert_eq!(
            migrated.0.query_row(
                "SELECT count(*) FROM local_mcp_calls WHERE argument_digest IS NULL",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            1
        );
        assert!(
            call(run, "one".into(), args(1))
                .await?
                .contains("无法核对原参数")
        );
        assert_eq!(count.load(Ordering::SeqCst), 1);
        server.abort();
        Ok(())
    }

    #[test]
    fn discover_late_grants_by_cursor_or_query() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("catalog.sqlite"))?;
        let bot = db.create_bot("Reader")?;
        db.add_mcp_server("inventory", "http://localhost:10001")?;
        let (_, revision) = db.start_mcp_probe("inventory")?;
        let tools = (0..260).map(|i| json!({"name":format!("count_{i:03}"),
            "description":if i >= 258 {"Reconcile stock"} else {"Count stock"},"inputSchema":{"type":"object"}})).collect::<Vec<_>>();
        db.finish_mcp_probe("inventory", revision, Some(&tools))?;
        for entry in &tools[..259] {
            db.allow_mcp_tool(bot, "inventory", entry["name"].as_str().unwrap(), true)?;
        }
        db.enqueue_text(
            crate::history::Thread::Bot(bot),
            "Find stock tools",
            None,
            &[],
        )?;
        let crate::jobs::QueueClaim::Started(run) = db.claim_direct_queue(bot)? else {
            panic!("missing turn")
        };
        let first: Value = serde_json::from_str(&db.list_run_mcp(run.id(), &json!({}))?)?;
        assert_eq!(first["tools"].as_array().unwrap().len(), 256);
        let rest: Value =
            serde_json::from_str(&db.list_run_mcp(run.id(), &json!({"after":first["after"]}))?)?;
        assert_eq!(rest.as_array().unwrap().len(), 3);
        assert_eq!(rest[0]["tool"]["name"], "count_256");
        let found: Value =
            serde_json::from_str(&db.list_run_mcp(run.id(), &json!({"query":"RECONCILE"}))?)?;
        assert_eq!(found.as_array().unwrap().len(), 1);
        assert_eq!(found[0]["tool"]["name"], "count_258");
        Ok(())
    }

    #[test]
    fn removing_server_revokes_grants_and_invalidates_in_flight_probe() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.sqlite3");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        db.add_mcp_server("inventory", "http://localhost:10001")?;
        let (_, initial) = db.start_mcp_probe("inventory")?;
        let tools = [json!({"name":"count"})];
        assert!(db.finish_mcp_probe("inventory", initial, Some(&tools))?);
        db.allow_mcp_tool(bot, "inventory", "count", true)?;
        let (_, stale) = db.start_mcp_probe("inventory")?;
        db.remove_mcp_server("inventory")?;
        drop(db);
        let mut db = Workspace::open(&path)?;
        assert!(db.mcp_servers(Some(bot))?.is_empty());
        db.add_mcp_server("inventory", "http://localhost:10002")?;
        let (_, current) = db.start_mcp_probe("inventory")?;
        assert!(!db.finish_mcp_probe("inventory", stale, Some(&tools))?);
        assert!(db.finish_mcp_probe("inventory", current, Some(&tools))?);
        assert_eq!(db.mcp_servers(Some(bot))?[0]["tools"][0]["granted"], false);
        Ok(())
    }
}
