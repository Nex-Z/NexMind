use crate::Workspace;
use rusqlite::{OptionalExtension, Result, Transaction, params};

/// Main conversations keep their legacy bot key. Additional conversations use
/// a separate key space so creating a bot can never displace a conversation.
pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='direct_threads')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    tx.execute_batch("CREATE TABLE direct_threads(id INTEGER PRIMARY KEY, bot INTEGER NOT NULL REFERENCES bots(id), title TEXT, CHECK(id=bot OR id<0));
        CREATE INDEX threads_by_owner ON direct_threads(bot,id);
        INSERT INTO direct_threads(id,bot) SELECT id,id FROM bots;
        CREATE TRIGGER main_conversation AFTER INSERT ON bots BEGIN INSERT INTO direct_threads(id,bot) VALUES(NEW.id,NEW.id); END;
        CREATE VIEW visible_direct_threads AS SELECT t.id,t.bot,coalesce(t.title,b.name) AS name,b.name AS bot_name FROM direct_threads t JOIN visible_bots b ON b.id=t.bot;
        CREATE TABLE task_selection(bot INTEGER PRIMARY KEY REFERENCES bots(id), thread INTEGER NOT NULL REFERENCES direct_threads(id));
        CREATE TABLE task_models(thread INTEGER NOT NULL REFERENCES direct_threads(id),endpoint TEXT NOT NULL,model TEXT NOT NULL,PRIMARY KEY(thread,endpoint));
        ALTER TABLE messages ADD COLUMN task INTEGER REFERENCES direct_threads(id);
        CREATE INDEX messages_by_conversation ON messages(coalesce(task,bot),id);
        CREATE TRIGGER check_message_task BEFORE INSERT ON messages WHEN NEW.task IS NOT NULL AND NOT EXISTS(SELECT 1 FROM direct_threads WHERE id=NEW.task AND id<0 AND bot=NEW.bot) BEGIN SELECT RAISE(ABORT,'invalid conversation owner'); END;
        CREATE VIEW direct_messages AS SELECT id,coalesce(task,bot) AS bot,bot AS owner,body,reply_to FROM messages;
        DROP TRIGGER append_dm_path;
        DROP VIEW active_messages;")?;
    let queue_seq: Option<i64> = tx
        .query_row(
            "SELECT seq FROM sqlite_sequence WHERE name='bot_queue'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    // These five tables are leaves of the FK graph. Copy with foreign keys
    // enabled; dropping an old table cannot cascade into another entity.
    for (table, definition) in [
        (
            "bot_drafts",
            "(owner INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,body TEXT NOT NULL)",
        ),
        (
            "bot_pins",
            "(owner INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,message INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE)",
        ),
        (
            "bot_queue",
            "(id INTEGER PRIMARY KEY AUTOINCREMENT,bot INTEGER NOT NULL REFERENCES direct_threads(id) ON DELETE CASCADE,body TEXT NOT NULL CHECK(length(trim(body))>0),reply_to INTEGER REFERENCES messages(id) ON DELETE SET NULL,queued_at INTEGER NOT NULL DEFAULT (CAST(unixepoch('subsec')*1000 AS INTEGER)))",
        ),
        (
            "dm_edges",
            "(message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE, bot INTEGER NOT NULL REFERENCES direct_threads(id),parent INTEGER REFERENCES messages(id),CHECK(parent IS NULL OR parent<message))",
        ),
        (
            "dm_active",
            "(bot INTEGER NOT NULL REFERENCES direct_threads(id),id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,PRIMARY KEY(bot,id)) WITHOUT ROWID",
        ),
    ] {
        tx.execute_batch(&format!("CREATE TABLE {table}_new {definition}; INSERT INTO {table}_new SELECT * FROM {table}; DROP TABLE {table}; ALTER TABLE {table}_new RENAME TO {table};"))?;
    }
    if let Some(seq) = queue_seq {
        tx.execute(
            "UPDATE sqlite_sequence SET seq=max(seq,?) WHERE name='bot_queue'",
            [seq],
        )?;
    }
    tx.execute_batch("CREATE INDEX queue_by_bot ON bot_queue(bot,id);
        CREATE INDEX dm_children ON dm_edges(bot,parent,message);
        CREATE VIEW active_messages AS SELECT m.* FROM dm_active a JOIN direct_messages m ON m.id=a.id AND m.bot=a.bot;
        CREATE TRIGGER append_dm_path AFTER INSERT ON messages BEGIN
        INSERT INTO dm_edges(message,bot,parent) VALUES(NEW.id,coalesce(NEW.task,NEW.bot),(SELECT max(id) FROM dm_active WHERE bot=coalesce(NEW.task,NEW.bot)));
        INSERT INTO dm_active(bot,id) VALUES(coalesce(NEW.task,NEW.bot),NEW.id); END;")
}

pub(crate) fn first_title(text: &str) -> String {
    let text = text.trim();
    let mut content = text;
    if let Some((prefix, rest)) = text.strip_prefix("[From ").and_then(|s| s.split_once(']'))
        && !prefix.contains(['\n', '\r'])
        && let Some((_, authority)) = prefix.rsplit_once(" · ")
        && matches!(
            authority.split(" — ").next(),
            Some("their own request" | "on their behalf at your level" | "information only")
        )
    {
        content = rest.trim();
    }
    let mut lines = content.lines().map(str::trim);
    let first = lines.next().unwrap_or("");
    let line = if first.to_ascii_lowercase().starts_with("<pasted-text")
        && first.ends_with('>')
        && content.to_ascii_lowercase().contains("</pasted-text>")
    {
        lines
            .find(|line| !line.is_empty() && !line.starts_with('<'))
            .unwrap_or("")
    } else {
        first
    };
    if line.is_empty() {
        "New task".into()
    } else if line.encode_utf16().count() > 48 {
        let mut units = 0;
        let mut title = line
            .chars()
            .take_while(|c| {
                units += c.len_utf16();
                units <= 47
            })
            .collect::<String>();
        title.push('…');
        title
    } else {
        line.to_owned()
    }
}
pub(crate) fn title_from_submission(
    db: &rusqlite::Connection,
    t: crate::history::Thread,
    body: &str,
) -> Result<()> {
    if let crate::history::Thread::Channel(id) = t {
        db.execute(
            "UPDATE room_threads SET title=? WHERE id=? AND title IN ('New thread','New task')",
            params![first_title(body), id],
        )?;
    }
    if let crate::history::Thread::Bot(id) = t
        && id < 0
    {
        db.execute(
            "UPDATE direct_threads SET title=? WHERE id=? AND title IN ('New thread','New task')",
            params![first_title(body), id],
        )?;
    }
    Ok(())
}
pub(crate) fn task_title(input: &str) -> String {
    let text = input.trim();
    if text.is_empty() {
        return "New thread".into();
    }
    let mut units = 0;
    text.chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= 80
        })
        .collect()
}
pub(crate) fn insert_task(tx: &Transaction<'_>, bot: i64, title: &str) -> Result<i64> {
    let id: i64 = tx.query_row(
        "UPDATE task_sequence SET last=last+1 WHERE key=1 RETURNING -last",
        [],
        |r| r.get(0),
    )?;
    tx.query_row("INSERT INTO direct_threads(id,bot,title) SELECT ?3,id,?2 FROM visible_bots WHERE id=?1 RETURNING id",params![bot,task_title(title),id],|r|r.get(0))
}

#[derive(Clone, PartialEq)]
pub struct DirectTask {
    pub id: i64,
    pub bot: i64,
    pub title: String,
    pub selected: bool,
    pub main: bool,
    pub routine: bool,
    pub burst: bool,
    pub execution: Option<RoutineExecution>,
    pub user_owned: bool,
    pub waiting_for_teammates: bool,
    pub private: bool,
    pub project: Option<i64>,
    pub pinned: bool,
    pub archived: Option<f64>,
    pub snoozed: Option<f64>,
    pub unread: bool,
    pub closed_by: Option<String>,
    pub read_cursor: Option<i64>,
    pub held: bool,
    pub tail: Option<i64>,
}

#[derive(Clone, PartialEq)]
pub struct RoutineExecution {
    pub run_id: i64,
    pub solo_goal_status: Option<String>,
    pub finished_goal_turns: usize,
    pub goal_title: Option<String>,
    pub goal_anchor: Option<i64>,
    pub goal_job: Option<i64>,
    pub goal_detail: Option<String>,
    pub name: String,
    pub routine: Option<i64>,
    pub destination: Option<i64>,
}

impl DirectTask {
    pub fn shown_in_switcher(&self, open: i64, now: f64) -> bool {
        self.id == open
            || self.main
            || self.pinned
            || (!self.routine
                && !self.burst
                && self.closed_by.is_none()
                && self.archived.is_none()
                && !self.snoozed.is_some_and(|until| until == 0. || until > now))
    }
    pub fn can_set_main(&self) -> bool {
        self.user_owned && !self.private && self.archived.is_none()
    }

    pub fn display_title(&self) -> &str {
        localized_title(&self.title)
    }
}
pub fn localized_title(title: &str) -> &str {
    match title {
        "New thread" | "New task" => "新会话",
        other => other,
    }
}

impl Workspace {
    pub fn direct_tasks(&self) -> Result<Vec<DirectTask>> {
        self.0.prepare("SELECT t.id,t.bot,t.name,t.id=coalesce(s.thread,t.bot),p.project,coalesce(f.pinned,0),f.archived,f.snoozed,t.id=m.id,coalesce(d.unread,0),d.cursor,CASE WHEN d.held IS NULL THEN 0 ELSE (d.held=0 OR EXISTS(SELECT 1 FROM dm_active a WHERE a.bot=t.id AND a.id=d.held)) AND NOT EXISTS(SELECT 1 FROM dm_active a JOIN assistant_messages m ON m.message=a.id WHERE a.bot=t.id AND a.id>d.held) END,(SELECT max(a.id) FROM dm_active a WHERE a.bot=t.id),h.name,run.id IS NOT NULL,(json_extract(rt.metadata,'$.openedBy') IS NOT NULL OR EXISTS(SELECT 1 FROM peer_thread_openers op WHERE op.target=t.id)),coalesce(json_extract(rt.metadata,'$.private')=1,0),EXISTS(SELECT 1 FROM waiting_peer_origins WHERE origin=t.id),run.name,run.routine,dest.thread,CASE WHEN solo.run IS NOT NULL THEN CASE WHEN run.status='cancelled' THEN 'stopped' ELSE coalesce((SELECT state FROM solo_goal_terminal_states WHERE run=solo.run),run.status) END END,CASE WHEN solo.run IS NULL THEN 0 ELSE (SELECT count(*) FROM routine_steps step JOIN job_runs job ON job.id=step.job WHERE step.run=solo.run AND job.finished IS NOT NULL) END,run.id,CASE WHEN solo.run IS NOT NULL THEN run.prompt END,CASE WHEN solo.run IS NOT NULL THEN coalesce((SELECT reason FROM routine_cancellation_reasons WHERE run=solo.run),(SELECT m.body FROM routine_waits w JOIN messages m ON m.id=w.question WHERE w.run=solo.run AND w.ended IS NULL),run.output) END,(SELECT message FROM solo_goal_anchors WHERE run=solo.run),CASE WHEN solo.run IS NOT NULL THEN run.job END,coalesce(length(json_extract(rt.metadata,'$.openedBy.burstId'))>0,0) FROM visible_direct_threads t
            LEFT JOIN routine_runs run ON run.id=(SELECT rr.id FROM routine_runs rr WHERE rr.thread=t.id ORDER BY rr.id DESC LIMIT 1)
            LEFT JOIN routine_solo_goal_runs solo ON solo.run=run.id LEFT JOIN routine_run_destinations dest ON dest.run=run.id LEFT JOIN restored_tasks rt ON rt.dm=t.id LEFT JOIN thread_closures h ON h.thread=t.id LEFT JOIN direct_reads d ON d.thread=t.id JOIN resolved_main_threads m ON m.bot=t.bot JOIN task_times c ON c.thread=t.id LEFT JOIN task_flags f ON f.thread=t.id LEFT JOIN task_order_time o ON o.thread=t.id LEFT JOIN task_projects p ON p.thread=t.id LEFT JOIN task_selection s ON s.bot=t.bot ORDER BY t.bot,coalesce(f.pinned,0) DESC,coalesce(o.stamp,c.created) DESC,t.id")?
            .query_map([], |r| Ok(DirectTask{id:r.get(0)?,bot:r.get(1)?,title:r.get(2)?,selected:r.get(3)?,project:r.get(4)?,pinned:r.get(5)?,archived:r.get(6)?,snoozed:r.get(7)?,main:r.get(8)?,unread:r.get(9)?,read_cursor:r.get(10)?,held:r.get(11)?,tail:r.get(12)?,closed_by:r.get(13)?,routine:r.get(14)?,burst:r.get(28)?,execution:match r.get::<_,Option<String>>(18)? { Some(name)=>Some(RoutineExecution { name,run_id:r.get(23)?,routine:r.get(19)?,destination:r.get(20)?,solo_goal_status:r.get(21)?,goal_anchor:r.get(26)?,goal_job:r.get(27)?,goal_title:r.get::<_,Option<String>>(24)?.map(|goal| crate::goal_decision::card_excerpt(&goal,180)),goal_detail:r.get::<_,Option<String>>(25)?.map(|detail| crate::goal_decision::card_excerpt(&detail,280)),finished_goal_turns:r.get(22)? }),None=>None },user_owned:!r.get::<_,bool>(14)? && !r.get::<_,bool>(15)?,private:r.get(16)?,waiting_for_teammates:r.get(17)?}))?.collect()
    }
    pub fn direct_owner(&self, thread: i64) -> Result<i64> {
        self.0
            .query_row("SELECT bot FROM direct_threads WHERE id=?", [thread], |r| {
                r.get(0)
            })
    }
    pub fn create_task(&mut self, bot: i64, title: &str, select: bool) -> Result<i64> {
        self.create_project_task(bot, title, select, None)
    }
    pub fn select_task(&self, bot: i64, thread: i64) -> Result<()> {
        remember(&self.0, bot, thread)
    }
    pub fn rename_task(&self, bot: i64, thread: i64, title: &str) -> Result<()> {
        self.patch_task(bot, thread, Some(title), None)
    }
    pub fn patch_task(
        &self,
        bot: i64,
        thread: i64,
        title: Option<&str>,
        project: Option<Option<i64>>,
    ) -> Result<()> {
        self.update_task(
            bot,
            thread,
            crate::task_state::TaskPatch {
                title,
                project,
                ..Default::default()
            },
        )
    }
}

pub(crate) fn remember(conn: &rusqlite::Connection, bot: i64, thread: i64) -> Result<()> {
    if conn.execute("INSERT INTO task_selection(bot,thread) SELECT bot,id FROM visible_direct_threads WHERE id=? AND bot=? ON CONFLICT(bot) DO UPDATE SET thread=excluded.thread",params![thread,bot])? != 1 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{history::Thread, jobs::End, pages::Cursor, room::Turn};
    #[test]
    fn switcher_keeps_main_pinned_and_open_tasks_visible() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let db = Workspace::open(&dir.path().join("switcher.sqlite"))?;
        let bot = db.create_bot("Reader")?;
        let mut task = db
            .direct_tasks()?
            .into_iter()
            .find(|t| t.bot == bot)
            .unwrap();
        task.snoozed = Some(0.);
        assert!(task.shown_in_switcher(-1, 100.));
        task.main = false;
        assert!(!task.shown_in_switcher(-1, 100.));
        task.snoozed = Some(100.);
        assert!(task.shown_in_switcher(-1, 100.));
        task.burst = true;
        assert!(!task.shown_in_switcher(-1, 100.));
        task.burst = false;
        task.closed_by = Some("Reader".into());
        assert!(!task.shown_in_switcher(-1, 100.));
        task.archived = Some(1.);
        task.routine = true;
        assert!(task.shown_in_switcher(task.id, 100.));
        task.pinned = true;
        assert!(task.shown_in_switcher(-1, 100.));
        Ok(())
    }
    #[test]
    fn sibling_conversations_keep_independent_state_and_one_bot_identity()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("tasks.sqlite");
        let mut db = Workspace::open(&path)?;
        let owner = db.create_bot("Iris")?;
        let other = db.create_bot("Other")?;
        let a = db.create_task(owner, "Alpha", true)?;
        let b = db.create_task(owner, "Beta", false)?;
        assert_eq!(db.bots()?.len(), 2);
        assert!(db.select_task(other, a).is_err());
        let (ta, tb) = (Thread::Bot(a), Thread::Bot(b));
        assert!(Thread::from_wire(&ta.wire_id()) == Some(ta));
        db.send(owner, "standing secret")?;
        db.send(a, "Alpha secret")?;
        db.send(b, "Beta secret")?;
        db.save_reply(a, "Alpha answer")?;
        db.pin_message(ta, 4)?;
        assert_eq!(
            db.pinned_message(ta)?.unwrap().author.as_deref(),
            Some("Iris")
        );
        assert!(db.pin_message(tb, 4).is_err());
        assert!(db.send_text(tb, "foreign quote", Some(4)).is_err());
        db.set_draft(ta, "pending Alpha")?;
        db.set_draft(tb, "pending Beta")?;
        db.enqueue_text(ta, "queued Alpha", Some(4), &[])?;
        db.set_scoped_model(owner, "custom", "base")?;
        db.set_scoped_model(a, "custom", "override")?;
        assert_eq!(db.scoped_model(b, "custom")?.as_deref(), Some("base"));
        assert_eq!(db.scoped_model(a, "custom")?.as_deref(), Some("override"));
        db.rename_task(owner, b, "Renamed")?;
        assert!(!db.dispatch_bot_queue(b)?);
        assert!(db.dispatch_bot_queue(a)?);
        let prompt = db.prompt(b)?;
        assert_eq!(prompt.len(), 2);
        assert_eq!(prompt[0]["role"], "system");
        assert!(
            prompt[0]["content"]
                .as_str()
                .unwrap()
                .contains("This conversation's notes")
        );
        assert_eq!(
            prompt[1],
            serde_json::json!({"role":"user","content":"Beta secret"})
        );
        assert_eq!(
            db.prompt(a)?.last().unwrap()["content"]
                .as_str()
                .unwrap()
                .contains("Alpha answer"),
            true
        );
        let first = db.start_turn(ta, Turn::single(owner))?;
        let second = db.start_turn(tb, Turn::single(owner))?;
        let anchor = db.prompt_at_leaf(a)?.1;
        db.end_turn(first, anchor, End::Completed, "finished Alpha")?;
        db.end_turn(second, Some(3), End::Completed, "finished Beta")?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.recent(owner)?, ["standing secret"]);
        assert!(db.direct_tasks()?.iter().any(|t| t.id == a && t.selected));
        assert_eq!(db.visible_title(tb)?.as_deref(), Some("Renamed"));
        assert_eq!(db.draft(ta)?, "pending Alpha");
        assert_eq!(db.draft(tb)?, "pending Beta");
        assert_eq!(
            db.wire_page(tb, Cursor::Tail, 20)?.unwrap()["messages"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let hits = crate::search::scoped_search(path.clone(), "secret", Some(tb), 20, || false)?;
        let results = db.wire_search_hits(Some(tb), hits)?.unwrap();
        assert_eq!(results["hits"][0]["botId"], owner.to_string());
        assert_eq!(results["hits"][0]["threadId"], tb.wire_id());
        let mut out = Vec::new();
        db.stored_transcript(ta)?
            .unwrap()
            .write_download(&mut out, false)?;
        let export = String::from_utf8(out)?;
        assert!(
            export.contains("Alpha answer")
                && !export.contains("Beta")
                && !export.contains("standing secret")
        );
        assert!(
            db.0.prepare("PRAGMA foreign_key_check")?
                .query([])?
                .next()?
                .is_none()
        );
        Ok(())
    }
}
