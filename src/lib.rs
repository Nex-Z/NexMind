pub mod about_me;
pub mod appearance;
pub mod attachment_drafts;
pub mod backup_file;
mod backup_history;
mod backup_restore;
pub mod bot;
pub mod bot_order;
pub mod bot_skills;
mod bot_template;
pub mod branches;
pub mod cancelled;
pub mod channel;
pub mod check_backs;
pub mod claude;
pub mod codex;
pub mod connections;
pub mod decider;
pub mod delete_rooms;
pub mod delete_tasks;
pub mod departments;
pub mod direct_reads;
pub mod direct_sends;
pub mod drafts;
pub mod export;
pub mod forks;
pub mod goal_decision;
pub mod grok;
pub mod history;
mod hold_words;
pub mod holds;
mod idle_clock;
pub mod inbox;
pub mod inbox_threads;
pub mod jobs;
pub mod live_output;
mod local_cli;
pub mod main_thread;
pub mod map_delivery;
pub mod markdown_view;
pub mod mcp;
pub mod mcp_http;
mod memory_archive;
mod memory_enabled;
mod memory_entries;
pub mod memory_files;
mod memory_forget;
mod memory_journal;
pub mod memory_open;
mod memory_recall;
mod memory_update;
pub mod mentions;
mod model_text;
mod native_sessions;
pub mod ollama;
pub mod pages;
mod peer_tasks;
pub mod person_messages;
pub mod pins;
mod playbooks;
pub mod projects;
pub mod questions;
pub mod queue;
pub mod reactions;
pub mod replies;
pub mod room;
pub mod room_feed;
pub mod room_forks;
pub mod room_questions;
pub mod room_reads;
pub mod room_sends;
pub mod room_threads;
pub mod routines;
pub mod search;
pub mod section_context;
pub mod soul;
pub mod speech;
pub mod stop;
pub mod stop_words;
pub mod task_state;
mod task_wire;
pub mod tasks;
pub mod team_backup;
pub mod team_import;
pub mod team_map;
pub mod team_sections;
pub mod team_template;
pub mod thread_notes;
mod thread_recall;
mod thread_tools;
mod tool_calls;
pub mod turn_limits;
mod utterances;
use rusqlite::{Connection, Result};
use std::{io, path::Path};

pub struct Workspace(Connection);

impl Workspace {
    pub(crate) fn local_directory() -> io::Result<std::path::PathBuf> {
        if let Some(dir) = std::env::var_os("NEXMIND_DATA_DIR") {
            return std::path::absolute(dir);
        }
        let dirs = directories::ProjectDirs::from("", "", "NexMind")
            .ok_or_else(|| io::Error::other("Workspace data directory unavailable"))?;
        Ok(dirs.data_local_dir().to_owned())
    }

    pub fn local() -> Result<Self, Box<dyn std::error::Error>> {
        let dir = Self::local_directory()?;
        std::fs::create_dir_all(&dir)?;
        Ok(Self::open(&dir.join("workspace.sqlite3"))?)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let mut conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL;")?;
        routines::migrate_shared_threads(&mut conn)?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS bots (
            id INTEGER PRIMARY KEY, name TEXT NOT NULL CHECK(length(trim(name))>0));
            CREATE TABLE IF NOT EXISTS appearance(id INTEGER PRIMARY KEY CHECK(id=1),skin TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS bubble_preference(id INTEGER PRIMARY KEY CHECK(id=1),colored INTEGER NOT NULL CHECK(colored IN (0,1)));
            CREATE TABLE IF NOT EXISTS archived_bots(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE);
            CREATE VIEW IF NOT EXISTS visible_bots AS SELECT b.* FROM bots b WHERE NOT EXISTS (SELECT 1 FROM archived_bots a WHERE a.bot=b.id);
            CREATE TABLE IF NOT EXISTS conversational_bots(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE);
            CREATE TABLE IF NOT EXISTS bot_profiles(bot INTEGER PRIMARY KEY REFERENCES bots(id),title TEXT NOT NULL,description TEXT NOT NULL,soul TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS bot_sidebar(bot INTEGER PRIMARY KEY REFERENCES bots(id), pinned INTEGER NOT NULL DEFAULT 0, unread INTEGER NOT NULL DEFAULT 0);
            CREATE TABLE IF NOT EXISTS messages (
            id INTEGER PRIMARY KEY, bot INTEGER NOT NULL REFERENCES bots(id),
            body TEXT NOT NULL CHECK(length(trim(body))>0));
            CREATE TABLE IF NOT EXISTS model_connection(id INTEGER PRIMARY KEY CHECK(id=1),endpoint TEXT NOT NULL,credential TEXT CHECK(credential IS NULL OR (length(credential)=46 AND substr(credential,1,14)='nexmind-model-' AND substr(credential,15) NOT GLOB '*[^a-f0-9]*')));
            CREATE TABLE IF NOT EXISTS provider_models(bot INTEGER NOT NULL REFERENCES bots(id),endpoint TEXT NOT NULL,model TEXT NOT NULL,PRIMARY KEY(bot,endpoint));
            CREATE TABLE IF NOT EXISTS bot_models(bot INTEGER PRIMARY KEY REFERENCES bots(id), model TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS assistant_messages(message INTEGER PRIMARY KEY REFERENCES messages(id));
            CREATE TABLE IF NOT EXISTS channels(id INTEGER PRIMARY KEY,name TEXT NOT NULL CHECK(length(trim(name))>0),instructions TEXT NOT NULL,folder TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS bot_drafts(owner INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,body TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS channel_drafts(owner INTEGER PRIMARY KEY REFERENCES channels(id) ON DELETE CASCADE,body TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS room_rounds(channel INTEGER PRIMARY KEY REFERENCES channels(id),turns INTEGER NOT NULL CHECK(turns BETWEEN 1 AND 5));
            CREATE TABLE IF NOT EXISTS room_policies(channel INTEGER PRIMARY KEY REFERENCES channels(id), mode TEXT NOT NULL CHECK(mode IN ('member','auto','everyone','mentions')), lead INTEGER REFERENCES bots(id));
            CREATE TABLE IF NOT EXISTS channel_members(channel INTEGER NOT NULL REFERENCES channels(id),bot INTEGER NOT NULL REFERENCES bots(id),PRIMARY KEY(channel,bot));
            CREATE TABLE IF NOT EXISTS channel_messages(id INTEGER PRIMARY KEY,channel INTEGER NOT NULL REFERENCES channels(id),body TEXT NOT NULL CHECK(length(trim(body))>0));
            CREATE TABLE IF NOT EXISTS channel_queue(id INTEGER PRIMARY KEY AUTOINCREMENT,channel INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,body TEXT NOT NULL CHECK(length(trim(body))>0),reply_to INTEGER REFERENCES channel_messages(id) ON DELETE SET NULL,queued_at INTEGER NOT NULL DEFAULT (CAST(unixepoch('subsec')*1000 AS INTEGER)));
            CREATE TABLE IF NOT EXISTS bot_pins(owner INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,message INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE);
            CREATE TABLE IF NOT EXISTS channel_pins(owner INTEGER PRIMARY KEY REFERENCES channels(id) ON DELETE CASCADE,message INTEGER NOT NULL REFERENCES channel_messages(id) ON DELETE CASCADE);
            CREATE TABLE IF NOT EXISTS bot_queue(id INTEGER PRIMARY KEY AUTOINCREMENT,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,body TEXT NOT NULL CHECK(length(trim(body))>0),reply_to INTEGER REFERENCES messages(id) ON DELETE SET NULL,queued_at INTEGER NOT NULL DEFAULT (CAST(unixepoch('subsec')*1000 AS INTEGER)));
            CREATE INDEX IF NOT EXISTS queue_by_bot ON bot_queue(bot,id);
            CREATE TABLE IF NOT EXISTS bot_batch_sizes(last_message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,size INTEGER NOT NULL CHECK(size>1));
            CREATE TABLE IF NOT EXISTS queue_mentions(line INTEGER NOT NULL REFERENCES channel_queue(id) ON DELETE CASCADE,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,PRIMARY KEY(line,bot));
            CREATE INDEX IF NOT EXISTS queue_by_channel ON channel_queue(channel,id);
            CREATE TABLE IF NOT EXISTS channel_speakers(message INTEGER PRIMARY KEY REFERENCES channel_messages(id),bot INTEGER NOT NULL REFERENCES bots(id),name TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS messages_by_channel ON channel_messages(channel,id);
            CREATE INDEX IF NOT EXISTS messages_by_bot ON messages(bot,id);",
        )?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS decision_models(endpoint TEXT PRIMARY KEY, model TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS decision_status(endpoint TEXT PRIMARY KEY, outcome TEXT NOT NULL, latency_ms INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS channel_routes(message INTEGER PRIMARY KEY REFERENCES channel_messages(id) ON DELETE CASCADE, probability REAL NOT NULL CHECK(probability BETWEEN 0 AND 1));")?;
        codex::initialize(&tx)?;
        check_backs::initialize(&tx)?;
        peer_tasks::initialize(&tx)?;
        bot_skills::initialize(&tx)?;
        holds::initialize(&tx)?;
        replies::initialize(&tx)?;
        search::initialize(&tx)?;
        export::initialize(&tx)?;
        branches::initialize(&tx)?;
        tasks::initialize(&tx)?;
        task_wire::initialize(&tx)?;
        forks::initialize(&tx)?;
        projects::initialize(&tx)?;
        delete_tasks::initialize(&tx)?;
        jobs::initialize(&tx)?;
        turn_route::initialize(&tx)?;
        mcp::initialize(&tx)?;
        task_state::initialize(&tx)?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS webhook_credentials (
            endpoint TEXT PRIMARY KEY, bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
            digest BLOB NOT NULL, sealed BLOB NOT NULL);
            CREATE TABLE IF NOT EXISTS webhook_definitions (
                id TEXT PRIMARY KEY, endpoint TEXT UNIQUE NOT NULL REFERENCES webhook_credentials(endpoint) ON DELETE CASCADE,
                definition TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS webhook_attempts (
                webhook TEXT NOT NULL REFERENCES webhook_definitions(id) ON DELETE CASCADE, attempt TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS attempts_by_webhook ON webhook_attempts(webhook);
            CREATE TABLE IF NOT EXISTS webhook_deliveries (
                webhook TEXT NOT NULL REFERENCES webhook_definitions(id) ON DELETE CASCADE,
                delivery TEXT NOT NULL, run INTEGER NOT NULL, received INTEGER NOT NULL,
                PRIMARY KEY(webhook,delivery));
            CREATE TABLE IF NOT EXISTS deleted_webhooks (
                id TEXT PRIMARY KEY, endpoint TEXT UNIQUE NOT NULL,
                bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
                definition TEXT NOT NULL, digest BLOB NOT NULL, sealed BLOB NOT NULL, deleted_at INTEGER NOT NULL)")?;
        bot_order::initialize(&tx)?;
        room_threads::initialize(&tx)?;
        attachment_drafts::initialize(&tx)?;
        tx.execute_batch(include_str!("group_holds.sql"))?;
        room_forks::initialize(&tx)?;
        room_reads::initialize(&tx)?;
        turn_limits::initialize(&tx)?;
        speech::initialize(&tx)?;
        questions::initialize(&tx)?;
        direct_sends::initialize(&tx)?;
        tx.execute_batch(include_str!("room_sends.sql"))?;
        routines::initialize(&tx)?;
        main_thread::initialize(&tx)?;
        direct_reads::initialize(&tx)?;
        thread_tools::initialize(&tx)?;
        let migrate_template_owner: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('shared_bot_templates') WHERE name='owner' AND [notnull]=1)", [], |r| r.get(0))?;
        if migrate_template_owner {
            tx.execute_batch(
                "ALTER TABLE shared_template_posts RENAME TO old_shared_template_posts;
                ALTER TABLE shared_bot_templates RENAME TO old_shared_bot_templates;",
            )?;
        }
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS shared_bot_templates(
            id TEXT PRIMARY KEY, owner INTEGER REFERENCES bots(id) ON DELETE CASCADE,
            document TEXT NOT NULL, created INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS shared_template_posts(
            run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE, call TEXT NOT NULL,
            template TEXT NOT NULL REFERENCES shared_bot_templates(id) ON DELETE CASCADE,
            dm INTEGER REFERENCES messages(id) ON DELETE SET NULL,
            room INTEGER REFERENCES channel_messages(id) ON DELETE SET NULL, PRIMARY KEY(run,call)
        );",
        )?;
        if migrate_template_owner {
            tx.execute_batch("INSERT INTO shared_bot_templates(id,owner,document,created) SELECT id,owner,document,created FROM old_shared_bot_templates ORDER BY rowid;
                INSERT INTO shared_template_posts(run,call,template,dm,room) SELECT run,call,template,dm,room FROM old_shared_template_posts;
                DROP TABLE old_shared_template_posts;
                DROP TABLE old_shared_bot_templates;")?;
        }
        thread_notes::initialize(&tx)?;
        memory_journal::initialize(&tx)?;
        memory_update::initialize(&tx)?;
        memory_archive::initialize(&tx)?;
        memory_recall::initialize(&tx)?;
        about_me::initialize(&tx)?;
        memory_forget::initialize(&tx)?;
        memory_enabled::initialize(&tx)?;
        cancelled::initialize(&tx)?;
        inbox::initialize(&tx)?;
        person_messages::initialize(&tx)?;
        reactions::initialize(&tx)?;
        team_import::initialize(&tx)?;
        section_context::initialize(&tx)?;
        playbooks::initialize(&tx)?;
        departments::initialize(&tx)?;
        routines::initialize_waits(&tx)?;
        tx.execute_batch(include_str!("backup_restore.sql"))?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS room_feed_drafts(room INTEGER PRIMARY KEY REFERENCES channels(id) ON DELETE CASCADE,body TEXT NOT NULL)")?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS chat_width_preference(id INTEGER PRIMARY KEY CHECK(id=1), width TEXT NOT NULL CHECK(width IN ('standard','wide','full')));
            CREATE TABLE IF NOT EXISTS interface_preference(id INTEGER PRIMARY KEY CHECK(id=1), advanced INTEGER NOT NULL CHECK(advanced IN (0,1)));
            INSERT OR IGNORE INTO interface_preference SELECT 1, EXISTS(SELECT 1 FROM appearance UNION ALL SELECT 1 FROM bot_drafts UNION ALL SELECT 1 FROM channel_drafts);")?;
        tx.execute_batch(include_str!("bot_colors.sql"))?;
        tx.commit()?;
        Ok(Self(conn))
    }

    pub fn create_bot(&self, name: &str) -> Result<i64> {
        self.0
            .execute("INSERT INTO bots(name) VALUES (?)", [name.trim()])?;
        Ok(self.0.last_insert_rowid())
    }

    pub fn bots(&self) -> Result<Vec<(i64, String)>> {
        self.0
            .prepare("SELECT b.id,b.name FROM visible_bots b JOIN bot_positions p ON p.bot=b.id LEFT JOIN bot_sidebar s ON s.bot=b.id ORDER BY coalesce(s.pinned,0) DESC,p.slot")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    }

    pub fn send(&self, bot: i64, body: &str) -> Result<()> {
        self.send_text(history::Thread::Bot(bot), body, None)
    }

    pub fn recent(&self, bot: i64) -> Result<Vec<String>> {
        self.0.prepare("SELECT body FROM (SELECT id,body FROM active_messages WHERE bot=? ORDER BY id DESC LIMIT 100) ORDER BY id")?
            .query_map([bot], |r| r.get(0))?.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_transcripts_survive_reopen() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.db");
        let db = Workspace::open(&path)?;
        let a = db.create_bot("A")?;
        let b = db.create_bot("B")?;
        db.send(a, "one")?;
        db.send(b, "other")?;
        db.send(a, "two")?;
        assert!(db.send(999, "orphan").is_err());
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.bots()?.len(), 2);
        assert_eq!(db.recent(a)?, ["one", "two"]);
        assert_eq!(db.recent(b)?, ["other"]);
        Ok(())
    }
}
pub mod copilot;
pub mod cursor;
pub mod opencode;
pub mod turn_route;
pub mod webhook_credentials;
pub mod webhook_filter;
pub mod webhook_ingress;
pub mod webhooks;
