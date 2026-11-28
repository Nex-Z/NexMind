use crate::{
    Workspace,
    channel::{Channel, insert_channel},
    routines::{RoutinePatch, save_definition},
    team_template::Template,
};
use rusqlite::{Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS imported_teams(
        id INTEGER PRIMARY KEY,slug TEXT NOT NULL,release TEXT NOT NULL,name TEXT NOT NULL,section TEXT NOT NULL UNIQUE,brief TEXT NOT NULL,
        leader INTEGER REFERENCES bots(id) ON DELETE SET NULL);
        CREATE TABLE IF NOT EXISTS map_positions(team INTEGER PRIMARY KEY, x REAL NOT NULL CHECK(abs(x)<100000), y REAL NOT NULL CHECK(abs(y)<100000));
        CREATE TABLE IF NOT EXISTS collapsed_teams(team INTEGER PRIMARY KEY REFERENCES imported_teams(id) ON DELETE CASCADE);
        CREATE TABLE IF NOT EXISTS team_members(team INTEGER NOT NULL REFERENCES imported_teams(id) ON DELETE CASCADE,
        bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,template_key TEXT NOT NULL,color TEXT NOT NULL,UNIQUE(team,template_key));
        CREATE TABLE IF NOT EXISTS team_channels(team INTEGER NOT NULL REFERENCES imported_teams(id) ON DELETE CASCADE,
        channel INTEGER PRIMARY KEY REFERENCES channels(id) ON DELETE CASCADE,template_key TEXT NOT NULL,UNIQUE(team,template_key));
        CREATE TABLE IF NOT EXISTS team_apps(team INTEGER NOT NULL REFERENCES imported_teams(id) ON DELETE CASCADE,
        key TEXT NOT NULL,label TEXT NOT NULL,reason TEXT NOT NULL,PRIMARY KEY(team,key));")
}
fn shorten(text: &str, limit: usize) -> String {
    let mut used = 0;
    text.chars()
        .take_while(|c| {
            used += c.len_utf16();
            used <= limit
        })
        .collect()
}
pub(crate) fn unique(names: &mut HashSet<String>, s: &str, limit: usize) -> String {
    let base = shorten(s.trim(), limit);
    let mut next = base.clone();
    let mut n = 2;
    while !names.insert(next.to_lowercase()) {
        let suffix = format!(" {n}");
        next = format!(
            "{}{suffix}",
            shorten(&base, limit - suffix.len()).trim_end()
        );
        n += 1;
    }
    next
}
pub(crate) fn reserved(db: &rusqlite::Connection, query: &str) -> Result<HashSet<String>> {
    db.prepare_cached(query)?
        .query_map([], |r| Ok(r.get::<_, String>(0)?.to_lowercase()))?
        .collect()
}
impl Workspace {
    pub fn preview_team(&self, template: &Template) -> Result<Value> {
        let mut names = reserved(&self.0, "SELECT name FROM bots")?;
        let mut details = template.details().clone();
        let mut books = Vec::new();
        if let Some(bots) = details["bots"].as_array_mut() {
            for (v, b) in bots.iter_mut().zip(&template.bots) {
                let name = unique(&mut names, &b.profile.name, 100);
                for k in &b.playbooks {
                    let book = &template.playbooks[k];
                    books.push(json!({"key":k,"member":name,"name":book.name,"summary":book.summary,"triggers":book.triggers,
                        "label":format!("{} · {name}",book.name)}));
                }
                v["importName"] = json!(name);
            }
        }
        details["playbooks"] = json!(books);
        Ok(details)
    }
    pub fn import_team(&self, template: &Template) -> Result<Value> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let section = unique(
            &mut reserved(&tx, "SELECT section FROM departments")?,
            &template.section,
            60,
        );
        let install_name = unique(
            &mut reserved(&tx, "SELECT section FROM imported_teams")?,
            &template.section,
            60,
        );
        let team:i64=tx.query_row("INSERT INTO imported_teams(slug,release,name,section,brief) VALUES(?,?,?,?,?) RETURNING id",
            params![template.key,template.release,template.name,install_name,template.brief],|r|r.get(0))?;
        let department = if template.details()["scope"] == "bot" {
            None
        } else {
            let id: i64 = tx.query_row(
                "INSERT INTO departments(section,package) VALUES(?,?) RETURNING id",
                params![section, team],
                |r| r.get(0),
            )?;
            crate::section_context::write(&tx, Some(id), &template.brief)?;
            Some(id)
        };
        let section = department.map(|_| section);
        let mut reserved = reserved(&tx, "SELECT name FROM bots")?;
        let mut ids = BTreeMap::new();
        let mut books = BTreeMap::new();
        for (key, book) in &template.playbooks {
            books.insert(key, book.install(&tx, team, key)?);
        }
        let mut bots = Vec::new();
        for member in &template.bots {
            let p = &member.profile;
            let name = unique(&mut reserved, &p.name, 100);
            let id = self.create_bot(&name)?;
            tx.execute(
                "INSERT INTO bot_profiles(bot,title,description,soul) VALUES(?,?,?,?)",
                params![id, p.title, p.description, p.soul],
            )?;
            tx.execute(
                "INSERT INTO team_members VALUES(?,?,?,?)",
                params![team, id, member.key, member.color],
            )?;
            tx.execute(
                "INSERT INTO restored_bots(bot,folder,appearance) VALUES(?,lower(hex(randomblob(16))),?)",
                params![id, member.appearance.to_string()],
            )?;
            if let Some(department) = department {
                tx.execute(
                    "INSERT INTO department_bots(bot,team,chief) VALUES(?,?,?)",
                    params![
                        id,
                        department,
                        template.leader.as_ref() == Some(&member.key)
                    ],
                )?;
            }
            for (position, key) in member.playbooks.iter().enumerate() {
                tx.execute(
                    "INSERT INTO bot_playbooks(bot,position,book) VALUES(?,?,?)",
                    params![id, position, books[key]],
                )?;
            }
            for key in &member.skills {
                if let Some(skill) = template.skills.get(key) {
                    self.install_skill_template(id, skill)?;
                }
            }
            ids.insert(member.key.as_str(), id);
            bots.push(json!({"id":id.to_string(),"threadId":format!("bot-{id}"),"name":name,"title":p.title,"description":p.description,"color":member.color,"section":section,"messages":[]}));
        }
        if let Some(key) = &template.leader {
            tx.execute(
                "UPDATE imported_teams SET leader=? WHERE id=?",
                params![ids.get(key.as_str()), team],
            )?;
        }
        let mut groups = Vec::new();
        let mut room_ids = BTreeMap::new();
        for r in &template.rooms {
            let members: Vec<i64> = r.members.iter().map(|k| ids[k.as_str()]).collect();
            let ch = Channel {
                name: r.name.clone(),
                members: members.clone(),
                folder: String::new(),
                instructions: r.bulletin.clone(),
            };
            let id = insert_channel(&tx, &ch)?;
            room_ids.insert(r.key.as_str(), id);
            let lead = r.lead.as_ref().map(|k| ids[k.as_str()]);
            tx.execute(
                "UPDATE room_policies SET mode=?,lead=? WHERE channel=?",
                params![r.mode, lead, id],
            )?;
            tx.execute(
                "INSERT INTO team_channels VALUES(?,?,?)",
                params![team, id, r.key],
            )?;
            if let Some(department) = department {
                tx.execute(
                    "INSERT INTO department_rooms(channel,team) VALUES(?,?)",
                    params![id, department],
                )?;
            }
            groups.push(json!({"id":id.to_string(),"threadId":format!("channel-{id}"),"name":r.name,"memberIds":members.iter().map(i64::to_string).collect::<Vec<_>>(),"section":section,"messages":[]}));
        }
        let mut routines = Vec::new();
        let now = chrono::Utc::now().timestamp_millis();
        for p in &template.routines {
            routines.push(save_definition(
                &tx,
                None,
                RoutinePatch {
                    bot_id: Some(ids[p.owner.as_str()].to_string()),
                    name: Some(p.name.clone()),
                    prompt: Some(p.prompt.clone()),
                    enabled: Some(false),
                    target: p.room.as_ref().map(|_| "room-goal".into()),
                    group_id: p
                        .room
                        .as_ref()
                        .map(|key| Some(room_ids[key.as_str()].to_string())),
                    schedule: Some(p.schedule.clone()),
                    duration_minutes: Some(p.duration_minutes as f64),
                    ..Default::default()
                },
                now,
            )?);
        }
        for app in &template.apps {
            tx.execute(
                "INSERT INTO team_apps VALUES(?,?,?,?)",
                params![
                    team,
                    app["key"].as_str(),
                    app["label"].as_str(),
                    app["reason"].as_str()
                ],
            )?;
        }
        tx.commit()?;
        Ok(
            json!({"name":template.name,"section":section,"bots":bots,"groups":groups,"routines":routines,"appsToConnect":template.apps.len(),
            "connections":template.apps,"offeredSkills":template.offered_skills,"skipped":template.details()["skipped"],"teamId":department.map(|id|id.to_string())}),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{room::Policy, team_template::Template};
    #[test]
    fn original_markdown_and_json_preview_and_install()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("team.sqlite");
        let db = Workspace::open(&file)?;
        let existing = db.create_bot("Package Scout")?;
        db.send(existing, "Personal note")?;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/team");
        let t = Template::from_path(&root.join("legacy-botmrr.v1.md"))?;
        let json_t = Template::from_path(&root.join("legacy-team.v1.json"))?;
        assert_eq!(t.details(), json_t.details());
        let preview = db.preview_team(&t)?;
        assert_eq!(preview["bots"][0]["importName"], "Package Scout 2");
        assert_eq!(db.bots()?.len(), 1);
        let result = db.import_team(&t)?;
        let bot = result["bots"][0]["id"].as_str().unwrap().parse::<i64>()?;
        let editor = result["bots"][1]["id"].as_str().unwrap().parse::<i64>()?;
        let installed = db.bot_skills(bot)?;
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].name, "source-check");
        assert!(!installed[0].enabled);
        assert!(db.bot_skills(editor)?.is_empty());
        assert!(
            db.skill_text(bot, "source-check")?
                .ends_with("# Source check\n")
        );
        let room = result["groups"][0]["id"].as_str().unwrap().parse::<i64>()?;
        assert_eq!(result["routines"][0]["enabled"], false);
        assert!(result["routines"][0]["nextRunAt"].is_null());
        assert_eq!(db.room_policy(room)?, Policy::Member(bot));
        assert_eq!(db.channel(room)?.members.len(), 2);
        assert!(!db.channel(room)?.members.contains(&existing));
        assert_eq!(
            db.0.query_row("SELECT leader FROM imported_teams", [], |r| r
                .get::<_, i64>(0))?,
            bot
        );
        assert_eq!(result["appsToConnect"], 1);
        let team = result["teamId"].as_str().unwrap().parse::<i64>()?;
        let sections = db.team_sections()?;
        assert_eq!(
            sections.owners.get(&crate::history::Thread::Bot(existing)),
            None
        );
        assert_eq!(sections.owners[&crate::history::Thread::Bot(bot)], team);
        assert_eq!(
            sections.owners[&crate::history::Thread::Channel(room)],
            team
        );
        assert!(!sections.groups[&team].collapsed);
        db.collapse_team(team, true)?;
        let details = db.team_details(team)?;
        assert_eq!(details.leader.as_deref(), Some("Package Scout 2"));
        assert_eq!(details.apps[0].0, "Reddit");
        assert_ne!(existing, bot);
        assert_eq!(
            db.history(crate::history::Thread::Bot(existing), None)?
                .messages[0]
                .text,
            "Personal note"
        );
        assert!(
            db.history(crate::history::Thread::Bot(bot), None)?
                .messages
                .is_empty()
        );
        // Fail after members and channels were written, before the final transaction commit.
        db.0.execute_batch("CREATE TEMP TRIGGER reject_team_app BEFORE INSERT ON team_apps BEGIN SELECT RAISE(ABORT,'test rollback'); END;")?;
        assert!(db.import_team(&t).is_err());
        assert_eq!(db.bots()?.len(), 3);
        assert_eq!(db.channels()?.len(), 1);
        drop(db);
        let db = Workspace::open(&file)?;
        assert!(db.team_sections()?.groups[&team].collapsed);
        db.collapse_team(team, false)?;
        assert!(!db.team_sections()?.groups[&team].collapsed);
        assert_eq!(db.bot_profile(bot)?.title, "Researcher");
        assert_eq!(
            db.channel(room)?.instructions,
            "Separate direct evidence from inference."
        );
        assert_eq!(
            db.0.query_row("SELECT label FROM team_apps", [], |r| r.get::<_, String>(0))?,
            "Reddit"
        );
        Ok(())
    }
    #[test]
    fn public_appearance_survives_import_and_reopen()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let mut doc: Value =
            serde_json::from_str(include_str!("../tests/fixtures/team/legacy-team.v1.json"))?;
        doc["package"]["agents"][0]["appearance"] = json!({
            "color":"green", "mascotBody":"blob", "mascotExpression":"happy", "privateNote":"local only"
        });
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("template.sqlite");
        let added = Workspace::open(&path)?.import_team(&Template::from_document(&doc)?)?;
        let bot: i64 = added["bots"][0]["id"].as_str().unwrap().parse()?;
        let db = Workspace::open(&path)?;
        assert_eq!(db.mascots()?[&bot].body, "blob");
        let stored: String = db.0.query_row(
            "SELECT appearance FROM restored_bots WHERE bot=?",
            [bot],
            |r| r.get(0),
        )?;
        assert_eq!(
            serde_json::from_str::<Value>(&stored)?,
            json!({"color":"green","mascotBody":"blob","mascotExpression":"happy"})
        );
        Ok(())
    }
    #[test]
    fn skill_preview_and_import_failure_leave_existing_workspace_intact()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let mut doc: Value =
            serde_json::from_str(include_str!("../tests/fixtures/team/legacy-team.v1.json"))?;
        let template = Template::from_document(&doc)?;
        doc["package"]["skills"]["entries"][0]["instructions"] =
            json!("---\nname: wrong-name\ndescription: mismatch\n---\nBody");
        assert!(Template::from_document(&doc).is_err());
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("import.sqlite");
        let db = Workspace::open(&path)?;
        let original = db.create_bot("Existing")?;
        db.0.execute_batch(
            "CREATE TEMP TRIGGER fail_install BEFORE INSERT ON owned_skills
            BEGIN SELECT RAISE(ABORT,'simulated skill write failure'); END;",
        )?;
        assert!(db.import_team(&template).is_err());
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.bots()?, vec![(original, "Existing".into())]);
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM imported_teams", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        db.import_team(&template)?;
        assert_eq!(db.bots()?.len(), 3);
        Ok(())
    }
    #[test]
    fn unassigned_skills_are_listed_in_manifest_order()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let mut doc: Value =
            serde_json::from_str(include_str!("../tests/fixtures/team/legacy-team.v1.json"))?;
        let entries = doc["package"]["skills"]["entries"].as_array_mut().unwrap();
        for name in ["z-extra", "a-extra"] {
            entries.push(json!({"name": name, "description":"Extra", "instructions":format!("---\nname: {name}\ndescription: Extra\n---\nBody")}));
        }
        let template = Template::from_document(&doc)?;
        assert_eq!(template.details()["skills"].as_array().unwrap().len(), 3);
        let dir = tempfile::tempdir()?;
        let db = Workspace::open(&dir.path().join("offers.sqlite"))?;
        let result = db.import_team(&template)?;
        assert_eq!(result["offeredSkills"], json!(["z-extra", "a-extra"]));
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM owned_skills", [], |row| row
                .get::<_, i64>(0))?,
            1
        );
        Ok(())
    }
    #[test]
    fn validates_the_local_member_graph_before_installing()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/team");
        let mut doc: Value =
            serde_json::from_slice(&std::fs::read(root.join("legacy-team.v1.json"))?)?;
        doc["package"]["rooms"][0]["members"][0] = json!("existing-bot");
        assert!(Template::from_document(&doc).is_err());
        let d = tempfile::tempdir()?;
        std::fs::write(d.path().join("team.md"), "---\nbotmrr: 2\n---\n")?;
        std::fs::write(d.path().join("bot.md"), "ambiguous")?;
        assert!(Template::from_path(d.path()).is_err());
        Ok(())
    }
}
