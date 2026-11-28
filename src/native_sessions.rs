use crate::person_messages::ToolRun;
#[derive(Clone, Copy)]
pub(crate) enum Engine {
    Claude,
    Grok,
    OpenCode,
    Copilot,
    Cursor,
}
impl Engine {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Cursor => "Cursor",
            Self::Grok => "Grok",
            Self::OpenCode => "OpenCode",
            Self::Copilot => "GitHub Copilot",
        }
    }

    fn table(self) -> &'static str {
        match self {
            Self::Claude => "claude_sessions",
            Self::Cursor => "cursor_sessions",
            Self::Copilot => "copilot_sessions",
            Self::OpenCode => "opencode_sessions",
            Self::Grok => "grok_sessions",
        }
    }
}
use rusqlite::{OptionalExtension, params};

pub(crate) fn take_session(
    engine: Engine,
    run: &ToolRun,
    anchor: Option<i64>,
) -> rusqlite::Result<(String, Option<String>)> {
    let mut db = rusqlite::Connection::open_with_flags(
        &run.path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let (wire, bot): (String, i64) = tx.query_row(
        "SELECT thread,bot FROM job_runs WHERE id=? AND finished IS NULL",
        [run.run],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let table = engine.table();
    let session=tx.query_row(&format!("SELECT s.session FROM {table} s JOIN job_runs j ON s.run=j.id JOIN dm_edges e ON e.parent=j.dm WHERE s.thread=? AND s.bot=? AND j.outcome='done' AND e.message=?"),params![wire,bot,anchor],|r|r.get::<_,String>(0)).optional()?;
    // The CLI can advance its own transcript even if our process dies before settlement.
    tx.execute(
        &format!("DELETE FROM {table} WHERE thread=? AND bot=?"),
        params![wire, bot],
    )?;
    tx.commit()?;
    Ok((format!("{wire}-{bot}"), session))
}
pub(crate) fn save_session(
    engine: Engine,
    run: &ToolRun,
    native: &str,
    context: Option<(i64, Option<i64>)>,
) -> rusqlite::Result<()> {
    let mut db = rusqlite::Connection::open_with_flags(
        &run.path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    let table = engine.table();
    let tx = db.transaction()?;
    let saved = tx.execute(&format!("INSERT INTO {table}(thread,bot,session,run) SELECT thread,bot,?,id FROM job_runs WHERE id=? AND finished IS NULL ON CONFLICT(thread,bot) DO UPDATE SET session=excluded.session,run=excluded.run"),params![native,run.run])?;
    if saved > 0
        && let Some((tokens, window)) = context
    {
        tx.execute(
            "INSERT INTO context_readings(run,tokens,window) VALUES(?,?,?)",
            params![run.run, tokens, window],
        )?;
    }
    tx.commit()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opencode_session_reopens_only_at_the_saved_branch_tip() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let db = rusqlite::Connection::open(file.path()).unwrap();
        db.execute_batch("CREATE TABLE bots(id INTEGER PRIMARY KEY); INSERT INTO bots VALUES(7); CREATE TABLE job_runs(id INTEGER PRIMARY KEY, thread TEXT, bot INTEGER, finished INTEGER, outcome TEXT, dm INTEGER);
            CREATE TABLE dm_edges(parent INTEGER,message INTEGER);
            INSERT INTO job_runs VALUES(1,'dm-7',7,NULL,NULL,10);
            INSERT INTO dm_edges VALUES(10,11);").unwrap();
        let tx = db.unchecked_transaction().unwrap();
        crate::codex::initialize(&tx).unwrap();
        tx.commit().unwrap();
        let run = ToolRun {
            path: file.path().into(),
            run: 1,
        };
        save_session(Engine::OpenCode, &run, "ses_previous", None).unwrap();
        db.execute_batch(
            "UPDATE job_runs SET finished=1,outcome='done' WHERE id=1;
            INSERT INTO job_runs VALUES(2,'dm-7',7,NULL,NULL,20);",
        )
        .unwrap();
        let next = ToolRun { run: 2, ..run };
        assert_eq!(take_session(Engine::Grok, &next, Some(11)).unwrap().1, None);
        assert_eq!(
            take_session(Engine::OpenCode, &next, Some(11))
                .unwrap()
                .1
                .as_deref(),
            Some("ses_previous")
        );
        save_session(Engine::OpenCode, &next, "ses_next", None).unwrap();
        db.execute_batch(
            "UPDATE job_runs SET finished=2,outcome='done' WHERE id=2;
            INSERT INTO dm_edges VALUES(20,21);
            INSERT INTO job_runs VALUES(3,'dm-7',7,NULL,NULL,30);",
        )
        .unwrap();
        let branch = ToolRun { run: 3, ..next };
        assert_eq!(
            take_session(Engine::OpenCode, &branch, Some(11)).unwrap().1,
            None
        );
    }
}
