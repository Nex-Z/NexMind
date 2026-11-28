use crate::{Workspace, history::Thread};
use rusqlite::{Result, Transaction, TransactionBehavior, params};

pub const CUSTOM_APPROVAL_RESTRICTION: &str =
    "A thread on Custom approval can only leave it from the packaged desktop app";

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS bot_approval_modes(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,mode TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS task_approval_modes(thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,mode TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS task_flags(thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE, pinned INTEGER NOT NULL DEFAULT 0,archived REAL,snoozed REAL);
        CREATE TABLE IF NOT EXISTS task_order_time(thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,stamp INTEGER NOT NULL);
        CREATE TRIGGER IF NOT EXISTS task_message_order AFTER INSERT ON messages BEGIN
        INSERT INTO task_order_time(thread,stamp) VALUES(coalesce(NEW.task,NEW.bot),CAST(unixepoch('subsec')*1000 AS INTEGER)) ON CONFLICT(thread) DO UPDATE SET stamp=max(stamp,excluded.stamp); END;")?;
    for (name, event) in [
        ("wake_task_start", "INSERT"),
        ("wake_task_end", "UPDATE OF finished"),
    ] {
        tx.execute_batch(&format!("CREATE TRIGGER IF NOT EXISTS {name} AFTER {event} ON job_runs WHEN NEW.thread GLOB 'bot-*' OR NEW.thread GLOB 'task-*' BEGIN UPDATE task_flags SET snoozed=NULL WHERE thread=CASE WHEN NEW.thread GLOB 'bot-*' THEN CAST(substr(NEW.thread,5) AS INTEGER) ELSE -CAST(substr(NEW.thread,6) AS INTEGER) END AND snoozed=0; END;"))?;
    }
    Ok(())
}

#[derive(Default)]
pub struct TaskPatch<'a> {
    pub title: Option<&'a str>,
    pub project: Option<Option<i64>>,
    pub pinned: Option<bool>,
    pub archived: Option<Option<f64>>,
    pub snoozed: Option<Option<f64>>,
    pub pinned_message: Option<Option<i64>>,
}

impl Workspace {
    pub fn bot_approval_preference(&self, bot: i64) -> Result<String> {
        self.0.query_row("SELECT coalesce(m.mode,'full') FROM visible_bots b LEFT JOIN bot_approval_modes m ON m.bot=b.id WHERE b.id=?", [bot], |row| row.get(0))
    }

    /// The bot default applies to new tasks. Existing tasks retain their own
    /// selection unless the user explicitly applies the change everywhere.
    pub fn set_simple_approval(
        &self,
        bot: i64,
        thread: Option<i64>,
        mode: &str,
        all: bool,
    ) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        Self::apply_simple_approval(&tx, bot, thread, mode, all)?;
        tx.commit()
    }
    pub(crate) fn apply_simple_approval(
        tx: &Transaction,
        bot: i64,
        thread: Option<i64>,
        mode: &str,
        all: bool,
    ) -> Result<()> {
        if !matches!(mode, "ask" | "full") || (thread.is_some() && all) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let selected: i64 = tx.query_row("SELECT coalesce(s.thread,b.id) FROM visible_bots b LEFT JOIN task_selection s ON s.bot=b.id WHERE b.id=?", [bot], |r| r.get(0))?;
        let target = thread.unwrap_or(selected);
        tx.query_row(
            "SELECT 1 FROM visible_direct_threads WHERE bot=? AND id=?",
            params![bot, target],
            |_| Ok(()),
        )?;
        let custom: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM direct_threads t LEFT JOIN task_approval_modes a ON a.thread=t.id LEFT JOIN restored_tasks rt ON rt.dm=t.id WHERE t.bot=? AND (? OR t.id=?) AND coalesce(a.mode,json_extract(rt.metadata,'$.approvalMode'),'')='custom')", params![bot,all,target], |r|r.get(0))?;
        if custom {
            return Err(rusqlite::Error::InvalidParameterName(
                CUSTOM_APPROVAL_RESTRICTION.into(),
            ));
        }
        if thread.is_none() {
            if !all {
                tx.execute("INSERT OR IGNORE INTO task_approval_modes(thread,mode) SELECT t.id,coalesce(json_extract(rt.metadata,'$.approvalMode'),(SELECT mode FROM bot_approval_modes WHERE bot=?1),'full') FROM direct_threads t LEFT JOIN restored_tasks rt ON rt.dm=t.id WHERE t.bot=?1 AND t.id<>?2",params![bot,target])?;
            }
            tx.execute("INSERT INTO bot_approval_modes VALUES(?,?) ON CONFLICT(bot) DO UPDATE SET mode=excluded.mode",params![bot,mode])?;
        }
        tx.execute("INSERT INTO task_approval_modes SELECT id,?1 FROM direct_threads WHERE bot=?2 AND (?3 OR id=?4) ON CONFLICT(thread) DO UPDATE SET mode=excluded.mode",params![mode,bot,all,target])?;
        Ok(())
    }
    pub fn update_task(&self, bot: i64, id: i64, patch: TaskPatch<'_>) -> Result<()> {
        if [patch.archived, patch.snoozed]
            .into_iter()
            .flatten()
            .flatten()
            .any(|n| !n.is_finite() || n < 0.)
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        tx.query_row(
            "SELECT 1 FROM visible_direct_threads WHERE id=? AND bot=?",
            params![id, bot],
            |_| Ok(()),
        )?;
        if let Some(title) = patch.title {
            tx.execute(
                "UPDATE direct_threads SET title=? WHERE id=?",
                params![crate::tasks::task_title(title), id],
            )?;
        }
        if let Some(project) = patch.project {
            crate::projects::assign(&tx, bot, id, project)?;
        }
        if patch.pinned.is_some() || patch.archived.is_some() || patch.snoozed.is_some() {
            tx.execute("INSERT INTO task_flags(thread,pinned,archived,snoozed) VALUES(?1,coalesce(?2,0),?3,?4)
                ON CONFLICT(thread) DO UPDATE SET pinned=coalesce(?2,pinned),archived=CASE WHEN ?5 THEN excluded.archived ELSE archived END,
                snoozed=CASE WHEN ?6 THEN excluded.snoozed ELSE snoozed END",
                params![id,patch.pinned,patch.archived.flatten(),patch.snoozed.flatten(),patch.archived.is_some(),patch.snoozed.is_some()])?;
        }
        if let Some(pin) = patch.pinned_message {
            match pin {
                Some(wire) => {
                    let local =
                        crate::forks::local_number(&tx, Thread::Bot(id), wire).map_err(|e| {
                            if matches!(e, rusqlite::Error::QueryReturnedNoRows) {
                                rusqlite::Error::InvalidQuery
                            } else {
                                e
                            }
                        })?;
                    if tx.execute("INSERT INTO bot_pins(owner,message) SELECT bot,id FROM direct_messages WHERE bot=? AND id=? ON CONFLICT(owner) DO UPDATE SET message=excluded.message",params![id,local])?!=1{return Err(rusqlite::Error::InvalidQuery);}
                }
                None => {
                    tx.execute("DELETE FROM bot_pins WHERE owner=?", [id])?;
                }
            }
        }
        if patch.archived.is_some() {
            crate::main_thread::keep_open(&tx, bot)?;
        }
        tx.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{forks::Anchor, jobs::End, room::Turn};
    #[test]
    fn approval_changes_cannot_cross_bot_boundaries_or_partially_replace_custom() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Workspace::open(&dir.path().join("approval.sqlite"))?;
        let first = db.create_bot("Writer")?;
        let second = db.create_bot("Reviewer")?;
        let child = db.create_task(first, "Review", false)?;
        db.set_simple_approval(first, None, "ask", true)?;
        assert!(
            db.set_simple_approval(second, Some(child), "full", false)
                .is_err()
        );
        let locked = db.create_task(first, "Custom", false)?;
        db.0.execute(
            "INSERT INTO restored_tasks(dm,metadata) VALUES(?,?)",
            params![locked, r#"{"approvalMode":"custom"}"#],
        )?;
        let before = db.task_settings(first)?;
        assert!(db.set_simple_approval(first, None, "full", true).is_err());
        assert_eq!(db.task_settings(first)?, before);
        assert_eq!(before["approvalMode"], "ask");
        Ok(())
    }
    #[test]
    fn task_flags_merge_atomically_and_only_activity_snoozes_wake_on_runs()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("flags.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Iris")?;
        let other = db.create_bot("Peer")?;
        let one = db.create_task(bot, "first", false)?;
        let two = db.create_task(bot, "second", false)?;
        let t = Thread::Bot(one);
        db.send(one, "source")?;
        db.send(two, "unrelated")?;
        let fork = db.fork_task(bot, one, Anchor::Latest)?;
        db.update_task(
            bot,
            one,
            TaskPatch {
                pinned: Some(true),
                archived: Some(Some(0.)),
                snoozed: Some(Some(0.)),
                pinned_message: Some(Some(1)),
                ..Default::default()
            },
        )?;
        assert!(
            db.update_task(
                other,
                one,
                TaskPatch {
                    pinned: Some(false),
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(
            db.update_task(
                bot,
                one,
                TaskPatch {
                    archived: Some(None),
                    title: Some("wrong"),
                    pinned_message: Some(Some(2)),
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert_eq!(db.visible_title(t)?.as_deref(), Some("first"));
        let state = db
            .direct_tasks()?
            .into_iter()
            .find(|r| r.bot == bot)
            .unwrap();
        assert_eq!(state.id, one);
        assert_eq!(state.archived, Some(0.));
        assert_eq!(state.snoozed, Some(0.));
        assert!(state.pinned);
        db.update_task(
            bot,
            fork,
            TaskPatch {
                pinned_message: Some(Some(1)),
                ..Default::default()
            },
        )?;
        let fork_pin = db.pinned_message(Thread::Bot(fork))?.unwrap().id;
        assert_ne!(fork_pin, 1);
        let future = chrono::Utc::now().timestamp_millis() as f64 + 3_600_000.;
        db.update_task(
            bot,
            two,
            TaskPatch {
                snoozed: Some(Some(future)),
                ..Default::default()
            },
        )?;
        for id in [one, two] {
            let run = db.start_turn(Thread::Bot(id), Turn::single(bot))?;
            db.end_turn(run, None, End::Stopped, "")?;
        }
        drop(db);
        let db = Workspace::open(&path)?;
        let rows = db.direct_tasks()?;
        assert_eq!(rows.iter().find(|r| r.id == one).unwrap().snoozed, None);
        assert_eq!(
            rows.iter().find(|r| r.id == two).unwrap().snoozed,
            Some(future)
        );
        let settings = db.task_settings(bot)?;
        let item = settings["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["threadId"] == Thread::Bot(fork).wire_id())
            .unwrap();
        assert_eq!(item["pinnedMessageId"], "dm-1");
        db.update_task(
            bot,
            one,
            TaskPatch {
                pinned: Some(false),
                archived: Some(None),
                pinned_message: Some(None),
                ..Default::default()
            },
        )?;
        assert!(db.pinned_message(t)?.is_none());
        assert_eq!(db.recent(one)?, ["source"]);
        Ok(())
    }
}
