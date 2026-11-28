use crate::{Workspace, thread_notes::redact};
use serde_json::{Value, json};

fn portable_key(
    name: &str,
    fallback: &str,
    used: &mut std::collections::HashSet<String>,
) -> String {
    let normalized = icu_normalizer::DecomposingNormalizer::new_nfkd().normalize(name);
    let folded: String = normalized
        .chars()
        .filter(|ch| !('\u{0300}'..='\u{036f}').contains(ch))
        .flat_map(char::to_lowercase)
        .collect();
    let mut stem = folded
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    stem.truncate(48);
    if stem.is_empty() {
        stem = fallback.to_string();
    }
    let mut key = stem.clone();
    let mut suffix = 2;
    while !used.insert(key.clone()) {
        key = format!("{stem}-{suffix}");
        suffix += 1;
    }
    key
}
fn excerpt(text: &str, limit: usize) -> String {
    let mut remaining = limit;
    text.chars()
        .take_while(|ch| {
            if let Some(left) = remaining.checked_sub(ch.len_utf16()) {
                remaining = left;
                true
            } else {
                false
            }
        })
        .collect()
}

fn bot_manifest(package: &Value) -> String {
    use std::fmt::Write;
    let field = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let mut text = format!(
        "---\n{package}\n---\n\n# {}\n\n{}\n\n## Activation\n\nOpen + → Import in NexMind and select this template folder. Keep the manifest and its skills folder together.\n\n## Mission\n\n{}\n\n## Outcomes\n",
        field(&package["name"]),
        field(&package["tagline"]),
        field(&package["summary"])
    );
    for outcome in package["outcomes"].as_array().into_iter().flatten() {
        let _ = writeln!(text, "- {}", field(outcome));
    }
    text.push_str("\n## Connections\n\n");
    if let Some(apps) = package["requirements"]["apps"]
        .as_array()
        .filter(|v| !v.is_empty())
    {
        for app in apps {
            let _ = writeln!(
                text,
                "- {}: {}",
                field(&app["label"]),
                field(&app["reason"])
            );
        }
    } else {
        text.push_str("None.\n");
    }
    text.push_str("\n## Team\n");
    for agent in package["agents"].as_array().into_iter().flatten() {
        let _ = write!(text, "\n### {}", field(&agent["name"]));
        if let Some(title) = agent["title"].as_str().filter(|s| !s.is_empty()) {
            let _ = write!(text, " ({title})");
        }
        text.push('\n');
        for key in ["description", "soul"] {
            if let Some(value) = agent[key].as_str().filter(|s| !s.is_empty()) {
                let _ = writeln!(text, "\n{value}");
            }
        }
        if let Some(skills) = agent["skills"].as_array().filter(|v| !v.is_empty()) {
            let _ = writeln!(
                text,
                "\nSkills: {}",
                skills
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    let chief = package["team"]["leader"].as_str().and_then(|key| {
        package["agents"]
            .as_array()?
            .iter()
            .find(|agent| agent["key"] == key)?["name"]
            .as_str()
    });
    let _ = write!(
        text,
        "\n## Chief of Staff\n\n{}\n\n## Routines\n\n",
        chief.unwrap_or("None.")
    );
    if let Some(routines) = package["routines"].as_array().filter(|v| !v.is_empty()) {
        for routine in routines {
            let prompt = routine["prompt"]
                .as_str()
                .unwrap_or_default()
                .lines()
                .next()
                .unwrap_or_default();
            let _ = writeln!(
                text,
                "- {} (paused on import): {}",
                field(&routine["name"]),
                excerpt(prompt, 200)
            );
        }
    } else {
        text.push_str("None.\n");
    }
    text.push_str("\n## Completion rule\n\nRoutines start paused. Connect apps with your own account. The template excludes chats, memory and credentials.\n");
    text
}
fn portable_routine(
    row: &Value,
    key: &str,
    position: usize,
    used: &mut std::collections::HashSet<String>,
) -> Value {
    json!({
        "key":portable_key(&redact(row["name"].as_str().unwrap_or_default()), &format!("routine-{}", position), used),
        "agent":key,
        "name":redact(row["name"].as_str().unwrap_or_default()),
        "prompt":redact(row["prompt"].as_str().unwrap_or_default()),
        "runOn":"maus",
        "schedule":row["schedule"],
        "durationMinutes":row["durationMinutes"],
        "enabledAfterInstall":false
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::team_template::Template;

    #[test]
    fn department_profile_roundtrip_keeps_roster_chief_and_brief()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("roster.sqlite"))?;
        let owner = db.create_bot("Café")?;
        let writer = db.create_bot("Cafe")?;
        let outsider = db.create_bot("Outsider")?;
        db.change_department_members(
            "Desk",
            &[owner, writer],
            &[],
            crate::departments::MemberAction::Create,
        )?
        .unwrap();
        db.0.execute("UPDATE department_bots SET chief=1 WHERE bot=?", [writer])?;
        db.save_section_context("Desk", "Check the daily brief")?;
        db.install_skill_text(
            owner,
            "local",
            "---\nname: verify\ndescription: Check\n---\nVerify.",
        )?;
        let original_room = db.create_configured_channel(
            &crate::channel::Channel {
                name: "Review room".into(),
                instructions: "Read the brief".into(),
                folder: String::new(),
                members: vec![owner, writer, outsider],
            },
            Some("Desk"),
            crate::room::Policy::Auto(Some(writer)),
        )?;
        db.save_routine(None,serde_json::from_value(json!({
            "botId":writer.to_string(),"groupId":original_room["id"],"target":"room-goal","name":"Room check",
            "prompt":"Review the brief","schedule":{"type":"daily","weekdays":[1,4],"time":"09:30"},"enabled":true
        }))?,1000)?;
        db.save_routine(None,serde_json::from_value(json!({
            "botId":writer.to_string(),"target":"room-goal","name":"Private check",
            "prompt":"Private milestone","schedule":{"type":"daily","weekdays":[2],"time":"09:30"}
        }))?,1000)?;
        for (member, instructions) in [(owner, "Original"), (writer, "Different")] {
            db.install_skill_text(
                member,
                "local",
                &format!("---\nname: pricing\ndescription: Review\n---\n{instructions}"),
            )?;
        }
        let args = json!({"action":"export","department":true});
        for (bot, chief) in [(writer, true), (owner, false)] {
            let thread = crate::history::Thread::Bot(bot);
            let run = db.start_turn(thread, crate::room::Turn::single(bot))?;
            let result = db.share_bot_turn(run.id(), "share-department", &args)?;
            if chief {
                let id = result.split_whitespace().last().unwrap();
                let card = db.local_template_details(id)?;
                assert!(
                    card["card"]["skipped"][0]
                        .as_str()
                        .unwrap()
                        .contains("skills[pricing]")
                );
                assert_eq!(card["card"]["counts"]["skills"], 1);
                assert_eq!(
                    db.local_template_details(id)?["card"]["scope"],
                    "department"
                );
                assert!(
                    db.template_files(id)?
                        .1
                        .iter()
                        .any(|(name, _)| name == "team.md")
                );
            } else {
                assert!(result.contains("Only a department's Chief"));
                assert!(db.history(thread, None)?.messages.is_empty());
            }
        }
        let doc = db.department_profile_package("Desk")?;
        assert_eq!(doc["package"]["team"]["leader"], "cafe-2");
        assert_eq!(doc["package"]["agents"].as_array().unwrap().len(), 2);
        assert!(!doc.to_string().contains("Outsider"));
        let template = Template::from_document(&doc)?;
        assert_eq!(template.details()["brief"], "Check the daily brief");
        let added = db.import_team(&template)?;
        assert_eq!(
            doc["package"]["rooms"][0]["members"],
            json!(["cafe", "cafe-2"])
        );
        let copied_room = added["groups"][0]["id"].as_str().unwrap().parse()?;
        assert_eq!(added["routines"].as_array().unwrap().len(), 1);
        let goal = &added["routines"][0];
        assert_eq!(doc["package"]["routines"][0]["room"], "review-room");
        assert_eq!(goal["target"], "room-goal");
        assert_eq!(goal["groupId"], added["groups"][0]["id"]);
        assert_ne!(goal["groupId"], original_room["id"]);
        assert_eq!(goal["botId"], added["bots"][1]["id"]);
        assert_eq!(goal["enabled"], false);
        let copied_writer = added["bots"][1]["id"].as_str().unwrap().parse()?;
        assert_eq!(
            db.room_policy(copied_room)?,
            crate::room::Policy::Member(copied_writer)
        );
        assert_eq!(db.channel(copied_room)?.instructions, "Read the brief");
        let new_owner = added["bots"][0]["id"].as_str().unwrap().parse()?;
        assert_eq!(db.bot_skills(new_owner)?[0].name, "verify");
        assert!(!db.bot_skills(new_owner)?[0].enabled);
        Ok(())
    }
    #[test]
    fn saving_the_same_folder_keeps_unrelated_files_and_restores_the_manifest()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let db = Workspace::open(&dir.path().join("workspace.sqlite"))?;
        let bot = db.create_bot("Review")?;
        let draft = db.save_bot_template(bot)?;
        let saved = db.save_template_folder(&draft, dir.path())?;
        std::fs::write(saved.join("notes.txt"), "local")?;
        std::fs::write(saved.join("bot.md"), "stale")?;
        assert_eq!(db.save_template_folder(&draft, dir.path())?, saved);
        assert_eq!(std::fs::read_to_string(saved.join("notes.txt"))?, "local");
        assert_eq!(Template::from_path(&saved)?.details()["name"], "Review");
        assert!(
            db.save_template_folder(&draft, std::path::Path::new("relative"))
                .is_err()
        );
        Ok(())
    }
    #[test]
    fn folder_skill_manifest_imports_from_disk_and_file_map()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let db = Workspace::open(&dir.path().join("workspace.db"))?;
        let bot = db.create_bot("Review")?;
        let mut meta = db.bot_profile_package(bot)?["package"].clone();
        meta["botmrr"] = json!(2);
        meta["skills"] = json!(["verify"]);
        meta["agents"][0]["skills"] = json!(["verify"]);
        let manifest = format!("---\n{}\n---\n", meta);
        let path = "skills/verify/SKILL.md";
        let raw = "---\nname: verify\ndescription: Check sources\n---\nVerify the date.";
        let mut files = json!({"bot.md":manifest});
        assert!(Template::from_files(files.as_object().unwrap()).is_err());
        files[path] = json!(raw);
        std::fs::create_dir_all(dir.path().join("skills/verify"))?;
        std::fs::write(dir.path().join("bot.md"), &manifest)?;
        std::fs::write(dir.path().join(path), raw)?;
        let mut department_files = files.clone();
        let members = department_files.as_object_mut().unwrap();
        let manifest = members.remove("bot.md").unwrap();
        members.insert("team.md".into(), manifest);
        let department = Template::from_files(members)?;
        assert_eq!(department.details()["scope"], "department");
        let installed = db.import_team(&department)?;
        let member = installed["bots"][0]["id"].as_str().unwrap().parse()?;
        let team: i64 = installed["teamId"].as_str().unwrap().parse()?;
        assert_eq!(
            db.team_sections()?.owners[&crate::history::Thread::Bot(member)],
            team
        );
        for template in [
            Template::from_files(files.as_object().unwrap())?,
            Template::from_path(dir.path())?,
        ] {
            let added = db.import_team(&template)?;
            let owner = added["bots"][0]["id"].as_str().unwrap().parse()?;
            assert_eq!(db.skill_text(owner, "verify")?, raw);
            assert!(!db.bot_skills(owner)?[0].enabled);
        }
        Ok(())
    }
    #[test]
    fn share_call_posts_once_in_the_executing_task()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        use crate::{history::Thread, room::Turn};
        let dir = tempfile::tempdir()?;
        let mut db = Workspace::open(&dir.path().join("turn.sqlite"))?;
        let bot = db.create_bot("Editor")?;
        let thread = Thread::Bot(db.create_task(bot, "Review", false)?);
        let run = db.start_turn(thread, Turn::single(bot))?;
        let args = json!({"action":"export"});
        let first = db.share_bot_turn(run.id(), "call-1", &args)?;
        assert_eq!(first, db.share_bot_turn(run.id(), "call-1", &args)?);
        let fallback = db.share_bot_turn(run.id(), "call-publish", &json!({"action":"publish"}))?;
        assert!(fallback.contains("still a draft"));
        let messages = db.history(thread, None)?.messages;
        assert_eq!(messages.len(), 1);
        let template = db.posted_template(thread, messages[0].id)?;
        assert_eq!(template.details()["name"], "Editor");
        assert!(
            db.posted_template(Thread::Bot(bot), messages[0].id)
                .is_err()
        );
        assert!(db.history(Thread::Bot(bot), None)?.messages.is_empty());
        let count: i64 =
            db.0.query_row("SELECT count(*) FROM shared_bot_templates", [], |r| {
                r.get(0)
            })?;
        assert_eq!(count, 1);
        Ok(())
    }

    #[test]
    fn portable_keys_fold_accents_and_disambiguate_names() {
        let mut used = Default::default();
        assert_eq!(portable_key("Café", "bot", &mut used), "cafe");
        assert_eq!(portable_key("CAFE", "bot", &mut used), "cafe-2");
        assert_eq!(portable_key("检查", "routine-3", &mut used), "routine-3");
    }

    #[test]
    fn exporting_routines_preserves_schedule_and_pauses_the_imported_copy()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let db = Workspace::open(&dir.path().join("routines.sqlite"))?;
        let bot = db.create_bot("Review")?;
        let other = db.create_bot("Writer")?;
        for (owner, name) in [(bot, "Review schedule"), (other, "Separate schedule")] {
            db.save_routine(
                None,
                serde_json::from_value(json!({
                    "botId":owner.to_string(),"name":name,"prompt":"Check the notes","durationMinutes":85,
                    "schedule":{"type":"daily","weekdays":[1,4],"time":"09:30"},"enabled":true
                }))?,
                1000,
            )?;
        }
        db.save_routine(
            None,
            serde_json::from_value(json!({
                "botId":bot.to_string(), "name":"Private goal", "prompt":"Private milestone",
                "target":"room-goal", "schedule":{"type":"daily","weekdays":[2],"time":"09:30"}
            }))?,
            1000,
        )?;
        let cron = json!({"type":"cron","expression":"0 9 * * 1","timeZone":"America/New_York"});
        let interval = json!({"type":"interval","everyMinutes":60,"anchorAt":60000,"weekdays":[1,4],
            "window":{"start":"09:00","end":"17:00"},"endsAt":1893456000000_i64});
        for (name, schedule) in [("Monday", &cron), ("Office hours", &interval)] {
            db.save_routine(None, serde_json::from_value(json!({
                "botId":bot.to_string(),"name":name,"prompt":"Check","schedule":schedule,"enabled":false
            }))?, 1000)?;
        }
        let package = db.bot_profile_package(bot)?;
        let plans = package["package"]["routines"].as_array().unwrap();
        assert_eq!(plans.len(), 3);
        assert_eq!(plans[0]["name"], "Review schedule");
        assert_eq!(plans[0]["key"], "review-schedule");
        assert_eq!(plans[0]["enabledAfterInstall"], false);
        let result = db.import_team(&Template::from_document(&package)?)?;
        for (index, expected) in [(1, cron), (2, interval)] {
            assert_eq!(plans[index]["schedule"], expected);
            assert_eq!(result["routines"][index]["schedule"], expected);
            assert_eq!(result["routines"][index]["durationMinutes"], 30);
        }
        let copied = &result["routines"][0];
        assert_eq!(plans[0]["durationMinutes"], 85);
        assert_eq!(copied["durationMinutes"], 85);
        assert_eq!(copied["schedule"], plans[0]["schedule"]);
        assert_eq!(copied["enabled"], false);
        assert!(copied["nextRunAt"].is_null());
        assert_eq!(copied["botId"], result["bots"][0]["id"]);
        Ok(())
    }

    #[test]
    fn shared_draft_survives_restart_and_keeps_the_original_skill_list()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("shares.sqlite");
        let db = Workspace::open(&path)?;
        let owner = db.create_bot("Editor")?;
        let other = db.create_bot("Reader")?;
        let draft = db.save_bot_template(owner)?;
        db.install_skill_text(
            owner,
            "local",
            "---\nname: check\ndescription: Check\n---\nCheck.",
        )?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(draft.len(), 16);
        let reopened = db.local_template_details(&draft)?;
        assert_eq!(reopened["card"]["counts"]["skills"], 0);
        assert_eq!(reopened["details"]["bots"][0]["name"], "Editor");
        let original = db.shared_bot_document(owner, &draft)?;
        assert!(original["package"].get("skills").is_none());
        assert!(db.bot_profile_package(owner)?["package"]["skills"].is_object());
        assert!(matches!(
            db.shared_bot_document(other, &draft),
            Err(rusqlite::Error::QueryReturnedNoRows)
        ));
        db.import_team(&Template::from_document(&original)?)?;
        Ok(())
    }

    #[test]
    fn department_limit_prefers_skills_enabled_by_any_fitted_member()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let db = Workspace::open(&dir.path().join("skills.sqlite"))?;
        let mut bots = Vec::new();
        for i in 0..5 {
            let bot = db.create_bot(&format!("Member {i}"))?;
            bots.push(bot);
            for j in 0..24 {
                let name = format!("entry-{i}-{j:02}");
                db.install_skill_text(
                    bot,
                    "local",
                    &format!("---\nname: {name}\ndescription: Check\n---\nVerify"),
                )?;
            }
        }
        for bot in &bots[..2] {
            db.install_skill_text(
                *bot,
                "local",
                "---\nname: zz-shared\ndescription: Check\n---\nShared",
            )?;
        }
        db.switch_skill(bots[1], "zz-shared", true)?;
        db.change_department_members("Desk", &bots, &[], crate::departments::MemberAction::Create)?
            .unwrap();
        let doc = db.department_profile_package("Desk")?;
        let entries = doc["package"]["skills"]["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 120);
        assert_eq!(
            doc["exportSkipped"],
            json!(["skills past the department's limit (skills[entry-4-23])"])
        );
        let imported = db.import_team(&Template::from_document(&doc)?)?;
        for (i, bot) in imported["bots"].as_array().unwrap().iter().enumerate() {
            let skills = db.bot_skills(bot["id"].as_str().unwrap().parse()?)?;
            assert_eq!(skills.iter().any(|s| s.name == "zz-shared"), i < 2);
            assert!(!skills.iter().any(|s| s.name == "entry-4-23"));
        }
        Ok(())
    }

    #[test]
    fn exporting_prioritizes_enabled_skills_at_the_member_limit()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let db = Workspace::open(&dir.path().join("skills.sqlite"))?;
        let bot = db.create_bot("Review")?;
        for i in 0..31 {
            let text = format!("---\nname: skill-{i:02}\ndescription: Example\n---\nCheck.");
            db.install_skill_text(bot, "local", &text)?;
        }
        db.switch_skill(bot, "skill-30", true)?;
        let package = db.bot_profile_package(bot)?;
        let names = package["package"]["agents"][0]["skills"]
            .as_array()
            .unwrap();
        assert_eq!(names.len(), 30);
        assert!(names.contains(&json!("skill-30")));
        assert!(!names.contains(&json!("skill-29")));
        Template::from_document(&package)?;
        Ok(())
    }

    #[test]
    fn profile_package_imports_as_a_new_bot_without_private_messages()
    -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let db = Workspace::open(&dir.path().join("profile.sqlite"))?;
        let bot = db.create_bot("写作助手")?;
        db.send(bot, "private-transcript-marker")?;
        let skill = "---\nname: verify\ndescription: Check sources\nprivate: internal-marker\n---\nVerify the source.\n";
        db.install_skill_text(bot, "private-source-marker", skill)?;
        let package = db.bot_profile_package(bot)?;
        for excluded in [
            "private-transcript-marker",
            "internal-marker",
            "private-source-marker",
        ] {
            assert!(!package.to_string().contains(excluded));
        }
        let added = db.import_team(&Template::from_document(&package)?)?;
        let id: i64 = added["bots"][0]["id"].as_str().unwrap().parse()?;
        assert_ne!(id, bot);
        assert!(added["section"].is_null());
        assert!(
            !db.team_sections()?
                .owners
                .contains_key(&crate::history::Thread::Bot(id))
        );
        assert_eq!(db.bot_profile(id)?.name, "写作助手 2");
        let skills = db.bot_skills(id)?;
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].name, "verify");
        assert!(!skills[0].enabled);
        assert!(
            db.skill_text(id, "verify")?
                .ends_with("Verify the source.\n")
        );
        assert!(
            db.history(crate::history::Thread::Bot(id), None)?
                .messages
                .is_empty()
        );
        Ok(())
    }
}

impl Workspace {
    /// Capture the exported package and its owner together so reopening the template
    /// after edits or a restart always shows the material that was shared.
    pub fn save_bot_template(&self, bot: i64) -> rusqlite::Result<String> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let id = self.insert_bot_template(&tx, bot)?;
        tx.commit()?;
        Ok(id)
    }

    fn insert_bot_template(
        &self,
        tx: &rusqlite::Transaction,
        bot: i64,
    ) -> rusqlite::Result<String> {
        let document = self.bot_profile_package(bot)?;
        self.insert_template(tx, Some(bot), document)
    }

    pub fn save_department_template(&self, section: &str) -> rusqlite::Result<String> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let document = self.department_document(&tx, section)?;
        let id = self.insert_template(&tx, None, document)?;
        tx.commit()?;
        Ok(id)
    }
    fn insert_template(
        &self,
        tx: &rusqlite::Transaction,
        bot: Option<i64>,
        document: Value,
    ) -> rusqlite::Result<String> {
        crate::team_template::Template::from_document(&document)
            .map_err(rusqlite::Error::InvalidParameterName)?;
        let id: String = self
            .0
            .query_row("SELECT lower(hex(randomblob(8)))", [], |r| r.get(0))?;
        tx.execute(
            "INSERT INTO shared_bot_templates(id,owner,document,created) VALUES(?,?,?,?)",
            rusqlite::params![
                id,
                bot,
                document.to_string(),
                chrono::Utc::now().timestamp_millis()
            ],
        )?;
        Ok(id)
    }

    pub(crate) fn share_bot_turn(
        &self,
        run: i64,
        call: &str,
        args: &Value,
    ) -> rusqlite::Result<String> {
        use rusqlite::{OptionalExtension, params};
        let publish = args["action"] == "publish";
        if (!publish && args["action"] != "export")
            || args
                .as_object()
                .is_none_or(|m| m.keys().any(|k| k != "action" && k != "department"))
            || args.get("department").is_some_and(|v| !v.is_boolean())
        {
            return Ok("Expected share with action export or publish for the current bot.".into());
        }
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let (bot, thread) = crate::memory_update::active(&tx, run)?;
        let department = args["department"].as_bool().unwrap_or(false);
        let section = if department {
            let section: Option<String> = tx.query_row("SELECT d.section FROM department_bots m JOIN departments d ON d.id=m.team WHERE m.bot=? AND m.chief AND trim(d.section)<>''", [bot], |r| r.get(0)).optional()?;
            if section.is_none() {
                return Ok("Only a department's Chief of Staff can share the department.".into());
            }
            section
        } else {
            None
        };
        let previous: Option<String> = tx
            .query_row(
                "SELECT template FROM shared_template_posts WHERE run=? AND call=?",
                params![run, call],
                |r| r.get(0),
            )
            .optional()?;
        let id = if let Some(id) = previous {
            id
        } else {
            let id = if publish {
                let latest:Option<String> = tx.query_row("SELECT id FROM shared_bot_templates WHERE owner=? AND document <> 'null' AND (json_type(document,'$.package.team') IS NOT NULL)=? ORDER BY created DESC,rowid DESC LIMIT 1",params![bot,department],|r|r.get(0)).optional()?;
                let Some(id) = latest else {
                    return Ok(
                        "There is no template to publish yet. Call share with action export first."
                            .into(),
                    );
                };
                id
            } else if let Some(section) = section {
                self.insert_template(&tx, Some(bot), self.department_document(&tx, &section)?)?
            } else {
                self.insert_bot_template(&tx, bot)?
            };
            let shown = publish && tx.query_row("SELECT EXISTS(SELECT 1 FROM shared_template_posts p JOIN job_runs r ON r.id=p.run WHERE p.template=? AND r.thread=? AND (p.dm IS NOT NULL OR p.room IS NOT NULL))",
                params![id,thread.wire_id()],|r|r.get::<_,bool>(0))?;
            let (dm, room) = if shown {
                (None, None)
            } else {
                let label = self.local_template_details(&id)?;
                let name = label["card"]["name"]
                    .as_str()
                    .ok_or(rusqlite::Error::InvalidQuery)?;
                let (dm, room) = crate::person_messages::insert_tool_message(
                    &tx,
                    thread,
                    bot,
                    &format!("已生成 {name} 的分享模板。"),
                )?;
                tx.execute(
                "INSERT INTO restored_messages(dm,room,assistant,record,metadata) VALUES(?,?,1,0,?)",
                params![dm,room,json!({"template":label["card"]}).to_string()],
            )?;
                (dm, room)
            };
            tx.execute(
                "INSERT INTO shared_template_posts(run,call,template,dm,room) VALUES(?,?,?,?,?)",
                params![run, call, id, dm, room],
            )?;
            id
        };
        tx.commit()?;
        if publish {
            return Ok(format!(
                "Community publishing is unavailable in this workspace. Template {id} is still a draft. The card offers Save folder and manual upload on GitHub."
            ));
        }
        Ok(format!(
            "Saved a draft template in this conversation. Template ID: {id}"
        ))
    }

    pub fn posted_template(
        &self,
        thread: crate::history::Thread,
        message: i64,
    ) -> rusqlite::Result<crate::team_template::Template> {
        let column = match thread {
            crate::history::Thread::Bot(_) => "dm",
            crate::history::Thread::Channel(_) => "room",
        };
        let (id, owner): (String,i64) = self.0.query_row(
            &format!("SELECT p.template,r.bot FROM shared_template_posts p JOIN job_runs r ON r.id=p.run WHERE r.thread=? AND p.{column}=?"),
            rusqlite::params![thread.wire_id(),message], |r| Ok((r.get(0)?,r.get(1)?)))?;
        crate::team_template::Template::from_document(&self.shared_bot_document(owner, &id)?)
            .map_err(rusqlite::Error::InvalidParameterName)
    }

    pub fn template_files(&self, id: &str) -> rusqlite::Result<(String, Vec<(String, String)>)> {
        let mut document = self.template_document(None, id)?;
        crate::team_template::Template::from_document(&document)
            .map_err(rusqlite::Error::InvalidParameterName)?;
        let package = &mut document["package"];
        let slug = package["id"]
            .as_str()
            .ok_or(rusqlite::Error::InvalidQuery)?
            .to_owned();
        let mut files = Vec::new();
        let mut file = |name: &str, text: &str| -> rusqlite::Result<()> {
            files.push((name.to_owned(), text.to_owned()));
            Ok(())
        };
        if let Some(skills) = package.as_object_mut().and_then(|obj| obj.remove("skills")) {
            let mut names = Vec::new();
            for skill in skills["entries"]
                .as_array()
                .ok_or(rusqlite::Error::InvalidQuery)?
            {
                let name = skill["name"]
                    .as_str()
                    .ok_or(rusqlite::Error::InvalidQuery)?;
                file(
                    &format!("skills/{name}/SKILL.md"),
                    skill["instructions"]
                        .as_str()
                        .ok_or(rusqlite::Error::InvalidQuery)?,
                )?;
                names.push(name);
            }
            package["skills"] = json!(names);
        }
        package["botmrr"] = json!(2);
        let manifest = bot_manifest(package);
        file(
            if package["team"].is_object() {
                "team.md"
            } else {
                "bot.md"
            },
            &manifest,
        )?;
        Ok((slug, files))
    }
    pub fn template_zip(&self, id: &str) -> rusqlite::Result<(String, Vec<u8>)> {
        use std::io::{Cursor, Write};
        let (slug, files) = self.template_files(id)?;
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let archive_error =
            |err: zip::result::ZipError| rusqlite::Error::ToSqlConversionFailure(Box::new(err));
        let mut file = |name: &str, text: &str| -> rusqlite::Result<()> {
            archive
                .start_file(format!("{slug}/{name}"), options)
                .map_err(archive_error)?;
            archive
                .write_all(text.as_bytes())
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
        };
        for (path, text) in files {
            file(&path, &text)?;
        }
        Ok((slug, archive.finish().map_err(archive_error)?.into_inner()))
    }
    pub fn save_template_folder(
        &self,
        id: &str,
        parent: &std::path::Path,
    ) -> Result<std::path::PathBuf, String> {
        let (slug, files) = self.template_files(id).map_err(|e| e.to_string())?;
        Self::write_template_folder(parent, slug, files)
    }

    pub fn write_template_folder(
        parent: &std::path::Path,
        slug: String,
        files: Vec<(String, String)>,
    ) -> Result<std::path::PathBuf, String> {
        use cap_fs_ext::DirExt;
        use cap_std::fs::Dir;
        if !parent.is_absolute() {
            return Err("请选择绝对目录路径".into());
        }
        let component = |s: &str| {
            !s.is_empty()
                && s != "."
                && s != ".."
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        };
        if !component(&slug) || files.iter().any(|(p, _)| !p.split('/').all(component)) {
            return Err("无效的模板文件名".into());
        }
        let root = Dir::open_ambient_dir(parent, cap_std::ambient_authority())
            .map_err(|e| e.to_string())?;
        let subdir = |base: &Dir, name: &str| -> std::io::Result<Dir> {
            match base.create_dir(name) {
                Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
                _ => {}
            }
            base.open_dir_nofollow(name)
        };
        let dest = subdir(&root, &slug).map_err(|e| e.to_string())?;
        for (path, text) in files {
            let mut dir = dest.try_clone().map_err(|e| e.to_string())?;
            let mut parts = path.split('/').peekable();
            while let Some(part) = parts.next() {
                if parts.peek().is_some() {
                    dir = subdir(&dir, part).map_err(|e| e.to_string())?;
                } else {
                    crate::memory_files::replace_file(&dir, part, Some(&text))
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(parent.join(slug))
    }
    pub fn local_template_details(&self, id: &str) -> rusqlite::Result<Value> {
        let document = self.template_document(None, id)?;
        let template = crate::team_template::Template::from_document(&document)
            .map_err(rusqlite::Error::InvalidParameterName)?;
        let mut details = template.details().clone();
        let scope = if document["package"]["team"].is_object() {
            "department"
        } else {
            "bot"
        };
        details["scope"] = json!(scope);
        let mut skipped = details["skipped"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| {
                format!(
                    "{}: {}",
                    item["part"].as_str().unwrap_or_default(),
                    item["reason"].as_str().unwrap_or_default()
                )
            })
            .collect::<Vec<_>>();
        skipped.extend(
            document["exportSkipped"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned),
        );
        let avatars = document["package"]["agents"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|agent| {
                let mut avatar = agent["appearance"].clone();
                avatar["name"] = agent["name"].clone();
                avatar["key"] = agent["key"].clone();
                avatar
            })
            .collect::<Vec<_>>();
        let mut counts = json!({});
        for key in ["bots", "skills", "routines", "apps"] {
            counts[key] = json!(details[key].as_array().map_or(0, Vec::len));
        }
        Ok(
            json!({"details":details,"card":{"id":id,"scope":scope,"status":"draft","name":details["name"],
            "tagline":details["tagline"],"counts":counts,"avatars":avatars,"skipped":skipped,"fallback":"unavailable"}}),
        )
    }

    pub fn delete_shared_template(&self, id: &str) -> rusqlite::Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let name: Option<String> = tx.query_row(
            "SELECT json_extract(document,'$.package.name') FROM shared_bot_templates WHERE id=?",
            [id],
            |r| r.get(0),
        )?;
        if let Some(name) = name {
            let text = format!("已删除 {name} 的分享模板。");
            for (table, key) in [("messages", "dm"), ("channel_messages", "room")] {
                let posted = format!(
                    "SELECT {key} FROM shared_template_posts WHERE template=?2 AND {key} IS NOT NULL"
                );
                tx.execute(
                    &format!("UPDATE {table} SET body=?1 WHERE id IN ({posted})"),
                    rusqlite::params![text, id],
                )?;
                tx.execute(&format!("UPDATE restored_messages SET metadata=json_remove(json_set(metadata,'$.template.status',?1),'$.template.fallback') WHERE {key} IN ({posted})"),rusqlite::params!["gone",id])?;
            }
            // Retain the receipt identity for replayed calls while releasing the package contents.
            tx.execute(
                "UPDATE shared_bot_templates SET document='null' WHERE id=?",
                [id],
            )?;
        }
        tx.commit()
    }
    pub fn shared_bot_document(&self, bot: i64, id: &str) -> rusqlite::Result<Value> {
        self.template_document(Some(bot), id)
    }
    fn template_document(&self, owner: Option<i64>, id: &str) -> rusqlite::Result<Value> {
        let raw: String = self.0.query_row(
            "SELECT document FROM shared_bot_templates WHERE id=?1 AND (?2 IS NULL OR owner=?2) AND document <> 'null'",
            rusqlite::params![id, owner],
            |row| row.get(0),
        )?;
        serde_json::from_str(&raw).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(err))
        })
    }

    /// Build a department roster from current membership, including the current chief.
    pub fn department_profile_package(&self, section: &str) -> rusqlite::Result<Value> {
        let tx = self.0.unchecked_transaction()?;
        let document = self.department_document(&tx, section)?;
        tx.commit()?;
        Ok(document)
    }
    fn department_document(
        &self,
        tx: &rusqlite::Transaction,
        section: &str,
    ) -> rusqlite::Result<Value> {
        let team: i64 = tx.query_row(
            "SELECT id FROM departments WHERE section=?",
            [section],
            |r| r.get(0),
        )?;
        let mut stmt=tx.prepare("SELECT m.bot,m.chief FROM department_bots m JOIN visible_bots b ON b.id=m.bot WHERE m.team=? ORDER BY m.bot")?;
        let roster = stmt
            .query_map([team], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        let mut conflicts = tx.prepare(
            "SELECT s.name FROM owned_skills s
            JOIN department_bots m ON m.bot=s.bot JOIN visible_bots b ON b.id=s.bot
            WHERE m.team=? GROUP BY s.name
            HAVING min(s.document)<>max(s.document) OR min(s.source)<>max(s.source)
                OR min(s.description)<>max(s.description) ORDER BY s.name",
        )?;
        let conflicts = conflicts
            .query_map([team], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let excluded = json!(conflicts).to_string();
        let mut excess = tx.prepare("WITH ranked AS (
            SELECT s.name,s.enabled,row_number() OVER (PARTITION BY s.bot ORDER BY s.enabled DESC,s.name) AS position
            FROM owned_skills s JOIN department_bots m ON m.bot=s.bot JOIN visible_bots b ON b.id=s.bot
            WHERE m.team=? AND s.name NOT IN (SELECT value FROM json_each(?))
        ) SELECT name FROM ranked WHERE position<=30 GROUP BY name
        ORDER BY max(enabled) DESC,name LIMIT -1 OFFSET 120")?;
        let excess = excess
            .query_map(rusqlite::params![team, excluded], |row| {
                row.get::<_, String>(0)
            })?
            .collect::<rusqlite::Result<std::collections::BTreeSet<_>>>()?;
        let section = redact(section);
        let brief: String = tx.query_row(
            "SELECT coalesce((SELECT body FROM section_briefs WHERE team=?),'')",
            [team],
            |r| r.get(0),
        )?;
        let mut definition = json!({"id":portable_key(&section,"team",&mut Default::default()),"release":"1.0.0","name":section,"tagline":section,
            "summary":section,"category":"Community","author":{"name":"Community"},"license":"Unspecified","setupMinutes":2,
            "requirements":{"apps":[],"capabilities":[]},"outcomes":["Recreate the department."],"team":{"name":section,"brief":redact(&brief)}});
        let mut keys = std::collections::HashSet::new();
        let mut agents = Vec::new();
        let mut member_keys = std::collections::HashMap::new();
        let mut routines = Vec::new();
        let mut routine_keys = std::collections::HashSet::new();
        let mut skills = std::collections::BTreeMap::new();
        let mut skipped: Vec<_> = conflicts
            .iter()
            .map(|name| format!("a skill two bots have in different versions (skills[{name}])"))
            .collect();
        for (index, (bot, chief)) in roster.into_iter().enumerate() {
            let doc = self.profile_package_excluding(bot, &excluded)?;
            let pkg = &doc["package"];
            let mut agent = pkg["agents"][0].clone();
            let key = portable_key(
                agent["name"].as_str().unwrap_or_default(),
                &format!("bot-{}", index + 1),
                &mut keys,
            );
            skipped.extend(self.skill_limit_notes(bot, &key, &excluded)?);
            member_keys.insert(bot, key.clone());
            agent["key"] = json!(key);
            if chief {
                definition["team"]["leader"] = json!(key);
            }
            if let Some(names) = agent.get_mut("skills").and_then(Value::as_array_mut) {
                names.retain(|name| !name.as_str().is_some_and(|name| excess.contains(name)));
                if names.is_empty() {
                    agent.as_object_mut().unwrap().remove("skills");
                }
            }
            for skill in pkg["skills"]["entries"].as_array().into_iter().flatten() {
                let name = skill["name"]
                    .as_str()
                    .ok_or(rusqlite::Error::InvalidQuery)?;
                if excess.contains(name) {
                    continue;
                }
                skills
                    .entry(name.to_owned())
                    .or_insert_with(|| skill.clone());
            }
            for plan in pkg["routines"].as_array().into_iter().flatten() {
                let mut plan = plan.clone();
                plan["agent"] = json!(key);
                plan["key"] = json!(portable_key(
                    plan["name"].as_str().unwrap_or_default(),
                    &format!("routine-{}", routines.len() + 1),
                    &mut routine_keys
                ));
                routines.push(plan);
            }
            agents.push(agent);
        }
        let mut rooms = Vec::new();
        let mut room_keys = std::collections::HashSet::new();
        let mut stmt =
            tx.prepare("SELECT channel FROM department_rooms WHERE team=? ORDER BY channel")?;
        for channel in stmt.query_map([team], |r| r.get::<_, i64>(0))? {
            let id = channel?;
            let room = self.channel_record(id)?;
            let members: Vec<_> = room
                .members
                .iter()
                .filter_map(|bot| member_keys.get(bot))
                .collect();
            let Some(first) = members.first() else {
                continue;
            };
            use crate::room::Policy;
            let responder = match self.room_policy(id)? {
                Policy::Auto(bot) => {
                    json!({"kind":"agent","agent":bot.and_then(|b|member_keys.get(&b)).unwrap_or(first)})
                }
                Policy::First => json!({"kind":"agent","agent":first}),
                Policy::Member(bot) if member_keys.contains_key(&bot) => {
                    json!({"kind":"agent","agent":member_keys[&bot]})
                }
                Policy::Everyone => json!({"kind":"everyone"}),
                _ => json!({"kind":"mentions"}),
            };
            let name = redact(&room.name);
            let key = portable_key(&name, &format!("room-{}", rooms.len() + 1), &mut room_keys);
            let mut goals = tx.prepare_cached(&format!("{} AND id IN (SELECT routine FROM routine_goal_rooms WHERE room=?) ORDER BY created,id", crate::routines::ROUTINE))?;
            for item in goals.query_map([id], |r| {
                Ok((r.get::<_, i64>(1)?, crate::routines::wire(r)?))
            })? {
                let (bot, row) = item?;
                let Some(owner) = member_keys.get(&bot) else {
                    continue;
                };
                let mut plan = portable_routine(&row, owner, routines.len() + 1, &mut routine_keys);
                if !members.contains(&owner) {
                    skipped.push(format!(
                        "a group chat goal whose lead isn't in the chat (routines[{}])",
                        plan["key"].as_str().unwrap_or_default()
                    ));
                    continue;
                }
                plan["room"] = json!(key);
                routines.push(plan);
            }
            let mut entry =
                json!({"key":key,"name":name,"members":members,"defaultResponder":responder});
            if !room.instructions.is_empty() {
                entry["bulletin"] = json!(redact(&room.instructions));
            }
            rooms.push(entry);
        }
        drop(stmt);
        if !rooms.is_empty() {
            definition["rooms"] = json!(rooms);
        }
        definition["agents"] = json!(agents);
        if !skills.is_empty() {
            definition["skills"] =
                json!({"version":1,"entries":skills.into_values().collect::<Vec<_>>()});
        }
        if !routines.is_empty() {
            definition["routines"] = json!(routines);
        }
        let mut doc = json!({"format":"openmaus.package","version":3,"package":definition});
        skipped.extend(
            excess
                .iter()
                .map(|name| format!("skills past the department's limit (skills[{name}])")),
        );
        if !skipped.is_empty() {
            doc["exportSkipped"] = json!(skipped);
        }
        crate::team_template::Template::from_document(&doc)
            .map_err(rusqlite::Error::InvalidParameterName)?;
        Ok(doc)
    }
    /// Build the portable profile, single-file skills, and personal routines for a bot.
    pub fn bot_profile_package(&self, bot: i64) -> rusqlite::Result<Value> {
        let mut doc = self.profile_package_excluding(bot, "[]")?;
        let key = doc["package"]["agents"][0]["key"]
            .as_str()
            .ok_or(rusqlite::Error::InvalidQuery)?;
        let skipped = self.skill_limit_notes(bot, key, "[]")?;
        if !skipped.is_empty() {
            doc["exportSkipped"] = json!(skipped);
        }
        Ok(doc)
    }

    fn skill_limit_notes(
        &self,
        bot: i64,
        key: &str,
        excluded: &str,
    ) -> rusqlite::Result<Vec<String>> {
        let mut stmt = self.0.prepare_cached("SELECT name FROM owned_skills WHERE bot=? AND name NOT IN (SELECT value FROM json_each(?)) ORDER BY enabled DESC,name LIMIT -1 OFFSET 30")?;
        stmt.query_map(rusqlite::params![bot, excluded], |row| {
            let name: String = row.get(0)?;
            Ok(format!(
                "skills past a bot's limit (agents[{key}].skills[{name}])"
            ))
        })?
        .collect()
    }
    fn profile_package_excluding(&self, bot: i64, excluded: &str) -> rusqlite::Result<Value> {
        let profile = self.bot_profile(bot)?;
        let name = redact(&profile.name);
        let title = redact(&profile.title);
        let description = redact(&profile.description);
        let key = portable_key(&name, "bot", &mut Default::default());
        let tagline = title
            .lines()
            .chain(description.lines())
            .find(|line| !line.trim().is_empty())
            .map(|s| excerpt(s.trim(), 160))
            .unwrap_or_else(|| "A bot shared from NexMind.".into());
        let summary = if description.trim().is_empty() {
            "A reusable bot profile.".into()
        } else {
            excerpt(description.trim(), 2000)
        };
        let mut appearance = json!({"color":self.bot_color(bot)?});
        let mut stmt = self.0.prepare_cached("SELECT json_extract(appearance,'$.mascotBody'),json_extract(appearance,'$.mascotExpression') FROM bot_appearance WHERE bot=?")?;
        let mut rows = stmt.query([bot])?;
        if let Some(row) = rows.next()? {
            for (index, key) in ["mascotBody", "mascotExpression"].into_iter().enumerate() {
                if let Some(value) = row.get::<_, Option<String>>(index)? {
                    appearance[key] = json!(redact(&value));
                }
            }
        }
        let mut document = json!({"format":"openmaus.package","version":3,"package":{
            "id":key,"release":"1.0.0","name":name,"tagline":tagline,"summary":summary,
            "category":"Community","author":{"name":"Community"},"license":"Unspecified",
            "setupMinutes":2,"outcomes":["Recreate this bot setup without copying private runtime state."],
            "requirements":{"apps":[],"capabilities":[]},
            "agents":[{"key":key,"name":name,"title":title,"description":description,"soul":redact(&profile.soul),
                "appearance":appearance}]
        }});
        let mut skills = self.0.prepare_cached(
            "SELECT name,description,document FROM (
                SELECT name,description,document FROM owned_skills WHERE bot=? AND name NOT IN (SELECT value FROM json_each(?))
                ORDER BY enabled DESC,name LIMIT 30
            ) ORDER BY name",
        )?;
        let mut rows = skills.query(rusqlite::params![bot, excluded])?;
        let mut entries = Vec::new();
        let mut names = Vec::new();
        while let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            let description = redact(&row.get::<_, String>(1)?);
            let raw: String = row.get(2)?;
            let normalized = raw.trim_start_matches('\u{feff}').replace("\r\n", "\n");
            let header = normalized
                .strip_prefix("---\n")
                .ok_or(rusqlite::Error::InvalidQuery)?;
            let body = if let Some((_, body)) = header.split_once("\n---\n") {
                body
            } else if header.ends_with("\n---") {
                ""
            } else {
                return Err(rusqlite::Error::InvalidQuery);
            };
            let instructions = format!(
                "---\nname: {}\ndescription: {}\n---\n{}",
                json!(name),
                json!(description),
                redact(body)
            );
            entries
                .push(json!({"name":name,"description":description,"instructions":instructions}));
            names.push(name);
        }
        if !entries.is_empty() {
            document["package"]["agents"][0]["skills"] = json!(names);
            document["package"]["skills"] = json!({"version":1,"entries":entries});
        }
        let mut stmt = self.0.prepare_cached(&format!(
            "{} AND bot=? ORDER BY created,id",
            crate::routines::ROUTINE
        ))?;
        let mut plans = Vec::new();
        let mut routine_keys = std::collections::HashSet::new();
        for row in stmt.query_map([bot], crate::routines::wire)? {
            let row = row?;
            if row["target"] == "room-goal" {
                continue;
            }
            if plans.len() == 50 {
                return Err(rusqlite::Error::InvalidParameterName(
                    "单个模板最多包含 50 个例程".into(),
                ));
            }
            plans.push(portable_routine(
                &row,
                &key,
                plans.len() + 1,
                &mut routine_keys,
            ));
        }
        if !plans.is_empty() {
            document["package"]["routines"] = json!(plans);
        }
        Ok(document)
    }
}
