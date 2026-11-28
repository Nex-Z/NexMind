use crate::Workspace;
#[cfg(test)]
use crate::memory_files::INDEX;
use crate::memory_files::{Result, hash};
use regex::Regex;
use rusqlite::{Transaction, params};
use std::{ops::Range, sync::LazyLock};

pub(crate) const PATH: &str = "memory/archive.md";
pub(crate) const MAX_LINES: usize = 200;
pub(crate) const MAX_BYTES: usize = 24000;
pub(crate) fn over_budget(text: &str) -> bool {
    text.len() > MAX_BYTES || text.lines().count() > MAX_LINES
}

pub(crate) struct Plan {
    pub text: String,
    pub moved: String,
}
struct Entry<'a> {
    lines: Range<usize>,
    priority: u8,
    date: &'a str,
}

pub(crate) fn plan(text: String, today: &str, protected: Option<&str>) -> Plan {
    static UNTIL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r" · until (\d{4}-\d\d-\d\d)(?: · |$)").unwrap());
    static CORE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:allerg\w*|anaphyla\w*|intoleran\w*|vegetarian|vegan|halal|kosher|gluten|lactose|diet\w*|diabet\w*|asthma\w*|epilep\w*|pregnan\w*|medicat\w*|medicine|medical|disabilit\w*|wheelchair|blind|deaf|health)\b").unwrap()
    });
    let unchanged = |text| Plan {
        text,
        moved: String::new(),
    };
    if !over_budget(&text) {
        return unchanged(text);
    }
    let lines: Vec<_> = text.split_inclusive('\n').collect();
    let mut candidates = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let start = i;
        let head = lines[i].trim_end_matches(['\n', '\r']);
        i += 1;
        let Some(entry) = crate::memory_entries::entry(&lines, start) else {
            continue;
        };
        i = entry.end;
        let body = entry.body;
        let priority = if body.starts_with("~~") {
            0
        } else if UNTIL.captures(body).is_some_and(|c| &c[1] < today) {
            1
        } else {
            2
        };
        if protected == Some(head) || (priority == 2 && CORE.is_match(body)) {
            continue;
        }
        candidates.push(Entry {
            lines: start..i,
            priority,
            date: entry.date,
        });
    }
    candidates.sort_by_key(|e| (e.priority, e.date, e.lines.start));
    let (mut count, mut bytes) = (lines.len(), text.len());
    let mut gone = vec![false; lines.len()];
    let mut headers = vec![false; lines.len()];
    for e in candidates {
        if count <= MAX_LINES && bytes <= MAX_BYTES {
            break;
        }
        headers[e.lines.start] = true;
        count -= e.lines.len();
        for i in e.lines {
            gone[i] = true;
            bytes -= lines[i].len();
        }
    }
    if count > MAX_LINES || bytes > MAX_BYTES {
        return unchanged(text);
    }
    let mut kept = String::with_capacity(bytes);
    let mut moved = String::new();
    for (i, line) in lines.into_iter().enumerate() {
        if headers[i] {
            moved.push_str(line.trim_end_matches(['\r', '\n']));
            moved.push_str(" · moved ");
            moved.push_str(today);
            moved.push('\n');
        } else if gone[i] {
            moved.push_str(line);
            if !line.ends_with('\n') {
                moved.push('\n');
            }
        } else {
            kept.push_str(line);
        }
    }
    Plan { text: kept, moved }
}

pub(crate) fn initialize(tx: &Transaction) -> rusqlite::Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS memory_archive_transfers(
        idx INTEGER PRIMARY KEY REFERENCES memory_changes(id) ON DELETE CASCADE,
        archive INTEGER NOT NULL REFERENCES memory_changes(id) ON DELETE CASCADE, index_body TEXT NOT NULL);")
}
impl Workspace {
    // If the archive reached disk first, finish the index replacement only while
    // its original hash still matches. External edits win over an interrupted tool.
    pub(crate) fn recover_archives(&self, bot: i64) -> Result<()> {
        let pending=self.0.prepare_cached("SELECT i.previous_hash,a.after_hash,x.index_body,i.path FROM memory_archive_transfers x JOIN memory_changes i ON i.id=x.idx JOIN memory_changes a ON a.id=x.archive WHERE i.bot=? AND i.pending=1")?
            .query_map([bot],|r|Ok((r.get::<_,Option<String>>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for (prior, archive_hash, body, path) in pending {
            let archive = self.memory_file(bot, PATH)?;
            if archive["exists"] == true && archive["hash"] == archive_hash {
                let (dir, leaf) = self.memory_location(bot, &path, true)?;
                let original = crate::memory_files::contents(dir.as_ref(), leaf)?;
                if original.as_deref().map(hash) == prior {
                    crate::memory_files::replace_file(dir.as_ref().unwrap(), leaf, Some(&body))?;
                }
            }
        }
        Ok(())
    }
}

impl Workspace {
    pub(crate) fn stage_archive(
        &self,
        tx: &Transaction,
        bot: i64,
        moved: &str,
        thread: Option<crate::history::Thread>,
        via: &str,
    ) -> Result<(i64, String)> {
        let (dir, leaf) = self.memory_location(bot, PATH, true)?;
        let prior = crate::memory_files::contents(dir.as_ref(), leaf)?;
        let mut appended = prior.clone().unwrap_or_default();
        if !appended.is_empty() && !appended.ends_with('\n') {
            appended.push('\n');
        }
        appended.push_str(&crate::thread_notes::redact(moved));
        if appended.len() > 256 * 1024 {
            return Err(crate::memory_files::Error::TooLarge);
        }
        let id =
            crate::memory_journal::stage(tx, bot, PATH, prior.as_deref(), Some(&appended), via)?;
        tx.execute(
            "UPDATE memory_changes SET actor=? WHERE id=?",
            params![if thread.is_some() { "bot" } else { "upkeep" }, id],
        )?;
        if let Some(thread) = thread {
            tx.execute(
                "INSERT INTO memory_change_threads VALUES(?,?)",
                params![id, thread.wire_id()],
            )?;
        }
        Ok((id, appended))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        history::Thread,
        jobs::{End, JobResult},
        memory_update::ToolEdit,
        room::Turn,
    };
    use serde_json::json;

    #[test]
    fn archive_budget_prioritizes_struck_expired_then_old_and_keeps_whole_entries() {
        let seed = format!(
            "{}- 2020-01-01 · ~~replaced~~ · superseded 2021-01-01\n  two lines\n- 2001-01-01 · allergy to peanuts\n- 2025-01-01 · expired · until 2025-12-31\n- 2000-01-02 · oldest active\n- 2000-01-01 · protected new edit\n",
            "Heading\n".repeat(197)
        );
        let result = plan(
            seed,
            "2026-01-01",
            Some("- 2000-01-01 · protected new edit"),
        );
        assert_eq!(result.text.lines().count(), 200);
        assert!(
            result.text.contains("allergy")
                && result.text.contains("new edit")
                && result.text.contains("oldest active")
        );
        assert_eq!(
            result.moved,
            "- 2020-01-01 · ~~replaced~~ · superseded 2021-01-01 · moved 2026-01-01\n  two lines\n- 2025-01-01 · expired · until 2025-12-31 · moved 2026-01-01\n"
        );
        let impossible = format!("{}- 2000-01-02 · ordinary note\n", "Heading\n".repeat(201));
        assert_eq!(
            plan(impossible.clone(), "2026-01-01", None).text,
            impossible
        );
        let by_bytes = format!(
            "- 2000-01-01 · {}\n- 2000-01-02 · code\n",
            "字".repeat(8000)
        );
        assert_eq!(
            plan(by_bytes, "2026-01-01", None).text,
            "- 2000-01-02 · code\n"
        );
    }

    #[test]
    fn indexed_recall_finds_archived_notes_after_reopen_and_excludes_other_bots() -> JobResult<()> {
        let d = tempfile::tempdir()?;
        let path = d.path().join("memory.sqlite");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("A")?;
        let other = db.create_bot("B")?;
        let seed = format!(
            "- 2000-02-01 · Old maple word is 松鼠.\n- 1999-01-01 · allergy to kiwi\n{}",
            "Section\n".repeat(198)
        );
        db.write_memory(bot, INDEX, Some(&seed), None, "ui")?;
        db.write_memory(bot,"memory/Client.md",Some("- 2000-01-01 · ~~GONE~~\n  hiddenphrase\n- 2001-02-03 · treaty · until 2002-01-01\nupdates"),None,"ui")?;
        let run = db.start_turn(Thread::Bot(bot), Turn::single(bot))?;
        let args = json!({"action":"append","text":"New ledger."});
        let ack = db.model_memory(run.id(), "archive", args.clone())?;
        assert!(ack.contains(PATH), "{ack}");
        let reopened = Workspace::open(&path)?;
        assert_eq!(reopened.model_memory(run.id(), "archive", args)?, ack);
        let archived = reopened.memory_file(bot, PATH)?;
        assert_eq!(
            archived["text"].as_str().unwrap().matches("松鼠").count(),
            1
        );
        let index = reopened.memory_file(bot, INDEX)?["text"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(index.contains("kiwi") && index.contains("ledger") && !index.contains("松鼠"));
        let search = |word: &str| json!({"scope":"memory","query":word});
        assert!(
            reopened
                .recall_memory(run.id(), search("maple 松鼠"))?
                .contains(PATH)
        );
        assert!(
            reopened
                .recall_memory(run.id(), search("松鼠"))?
                .contains(PATH)
        );
        for word in ["GONE", "hiddenphrase", "treaty"] {
            assert!(
                reopened
                    .recall_memory(run.id(), search(word))?
                    .starts_with("No matching")
            );
        }
        let second = db.start_turn(Thread::Bot(other), Turn::single(other))?;
        assert!(
            db.recall_memory(second.id(), search("maple"))?
                .starts_with("No matching")
        );
        db.end_turn(second, None, End::Completed, "")?;
        db.end_turn(run, None, End::Completed, "")?;
        Ok(())
    }

    #[test]
    fn interrupted_archive_finishes_index_only_if_its_prior_content_survived() -> JobResult<()> {
        for (source, external) in [
            (INDEX, true),
            (INDEX, false),
            ("memory/topic.md", true),
            ("memory/topic.md", false),
        ] {
            let d = tempfile::tempdir()?;
            let path = d.path().join("memory.sqlite");
            let mut db = Workspace::open(&path)?;
            let bot = db.create_bot("Archive")?;
            let thread = Thread::Bot(bot);
            db.write_memory(bot, source, Some("before"), None, "ui")?;
            let run = db.start_turn(thread, Turn::single(bot))?;
            let tool = ToolEdit {
                run: run.id(),
                call: "compound",
                thread,
                response: "done",
                moved: "moved entry\n",
                restated: None,
            };
            let tx = db.0.unchecked_transaction()?;
            let (archive, archived) =
                db.stage_archive(&tx, bot, tool.moved, Some(tool.thread), "tool")?;
            let idx = crate::memory_journal::stage(
                &tx,
                bot,
                source,
                Some("before"),
                Some("after"),
                "tool",
            )?;
            tx.execute(
                "INSERT INTO memory_archive_transfers VALUES(?,?,?)",
                params![idx, archive, "after"],
            )?;
            tx.execute(
                "INSERT INTO pending_memory_tools VALUES(?,?,?,?)",
                params![idx, run.id(), "compound", "done"],
            )?;
            tx.commit()?;
            std::fs::write(db.memory_root(bot)?.join(PATH), archived)?;
            if external {
                std::fs::write(db.memory_root(bot)?.join(source), "external")?;
            }
            let recovered = Workspace::open(&path)?;
            drop(recovered.lock_memory(bot)?);
            assert_eq!(
                recovered.memory_file(bot, source)?["text"],
                if external { "external" } else { "after" }
            );
            assert_eq!(
                crate::memory_update::received(&recovered.0, run.id(), "compound")?.is_some(),
                !external
            );
            assert!(
                recovered.memory_file(bot, PATH)?["text"]
                    .as_str()
                    .unwrap()
                    .contains("moved entry")
            );
        }
        Ok(())
    }
}
