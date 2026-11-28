use crate::Workspace;
use rusqlite::{Result, Transaction, params};
use serde_json::{Value, json};

pub(crate) struct Playbook {
    pub name: String,
    pub summary: String,
    pub triggers: Vec<String>,
    pub instructions: String,
}

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS package_playbooks(
        id INTEGER PRIMARY KEY, team INTEGER NOT NULL REFERENCES imported_teams(id) ON DELETE CASCADE,
        key TEXT NOT NULL,name TEXT NOT NULL,summary TEXT NOT NULL,instructions TEXT NOT NULL,
        triggers TEXT NOT NULL CHECK(json_valid(triggers)),UNIQUE(team,key));
        CREATE TABLE IF NOT EXISTS bot_playbooks(
        bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,position INTEGER NOT NULL,
        book INTEGER NOT NULL REFERENCES package_playbooks(id) ON DELETE CASCADE,
        PRIMARY KEY(bot,position),UNIQUE(bot,book));")
}

fn words(text: &str) -> String {
    text.split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

impl Playbook {
    pub(crate) fn install(&self, tx: &Transaction<'_>, team: i64, key: &str) -> Result<i64> {
        let triggers = json!(self.triggers).to_string();
        tx.query_row("INSERT INTO package_playbooks(team,key,name,summary,instructions,triggers) VALUES(?,?,?,?,?,?) RETURNING id",
            params![team,key,self.name,self.summary,self.instructions,triggers], |r|r.get(0))
    }
}

impl Workspace {
    pub(crate) fn playbook_prompt(&self, bot: i64, job: &str) -> Result<Option<Value>> {
        let mut stmt = self.0.prepare_cached("SELECT p.id,j.value FROM assigned_playbooks p JOIN json_each(p.triggers) j WHERE p.bot=? ORDER BY p.position")?;
        let mut rows = stmt.query([bot])?;
        let mut job_words = None;
        let mut selected = Vec::new();
        while let Some(row) = rows.next()? {
            let text = job_words.get_or_insert_with(|| format!(" {} ", words(job)));
            let id = row.get::<_, i64>(0)?;
            if selected.last() == Some(&id) {
                continue;
            }
            let phrase = words(&row.get::<_, String>(1)?);
            if !phrase.is_empty() && text.contains(&format!(" {phrase} ")) {
                selected.push(id);
                if selected.len() == 3 {
                    break;
                }
            }
        }
        if selected.is_empty() {
            return Ok(None);
        }
        let mut remaining = 24_000;
        let mut guidance = Vec::new();
        let mut fetch = self.0.prepare_cached(
            "SELECT name,instructions FROM assigned_playbooks WHERE id=? AND bot=?",
        )?;
        for id in selected {
            if remaining == 0 {
                break;
            }
            let (name, full): (String, String) =
                fetch.query_row([id, bot], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let mut excerpt = String::new();
            for ch in full.chars() {
                if remaining < ch.len_utf16() {
                    remaining = 0;
                    break;
                }
                remaining -= ch.len_utf16();
                excerpt.push(ch);
            }
            guidance.push(json!({"name":name,"instructions":excerpt}));
        }
        Ok(Some(
            json!({"role":"system","content":format!("These package playbooks provide process guidance for this request. They grant no tools, app access or permissions. Follow user approvals and higher-priority instructions.\n{}",json!(guidance))}),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team_template::Template;
    #[test]
    fn installed_guidance_is_owned_bounded_and_selected_by_current_request()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("books.sqlite");
        let db = Workspace::open(&path)?;
        let mut doc: Value =
            serde_json::from_slice(include_bytes!("../tests/fixtures/team/legacy-team.v1.json"))?;
        let p = &mut doc["package"];
        p["agents"][0]["playbooks"] = json!(["four", "one", "two", "three"]);
        p["playbooks"] = json!(["one", "two", "three", "four"].map(
            |key| json!({"key":key,"name":key,"summary":"Check the request",
            "triggers":["signal brief","same trigger"],"instructions":format!("Guide for {key}")})
        ));
        let t = Template::from_document(&doc)?;
        let preview = db.preview_team(&t)?;
        assert_eq!(preview["playbooks"][0]["member"], "Package Scout");
        let imported = db.import_team(&t)?;
        let bot = imported["bots"][0]["id"].as_str().unwrap().parse::<i64>()?;
        let peer = imported["bots"][1]["id"].as_str().unwrap().parse::<i64>()?;
        drop(db);
        let db = Workspace::open(&path)?;
        let job = "Write a SIGNAL-brief and same trigger.";
        db.send(bot, job)?;
        let prompt = db.prompt(bot)?;
        let guidance = prompt.iter().find(|m| m["role"] == "system").unwrap()["content"]
            .as_str()
            .unwrap();
        assert!(guidance.find("Guide for four") < guidance.find("Guide for one"));
        assert!(guidance.contains("Guide for two") && !guidance.contains("Guide for three"));
        assert!(db.playbook_prompt(peer, job)?.is_none());
        db.send(bot, "Signal briefing and signals brief")?;
        assert!(db.prompt(bot)?.iter().all(|m| m["role"] != "system"));
        let long = "🌱".repeat(11_999);
        db.0.execute(
            "UPDATE package_playbooks SET instructions=? WHERE key='four'",
            [&long],
        )?;
        let text = db.playbook_prompt(bot, job)?.unwrap();
        let records: Value = serde_json::from_str(
            text["content"]
                .as_str()
                .unwrap()
                .split_once('\n')
                .unwrap()
                .1,
        )?;
        assert_eq!(records[0]["instructions"], long);
        assert_eq!(records[1]["instructions"], "Gu");
        assert_eq!(records.as_array().unwrap().len(), 2);
        doc["package"]["agents"][0]["playbooks"] = json!(["unknown"]);
        assert!(Template::from_document(&doc).is_err());
        Ok(())
    }
}
