use crate::{Workspace, history::Thread};
use rusqlite::{OptionalExtension, Result, params};

impl Thread {
    pub(crate) fn draft_table(self) -> (&'static str, i64) {
        match self {
            Self::Bot(id) => ("bot_drafts", id),
            Self::Channel(id) => ("channel_drafts", id),
        }
    }
}

impl Workspace {
    pub fn draft(&self, thread: Thread) -> Result<String> {
        let (table, owner) = thread.draft_table();
        Ok(self
            .0
            .query_row(
                &format!("SELECT body FROM {table} WHERE owner=?"),
                [owner],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default())
    }

    pub fn set_draft(&self, thread: Thread, body: &str) -> Result<()> {
        let (table, owner) = thread.draft_table();
        if body.is_empty() {
            self.0
                .execute(&format!("DELETE FROM {table} WHERE owner=?"), [owner])?;
        } else {
            self.0.execute(&format!("INSERT INTO {table}(owner,body) VALUES(?,?) ON CONFLICT(owner) DO UPDATE SET body=excluded.body"), params![owner, body])?;
        }
        Ok(())
    }

    pub fn submit_draft(&mut self, thread: Thread, text: &str, target: Option<i64>) -> Result<()> {
        let tx = self.0.transaction()?;
        crate::replies::insert_text(&tx, thread, text, target)?;
        crate::tasks::title_from_submission(&tx, thread, text)?;
        let (table, owner) = thread.draft_table();
        tx.execute(
            &format!("DELETE FROM {table} WHERE owner=? AND body=?"),
            params![owner, text],
        )?;
        tx.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::Channel;
    #[test]
    fn failed_send_preserves_draft_and_success_clears_only_its_owner() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drafts.db");
        let mut db = Workspace::open(&path)?;
        let bot = Thread::Bot(db.create_bot("A")?);
        let room = Thread::Channel(db.create_channel(&Channel {
            name: "R".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![],
        })?);
        db.set_draft(bot, "A\n B")?;
        db.set_draft(room, "room draft")?;
        drop(db);
        let mut db = Workspace::open(&path)?;
        assert_eq!(db.draft(bot)?, "A\n B");
        assert!(db.submit_draft(bot, "A\n B", Some(99)).is_err());
        assert_eq!(db.draft(bot)?, "A\n B");
        db.submit_draft(bot, "A\n B", None)?;
        assert!(db.draft(bot)?.is_empty());
        assert_eq!(db.draft(room)?, "room draft");
        assert_eq!(db.history(bot, None)?.messages.len(), 1);
        Ok(())
    }
}
