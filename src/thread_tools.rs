use crate::{Workspace, history::Thread, memory_update::active};
use rusqlite::{Connection, OptionalExtension, Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS thread_closures(thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,
        actor INTEGER NOT NULL REFERENCES bots(id), name TEXT NOT NULL, at INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS thread_action_receipts(run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,call TEXT NOT NULL,
        response TEXT NOT NULL,PRIMARY KEY(run,call));")
}

pub(crate) fn schemas() -> Vec<Value> {
    let id = json!({"type":"string","description":"A conversation ID returned by list_threads."});
    [
        ("list_threads","List this bot's private conversations, newest created first, 100 per page.",json!({"page":{"type":"integer","minimum":1}}),json!([])),
        ("rename_thread","Rename only the current private conversation to a concise title.",json!({"title":{"type":"string"}}),json!(["title"])),
        ("set_main_thread","Only when requested, choose one of your open private conversations as main. Omit thread_id for the current one, or use clear to restore automatic selection.",json!({"thread_id":id,"clear":{"type":"boolean"}}),json!([])),
        ("close_thread","Mark another idle conversation of yours as finished after reviewing its result. Its messages stay available. Do not retry a refused close.",json!({"thread_id":id}),json!(["thread_id"])),
    ].into_iter().map(|(name,description,properties,required)|json!({"type":"function","function":{"name":name,"description":description,"parameters":{"type":"object","additionalProperties":false,"properties":properties,"required":required}}})).collect()
}

fn list(conn: &Connection, bot: i64, page: u64) -> Result<Value> {
    let total: i64 = conn.query_row(
        "SELECT count(*) FROM visible_direct_threads WHERE bot=?",
        [bot],
        |r| r.get(0),
    )?;
    let offset = page
        .saturating_sub(1)
        .saturating_mul(100)
        .min(i64::MAX as u64) as i64;
    let mut q=conn.prepare_cached("SELECT t.id,t.name,t.bot_name,c.created,coalesce(d.unread,0),f.archived IS NOT NULL,
        CASE WHEN EXISTS(SELECT 1 FROM inbox_asks a WHERE NOT a.is_room AND a.thread=t.id) THEN 'waiting-on-you'
        WHEN EXISTS(SELECT 1 FROM job_runs j WHERE j.thread=CASE WHEN t.id>0 THEN 'bot-'||t.id ELSE 'task-'||(-t.id) END AND j.finished IS NULL) THEN 'running'
        WHEN EXISTS(SELECT 1 FROM bot_queue q WHERE q.bot=t.id) THEN 'queued'
        WHEN h.thread IS NOT NULL THEN 'closed' ELSE 'idle' END
        FROM visible_direct_threads t JOIN task_times c ON c.thread=t.id LEFT JOIN direct_reads d ON d.thread=t.id
        LEFT JOIN task_flags f ON f.thread=t.id LEFT JOIN thread_closures h ON h.thread=t.id WHERE t.bot=? ORDER BY c.created DESC,t.id ASC LIMIT 100 OFFSET ?")?;
    let rows=q.query_map(params![bot,offset],|r|{
        let mut row=json!({"threadId":Thread::Bot(r.get(0)?).wire_id(),"botId":bot.to_string(),"botName":r.get::<_,String>(2)?,
            "title":r.get::<_,String>(1)?,"state":r.get::<_,String>(6)?,"unread":r.get::<_,bool>(4)?,"openedAt":r.get::<_,i64>(3)?,"own":true});
        if r.get::<_,bool>(5)? { row["archived"]=json!(true); }
        Ok(row)
    })?.collect::<Result<Vec<_>>>()?;
    Ok(json!({"threads":rows,"total":total,"page":page,"pageSize":100}))
}

fn direct(raw: Option<&str>, source: Thread) -> Option<i64> {
    match raw.map_or(Some(source), Thread::from_wire) {
        Some(Thread::Bot(id)) => Some(id),
        _ => None,
    }
}
const MISSING: &str = "No matching private conversation belongs to this bot.";

impl Workspace {
    pub(crate) fn organize_thread(
        &self,
        run: i64,
        call: &str,
        name: &str,
        args: &Value,
    ) -> Result<String> {
        let behavior = if name == "list_threads" {
            TransactionBehavior::Deferred
        } else {
            TransactionBehavior::Immediate
        };
        let tx = Transaction::new_unchecked(&self.0, behavior)?;
        let (bot, source) = active(&tx, run)?;
        if name == "list_threads" {
            let page = args.get("page").map_or(Some(1), Value::as_u64);
            return match page.filter(|&n| n > 0) {
                Some(page) => Ok(list(&tx, bot, page)?.to_string()),
                None => Ok("Expected a positive page number.".into()),
            };
        }
        if let Some(old) = tx
            .query_row(
                "SELECT response FROM thread_action_receipts WHERE run=? AND call=?",
                params![run, call],
                |r| r.get(0),
            )
            .optional()?
        {
            return Ok(old);
        }
        let result=match name {
            "rename_thread"=>{
                let Thread::Bot(id)=source else{return Ok("Only the current private conversation can be renamed.".into());};
                let title=args["title"].as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
                if title.is_empty(){return Ok("Provide a short title.".into());}
                let old:String=tx.query_row("SELECT name FROM visible_direct_threads WHERE id=?",[id],|r|r.get(0))?;
                if old.ends_with(" · Results") || tx.query_row("SELECT EXISTS(SELECT 1 FROM routine_runs WHERE thread=?)",[id],|r|r.get::<_,bool>(0))? {return Ok("An automation results conversation keeps its name.".into());}
                let title=crate::tasks::task_title(&title);
                tx.execute("UPDATE direct_threads SET title=? WHERE id=?",params![title,id])?;
                json!({"renamed":true,"title":title,"previous":old})
            }
            "set_main_thread"=>{
                if args.get("clear").is_some_and(|v|!v.is_boolean()) || args.get("thread_id").is_some_and(|v|!v.is_string()) {return Ok("Invalid main thread arguments.".into());}
                let raw=args["thread_id"].as_str().map(str::trim).filter(|s|!s.is_empty());
                let clear=args["clear"]==true;
                if clear && raw.is_some(){return Ok("Set a thread or clear the selection.".into());}
                let choice=if clear {None} else {
                    let Some(id)=direct(raw,source) else{return Ok(MISSING.into());};Some(id)
                };
                match crate::main_thread::set_choice(&tx,bot,choice){
                    Ok(())=>json!({"cleared":clear,"threadId":choice.map(|id|Thread::Bot(id).wire_id())}),
                    Err(rusqlite::Error::InvalidQuery)=>return Ok("Choose an open conversation belonging to this bot.".into()),
                    Err(e)=>return Err(e),
                }
            }
            "close_thread"=>{
                let Some(raw)=args["thread_id"].as_str() else{return Ok("Provide a private conversation ID.".into());};
                let Some(id)=direct(Some(raw),source) else{return Ok(MISSING.into());};
                if source==Thread::Bot(id){return Ok("Finish the current turn before closing it from another conversation.".into());}
                let info=tx.query_row("SELECT t.name,t.bot_name, f.archived IS NOT NULL FROM visible_direct_threads t LEFT JOIN task_flags f ON f.thread=t.id WHERE t.id=? AND t.bot=?",params![id,bot],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,bool>(2)?))).optional()?;
                let Some((title,who,archived))=info else{return Ok(MISSING.into());};
                let busy:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM job_runs WHERE thread=?1 AND finished IS NULL)
                    OR EXISTS(SELECT 1 FROM bot_queue WHERE bot=?2) OR EXISTS(SELECT 1 FROM inbox_asks WHERE NOT is_room AND thread=?2)",params![Thread::Bot(id).wire_id(),id],|r|r.get(0))?;
                if busy{return Ok("The target is running, queued or waiting for an answer. Leave it open.".into());}
                let inserted=tx.execute("INSERT OR IGNORE INTO thread_closures(thread,actor,name,at) VALUES(?,?,?,CAST(unixepoch('subsec')*1000 AS INTEGER))",params![id,bot,who])?;
                if inserted>0 {tx.execute("UPDATE direct_reads SET unread=0,held=NULL WHERE thread=?",[id])?;}
                json!({"closed":true,"alreadyClosed":inserted==0,"threadId":Thread::Bot(id).wire_id(),"botName":who,"title":title,"archived":archived})
            }
            _=>return Ok("Unknown conversation action.".into())
        }.to_string();
        tx.execute(
            "INSERT INTO thread_action_receipts VALUES(?,?,?)",
            params![run, call, result],
        )?;
        tx.commit()?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{jobs::End, room::Turn, task_state::TaskPatch};
    #[test]
    fn bot_actions_require_an_owned_idle_target_and_reopen_on_admission()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let d = tempfile::tempdir()?;
        let mut db = Workspace::open(&d.path().join("tools.db"))?;
        let bot = db.create_bot("Writer")?;
        let peer = db.create_bot("Review")?;
        let side = db.create_task(bot, "Filed", false)?;
        let target = Thread::Bot(side).wire_id();
        for n in 0..100 {
            db.create_task(bot, &n.to_string(), false)?;
        }
        let run = db.start_turn(Thread::Bot(bot), Turn::single(bot))?;
        let call = |args| db.organize_thread(run.id(), "listing", "list_threads", &args);
        let page: Value = serde_json::from_str(&call(json!({"page":2}))?)?;
        assert_eq!(page["total"], 102);
        assert_eq!(page["threads"].as_array().unwrap().len(), 2);
        assert_eq!(page["threads"][1]["state"], "running");
        let rename = db.organize_thread(
            run.id(),
            "name",
            "rename_thread",
            &json!({"title":"  Green   report  "}),
        )?;
        assert_eq!(
            serde_json::from_str::<Value>(&rename)?["title"],
            "Green report"
        );
        for (raw, why) in [
            (Thread::Bot(peer).wire_id(), "matching"),
            (Thread::Bot(bot).wire_id(), "current"),
        ] {
            assert!(
                db.organize_thread(run.id(), "no", "close_thread", &json!({"thread_id":raw}))?
                    .contains(why)
            );
        }
        let item = json!({"thread_id":target});
        let q = db.enqueue_text(Thread::Bot(side), "later", None, &[])?;
        assert!(
            db.organize_thread(run.id(), "busy", "close_thread", &item)?
                .contains("queued")
        );
        db.cancel_waiting(Thread::Bot(side), q)?;
        let changed = db.organize_thread(run.id(), "main", "set_main_thread", &item)?;
        assert_eq!(serde_json::from_str::<Value>(&changed)?["threadId"], target);
        let first = db.organize_thread(run.id(), "done", "close_thread", &item)?;
        assert_eq!(
            db.organize_thread(run.id(), "done", "close_thread", &item)?,
            first
        );
        db.update_task(
            bot,
            side,
            TaskPatch {
                pinned: Some(true),
                ..Default::default()
            },
        )?;
        assert_eq!(
            db.delete_tasks(bot, &[side], true)?.refused[0].1,
            "not-closed"
        );
        let next = db.start_turn(Thread::Bot(side), Turn::single(bot))?;
        assert!(
            db.direct_tasks()?
                .iter()
                .find(|t| t.id == side)
                .unwrap()
                .closed_by
                .is_none()
        );
        db.end_turn(next, None, End::Completed, "again")?;
        db.update_task(
            bot,
            side,
            TaskPatch {
                pinned: Some(false),
                ..Default::default()
            },
        )?;
        db.organize_thread(run.id(), "again", "close_thread", &item)?;
        assert_eq!(db.delete_tasks(bot, &[side], true)?.deleted, [side]);
        db.end_turn(run, None, End::Completed, "ready")?;
        Ok(())
    }
}
