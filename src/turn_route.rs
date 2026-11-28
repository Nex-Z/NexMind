use regex::{Regex, RegexBuilder};
use serde_json::Value;
use std::{collections::HashSet, sync::LazyLock};

static ACTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(build|fix|debug|implement|refactor|write|create|generate|deploy|install|run|test|search|find|look up|browse|open|edit|change|update|delete|remove|rename|move|migrate|analy[sz]e|review|compare|research|summari[sz]e|translate|draft|send|email|schedule|book|download|upload|scrape|clone|commit|push|merge|plan|design|calculate|convert)\b").unwrap()
});
static CODE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(r"`{3}|`[^`\n]+\x60|\b(function|const|let|class|import|def|SELECT|FROM)\b|[{};]\s*$|\w+\.(ts|tsx|js|py|go|rs|json|md|sh|yml|yaml|sql|css|html)\b|https?://|(^|\s)[~.]?/[\w.-]+/").multi_line(true).build().unwrap()
});
static CONTINUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(yes|yep|yeah|ok(ay)?|sure|go( ahead| on)?|do it|continue|proceed|please do|sounds good|retry|try again|продолж(и|ай|айте|ите|ить|им)|давай(те)?|дальше)($|[^\pL\pN_])").unwrap()
});
static ACK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(thanks|thank you|thx|ty|cool|nice|great|perfect|awesome|got it|lol|haha)\b[\s!.]*$",
    )
    .unwrap()
});
static FAST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(^|[-_/. ])(haiku|flash|mini|nano|lite|small|fast|instant|spark|turbo|air)($|[-_/. 0-9])").unwrap()
});
static VENDOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(gpt|claude|gemini|glm|deepseek|grok|qwen|mistral|llama|composer|kimi)")
        .unwrap()
});

pub struct DirectTurn<'a> {
    pub conversational: bool,
    pub follows_bot_model: bool,
    pub automated: bool,
    pub text: &'a str,
    pub attachments: usize,
    pub prior_tools: bool,
    pub context_tokens: u64,
}
impl DirectTurn<'_> {
    pub fn simple(&self) -> bool {
        let text = self.text.trim();
        self.conversational
            && self.follows_bot_model
            && !self.automated
            && !text.is_empty()
            && self.attachments == 0
            && text.encode_utf16().count() <= 280
            && text.split('\n').count() <= 4
            && !CODE.is_match(text)
            && !ACTION.is_match(text)
            && !CONTINUE.is_match(text)
            && (!self.prior_tools || ACK.is_match(text))
            && text.bytes().filter(|b| *b == b'?').count() <= 2
    }
    /// Returns an alternate catalog entry only when the current turn can use it.
    pub fn alternate<'a>(
        &self,
        current: &str,
        options: &'a [Value],
        refused: &HashSet<String>,
    ) -> Option<&'a Value> {
        if !self.simple() {
            return None;
        }
        alternate_model(current, options, refused, self.context_tokens)
    }
}

pub(crate) fn alternate_model<'a>(
    current: &str,
    options: &'a [Value],
    refused: &HashSet<String>,
    context_tokens: u64,
) -> Option<&'a Value> {
    if FAST.is_match(current) {
        return None;
    }
    let own = options.iter().find(|o| o["id"] == current)?;
    if own["custom"] == true {
        return None;
    }
    let vendor = |id: &str| VENDOR.find(id).map(|m| m.as_str().to_ascii_lowercase());
    let option = options.iter().find(|o| {
        let Some(id) = o["id"].as_str() else {
            return false;
        };
        let same = if own["provider"].is_string() || o["provider"].is_string() {
            own["provider"] == o["provider"]
        } else {
            vendor(current) == vendor(id)
        };
        same && o["custom"] != true && !refused.contains(id) && FAST.is_match(id)
    })?;
    if let Some(window) = option["contextWindow"].as_u64()
        && window > 0
        && u128::from(context_tokens) * 5 > u128::from(window) * 3
    {
        return None;
    }
    Some(option)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn personal(text: &str) -> DirectTurn<'_> {
        DirectTurn {
            conversational: true,
            follows_bot_model: true,
            automated: false,
            text,
            attachments: 0,
            prior_tools: false,
            context_tokens: 0,
        }
    }
    #[test]
    fn short_chat_only_without_overrides() {
        for text in ["hey, how are you?", "شلونك اليوم؟", "thanks!"] {
            assert!(personal(text).simple());
        }
        for text in [
            "",
            "yes do it",
            "Продолжайте, пожалуйста",
            "server/index.ts",
            "can you research flights",
            "why? how? when?",
            "can you look at https://example.com",
        ] {
            assert!(!personal(text).simple(), "{text}");
        }
        assert!(!personal(&"🙂".repeat(141)).simple());
        assert!(
            !DirectTurn {
                automated: true,
                ..personal("hello")
            }
            .simple()
        );
        assert!(
            !DirectTurn {
                follows_bot_model: false,
                ..personal("hello")
            }
            .simple()
        );
        assert!(
            !DirectTurn {
                attachments: 1,
                ..personal("hello")
            }
            .simple()
        );
        assert!(
            !DirectTurn {
                prior_tools: true,
                ..personal("what else?")
            }
            .simple()
        );
        assert!(
            DirectTurn {
                prior_tools: true,
                ..personal("thanks!")
            }
            .simple()
        );
    }
    #[test]
    fn catalog_order_provider_refusals_and_context() {
        let options = [
            json!({"id":"gpt-pro","provider":"a"}),
            json!({"id":"gemini-flash","provider":"b"}),
            json!({"id":"gpt-fast","provider":"a","custom":true}),
            json!({"id":"gpt-mini","provider":"a","contextWindow":100}),
            json!({"id":"gpt-nano","provider":"a"}),
        ];
        let refused = HashSet::new();
        let mut turn = personal("hello");
        turn.context_tokens = 60;
        assert_eq!(
            turn.alternate("gpt-pro", &options, &refused).unwrap()["id"],
            "gpt-mini"
        );
        turn.context_tokens = 61;
        assert!(turn.alternate("gpt-pro", &options, &refused).is_none());
        assert_eq!(
            turn.alternate("gpt-pro", &options, &HashSet::from(["gpt-mini".into()]))
                .unwrap()["id"],
            "gpt-nano"
        );
        assert!(turn.alternate("gpt-nano", &options, &refused).is_none());
    }
}
pub(crate) fn initialize(tx: &rusqlite::Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS quick_model_messages(
        message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
        run INTEGER UNIQUE NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,
        instance TEXT NOT NULL, model TEXT NOT NULL, label TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS desktop_message_edits(message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE);
        CREATE TABLE IF NOT EXISTS direct_context_usage(thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,tokens INTEGER NOT NULL CHECK(tokens>=0));
        CREATE TABLE IF NOT EXISTS refused_quick_models(instance TEXT NOT NULL, model TEXT NOT NULL,
        PRIMARY KEY(instance,model)) WITHOUT ROWID;",
    )
}

static REFUSED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(400|404)\b|invalid_request_error|model_not_found|not supported|unsupported|not available|does not exist|may not exist|not have access|unknown model|invalid model|no such model|not found").unwrap()
});
pub(crate) fn refusal_names_model(error: &str, model: &str) -> bool {
    REFUSED.is_match(error)
        && [
            Some(model),
            model.rsplit("::").next(),
            model.rsplit('/').next(),
        ]
        .into_iter()
        .flatten()
        .any(|name| !name.is_empty() && error.contains(name))
}

impl crate::Workspace {
    pub fn refused_quick_models(&self, instance: &str) -> rusqlite::Result<HashSet<String>> {
        self.0
            .prepare_cached("SELECT model FROM refused_quick_models WHERE instance=?")?
            .query_map([instance], |r| r.get(0))?
            .collect()
    }
    pub fn record_quick_choice(
        &self,
        run: i64,
        message: i64,
        instance: &str,
        model: &str,
        label: &str,
    ) -> rusqlite::Result<bool> {
        let count = self.0.execute("INSERT INTO quick_model_messages(message,run,instance,model,label)
            SELECT m.id,j.id,?3,?4,?5 FROM job_runs j JOIN direct_messages m ON j.thread=(CASE WHEN m.bot<0 THEN 'task-'||(-m.bot) ELSE 'bot-'||m.bot END)
            WHERE j.id=?1 AND m.id=?2 AND j.finished IS NULL AND NOT EXISTS(SELECT 1 FROM assistant_messages WHERE message=m.id)
            AND NOT EXISTS(SELECT 1 FROM run_stops WHERE run=j.id)
            AND NOT EXISTS(SELECT 1 FROM refused_quick_models WHERE instance=?3 AND model=?4)
            ON CONFLICT(message) DO UPDATE SET run=excluded.run,instance=excluded.instance,model=excluded.model,label=excluded.label",
            rusqlite::params![run,message,instance,model,label])?;
        Ok(count == 1)
    }
    pub fn claim_quick_fallback(&mut self, run: i64, reason: &str) -> rusqlite::Result<bool> {
        use rusqlite::OptionalExtension;
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let route=tx.query_row("SELECT q.instance,q.model FROM quick_model_messages q JOIN job_runs j ON j.id=q.run
            WHERE q.run=? AND j.finished IS NULL AND NOT EXISTS(SELECT 1 FROM run_stops WHERE run=q.run)",[run],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional()?;
        let Some((instance, model)) = route else {
            return Ok(false);
        };
        if !refusal_names_model(reason, &model) {
            return Ok(false);
        }
        tx.execute(
            "INSERT OR IGNORE INTO refused_quick_models VALUES(?,?)",
            rusqlite::params![instance, model],
        )?;
        tx.execute("DELETE FROM quick_model_messages WHERE run=?", [run])?;
        tx.commit()?;
        Ok(true)
    }
}

#[test]
fn quick_refusal_is_scoped_and_claimed_once() {
    use crate::{Workspace, history::Thread, jobs::QueueClaim, pages::Cursor};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("quick.sqlite3");
    let mut db = Workspace::open(&path).unwrap();
    let bot = db.create_bot("Writer").unwrap();
    db.accept_direct_text(bot, None, "Hello", None, None)
        .unwrap();
    let QueueClaim::Started(run) = db.claim_api_queue(bot).unwrap() else {
        panic!("turn missing")
    };
    let thread = Thread::Bot(bot);
    let message = db.latest_message(thread).unwrap().unwrap();
    let id = run.id();
    let model = "anthropic/haiku-9";
    assert!(
        db.record_quick_choice(id, message, "engine-1", model, "Haiku 9")
            .unwrap()
    );
    let page = db.wire_page(thread, Cursor::Tail, 5).unwrap().unwrap();
    assert_eq!(page["messages"][0]["quickModel"], "Haiku 9");
    assert!(
        !db.claim_quick_fallback(id, "400 Bad Request: input is too long")
            .unwrap()
    );
    db.0.execute("INSERT INTO run_stops VALUES(?)", [id])
        .unwrap();
    assert!(
        !db.claim_quick_fallback(id, "model_not_found: haiku-9")
            .unwrap()
    );
    db.0.execute("DELETE FROM run_stops WHERE run=?", [id])
        .unwrap();
    assert!(
        db.claim_quick_fallback(id, "model_not_found: haiku-9")
            .unwrap()
    );
    assert!(
        !db.claim_quick_fallback(id, "model_not_found: haiku-9")
            .unwrap()
    );
    assert!(
        !db.record_quick_choice(id, message, "engine-1", model, "Haiku 9")
            .unwrap()
    );
    assert!(
        db.wire_page(thread, Cursor::Tail, 5).unwrap().unwrap()["messages"][0]
            .get("quickModel")
            .is_none()
    );
    drop(run);
    drop(db);
    let db = Workspace::open(&path).unwrap();
    assert!(db.refused_quick_models("engine-1").unwrap().contains(model));
    assert!(db.refused_quick_models("engine-2").unwrap().is_empty());
}

impl crate::person_messages::ToolRun {
    fn quick_workspace(&self) -> rusqlite::Result<crate::Workspace> {
        let conn = rusqlite::Connection::open_with_flags(
            &self.path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
        )?;
        conn.pragma_update(None, "foreign_keys", true)?;
        Ok(crate::Workspace(conn))
    }

    pub(crate) fn quick_candidate(
        &self,
        scope: &str,
        text: &str,
    ) -> rusqlite::Result<Option<(i64, HashSet<String>, u64)>> {
        use crate::history::Thread;
        let db = self.quick_workspace()?;
        let wire: String =
            db.0.query_row("SELECT thread FROM job_runs WHERE id=?", [self.run], |r| {
                r.get(0)
            })?;
        let Some(thread @ Thread::Bot(id)) = Thread::from_wire(&wire) else {
            return Ok(None);
        };
        let bot = db.direct_owner(id)?;
        if !db.conversational_replies(bot)? {
            return Ok(None);
        }
        let page = db.history(thread, None)?;
        let Some(last) = page.messages.last() else {
            return Ok(None);
        };
        if last.assistant || last.text != text {
            return Ok(None);
        }
        let personal: bool = db.0.query_row(
            "SELECT (EXISTS(SELECT 1 FROM desktop_draft_messages WHERE message=?1)
          OR EXISTS(SELECT 1 FROM desktop_message_edits WHERE message=?1)
          OR EXISTS(SELECT 1 FROM direct_sends WHERE message=?1))
          AND NOT EXISTS(SELECT 1 FROM task_models WHERE thread=?2 AND endpoint=?3)
          AND NOT EXISTS(SELECT 1 FROM dm_questions WHERE message=?4)",
            rusqlite::params![last.id, id, scope, last.quote.as_ref().map(|q| q.id)],
            |r| r.get(0),
        )?;
        if !personal {
            return Ok(None);
        }
        let prior_tools = page
            .messages
            .iter()
            .rev()
            .skip(1)
            .take_while(|m| m.assistant)
            .any(|m| {
                !m.mcp_activity.is_empty() || m.question.is_some() || !m.peer_receipts.is_empty()
            });
        let (_, files) = db.transcript_files(thread, text)?;
        let signals = DirectTurn {
            conversational: true,
            follows_bot_model: true,
            automated: false,
            text,
            attachments: files.len(),
            prior_tools,
            context_tokens: 0,
        };
        Ok(if signals.simple() {
            Some((
                last.id,
                db.refused_quick_models(scope)?,
                match db.context_reading(id)? {
                    Some((tokens,_)) => tokens as u64,
                    None => db.0.query_row(
                        "SELECT coalesce((SELECT tokens FROM direct_context_usage WHERE thread=?1
                         AND NOT EXISTS(SELECT 1 FROM context_readings r JOIN job_runs j ON j.id=r.run WHERE j.thread=?2)
                         AND NOT EXISTS(SELECT 1 FROM dm_active a JOIN restored_messages m ON m.dm=a.id
                         WHERE a.bot=?1 AND json_extract(m.metadata,'$.kind')='compaction')),0)",
                        rusqlite::params![id,wire],|r|r.get(0))?,
                },
            ))
        } else {
            None
        })
    }
    pub(crate) async fn save_context_usage(&self, tokens: u64) -> Result<(), String> {
        let ticket = self.clone();
        tokio::task::spawn_blocking(move || -> rusqlite::Result<()> {
            let mut db = ticket.quick_workspace()?;
            let tx=db.0.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let wire: String = tx.query_row("SELECT thread FROM job_runs WHERE id=?", [ticket.run], |r| r.get(0))?;
            if let Some(crate::history::Thread::Bot(thread)) = crate::history::Thread::from_wire(&wire) {
                let active=tx.execute("INSERT INTO direct_context_usage(thread,tokens) SELECT ?1,?2 WHERE EXISTS(SELECT 1 FROM job_runs WHERE id=?3 AND finished IS NULL)
                    ON CONFLICT(thread) DO UPDATE SET tokens=excluded.tokens",rusqlite::params![thread,tokens,ticket.run])?;
                if active>0 && tokens>0 {
                    tx.execute("INSERT INTO context_readings(run,tokens) VALUES(?,?) ON CONFLICT(run) DO UPDATE SET tokens=excluded.tokens",rusqlite::params![ticket.run,tokens])?;
                }
            }
            tx.commit()?;
            Ok(())
        }).await.map_err(|e|e.to_string())?.map_err(|e|e.to_string())
    }
    pub(crate) fn arm_quick(
        &self,
        message: i64,
        scope: &str,
        model: &str,
        label: &str,
    ) -> rusqlite::Result<bool> {
        self.quick_workspace()?
            .record_quick_choice(self.run, message, scope, model, label)
    }
    pub(crate) fn fallback_quick(&self, reason: &str) -> rusqlite::Result<bool> {
        self.quick_workspace()?
            .claim_quick_fallback(self.run, reason)
    }
}
