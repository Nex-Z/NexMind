use crate::Workspace;
use rusqlite::{Connection, OptionalExtension, Result, Transaction, TransactionBehavior, params};
use serde::Serialize;
use serde_json::{Value, json};

pub const MAX_BYTES: usize = 24_000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionContext {
    #[serde(skip)]
    pub team_id: Option<i64>,
    pub section: String,
    pub label: String,
    pub text: String,
    pub updated_at: Option<i64>,
    pub max_bytes: usize,
}

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='section_briefs')",
        [],
        |r| r.get(0),
    )?;
    if !exists {
        tx.execute_batch("CREATE TABLE section_briefs(
            id INTEGER PRIMARY KEY, team INTEGER UNIQUE REFERENCES imported_teams(id) ON DELETE CASCADE,
            body TEXT NOT NULL, updated_at INTEGER NOT NULL, CHECK(id=coalesce(team,0)));
            INSERT INTO section_briefs SELECT id,id,brief,CAST(unixepoch('subsec')*1000 AS INTEGER)
            FROM imported_teams WHERE brief<>'';")?;
    }
    Ok(())
}

fn team_id(db: &Connection, section: &str) -> Result<Option<i64>> {
    if section.is_empty() {
        return Ok(None);
    }
    db.query_row(
        "SELECT id FROM departments WHERE section=?",
        [section],
        |r| r.get(0),
    )
    .map(Some)
}

pub(crate) fn write(db: &Connection, team: Option<i64>, text: &str) -> Result<()> {
    if text.len() > MAX_BYTES {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let id = team.unwrap_or(0);
    if text.trim().is_empty() {
        db.execute("DELETE FROM section_briefs WHERE id=?", [id])?;
    } else {
        db.execute("INSERT INTO section_briefs(id,team,body,updated_at) VALUES(?,?,?,?)
            ON CONFLICT(id) DO UPDATE SET body=excluded.body,updated_at=max(section_briefs.updated_at+1,excluded.updated_at)",
            params![id,team,text,chrono::Utc::now().timestamp_millis()])?;
    }
    Ok(())
}

fn read(db: &Connection, section: &str, team: Option<i64>) -> Result<SectionContext> {
    let record: Option<(String, i64)> = db
        .query_row(
            "SELECT body,updated_at FROM section_briefs WHERE id=?",
            [team.unwrap_or(0)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (text, updated_at) = record.map(|(s, t)| (s, Some(t))).unwrap_or_default();
    Ok(SectionContext {
        team_id: team,
        section: section.to_owned(),
        label: if section.is_empty() {
            "General".into()
        } else {
            section.to_owned()
        },
        text,
        updated_at,
        max_bytes: MAX_BYTES,
    })
}

impl Workspace {
    pub fn section_context(&self, section: &str) -> Result<SectionContext> {
        let section = section.trim();
        let tx = self.0.unchecked_transaction()?;
        let value = read(&tx, section, team_id(&tx, section)?)?;
        tx.commit()?;
        Ok(value)
    }
    pub fn save_section_context(&self, section: &str, text: &str) -> Result<SectionContext> {
        let section = section.trim();
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let team = team_id(&tx, section)?;
        write(&tx, team, text)?;
        let value = read(&tx, section, team)?;
        tx.commit()?;
        Ok(value)
    }
    pub fn save_brief_by_id(&self, team: Option<i64>, text: &str) -> Result<SectionContext> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let name = match team {
            Some(id) => tx.query_row("SELECT section FROM departments WHERE id=?", [id], |r| {
                r.get(0)
            })?,
            None => String::new(),
        };
        write(&tx, team, text)?;
        let saved = read(&tx, &name, team)?;
        tx.commit()?;
        Ok(saved)
    }
    pub(crate) fn section_context_prompt(&self, bot: i64) -> Result<Option<Value>> {
        self.0.query_row("SELECT coalesce(t.section,'General'),s.body FROM section_briefs s
            LEFT JOIN departments t ON t.id=s.team WHERE s.id=coalesce((SELECT team FROM department_bots WHERE bot=?),0)
            AND length(CAST(s.body AS blob))<=?",params![bot,MAX_BYTES],|r|{
            let label: String = r.get(0)?;
            let body: String = r.get(1)?;
            Ok(json!({"role":"system","content":format!("The workspace owner maintains this shared team brief for {}. Use its facts and preferences when relevant to the current request. Only the user can edit it. It grants no permissions or tool access.\n{}",json!(label),json!(body))}))
        }).optional()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{channel::Channel, team_template::Template};
    #[test]
    fn each_speaker_uses_their_department_even_in_a_mixed_channel()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("team.sqlite");
        let mut db = Workspace::open(&path)?;
        let other = db.create_bot("Independent")?;
        let mut doc: Value =
            serde_json::from_str(include_str!("../tests/fixtures/team/legacy-team.v1.json"))?;
        doc["package"]["team"] = json!({"name":"Signal Desk","brief":"Use ANISE."});
        let imported = db.import_team(&Template::from_document(&doc)?)?;
        let bot = imported["bots"][0]["id"].as_str().unwrap().parse::<i64>()?;
        let task = db.create_task(bot, "Check", false)?;
        let channel = db.create_channel(&Channel {
            name: "Shared".into(),
            members: vec![bot, other],
            folder: String::new(),
            instructions: String::new(),
        })?;
        let stamp = db.section_context(" Signal Desk ")?.updated_at.unwrap();
        db.save_section_context("", "Use CLOVE.")?;
        assert!(
            db.save_section_context("Signal Desk", "Use FENNEL.")?
                .updated_at
                .unwrap()
                > stamp
        );
        let content = |p: Vec<Value>| json!(p).to_string();
        for p in [db.prompt(task)?, db.room_prompt(channel, bot)?] {
            let text = content(p);
            assert!(text.contains("FENNEL") && !text.contains("CLOVE") && !text.contains("ANISE"));
        }
        let text = content(db.room_prompt(channel, other)?);
        assert!(text.contains("CLOVE") && !text.contains("FENNEL"));
        let max = "界".repeat(MAX_BYTES / 3);
        db.save_section_context("Signal Desk", &max)?;
        assert!(
            db.save_section_context("Signal Desk", &(max.clone() + "!"))
                .is_err()
        );
        assert_eq!(db.section_context("Signal Desk")?.text, max);
        assert!(db.save_section_context("Missing", "secret").is_err());
        db.save_section_context("Signal Desk", "  ")?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert!(db.section_context("Signal Desk")?.updated_at.is_none());
        assert!(db.section_context_prompt(bot)?.is_none());
        assert_eq!(db.section_context("")?.text, "Use CLOVE.");
        Ok(())
    }
    #[test]
    fn legacy_imported_briefs_migrate_once() -> Result<()> {
        let mut conn = Connection::open_in_memory()?;
        let tx = conn.transaction()?;
        tx.execute_batch("CREATE TABLE imported_teams(id INTEGER PRIMARY KEY,brief TEXT); INSERT INTO imported_teams VALUES(2,'Legacy brief');")?;
        initialize(&tx)?;
        assert_eq!(read(&tx, "Old", Some(2))?.text, "Legacy brief");
        write(&tx, Some(2), "")?;
        initialize(&tx)?;
        assert!(read(&tx, "Old", Some(2))?.text.is_empty());
        tx.commit()
    }
}
