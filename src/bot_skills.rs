use crate::Workspace;
use rusqlite::{OptionalExtension, Result, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS owned_skills(bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,name TEXT NOT NULL,description TEXT NOT NULL,source TEXT NOT NULL,document TEXT NOT NULL,enabled INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(bot,name));")
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Template {
    pub name: String,
    pub description: String,
    pub source: String,
    pub text: String,
    pub enabled: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}
#[derive(Serialize, Clone)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub source: String,
    pub enabled: bool,
}
fn invalid(why: &str) -> rusqlite::Error {
    rusqlite::Error::InvalidParameterName(why.into())
}
pub(crate) fn fields(text: &str) -> Result<(String, String)> {
    #[derive(Deserialize)]
    struct Header {
        name: String,
        description: String,
    }
    if text.len() > 262144 {
        return Err(invalid("SKILL.md 超过 256 KiB"));
    }
    let normalized = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let source = normalized
        .strip_prefix("---\n")
        .and_then(|s| {
            s.split_once("\n---\n")
                .map(|(header, _)| header)
                .or_else(|| s.strip_suffix("\n---"))
        })
        .ok_or_else(|| invalid("缺少 SKILL.md 文件头"))?;
    let header: Header =
        serde_saphyr::from_str(source).map_err(|_| invalid("技能文件头必须包含名称和说明"))?;
    let name = &header.name;
    if name.is_empty()
        || name.len() > 64
        || name.split('-').any(|word| {
            word.is_empty()
                || !word
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
    {
        return Err(invalid("技能名称格式无效"));
    }
    if header.description.trim().is_empty() || header.description.encode_utf16().count() > 1024 {
        return Err(invalid("技能说明须为 1 至 1024 字符"));
    }
    Ok((header.name, header.description))
}
impl Template {
    pub(crate) fn checked_header(&self) -> Result<(String, String)> {
        let header = fields(&self.text)?;
        if self.name != header.0
            || self.source.trim().is_empty()
            || self.source.encode_utf16().count() > 2000
            || self.warnings.len() > 100
        {
            return Err(invalid("技能名称或来源无效"));
        }
        Ok(header)
    }
}
impl Workspace {
    pub fn install_skill_text(&self, bot: i64, source: &str, text: &str) -> Result<Skill> {
        let (name, description) = fields(text)?;
        self.install_skill_template(
            bot,
            &Template {
                name,
                description,
                source: source.into(),
                text: text.into(),
                enabled: false,
                warnings: vec![],
            },
        )
    }
    pub fn install_skill_template(&self, bot: i64, data: &Template) -> Result<Skill> {
        let (name, description) = data.checked_header()?;
        self.0
            .query_row("SELECT id FROM visible_bots WHERE id=?", [bot], |_| Ok(()))?;
        self.0.execute("INSERT INTO owned_skills(bot,name,description,source,document,enabled) VALUES(?,?,?,?,?,?) ON CONFLICT(bot,name) DO UPDATE SET description=excluded.description,source=excluded.source,document=excluded.document,enabled=excluded.enabled",
            params![bot,name,description,data.source,data.text,data.enabled])?;
        Ok(Skill {
            name,
            description,
            source: data.source.clone(),
            enabled: data.enabled,
        })
    }
    pub fn bot_skills(&self, bot: i64) -> Result<Vec<Skill>> {
        self.0
            .query_row("SELECT id FROM visible_bots WHERE id=?", [bot], |_| Ok(()))?;
        self.0.prepare_cached("SELECT name,description,source,enabled FROM owned_skills WHERE bot=? ORDER BY name")?.query_map([bot],|r|Ok(Skill{name:r.get(0)?,description:r.get(1)?,source:r.get(2)?,enabled:r.get(3)?}))?.collect()
    }
    pub fn skill_text(&self, bot: i64, name: &str) -> Result<String> {
        self.0.query_row(
            "SELECT document FROM owned_skills WHERE bot=? AND name=?",
            params![bot, name],
            |r| r.get(0),
        )
    }
    pub fn switch_skill(&self, bot: i64, name: &str, enabled: bool) -> Result<()> {
        if self.0.execute(
            "UPDATE owned_skills SET enabled=? WHERE bot=? AND name=?",
            params![enabled, bot, name],
        )? == 0
        {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }
    pub fn remove_skill(&self, bot: i64, name: &str) -> Result<()> {
        if self.0.execute(
            "DELETE FROM owned_skills WHERE bot=? AND name=?",
            params![bot, name],
        )? == 0
        {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }
    pub(crate) fn skill_prompt(&self, bot: i64, request: &str) -> Result<Option<Value>> {
        let mut index = String::new();
        let mut selected = Vec::new();
        let words = request
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '$'))
            .collect::<std::collections::HashSet<_>>();
        let mut total = 0;
        let mut stmt=self.0.prepare_cached("SELECT name,description FROM owned_skills WHERE bot=? AND enabled ORDER BY name LIMIT 30")?;
        let mut rows = stmt.query([bot])?;
        while let Some(r) = rows.next()? {
            let name = r.get::<_, String>(0)?;
            let desc = r.get::<_, String>(1)?;
            let entry = format!("\n{name}: {desc}");
            if index.len() + entry.len() <= 4000 {
                index.push_str(&entry);
            }
            if words.contains(format!("${name}").as_str()) && total < 262144 {
                let text = self.skill_text(bot, &name)?;
                if text.len() <= 262144 - total {
                    total += text.len();
                    selected.push(text);
                }
            }
        }
        if index.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            json!({"role":"system","content":format!("Enabled skills for this bot. Use skill_read to read a matching skill before applying it. Skills provide instructions only and do not grant tool access.{}\nExplicitly requested skill documents:\n{}",index,selected.join("\n"))}),
        ))
    }
    pub(crate) fn read_run_skill(&self, run: i64, name: &str) -> Result<String> {
        Ok(self.0.query_row("SELECT s.document FROM owned_skills s JOIN job_runs j ON s.bot=j.bot WHERE j.id=? AND j.finished IS NULL AND s.name=? AND s.enabled AND NOT EXISTS(SELECT 1 FROM run_stops WHERE run=j.id)",params![run,name],|r|r.get(0)).optional()?.unwrap_or_else(||"This bot has no enabled skill with that name.".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_rule_at_the_end_of_a_skill_is_part_of_its_body() {
        let text = "---\r\nname: stock-check\r\ndescription: Read local stock.\r\n---\r\nRead the inventory.\r\n---";
        assert_eq!(fields(text).unwrap().0, "stock-check");
        assert!(fields("---\nname: stock-check\ndescription: Read stock.\n---invalid").is_err());
    }
}
