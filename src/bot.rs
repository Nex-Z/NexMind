use crate::Workspace;
use rusqlite::{OptionalExtension, Result, params};
use std::collections::HashMap;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct BotFlags {
    pub pinned: bool,
    pub unread: bool,
}
#[derive(Default, Debug, Clone, PartialEq, serde::Serialize)]
pub struct BotProfile {
    pub name: String,
    pub title: String,
    pub description: String,
    pub soul: String,
}
#[derive(Default, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfilePatch {
    #[serde(default, rename = "mascotBody", deserialize_with = "present_text")]
    pub mascot_body: Option<String>,
    #[serde(default, deserialize_with = "present_text")]
    pub color: Option<String>,
    #[serde(default, rename = "replyStyle", deserialize_with = "present_text")]
    pub reply_style: Option<String>,
    #[serde(default, deserialize_with = "present_text")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "present_text")]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "present_text")]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "present_text")]
    pub soul: Option<String>,
}
fn present_text<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<String>, D::Error> {
    <String as serde::Deserialize>::deserialize(d).map(Some)
}
impl BotProfile {
    pub fn changes(&self, previous: Option<&Self>) -> ProfilePatch {
        let field = |old: Option<&String>, new: &String| (old != Some(new)).then(|| new.clone());
        ProfilePatch {
            mascot_body: None,
            color: None,
            reply_style: None,
            name: field(previous.map(|p| &p.name), &self.name),
            title: field(previous.map(|p| &p.title), &self.title),
            description: field(previous.map(|p| &p.description), &self.description),
            soul: field(previous.map(|p| &p.soul), &self.soul),
        }
    }
    pub fn validate(&self) -> std::result::Result<(), String> {
        self.changes(None).validate()
    }
}
impl ProfilePatch {
    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.mascot_body.as_deref().is_some_and(|body| {
            !matches!(
                body,
                "cursor"
                    | "blob"
                    | "circle"
                    | "squircle"
                    | "capsule"
                    | "drop"
                    | "shield"
                    | "hexagon"
                    | "diamond"
                    | "star"
            )
        }) {
            return Err("invalid mascot body".into());
        }
        if self.color.as_deref().is_some_and(|color| {
            !matches!(
                color,
                "green"
                    | "blue"
                    | "red"
                    | "orange"
                    | "purple"
                    | "cyan"
                    | "pink"
                    | "yellow"
                    | "teal"
                    | "coral"
                    | "silver"
                    | "chrome"
            )
        }) {
            return Err("invalid bot color".into());
        }
        if self
            .reply_style
            .as_deref()
            .is_some_and(|s| !matches!(s, "conversational" | "default"))
        {
            return Err("replyStyle must be default or conversational".into());
        }
        for (text, limit, label) in [
            (self.name.as_deref(), 100, "名称"),
            (self.title.as_deref(), 200, "职位"),
        ] {
            let Some(text) = text else {
                continue;
            };
            if text.encode_utf16().count() > limit
                || text
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
            {
                return Err(format!("{label}必须为单行且长度不能超过 {limit}"));
            }
        }
        if self.name.as_deref().is_some_and(|s| s.trim().is_empty()) {
            return Err("名称不能为空".into());
        }
        if self
            .description
            .as_ref()
            .is_some_and(|s| s.encode_utf16().count() > 4000)
        {
            return Err("简介长度超过 4000".into());
        }
        if self.soul.as_ref().is_some_and(|s| s.len() > 24000) {
            return Err("长期指令超过 24000 字节".into());
        }
        Ok(())
    }
}
pub(crate) fn model_effort(
    db: &rusqlite::Connection,
    thread: crate::history::Thread,
    bot: i64,
    scope: &str,
) -> Result<Option<(String, String)>> {
    use rusqlite::OptionalExtension;
    if let crate::history::Thread::Bot(id) = thread
        && id < 0
    {
        let selection = db
            .query_row(
                "SELECT model,effort FROM task_model_efforts WHERE thread=? AND scope=?",
                params![id, scope],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()?;
        if let Some((model, level)) = selection {
            return Ok(level.map(|level| (model, level)));
        }
    }
    let sql = match scope {
        crate::codex::SCOPE => "SELECT model,effort FROM codex_bot_efforts WHERE bot=?",
        crate::claude::SCOPE => "SELECT model,effort FROM claude_bot_efforts WHERE bot=?",
        _ => return Ok(None),
    };
    db.query_row(sql, [bot], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
}
impl Workspace {
    pub fn bot_model_selection(
        &self,
        bot: i64,
        http: Option<&crate::ollama::Provider>,
    ) -> Result<Option<serde_json::Value>> {
        let (scope, instance) = match self.local_cli_scope(bot)? {
            Some(crate::codex::SCOPE) => (crate::codex::SCOPE, "codex"),
            Some(crate::claude::SCOPE) => (crate::claude::SCOPE, "claude"),
            Some(crate::copilot::SCOPE) => (crate::copilot::SCOPE, crate::copilot::INSTANCE),
            Some(crate::cursor::SCOPE) => (crate::cursor::SCOPE, crate::cursor::INSTANCE),
            Some(crate::opencode::SCOPE) => (crate::opencode::SCOPE, crate::opencode::INSTANCE),
            Some(crate::grok::SCOPE) => (crate::grok::SCOPE, "grok"),
            _ => {
                let Some(provider) = http else {
                    return Ok(None);
                };
                (
                    provider.scope(),
                    if provider.label() == "Ollama" {
                        "ollama"
                    } else {
                        "openai-compat"
                    },
                )
            }
        };
        let Some(model) = self.scoped_model(bot, scope)? else {
            return Ok(None);
        };
        let mut selection = serde_json::json!({"instanceId":instance,"model":model});
        if let Some((chosen, level)) = model_effort(
            &self.0,
            crate::history::Thread::Bot(bot),
            self.direct_owner(bot)?,
            scope,
        )? && chosen == model
        {
            selection["effort"] = level.into();
        }
        Ok(Some(selection))
    }
    pub fn bot_profile(&self, id: i64) -> Result<BotProfile> {
        self.0.query_row("SELECT name,coalesce(title,''),coalesce(description,''),coalesce(soul,'') FROM bots LEFT JOIN bot_profiles ON bot=id WHERE id=?",[id],|r|Ok(BotProfile{name:r.get(0)?,title:r.get(1)?,description:r.get(2)?,soul:r.get(3)?}))
    }

    pub fn save_bot_profile(
        &mut self,
        id: i64,
        profile: &BotProfile,
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        self.patch_bot_profile(id, &profile.changes(None))?;
        Ok(())
    }
    pub fn patch_bot_profile(&self, id: i64, patch: &ProfilePatch) -> Result<BotProfile> {
        self.patch_bot_profile_and_section(id, patch, None)
    }
    pub fn patch_bot_profile_and_section(
        &self,
        id: i64,
        patch: &ProfilePatch,
        section: Option<&str>,
    ) -> Result<BotProfile> {
        self.write_bot_profile(Some(id), patch, section, None)
            .map(|(_, profile)| profile)
    }
    pub fn create_bot_with_profile(
        &self,
        patch: &ProfilePatch,
        section: Option<&str>,
    ) -> Result<(i64, BotProfile)> {
        self.write_bot_profile(None, patch, section, None)
    }
    pub fn create_bot_with_model(
        &self,
        patch: &ProfilePatch,
        section: Option<&str>,
        scope: &str,
        model: &str,
        effort: Option<&str>,
    ) -> Result<(i64, BotProfile)> {
        self.write_bot_profile(None, patch, section, Some((scope, model, effort)))
    }
    pub fn change_child_model(
        &self,
        bot: i64,
        thread: i64,
        scope: &str,
        model: &str,
        effort: Option<&str>,
    ) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let wire = crate::history::Thread::Bot(thread).wire_id();
        let settings = self.task_settings(bot)?;
        let task = settings["tasks"]
            .as_array()
            .and_then(|tasks| tasks.iter().find(|task| task["threadId"] == wire))
            .filter(|_| thread < 0)
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        if task["busy"] == true {
            return Err(rusqlite::Error::InvalidParameterName(
                "Interrupt the task or let it finish before changing its model".into(),
            ));
        }
        let cli = scope.starts_with("cli:").then_some(scope);
        tx.execute("INSERT INTO task_engines(thread,scope) VALUES(?,?) ON CONFLICT(thread) DO UPDATE SET scope=excluded.scope", params![thread,cli])?;
        self.set_scoped_model(thread, scope, model)?;
        tx.execute("INSERT INTO task_model_efforts(thread,scope,model,effort) VALUES(?,?,?,?) ON CONFLICT(thread) DO UPDATE SET scope=excluded.scope,model=excluded.model,effort=excluded.effort",params![thread,scope,model,effort])?;
        tx.commit()
    }
    pub fn change_bot_model(
        &self,
        bot: i64,
        scope: &str,
        model: &str,
        effort: Option<&str>,
    ) -> Result<(i64, BotProfile)> {
        self.write_bot_profile(
            Some(bot),
            &ProfilePatch::default(),
            None,
            Some((scope, model, effort)),
        )
    }
    fn write_bot_profile(
        &self,
        id: Option<i64>,
        patch: &ProfilePatch,
        section: Option<&str>,
        model: Option<(&str, &str, Option<&str>)>,
    ) -> Result<(i64, BotProfile)> {
        patch
            .validate()
            .map_err(rusqlite::Error::InvalidParameterName)?;
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if let Some(bot) = id
            && model.is_some()
            && self.task_settings(bot)?["tasks"]
                .as_array()
                .is_some_and(|tasks| tasks.iter().any(|task| task["busy"] == true))
        {
            return Err(rusqlite::Error::InvalidParameterName(
                "Interrupt the bot or let it finish before changing its model".into(),
            ));
        }
        let creating = id.is_none();
        let id = match id {
            Some(id) => tx.query_row("SELECT id FROM visible_bots WHERE id=?", [id], |row| {
                row.get(0)
            })?,
            None => self.create_bot(
                patch
                    .name
                    .as_deref()
                    .ok_or_else(|| rusqlite::Error::InvalidParameterName("名称不能为空".into()))?,
            )?,
        };
        if let Some(style) = &patch.reply_style {
            self.set_conversational_replies(id, style == "conversational")?;
        }
        if let Some(body) = &patch.mascot_body {
            tx.execute("INSERT INTO bot_body_choices(bot,body) VALUES(?,?) ON CONFLICT(bot) DO UPDATE SET body=excluded.body", params![id, body])?;
            if creating && patch.color.is_none() {
                tx.execute("UPDATE bot_starter_colors SET color=json_extract('[\"green\",\"blue\",\"red\",\"orange\",\"purple\",\"cyan\",\"pink\",\"yellow\",\"teal\",\"coral\"]', '$[' || ((SELECT count(*)-1 FROM bots)%10) || ']') WHERE bot=?", [id])?;
            }
        }
        if let Some(color) = &patch.color {
            tx.execute("INSERT INTO bot_starter_colors(bot,color) VALUES(?,?) ON CONFLICT(bot) DO UPDATE SET color=excluded.color", params![id,color])?;
            tx.execute(
                "UPDATE restored_bots SET appearance=json_set(appearance,'$.color',?) WHERE bot=?",
                params![color, id],
            )?;
            tx.execute(
                "UPDATE team_members SET color=? WHERE bot=?",
                params![color, id],
            )?;
        }
        if let Some(name) = &patch.name {
            tx.execute(
                "UPDATE bots SET name=? WHERE id=? AND name<>?",
                params![name.trim(), id, name.trim()],
            )?;
        }
        if patch.title.is_some() || patch.description.is_some() || patch.soul.is_some() {
            tx.execute("INSERT INTO bot_profiles(bot,title,description,soul) VALUES(?1,coalesce(?2,''),coalesce(?3,''),coalesce(?4,''))
                ON CONFLICT(bot) DO UPDATE SET title=coalesce(?2,title),description=coalesce(?3,description),soul=coalesce(?4,soul)",params![id,patch.title,patch.description,patch.soul])?;
        }
        if let Some(section) = section {
            let section = section.trim();
            if section.encode_utf16().count() > 60 {
                return Err(rusqlite::Error::InvalidParameterName(
                    "section exceeds 60 characters".into(),
                ));
            }
            let team: Option<i64> = if section.is_empty() {
                None
            } else {
                tx.execute(
                    "INSERT INTO departments(section) VALUES(?) ON CONFLICT(section) DO NOTHING",
                    [section],
                )?;
                Some(tx.query_row(
                    "SELECT id FROM departments WHERE section=?",
                    [section],
                    |r| r.get(0),
                )?)
            };
            if tx
                .prepare("SELECT 1 FROM department_bots WHERE bot=? AND chief=1")?
                .exists([id])?
            {
                tx.execute(
                    "UPDATE department_bots SET chief=0 WHERE team IS ? AND chief=1 AND bot<>?",
                    params![team, id],
                )?;
            }
            tx.execute("INSERT INTO department_bots(bot,team,chief) VALUES(?,?,0) ON CONFLICT(bot) DO UPDATE SET team=excluded.team",params![id,team])?;
        }
        if let Some((scope, model, effort)) = model {
            tx.execute("DELETE FROM codex_bot_efforts WHERE bot=?", [id])?;
            tx.execute("DELETE FROM claude_bot_efforts WHERE bot=?", [id])?;
            if let Some(level) = effort {
                let insert = match scope {
                    crate::codex::SCOPE => "INSERT INTO codex_bot_efforts VALUES(?,?,?)",
                    crate::claude::SCOPE => "INSERT INTO claude_bot_efforts VALUES(?,?,?)",
                    _ => return Err(rusqlite::Error::InvalidQuery),
                };
                tx.execute(insert, params![id, model, level])?;
            }
            let cli = matches!(
                scope,
                crate::codex::SCOPE
                    | crate::claude::SCOPE
                    | crate::grok::SCOPE
                    | crate::opencode::SCOPE
                    | crate::copilot::SCOPE
                    | crate::cursor::SCOPE
            );
            Self::write_cli_scope(&tx, id, cli.then_some(scope))?;
            self.set_scoped_model(id, scope, model)?;
        }
        let result = self.bot_profile(id)?;
        tx.commit()?;
        Ok((id, result))
    }
    pub fn archived_bots(&self) -> Result<Vec<(i64, String)>> {
        self.0
            .prepare(
                "SELECT b.id,b.name FROM archived_bots a JOIN bots b ON a.bot=b.id ORDER BY b.id",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    }

    pub fn archive_bot(&self, id: i64) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let inserted=self.0.execute("INSERT INTO archived_bots(bot)
            SELECT id FROM visible_bots WHERE id=?1 AND EXISTS(SELECT 1 FROM visible_bots WHERE id<>?1)",[id])?;
        if inserted == 0 {
            return Err("机器人已归档或是最后一个可用的机器人".into());
        }
        Ok(())
    }

    pub fn restore_bots(&mut self, ids: &[i64]) -> Result<()> {
        let tx = self.0.transaction()?;
        for id in ids {
            tx.execute("DELETE FROM archived_bots WHERE bot=?", [id])?;
        }
        tx.commit()
    }
    pub fn sidebar_flags(&self) -> Result<HashMap<i64, BotFlags>> {
        self.0
            .prepare("SELECT b.id,coalesce(s.pinned,0),EXISTS(SELECT 1 FROM direct_threads t JOIN direct_reads d ON d.thread=t.id LEFT JOIN task_flags f ON f.thread=t.id WHERE t.bot=b.id AND d.unread AND f.archived IS NULL) FROM bots b LEFT JOIN bot_sidebar s ON s.bot=b.id WHERE s.bot IS NOT NULL OR EXISTS(SELECT 1 FROM direct_threads t JOIN direct_reads d ON d.thread=t.id WHERE t.bot=b.id AND d.unread)")?
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    BotFlags {
                        pinned: r.get(1)?,
                        unread: r.get(2)?,
                    },
                ))
            })?
            .collect()
    }
    pub fn pin_bot(&self, bot: i64, pin: bool) -> Result<()> {
        self.0.execute("INSERT INTO bot_sidebar(bot,pinned) VALUES(?,?) ON CONFLICT(bot) DO UPDATE SET pinned=excluded.pinned",params![bot,pin])?;
        Ok(())
    }
    pub fn mark_unread(&self, bot: i64, unread: bool) -> Result<()> {
        use crate::direct_reads::ReadAction;
        self.direct_read(
            bot,
            None,
            if unread {
                ReadAction::Unread
            } else {
                ReadAction::Read
            },
            None,
        )
    }
    pub fn conversational_replies(&self, bot: i64) -> Result<bool> {
        self.0.query_row("SELECT EXISTS(SELECT 1 FROM conversational_bots WHERE bot=bots.id) FROM bots WHERE id=?", [bot], |r| r.get(0))
    }
    pub fn set_conversational_replies(&self, bot: i64, enabled: bool) -> Result<()> {
        if enabled {
            self.0.execute(
                "INSERT INTO conversational_bots(bot) VALUES(?) ON CONFLICT(bot) DO NOTHING",
                [bot],
            )?;
        } else {
            self.0
                .execute("DELETE FROM conversational_bots WHERE bot=?", [bot])?;
        }
        Ok(())
    }
    pub(crate) fn append_reply_style(
        &self,
        bot: i64,
        messages: &mut Vec<serde_json::Value>,
    ) -> Result<()> {
        if self.conversational_replies(bot)? {
            messages.push(serde_json::json!({"role":"system","content":"Reply conversationally in the user's language. Match their level of detail. Separate distinct points with blank lines. Prefer short plain-text messages unless the user asks for another format or the content requires it. Fence code. Ask a brief follow-up when helpful."}));
        }
        Ok(())
    }

    pub fn duplicate_bot(&mut self, bot: i64) -> Result<(i64, String)> {
        let tx = self.0.transaction()?;
        let name: String =
            tx.query_row("SELECT name || ' copy' FROM bots WHERE id=?", [bot], |r| {
                r.get(0)
            })?;
        tx.execute("INSERT INTO bots(name) VALUES(?)", [&name])?;
        let id = tx.last_insert_rowid();
        tx.execute("INSERT INTO bot_profiles(bot,title,description,soul) SELECT ?,title,description,soul FROM bot_profiles WHERE bot=?",params![id,bot])?;
        let scope: Option<String> = tx
            .query_row(
                "SELECT scope FROM bot_engine_scopes WHERE bot=?",
                [bot],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        Self::write_cli_scope(&tx, id, scope.as_deref())?;
        tx.execute(
            "INSERT INTO bot_models(bot,model) SELECT ?,model FROM bot_models WHERE bot=?",
            params![id, bot],
        )?;
        tx.execute("INSERT INTO provider_models(bot,endpoint,model) SELECT ?,endpoint,model FROM provider_models WHERE bot=?",params![id,bot])?;
        tx.commit()?;
        Ok((id, name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conversational_setting_scopes_prompt_and_survives_restart() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("styles.sqlite");
        let db = Workspace::open(&path)?;
        let writer = db.create_bot("Writer")?;
        let editor = db.create_bot("Editor")?;
        let initial = db.prompt(writer)?;
        db.set_conversational_replies(writer, true)?;
        drop(db);
        let db = Workspace::open(&path)?;
        let has_style = |messages: Vec<serde_json::Value>| {
            messages.iter().any(|m| {
                m["role"] == "system"
                    && m["content"]
                        .as_str()
                        .is_some_and(|s| s.contains("Reply conversationally"))
            })
        };
        assert!(has_style(db.prompt(writer)?));
        assert!(!has_style(db.prompt(editor)?));
        db.set_conversational_replies(writer, false)?;
        assert_eq!(db.prompt(writer)?, initial);
        Ok(())
    }

    #[test]
    fn creating_bot_and_assigning_section_commit_together() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.sqlite");
        let db = Workspace::open(&path)?;
        let profile = ProfilePatch {
            name: Some("  Writer  ".into()),
            title: Some("Editor".into()),
            description: Some("Proofreads drafts".into()),
            ..Default::default()
        };
        assert!(
            db.create_bot_with_profile(&profile, Some(&"界".repeat(61)))
                .is_err()
        );
        assert!(db.bots()?.is_empty());
        let (id, created) = db.create_bot_with_profile(&profile, Some(" Publishing "))?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.bot_profile(id)?, created);
        assert_eq!(created.name, "Writer");
        assert_eq!(created.title, "Editor");
        assert_eq!(created.description, "Proofreads drafts");
        assert_eq!(db.task_settings(id)?["section"], "Publishing");
        let mut db = db;
        let child = db.create_task(id, "Proofread", false)?;
        let turn = db
            .start_turn(
                crate::history::Thread::Bot(child),
                crate::room::Turn::single(id),
            )
            .unwrap();
        assert!(
            db.change_bot_model(id, crate::codex::SCOPE, "test", Some("low"))
                .is_err()
        );
        assert!(!db.uses_codex(id)?);
        db.end_turn(turn, None, crate::jobs::End::Stopped, "")
            .unwrap();
        db.change_bot_model(id, crate::codex::SCOPE, "test", Some("low"))?;
        assert!(db.uses_codex(id)?);
        Ok(())
    }
    #[test]
    fn archive_retains_conversations_and_excludes_unavailable_room_members() -> Result<()> {
        use crate::{channel::Channel, history::Thread, room::Policy};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("archive.sqlite");
        let mut db = Workspace::open(&path)?;
        let first = db.create_bot("First")?;
        let second = db.create_bot("Second")?;
        let third = db.create_bot("Third")?;
        let room = db.create_channel(&Channel {
            name: "Work".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![second, first],
        })?;
        db.update_channel(room, "", "", &[second, first], Policy::Auto(Some(second)))?;
        db.set_draft(Thread::Bot(second), "unsent")?;
        db.send(second, "old private text")?;
        db.pin_bot(second, true)?;
        db.archive_bot(second).unwrap();
        db.archive_bot(third).unwrap();
        assert!(db.archive_bot(first).is_err());
        drop(db);
        let mut db = Workspace::open(&path)?;
        assert_eq!(db.bots()?, vec![(first, "First".into())]);
        assert_eq!(db.archived_bots()?.len(), 2);
        assert!(crate::search::search(path, "private", || false)?.is_empty());
        assert_eq!(db.room_responders(room, "@everyone").unwrap(), [first]);
        assert_eq!(db.room_responders(room, "status?").unwrap(), [first]);
        assert_eq!(db.channel(room)?.members, [second, first]);
        db.restore_bots(&[second, third])?;
        assert!(db.archived_bots()?.is_empty());
        assert_eq!(db.bots()?[0].0, second);
        assert_eq!(db.recent(second)?, ["old private text"]);
        assert_eq!(db.draft(Thread::Bot(second))?, "unsent");
        assert_eq!(db.room_responders(room, "status?").unwrap(), [second]);
        Ok(())
    }

    #[test]
    fn profile_limits_copy_and_recovery() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profiles.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Original")?;
        let profile = BotProfile {
            name: "Editor".into(),
            title: "Review".into(),
            description: "Editorial assistant".into(),
            soul: "界".repeat(8000),
        };
        db.save_bot_profile(bot, &profile).unwrap();
        db.send(bot, "prior transcript")?;
        let (copy, _) = db.duplicate_bot(bot)?;
        let mut invalid = db.bot_profile(bot)?;
        invalid.name = "Changed".into();
        invalid.soul.push('x');
        assert!(db.save_bot_profile(bot, &invalid).is_err());
        invalid.soul.clear();
        invalid.name = "😀".repeat(50);
        assert!(invalid.validate().is_ok());
        invalid.name.push('a');
        assert!(invalid.validate().is_err());
        invalid.name = "Changed".into();
        invalid.title = "two\nlines".into();
        assert!(db.save_bot_profile(bot, &invalid).is_err());
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.bot_profile(bot)?, profile);
        assert_eq!(db.bot_profile(copy)?.soul, profile.soul);
        assert_eq!(db.recent(bot)?, ["prior transcript"]);
        assert!(db.recent(copy)?.is_empty());
        assert_eq!(db.prompt(copy)?[0]["content"], profile.soul);
        Ok(())
    }
    #[test]
    fn pinned_order_and_independent_copy_survive_reopen() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bots.db");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("A")?;
        let b = db.create_bot("B")?;
        db.pin_bot(b, true)?;
        db.mark_unread(b, true)?;
        db.set_bot_model(b, "local")?;
        db.set_scoped_model(b, "test-endpoint", "other")?;
        db.set_voice(b, "Writer")?;
        db.select_local_cli(b, Some(crate::codex::SCOPE))?;
        db.send(b, "private")?;
        let (copy, name) = db.duplicate_bot(b)?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(name, "B copy");
        assert_eq!(db.voice(b)?.as_deref(), Some("Writer"));
        assert_eq!(db.voice(copy)?, None);
        assert_eq!(db.local_cli_scope(copy)?, Some(crate::codex::SCOPE));
        assert_eq!(
            db.bots()?.iter().map(|r| r.0).collect::<Vec<_>>(),
            [b, copy, a]
        );
        assert_eq!(db.bot_model(copy)?.as_deref(), Some("local"));
        assert_eq!(
            db.scoped_model(copy, "test-endpoint")?.as_deref(),
            Some("other")
        );
        assert!(db.recent(copy)?.is_empty());
        assert!(!db.sidebar_flags()?.contains_key(&copy));
        db.pin_bot(b, false)?;
        assert!(db.sidebar_flags()?[&b].unread);
        Ok(())
    }
}

#[cfg(test)]
mod patch_tests {
    use super::*;
    #[test]
    fn two_editors_save_changed_fields_and_clear_text_atomically() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.db");
        let a = Workspace::open(&path)?;
        let b = Workspace::open(&path)?;
        let bot = a.create_bot("Ada")?;
        let original = a.bot_profile(bot)?;
        let mut form = original.clone();
        form.title = "Editor".into();
        let api: ProfilePatch =
            serde_json::from_str(r#"{"name":"Jade","soul":"Be brief"}"#).unwrap();
        b.patch_bot_profile(bot, &api)?;
        let saved = a.patch_bot_profile(bot, &form.changes(Some(&original)))?;
        assert_eq!(
            (&saved.name, &saved.title, &saved.soul),
            (&"Jade".into(), &"Editor".into(), &"Be brief".into())
        );
        assert!(serde_json::from_str::<ProfilePatch>(r#"{"soul":null}"#).is_err());
        let bad = ProfilePatch {
            name: Some("incorrect".into()),
            soul: Some("中".repeat(8001)),
            ..Default::default()
        };
        assert!(b.patch_bot_profile(bot, &bad).is_err());
        assert_eq!(a.bot_profile(bot)?, saved);
        b.patch_bot_profile(
            bot,
            &ProfilePatch {
                title: Some(String::new()),
                ..Default::default()
            },
        )?;
        let after = a.bot_profile(bot)?;
        assert_eq!(after.title, "");
        assert_eq!(after.soul, "Be brief");
        Ok(())
    }
}
