use crate::Workspace;
use rusqlite::{Connection, OptionalExtension, Result, Transaction, TransactionBehavior, params};

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS bot_main_threads(
        bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
        choice INTEGER REFERENCES direct_threads(id) ON DELETE SET NULL,
        kept INTEGER REFERENCES direct_threads(id) ON DELETE SET NULL);
        CREATE VIEW IF NOT EXISTS resolved_main_threads AS SELECT b.id AS bot,
            coalesce(m.kept,(SELECT t.id FROM direct_threads t JOIN task_times c ON c.thread=t.id WHERE t.bot=b.id ORDER BY c.created,t.id DESC LIMIT 1)) AS id
            FROM visible_bots b LEFT JOIN bot_main_threads m ON m.bot=b.id;
        CREATE TRIGGER IF NOT EXISTS first_main_thread AFTER INSERT ON direct_threads BEGIN
            INSERT OR IGNORE INTO bot_main_threads(bot,kept) VALUES(NEW.bot,NEW.id); UPDATE bot_main_threads SET kept=NEW.id WHERE bot=NEW.bot AND kept IS NULL; END;")?;
    let existing = tx
        .prepare("SELECT id FROM bots WHERE id NOT IN(SELECT bot FROM bot_main_threads)")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<Vec<i64>>>()?;
    for bot in existing {
        let kept = initial(tx, bot)?;
        tx.execute(
            "INSERT INTO bot_main_threads(bot,kept) VALUES(?,?)",
            params![bot, kept],
        )?;
    }
    Ok(())
}

fn initial(db: &Connection, bot: i64) -> Result<Option<i64>> {
    db.query_row("SELECT t.id FROM direct_threads t JOIN task_times c ON c.thread=t.id
        LEFT JOIN task_flags f ON f.thread=t.id LEFT JOIN task_selection s ON s.bot=t.bot
        WHERE t.bot=? AND f.archived IS NULL AND NOT EXISTS(SELECT 1 FROM routine_runs rr WHERE rr.thread=t.id) ORDER BY
        (SELECT max(m.id) FROM direct_messages m WHERE m.bot=t.id AND NOT EXISTS(SELECT 1 FROM assistant_messages a WHERE a.message=m.id)) DESC,
        (t.id=coalesce(s.thread,t.bot)) DESC,c.created,t.id DESC LIMIT 1",[bot],|r|r.get(0)).optional()
}

pub(crate) fn keep_open(db: &Connection, bot: i64) -> Result<()> {
    db.execute("UPDATE bot_main_threads SET kept=(SELECT t.id FROM direct_threads t JOIN task_times c ON c.thread=t.id
        LEFT JOIN task_flags f ON f.thread=t.id LEFT JOIN restored_tasks rt ON rt.dm=t.id WHERE t.bot=?1 AND f.archived IS NULL AND NOT EXISTS(SELECT 1 FROM routine_runs rr WHERE rr.thread=t.id) ORDER BY (json_extract(rt.metadata,'$.openedBy') IS NOT NULL OR EXISTS(SELECT 1 FROM peer_thread_openers op WHERE op.target=t.id)),c.created,t.id DESC LIMIT 1)
        WHERE bot=?1 AND NOT EXISTS(SELECT 1 FROM direct_threads t LEFT JOIN task_flags f ON f.thread=t.id WHERE t.id=kept AND f.archived IS NULL AND NOT EXISTS(SELECT 1 FROM routine_runs rr WHERE rr.thread=t.id))",[bot])?;
    Ok(())
}

pub(crate) fn set_choice(tx: &Connection, bot: i64, choice: Option<i64>) -> Result<()> {
    tx.query_row("SELECT 1 FROM visible_bots WHERE id=?", [bot], |_| Ok(()))?;
    let kept = if let Some(id) = choice {
        let valid=tx.query_row("SELECT EXISTS(SELECT 1 FROM visible_direct_threads t LEFT JOIN task_flags f ON f.thread=t.id WHERE t.bot=? AND t.id=? AND f.archived IS NULL AND NOT EXISTS(SELECT 1 FROM peer_thread_openers op WHERE op.target=t.id) AND NOT EXISTS(SELECT 1 FROM restored_tasks rt WHERE rt.dm=t.id AND (json_extract(rt.metadata,'$.private')=1 OR json_extract(rt.metadata,'$.openedBy') IS NOT NULL)) AND NOT EXISTS(SELECT 1 FROM routine_runs rr WHERE rr.thread=t.id))",params![bot,id],|r|r.get::<_,bool>(0))?;
        if !valid {
            return Err(rusqlite::Error::InvalidQuery);
        }
        Some(id)
    } else {
        initial(tx, bot)?
    };
    tx.execute("INSERT INTO bot_main_threads(bot,choice,kept) VALUES(?,?,?) ON CONFLICT(bot) DO UPDATE SET choice=excluded.choice,kept=excluded.kept",params![bot,choice,kept])?;
    Ok(())
}

impl Workspace {
    pub fn main_thread_id(&self, bot: i64) -> Result<i64> {
        self.0.query_row(
            "SELECT id FROM resolved_main_threads WHERE bot=?",
            [bot],
            |r| r.get(0),
        )
    }
    pub fn set_main_thread(&self, bot: i64, choice: Option<i64>) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        set_choice(&tx, bot, choice)?;
        tx.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{history::Thread, task_state::TaskPatch};

    #[test]
    fn archiving_main_prefers_person_started_even_if_bot_started_is_older() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let handoff = db.create_task(bot, "Hand-off", false)?;
        let personal = db.create_task(bot, "Notes", false)?;
        db.0.execute(
            "INSERT INTO restored_tasks(dm,metadata) VALUES(?,?)",
            params![handoff, r#"{"openedBy":{"name":"Reviewer"}}"#],
        )?;
        let archive = |id| {
            db.update_task(
                bot,
                id,
                TaskPatch {
                    archived: Some(Some(1.)),
                    ..Default::default()
                },
            )
        };
        archive(bot)?;
        assert_eq!(db.main_thread_id(bot)?, personal);
        archive(personal)?;
        assert_eq!(db.main_thread_id(bot)?, handoff);
        drop(db);
        assert_eq!(Workspace::open(&path)?.main_thread_id(bot)?, handoff);
        Ok(())
    }

    #[test]
    fn selection_archive_restore_deletion_and_explicit_reset() -> Result<()> {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("main.sqlite");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("Review")?;
        let b = db.create_bot("Writer")?;
        let side = db.create_task(a, "Forecast", true)?;
        let last = db.create_task(a, "Notes", true)?;
        assert_eq!(db.main_thread_id(a)?, a);
        assert!(db.set_main_thread(b, Some(side)).is_err());
        for metadata in [r#"{"openedBy":"guest"}"#, r#"{"private":true}"#] {
            db.0.execute(
                "INSERT INTO restored_tasks(dm,metadata) VALUES(?,?)",
                params![side, metadata],
            )?;
            let tasks = db.direct_tasks()?;
            assert!(
                !tasks
                    .iter()
                    .find(|task| task.id == side)
                    .unwrap()
                    .can_set_main()
            );
            assert!(db.set_main_thread(a, Some(side)).is_err());
            db.0.execute("DELETE FROM restored_tasks WHERE dm=?", [side])?;
        }
        db.set_main_thread(a, Some(side))?;
        let settings = db.task_settings(a)?;
        assert_eq!(settings["threadId"], Thread::Bot(last).wire_id());
        assert_eq!(settings["mainThreadId"], Thread::Bot(side).wire_id());
        db.update_task(
            a,
            side,
            TaskPatch {
                archived: Some(Some(1.)),
                ..Default::default()
            },
        )?;
        assert_eq!(db.main_thread_id(a)?, a);
        assert!(db.set_main_thread(a, Some(side)).is_err());
        db.update_task(
            a,
            side,
            TaskPatch {
                archived: Some(None),
                ..Default::default()
            },
        )?;
        assert_eq!(db.main_thread_id(a)?, a);
        db.send(last, "latest human message")?;
        db.set_main_thread(a, None)?;
        assert_eq!(db.main_thread_id(a)?, last);
        db.delete_tasks(a, &[last], false)?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.main_thread_id(a)?, a);
        assert_eq!(db.direct_tasks()?.iter().filter(|t| t.main).count(), 2);
        Ok(())
    }
}
