use crate::{
    Workspace,
    history::Thread,
    tasks::{insert_task, remember},
};
use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};
use std::collections::BTreeSet;

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS task_sequence(key INTEGER PRIMARY KEY CHECK(key=1),last INTEGER NOT NULL);
        INSERT OR IGNORE INTO task_sequence SELECT 1,-min(coalesce(min(id),0),0) FROM direct_threads;")
}
pub struct DeletedTasks {
    pub deleted: Vec<i64>,
    pub refused: Vec<(i64, &'static str)>,
    pub selected: i64,
}
impl Workspace {
    pub fn delete_tasks(
        &mut self,
        bot: i64,
        ids: &[i64],
        closed_only: bool,
    ) -> Result<DeletedTasks> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        tx.query_row("SELECT id FROM visible_bots WHERE id=?", [bot], |_| Ok(()))?;
        let previous = tx
            .query_row(
                "SELECT thread FROM task_selection WHERE bot=?",
                [bot],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(bot);
        let mut seen = BTreeSet::new();
        let mut deleted = Vec::new();
        let mut refused = Vec::new();
        for &id in ids.iter().filter(|id| seen.insert(**id)) {
            if !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM direct_threads WHERE bot=? AND id=?)",
                params![bot, id],
                |r| r.get::<_, bool>(0),
            )? {
                refused.push((id, "not-found"));
                continue;
            }
            let t = Thread::Bot(id);
            if self
                .turn_running(t)
                .map_err(|_| rusqlite::Error::InvalidQuery)?
            {
                refused.push((id, "busy"));
                continue;
            }
            if closed_only && !tx.query_row("SELECT EXISTS(SELECT 1 FROM thread_closures c LEFT JOIN task_flags f ON f.thread=c.thread WHERE c.thread=? AND coalesce(f.pinned,0)=0)",[id],|r|r.get::<_,bool>(0))? {
                refused.push((id, "not-closed"));
                continue;
            }
            tx.execute("DELETE FROM task_selection WHERE thread=?", [id])?;
            tx.execute("DELETE FROM job_runs WHERE thread=?", [t.wire_id()])?;
            tx.execute("DELETE FROM assistant_messages WHERE message IN (SELECT id FROM direct_messages WHERE bot=?)",[id])?;
            tx.execute("DELETE FROM messages WHERE coalesce(task,bot)=?", [id])?;
            tx.execute("DELETE FROM task_models WHERE thread=?", [id])?;
            tx.execute("DELETE FROM direct_threads WHERE id=?", [id])?;
            deleted.push(id);
        }
        let selected = if deleted.contains(&previous) {
            let next=tx.query_row("SELECT t.id FROM direct_threads t JOIN task_times c ON c.thread=t.id
                LEFT JOIN thread_closures h ON h.thread=t.id LEFT JOIN restored_tasks rt ON rt.dm=t.id
                LEFT JOIN task_flags f ON f.thread=t.id LEFT JOIN task_order_time o ON o.thread=t.id WHERE t.bot=?1 AND NOT EXISTS(SELECT 1 FROM routine_runs rr WHERE rr.thread=t.id)
                ORDER BY CASE WHEN f.archived IS NOT NULL THEN 2 WHEN coalesce(f.pinned,0)=0 AND (h.thread IS NOT NULL OR json_extract(rt.metadata,'$.openedBy') IS NOT NULL OR EXISTS(SELECT 1 FROM peer_thread_openers op WHERE op.target=t.id) OR f.snoozed=0 OR f.snoozed>unixepoch('subsec')*1000) THEN 1 ELSE 0 END,
                coalesce(f.pinned,0) DESC,coalesce(o.stamp,c.created) DESC,t.id LIMIT 1",[bot],|r|r.get(0)).optional()?;
            let id = match next {
                Some(t) => t,
                None => insert_task(&tx, bot, "")?,
            };
            remember(&tx, bot, id)?;
            id
        } else {
            previous
        };
        crate::main_thread::keep_open(&tx, bot)?;
        tx.commit()?;
        Ok(DeletedTasks {
            deleted,
            refused,
            selected,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{forks::Anchor, jobs::End, room::Turn};
    #[test]
    fn deleting_closed_selection_prefers_personal_task_over_local_handoff() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local-handoff.sqlite");
        let mut db = Workspace::open(&path)?;
        let writer = db.create_bot("Writer")?;
        let desk = db.create_bot("Desk")?;
        let handed = db.create_task(writer, "Review", false)?;
        let personal = db.create_task(writer, "Notes", false)?;
        db.0.execute("INSERT INTO peer_thread_openers(target,sender,name,origin,standing,at) VALUES(?,?,'Desk',?,1,1)",
            params![handed, desk, desk])?;
        db.0.execute(
            "INSERT INTO task_order_time(thread,stamp) VALUES(?,?)",
            params![handed, i64::MAX],
        )?;
        assert!(db.set_main_thread(writer, Some(handed)).is_err());
        db.0.execute(
            "INSERT INTO thread_closures(thread,actor,name,at) VALUES(?,?,'Desk',1)",
            params![writer, desk],
        )?;
        let report = db.delete_tasks(writer, &[handed, writer, desk, writer], true)?;
        assert_eq!(report.deleted, [writer]);
        assert_eq!(
            report.refused,
            [(handed, "not-closed"), (desk, "not-found")]
        );
        assert_eq!(report.selected, personal);
        drop(db);
        assert_eq!(Workspace::open(&path)?.main_thread_id(writer)?, personal);
        Ok(())
    }

    #[test]
    fn deleting_selected_task_skips_handoffs_unless_pinned() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Workspace::open(&dir.path().join("delete.sqlite"))?;
        let bot = db.create_bot("Writer")?;
        let handed = db.create_task(bot, "Hand-off", false)?;
        db.0.execute(
            "INSERT INTO restored_tasks(dm,metadata) VALUES(?,?)",
            params![handed, r#"{"openedBy":{"name":"Reviewer"}}"#],
        )?;
        db.0.execute(
            "INSERT OR REPLACE INTO task_order_time(thread,stamp) VALUES(?,?)",
            params![handed, i64::MAX],
        )?;
        let selected = db.create_task(bot, "Temporary", true)?;
        assert_eq!(db.delete_tasks(bot, &[selected], false)?.selected, bot);
        db.update_task(
            bot,
            handed,
            crate::task_state::TaskPatch {
                pinned: Some(true),
                ..Default::default()
            },
        )?;
        let selected = db.create_task(bot, "Temporary", true)?;
        assert_eq!(db.delete_tasks(bot, &[selected], false)?.selected, handed);
        Ok(())
    }

    #[test]
    fn deletion_keeps_forks_and_exports_and_never_recycles_conversation_ids()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("delete.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("A")?;
        let peer = db.create_bot("Peer")?;
        let thread = Thread::Bot(bot);
        db.send(bot, "first")?;
        db.save_reply(bot, "before deletion")?;
        db.send_text(thread, "quoted", Some(2))?;
        db.pin_message(thread, 2)?;
        db.set_draft(thread, "old draft")?;
        db.enqueue_text(thread, "old queue", Some(2), &[])?;
        let copy = db.fork_task(bot, bot, Anchor::Message(2))?;
        let extra = db.create_task(bot, "extra", false)?;
        db.set_scoped_model(extra, "x", "y")?;
        db.select_task(bot, bot)?;
        let snapshot = db.stored_transcript(thread)?.unwrap();
        let running = db.start_turn(thread, Turn::single(bot))?;
        let report = db.delete_tasks(bot, &[bot, extra, extra, peer], false)?;
        assert_eq!(report.deleted, [extra]);
        assert_eq!(report.refused, [(bot, "busy"), (peer, "not-found")]);
        assert_eq!(report.selected, bot);
        db.end_turn(running, None, End::Stopped, "")?;
        let report = db.delete_tasks(bot, &[bot], true)?;
        assert_eq!(report.refused, [(bot, "not-closed")]);
        let report = db.delete_tasks(bot, &[bot], false)?;
        assert_eq!(report.selected, copy);
        assert!(db.start_turn(thread, Turn::single(bot)).is_err());
        assert!(db.visible_title(thread)?.is_none());
        assert!(db.waiting_lines()?.is_empty());
        assert_eq!(db.recent(copy)?, ["first", "before deletion"]);
        let mut json = Vec::new();
        snapshot.write_download(&mut json, true)?;
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&json)?["messages"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        let staged = snapshot.stage_file()?;
        let dest = dir.path().join("saved.md");
        staged.save(&dest)?;
        assert!(std::fs::read_to_string(dest)?.contains("before deletion"));
        let report = db.delete_tasks(bot, &[copy], false)?;
        assert!(report.selected < extra);
        assert_eq!(db.task_settings(bot)?["tasks"].as_array().unwrap().len(), 1);
        assert_eq!(db.prompt(report.selected)?.len(), 0);
        drop(db);
        let db = Workspace::open(&path)?;
        assert!(
            db.0.prepare("PRAGMA foreign_key_check")?
                .query([])?
                .next()?
                .is_none()
        );
        assert_eq!(db.bots()?.len(), 2);
        Ok(())
    }
}
