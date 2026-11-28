use crate::{Workspace, tasks::insert_task};
use rusqlite::{Result, Transaction, TransactionBehavior, params};
use std::{collections::BTreeSet, sync::LazyLock};

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS projects(id INTEGER PRIMARY KEY AUTOINCREMENT,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,name TEXT NOT NULL,emoji TEXT,position INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS projects_by_bot ON projects(bot,position);
        CREATE TABLE IF NOT EXISTS task_projects(thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,project INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE);
        CREATE INDEX IF NOT EXISTS tasks_in_project ON task_projects(project);")
}

#[derive(Clone, PartialEq, Debug)]
pub struct Project {
    pub id: i64,
    pub bot: i64,
    pub name: String,
    pub emoji: Option<String>,
}

pub fn valid_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && name.encode_utf16().count() <= 80
}
pub fn valid_emoji(text: &str) -> bool {
    static SINGLE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\A[\p{Emoji}&&[^\p{Emoji_Component}]]\z").unwrap());
    static COMPONENT: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\A\p{Emoji_Component}\z").unwrap());
    text.encode_utf16().count() <= 64
        && !COMPONENT.is_match(text)
        && (SINGLE.is_match(text) || emojis::get(text).is_some_and(|e| e.as_str() == text))
}

impl Workspace {
    pub fn projects(&self) -> Result<Vec<Project>> {
        self.0.prepare("SELECT p.id,p.bot,p.name,p.emoji FROM projects p JOIN visible_bots b ON b.id=p.bot ORDER BY p.bot,p.position,p.id")?.query_map([],|r|Ok(Project{id:r.get(0)?,bot:r.get(1)?,name:r.get(2)?,emoji:r.get(3)?}))?.collect()
    }
    pub fn save_project(
        &self,
        bot: i64,
        id: Option<i64>,
        name: Option<&str>,
        emoji: Option<Option<&str>>,
    ) -> Result<i64> {
        if name.is_some_and(|n| !valid_name(n)) || emoji.flatten().is_some_and(|e| !valid_emoji(e))
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let name = name.map(str::trim);
        if let Some(id) = id {
            self.0.query_row("UPDATE projects SET name=coalesce(?3,name),emoji=CASE WHEN ?4 THEN ?5 ELSE emoji END WHERE id=?1 AND bot=?2 AND bot IN (SELECT id FROM visible_bots) RETURNING id",params![id,bot,name,emoji.is_some(),emoji.flatten()],|r|r.get(0))
        } else {
            let name = name.ok_or(rusqlite::Error::InvalidQuery)?;
            self.0.query_row("INSERT INTO projects(bot,name,emoji,position) SELECT id,?2,?3,(SELECT coalesce(max(position),0)+1 FROM projects WHERE bot=?1) FROM visible_bots WHERE id=?1 RETURNING id",params![bot,name,emoji.flatten()],|r|r.get(0))
        }
    }
    pub fn delete_project(&self, bot: i64, id: i64) -> Result<()> {
        if self.0.execute(
            "DELETE FROM projects WHERE bot=? AND id=? AND bot IN(SELECT id FROM visible_bots)",
            params![bot, id],
        )? != 1
        {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }
    pub fn reorder_projects(&mut self, bot: i64, ordered: &[i64]) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.query_row("SELECT 1 FROM visible_bots WHERE id=?", [bot], |_| Ok(()))?;
        let old = tx
            .prepare("SELECT id FROM projects WHERE bot=?")?
            .query_map([bot], |r| r.get(0))?
            .collect::<Result<BTreeSet<i64>>>()?;
        if old.len() != ordered.len() || old != ordered.iter().copied().collect() {
            return Err(rusqlite::Error::InvalidQuery);
        }
        for (position, id) in ordered.iter().enumerate() {
            tx.execute(
                "UPDATE projects SET position=? WHERE id=?",
                params![position as i64, id],
            )?;
        }
        tx.commit()
    }
    pub fn move_task(&mut self, bot: i64, thread: i64, to: Option<i64>) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        assign(&tx, bot, thread, to)?;
        tx.commit()
    }
    pub fn create_project_task(
        &mut self,
        bot: i64,
        title: &str,
        select: bool,
        project: Option<i64>,
    ) -> Result<i64> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = Self::insert_project_task(&tx, bot, title, select, project)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn create_blank_task_with_files(
        &mut self,
        bot: i64,
        project: Option<i64>,
        files: &[std::path::PathBuf],
    ) -> std::result::Result<i64, Box<dyn std::error::Error + Send + Sync>> {
        self.create_blank_task(bot, project, files, None)
    }

    pub fn create_blank_task(
        &mut self,
        bot: i64,
        project: Option<i64>,
        files: &[std::path::PathBuf],
        approval: Option<&str>,
    ) -> std::result::Result<i64, Box<dyn std::error::Error + Send + Sync>> {
        self.create_blank_task_with_model(bot, project, files, approval, None)
    }

    pub fn create_blank_task_with_model(
        &mut self,
        bot: i64,
        project: Option<i64>,
        files: &[std::path::PathBuf],
        approval: Option<&str>,
        model: Option<(&str, &str)>,
    ) -> std::result::Result<i64, Box<dyn std::error::Error + Send + Sync>> {
        self.create_blank_task_inner(bot, project, files, approval, model, None)
    }

    pub fn send_blank_task(
        &mut self,
        bot: i64,
        project: Option<i64>,
        files: &[std::path::PathBuf],
        approval: Option<&str>,
        model: Option<(&str, &str)>,
        text: &str,
    ) -> std::result::Result<i64, Box<dyn std::error::Error + Send + Sync>> {
        if text.trim().is_empty() && files.is_empty() {
            return Err("消息为空".into());
        }
        self.create_blank_task_inner(bot, project, files, approval, model, Some(text))
    }

    fn create_blank_task_inner(
        &mut self,
        bot: i64,
        project: Option<i64>,
        files: &[std::path::PathBuf],
        approval: Option<&str>,
        model: Option<(&str, &str)>,
        text: Option<&str>,
    ) -> std::result::Result<i64, Box<dyn std::error::Error + Send + Sync>> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = Self::insert_project_task(&tx, bot, "", true, project)?;
        if let Some(mode) = approval {
            Self::apply_simple_approval(&tx, bot, Some(id), mode, false)?;
        }
        if let Some((scope, model)) = model {
            tx.execute(
                "INSERT INTO task_models(thread,endpoint,model) VALUES(?,?,?)",
                params![id, scope, model],
            )?;
        }
        let staged = files
            .iter()
            .map(|path| Self::stage_file_in(&tx, crate::history::Thread::Bot(id), path))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if let Some(text) = text {
            Self::enqueue_direct_draft_in(&tx, id, text, None, &staged, true)?;
        }
        tx.commit()?;
        Ok(id)
    }

    fn insert_project_task(
        tx: &Transaction,
        bot: i64,
        title: &str,
        select: bool,
        project: Option<i64>,
    ) -> Result<i64> {
        let id = insert_task(tx, bot, title)?;
        if project.is_some() {
            assign(tx, bot, id, project)?;
        }
        if select {
            crate::tasks::remember(tx, bot, id)?;
        }

        Ok(id)
    }
}

pub(crate) fn assign(tx: &Transaction<'_>, bot: i64, thread: i64, to: Option<i64>) -> Result<()> {
    tx.query_row(
        "SELECT 1 FROM visible_direct_threads WHERE id=? AND bot=?",
        params![thread, bot],
        |_| Ok(()),
    )?;
    match to {
        Some(project)=>{if tx.execute("INSERT INTO task_projects(thread,project) SELECT ?1,id FROM projects WHERE id=?2 AND bot=?3 ON CONFLICT(thread) DO UPDATE SET project=excluded.project",params![thread,project,bot])?!=1{return Err(rusqlite::Error::InvalidQuery);}}
        None=>{tx.execute("DELETE FROM task_projects WHERE thread=?",[thread])?;}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{forks::Anchor, history::Thread};

    #[test]
    fn first_submission_rolls_back_the_blank_task_on_queue_failure()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("workspace.sqlite"))?;
        let bot = db.create_bot("Review")?;
        let project = db.save_project(bot, None, Some("Work"), None)?;
        let before = db.direct_tasks()?.len();
        let attachment = dir.path().join("meeting.txt");
        std::fs::write(&attachment, "Original notes")?;
        db.0.execute_batch(
            "CREATE TEMP TRIGGER reject_first_send BEFORE INSERT ON bot_queue
             BEGIN SELECT RAISE(ABORT, 'queue denied'); END;",
        )?;
        let send = |db: &mut Workspace| {
            db.send_blank_task(
                bot,
                Some(project),
                std::slice::from_ref(&attachment),
                Some("ask"),
                Some(("cli:codex", "picked")),
                "First message",
            )
        };
        assert!(
            send(&mut db)
                .unwrap_err()
                .to_string()
                .contains("queue denied")
        );
        assert_eq!(db.direct_tasks()?.len(), before);
        assert_eq!(
            db.0.query_row(
                "SELECT (SELECT count(*) FROM task_projects) +
                        (SELECT count(*) FROM task_models) +
                        (SELECT count(*) FROM task_approval_modes) +
                        (SELECT count(*) FROM draft_files) +
                        (SELECT count(*) FROM sent_files)",
                [],
                |row| row.get::<_, i64>(0),
            )?,
            0
        );

        db.0.execute_batch("DROP TRIGGER reject_first_send")?;
        let thread = send(&mut db)?;
        let tasks = db.direct_tasks()?;
        assert_eq!(tasks.len(), before + 1);
        assert!(
            tasks
                .iter()
                .any(|task| task.id == thread && task.selected && task.project == Some(project))
        );
        let body = db.0.query_row(
            "SELECT body FROM bot_queue JOIN desktop_draft_lines ON line=id WHERE bot=?",
            [thread],
            |row| row.get::<_, String>(0),
        )?;
        let (caption, files) = db.transcript_files(Thread::Bot(thread), &body)?;
        assert_eq!(caption, "First message");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].1, "meeting.txt");
        assert_eq!(
            db.scoped_model(thread, "cli:codex")?.as_deref(),
            Some("picked")
        );
        let approval: String = db.0.query_row(
            "SELECT mode FROM task_approval_modes WHERE thread=?",
            [thread],
            |row| row.get(0),
        )?;
        assert_eq!(approval, "ask");
        Ok(())
    }
    #[test]
    fn held_approval_is_committed_only_to_the_new_thread() -> crate::jobs::JobResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("approval.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Review")?;
        let missing = dir.path().join("missing.txt");
        assert!(
            db.create_blank_task_with_model(
                bot,
                None,
                &[missing],
                Some("ask"),
                Some(("cli:codex", "picked"))
            )
            .is_err()
        );
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM task_approval_modes", [], |r| r
                .get::<_, usize>(0))?,
            0
        );
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM task_models", [], |r| r
                .get::<_, usize>(0))?,
            0
        );
        let task = db.create_blank_task_with_model(
            bot,
            None,
            &[],
            Some("ask"),
            Some(("cli:codex", "picked")),
        )?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(
            db.scoped_model(task, "cli:codex")?.as_deref(),
            Some("picked")
        );
        assert_eq!(db.scoped_model(bot, "cli:codex")?, None);
        assert_eq!(db.bot_approval_preference(bot)?, "full");
        assert_eq!(
            db.0.query_row(
                "SELECT mode FROM task_approval_modes WHERE thread=?",
                [task],
                |r| r.get::<_, String>(0)
            )?,
            "ask"
        );
        Ok(())
    }
    #[test]
    fn blank_attachment_uses_bytes_from_selection()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        use crate::attachment_drafts::PendingFile;
        let dir = tempfile::tempdir()?;
        let original = dir.path().join("plan.txt");
        std::fs::write(&original, "first")?;
        let snapshot = PendingFile::capture(&original)?;
        std::fs::write(&original, "changed")?;
        std::fs::remove_file(&original)?;
        let mut db = Workspace::open(&dir.path().join("workspace.sqlite"))?;
        let bot = db.create_bot("Review")?;
        let task =
            db.create_blank_task_with_files(bot, None, std::slice::from_ref(&snapshot.path))?;
        let path = snapshot.path.clone();
        drop(snapshot);
        assert!(!path.exists());
        let file: (String, Vec<u8>) = db.0.query_row(
            "SELECT name,content FROM draft_files WHERE dm=?",
            [task],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(file, ("plan.txt".into(), b"first".to_vec()));
        Ok(())
    }
    #[test]
    fn first_attachment_send_can_retry_without_a_partial_task()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("workspace.sqlite"))?;
        let bot = db.create_bot("Review")?;
        let paths = [dir.path().join("first.txt"), dir.path().join("second.txt")];
        std::fs::write(&paths[0], "one")?;
        assert!(db.create_blank_task_with_files(bot, None, &paths).is_err());
        assert_eq!(db.direct_tasks()?.len(), 1);
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM draft_files", [], |r| r
                .get::<_, usize>(0))?,
            0
        );
        std::fs::write(&paths[1], "two")?;
        let task = db.create_blank_task_with_files(bot, None, &paths)?;
        let files = db.draft_files(Thread::Bot(task))?;
        assert_eq!(files.len(), 2);
        std::fs::remove_file(&paths[0])?;
        db.enqueue_desktop_draft(task, "", None, &files)?;
        Ok(())
    }
    #[test]
    fn failed_selection_rolls_back_new_thread_and_project_before_retry() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("selection.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Review")?;
        let folder = db.save_project(bot, None, Some("Work"), None)?;
        let prior = db.create_project_task(bot, "Existing", true, Some(folder))?;
        let before = db.direct_tasks()?.len();
        db.0.execute_batch("CREATE TEMP TRIGGER reject_selection BEFORE UPDATE ON task_selection BEGIN SELECT RAISE(ABORT, 'selection denied'); END;")?;
        let error = db
            .create_project_task(bot, "", true, Some(folder))
            .unwrap_err();
        assert!(error.to_string().contains("selection denied"));
        drop(db);

        let mut db = Workspace::open(&path)?;
        let tasks = db.direct_tasks()?;
        assert_eq!(tasks.len(), before);
        assert!(tasks.iter().any(|t| t.id == prior && t.selected));
        assert_eq!(
            db.0.query_row(
                "SELECT count(*) FROM task_projects WHERE project=?",
                [folder],
                |r| r.get::<_, usize>(0)
            )?,
            1
        );
        let created = db.create_project_task(bot, "", true, Some(folder))?;
        let tasks = db.direct_tasks()?;
        assert_eq!(tasks.len(), before + 1);
        assert!(
            tasks
                .iter()
                .any(|t| t.id == created && t.selected && t.project == Some(folder))
        );
        Ok(())
    }
    #[test]
    fn folder_operations_preserve_tasks_and_rollback_invalid_cross_bot_moves() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("folders.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("A")?;
        let other = db.create_bot("B")?;
        let inbox = db.save_project(bot, None, Some(" Inbox "), Some(Some("📬")))?;
        let video = db.save_project(bot, None, Some("Media"), Some(Some("👩🏽‍💻")))?;
        let foreign = db.save_project(other, None, Some("Other"), None)?;
        let id = db.create_project_task(bot, "Title", true, Some(inbox))?;
        let ct = Thread::Bot(id);
        db.send(id, "original")?;
        db.set_draft(ct, "draft")?;
        assert!(
            db.create_project_task(bot, "invalid", true, Some(foreign))
                .is_err()
        );
        assert!(
            db.patch_task(bot, id, Some("invalid"), Some(Some(foreign)))
                .is_err()
        );
        assert_eq!(db.visible_title(ct)?.unwrap(), "Title");
        assert!(db.reorder_projects(bot, &[inbox, inbox]).is_err());
        assert!(db.reorder_projects(bot, &[inbox, foreign]).is_err());
        db.reorder_projects(bot, &[video, inbox])?;
        db.save_project(bot, Some(video), Some("Clips"), Some(None))?;
        db.move_task(bot, id, Some(video))?;
        let fork = db.fork_task(bot, id, Anchor::Latest)?;
        assert!(
            db.direct_tasks()?
                .iter()
                .any(|t| t.id == fork && t.project == Some(video))
        );
        drop(db);
        let db = Workspace::open(&path)?;
        let rows = db.projects()?;
        assert_eq!(
            rows.iter().map(|p| p.id).collect::<Vec<_>>(),
            [video, inbox, foreign]
        );
        assert_eq!(rows[0].name, "Clips");
        assert_eq!(rows[0].emoji, None);
        assert!(db.delete_project(other, video).is_err());
        db.delete_project(bot, video)?;
        assert!(
            db.direct_tasks()?
                .iter()
                .filter(|t| t.id == fork || t.id == id)
                .all(|t| t.project.is_none())
        );
        assert_eq!(db.recent(id)?, ["original"]);
        assert_eq!(db.draft(ct)?, "draft");
        assert_eq!(db.projects()?.len(), 2);
        Ok(())
    }
    #[test]
    fn folder_labels_use_utf16_limits_and_whole_emoji() {
        assert!(valid_name(&"猫".repeat(80)));
        assert!(!valid_name(&"😀".repeat(41)));
        for yes in ["📁", "👩🏽‍💻", "🇭🇰", "1️⃣", "🧪", "©", "❤️"] {
            assert!(valid_emoji(yes), "{yes}");
        }
        for no in ["", "12", "#", "0", "🏽", "🇭", "📂📁", "cat", "👩‍📂"] {
            assert!(!valid_emoji(no), "{no}");
        }
    }
}
