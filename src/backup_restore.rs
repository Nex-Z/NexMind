use crate::{
    Workspace,
    backup_file::{Backup, Owner, Task},
    history::Thread,
    team_backup::BackupResult,
    team_import::{reserved, unique},
};
use rusqlite::{Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
type Ids = HashMap<String, i64>;

fn section(
    tx: &Transaction,
    names: &mut HashSet<String>,
    ids: &mut Ids,
    owner: &Owner,
) -> BackupResult<i64> {
    let raw = owner.section.as_deref().unwrap_or("").trim();
    if let Some(id) = ids.get(raw) {
        return Ok(*id);
    }
    let name = unique(
        names,
        if raw.is_empty() { "Imported bots" } else { raw },
        60,
    );
    let id = tx.query_row(
        "INSERT INTO departments(section) VALUES(?) RETURNING id",
        [name],
        |r| r.get(0),
    )?;
    ids.insert(raw.into(), id);
    Ok(id)
}

impl Workspace {
    pub fn restore_team_backup(&self, backup: &Backup) -> BackupResult<Value> {
        backup.validate()?;
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let mut sections = Ids::new();
        let mut section_names = reserved(&tx, "SELECT section FROM departments")?;
        let mut bot_names = reserved(&tx, "SELECT name FROM bots")?;
        let mut room_names = reserved(&tx, "SELECT name FROM channels")?;
        let mut ids = Ids::new();
        let mut bots = Vec::new();
        let mut groups = Vec::new();
        let mut routines = Vec::new();
        for b in &backup.bots {
            let dept = section(&tx, &mut section_names, &mut sections, &b.owner)?;
            let name = unique(&mut bot_names, &b.owner.name, 100);
            let id = self.create_bot(&name)?;
            ids.insert(b.owner.key.clone(), id);
            tx.execute(
                "INSERT INTO bot_profiles(bot,title,description,soul) VALUES(?,?,?,?)",
                params![id, b.title, b.description, b.soul.as_deref().unwrap_or("")],
            )?;
            tx.execute(
                "INSERT INTO department_bots VALUES(?,?,?)",
                params![id, dept, b.chief_of_staff],
            )?;
            let mut appearance = json!({"color":b.color});
            for (field, val) in [
                ("mascotBody", &b.mascot_body),
                ("mascotExpression", &b.mascot_expression),
                ("mascotFaceColor", &b.mascot_face_color),
                ("mascotBodyColor", &b.mascot_body_color),
                ("mascotMaterial", &b.mascot_material),
            ] {
                if let Some(v) = val {
                    appearance[field] = json!(v);
                }
            }
            tx.execute("INSERT INTO restored_bots(bot,folder,appearance) VALUES(?,lower(hex(randomblob(16))),?)",params![id,appearance.to_string()])?;
            if let Some(m) = &b.memory {
                let mut stage =
                    tx.prepare_cached("INSERT INTO restore_memory(bot,path,body) VALUES(?,?,?)")?;
                if !m.file.is_empty() {
                    stage.execute(params![
                        id,
                        crate::memory_files::INDEX,
                        crate::team_backup::portable_memory(&m.file)?
                    ])?;
                }
                for (sub, notes) in [("memory", &m.topics), ("memory/log", &m.logs)] {
                    for note in notes {
                        stage.execute(params![
                            id,
                            format!("{sub}/{}", note.name),
                            crate::team_backup::portable_memory(&note.text)?
                        ])?;
                    }
                }
            }
            for (pos, book) in b.playbooks.iter().enumerate() {
                tx.execute("INSERT INTO restored_playbooks(bot,position,key,name,summary,instructions,triggers) VALUES(?,?,?,?,?,?,?)",
                    params![id,pos,book.key,book.name,book.summary,book.instructions,serde_json::to_string(&book.triggers)?])?;
            }
        }
        for b in &backup.bots {
            let id = ids[&b.owner.key];
            restore_tasks(&tx, &ids, Thread::Bot(id), &b.owner)?;
            let mut bot = self.task_settings(id)?;
            bot["title"] = json!(b.title);
            bot["description"] = json!(b.description);
            bot["color"] = json!(b.color);
            if b.hidden {
                bot["hidden"] = json!(true);
            }
            bots.push(bot);
        }
        let mut group_ids = HashMap::new();
        for g in &backup.groups {
            let dept = section(&tx, &mut section_names, &mut sections, &g.owner)?;
            let name = unique(&mut room_names, &g.owner.name, 200);
            let members = g.member_ids.iter().map(|id| ids[id]).collect::<Vec<_>>();
            let id = crate::channel::insert_channel(
                &tx,
                &crate::channel::Channel {
                    name,
                    instructions: g.bulletin.clone(),
                    folder: String::new(),
                    members: members.clone(),
                },
            )?;
            tx.execute(
                "INSERT INTO department_rooms VALUES(?,?)",
                params![id, dept],
            )?;
            let r = &g.default_responder;
            let (kind, lead) = match r.kind.as_str() {
                "member" => ("member", r.bot_id.as_ref().map(|k| ids[k])),
                "auto" => ("auto", r.fallback_bot_id.as_ref().map(|k| ids[k])),
                "everyone" => ("everyone", None),
                "mentions" => ("mentions", None),
                _ if !members.is_empty() => ("member", members.first().copied()),
                _ => ("mentions", None),
            };
            tx.execute(
                "UPDATE room_policies SET mode=?,lead=? WHERE channel=?",
                params![kind, lead, id],
            )?;
            restore_tasks(&tx, &ids, Thread::Channel(id), &g.owner)?;
            group_ids.insert(&g.owner.key, id);
            groups.push(self.room_settings(id)?);
        }
        for r in &backup.routines {
            let def = crate::routines::save_definition(
                &tx,
                None,
                crate::routines::RoutinePatch {
                    name: Some(r.name.clone()),
                    prompt: Some(r.prompt.clone()),
                    bot_id: Some(ids[&r.bot_id].to_string()),
                    schedule: Some(r.schedule.clone()),
                    enabled: Some(false),
                    target: Some(r.target.clone()),
                    group_id: r
                        .group_id
                        .as_ref()
                        .filter(|_| r.target == "room-goal")
                        .map(|key| Some(group_ids[key].to_string())),
                    run_on: Some(r.run_on.clone()),
                    duration_minutes: Some(r.duration_minutes),
                    results_thread_id: None,
                },
                chrono::Utc::now().timestamp_millis(),
            )?;
            tx.execute(
                "UPDATE restored_routines SET duration=?2,timeout=?3 WHERE id=?1",
                params![def["id"].as_str(), r.duration_minutes, r.timeout_minutes],
            )?;
            routines.push(def);
        }
        for b in &backup.bots {
            if b.hidden {
                tx.execute(
                    "INSERT INTO archived_bots(bot) VALUES(?)",
                    [ids[&b.owner.key]],
                )?;
            }
        }
        tx.commit()?;
        let mut warnings = Vec::new();
        for &id in ids.values() {
            if let Err(e) = self.flush_restored_memory(id) {
                warnings.push(format!(
                    "成员 {id} 已恢复；记忆已保存在数据库，打开时将重试：{e}"
                ));
            }
        }
        Ok(
            json!({"name":backup.name,"bots":bots,"groups":groups,"routines":routines,"warnings":warnings}),
        )
    }
}

fn restore_tasks(tx: &Transaction, ids: &Ids, owner: Thread, source: &Owner) -> BackupResult<()> {
    let mut selected = None;
    for (index, task) in source.tasks.iter().enumerate() {
        let thread = match (owner, index) {
            (t, 0) => t,
            (Thread::Bot(id), _) => Thread::Bot(crate::tasks::insert_task(tx, id, &task.title)?),
            (Thread::Channel(id), _) => Thread::Channel(crate::room_threads::insert_room_thread(
                tx,
                id,
                &task.title,
            )?),
        };
        restore_lines(tx, ids, thread, task)?;
        let newest = task
            .messages
            .iter()
            .map(|m| m.at)
            .max()
            .unwrap_or(0)
            .max(task.created_at);
        let (dm, room) = match thread {
            Thread::Bot(id) => {
                tx.execute(
                    "UPDATE direct_threads SET title=? WHERE id=?",
                    params![task.title, id],
                )?;
                tx.execute(
                    "UPDATE task_times SET created=?,updated=? WHERE thread=?",
                    params![task.created_at, newest, id],
                )?;
                if task.pinned {
                    tx.execute("INSERT INTO task_flags(thread,pinned) VALUES(?,1)", [id])?;
                }
                if let Some(c) = &task.closed_by
                    && let Some(actor) = ids.get(&c.bot_id)
                {
                    tx.execute(
                        "INSERT INTO thread_closures(thread,actor,name,at) VALUES(?,?,?,?)",
                        params![id, actor, c.name, c.at],
                    )?;
                }
                (Some(id), None)
            }
            Thread::Channel(id) => {
                tx.execute(
                    "UPDATE room_threads SET title=?,created=?,updated=?,pinned=? WHERE id=?",
                    params![task.title, task.created_at, newest, task.pinned, id],
                )?;
                if let Some(limit) = task.turn_timeout_minutes {
                    tx.execute(
                        "INSERT INTO room_task_limits VALUES(?,?)",
                        params![id, limit],
                    )?;
                }
                (None, Some(id))
            }
        };
        let mut meta = json!({});
        if let Some(opener) = &task.opened_by
            && let Some(bot) = ids.get(&opener.bot_id)
        {
            let mut who = json!({"botId":bot.to_string(),"name":opener.name,"at":opener.at});
            if let Some(kind) = &opener.kind {
                who["kind"] = json!(kind);
            }
            meta["openedBy"] = who;
        }
        if task.title_from_first_message {
            meta["titleFromFirstMessage"] = json!(true);
        }
        if let Some(limit) = task.turn_timeout_minutes
            && dm.is_some()
        {
            meta["turnTimeoutMinutes"] = json!(limit);
        }
        if meta != json!({}) {
            tx.execute(
                "INSERT INTO restored_tasks VALUES(?,?,?)",
                params![dm, room, meta.to_string()],
            )?;
        }
        if task.key == source.active_task {
            selected = Some(thread);
        }
    }
    match (owner, selected) {
        (Thread::Bot(bot), Some(Thread::Bot(id))) => crate::tasks::remember(tx, bot, id)?,
        (Thread::Channel(room), Some(Thread::Channel(id))) => {
            crate::room_threads::select(tx, room, id)?
        }
        _ => return Err("选中的会话不存在".into()),
    }
    Ok(())
}

fn restore_lines(tx: &Transaction, ids: &Ids, thread: Thread, task: &Task) -> BackupResult<()> {
    let mut messages = HashMap::new();
    let mut replies = Vec::new();
    for m in &task.messages {
        let mut metadata = json!({});
        let speaker = m
            .from
            .as_ref()
            .and_then(|s| ids.get(&s.bot_id).map(|id| (*id, s)));
        let mut body = std::borrow::Cow::Borrowed(m.text.as_str());
        if let Some((id, s)) = speaker {
            metadata["from"] = json!({"botId":id.to_string(),"name":s.name,"color":s.color});
        } else if let Some(s) = &m.from {
            body = std::borrow::Cow::Owned(format!("{}:\n{}", s.name, m.text));
        }
        if let Some(code) = &m.text_code
            && (speaker.is_some() || m.from.is_none())
        {
            metadata["textCode"] = json!(code);
            if let Some(params) = &m.text_params {
                metadata["textParams"] =
                    json!({"before":params["before"],"content":params["content"]});
            }
        }
        if let Some(post) = &m.peer_post {
            let mut peer = json!({});
            if let Some(flag) = post["unattended"].as_bool() {
                peer["unattended"] = json!(flag);
            }
            metadata["peerPost"] = peer;
        }
        crate::replies::insert_text(tx, thread, &body, None)?;
        let message = tx.last_insert_rowid();
        let assistant = m.role == "bot";
        let (dm, room) = match thread {
            Thread::Bot(_) => {
                let parent = m.parent_id.as_deref().map(|key| messages[key]);
                tx.execute(
                    "UPDATE dm_edges SET parent=? WHERE message=?",
                    params![parent, message],
                )?;
                if assistant {
                    tx.execute("INSERT INTO assistant_messages VALUES(?)", [message])?;
                }
                (Some(message), None)
            }
            Thread::Channel(_) => {
                if let Some((actor, s)) = speaker
                    && assistant
                {
                    tx.execute(
                        "INSERT INTO channel_speakers VALUES(?,?,?)",
                        params![message, actor, s.name],
                    )?;
                }
                (None, Some(message))
            }
        };
        if let Some(message) = room
            && m.via.as_deref() == Some("api")
        {
            tx.execute("INSERT INTO room_api_messages VALUES(?)", [message])?;
        }
        if metadata != json!({})
            || m.server_card
            || (room.is_some() && assistant && speaker.is_none())
        {
            tx.execute(
                "INSERT INTO restored_messages VALUES(?,?,?,?,?)",
                params![
                    dm,
                    room,
                    assistant,
                    m.server_card && assistant,
                    metadata.to_string()
                ],
            )?;
        }
        tx.execute(
            if dm.is_some() {
                "UPDATE message_order SET at_ms=? WHERE dm=?"
            } else {
                "UPDATE message_order SET at_ms=? WHERE room=?"
            },
            params![m.at, message],
        )?;
        messages.insert(m.id.as_str(), message);
        if let Some(target) = &m.reply_to_id {
            replies.push((message, target.as_str()));
        }
    }
    let sql = match thread {
        Thread::Bot(_) => "UPDATE messages SET reply_to=? WHERE id=?",
        Thread::Channel(_) => "UPDATE channel_messages SET reply_to=? WHERE id=?",
    };
    let mut update = tx.prepare_cached(sql)?;
    for (message, target) in replies {
        update.execute(params![messages[target], message])?;
    }
    if let Thread::Bot(id) = thread {
        crate::branches::select_path(tx, id, task.active_leaf_id.as_deref().map(|k| messages[k]))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::Channel;

    #[test]
    fn explicit_look_survives_template_install_and_backup_restore() -> BackupResult<()> {
        use crate::{bot::ProfilePatch, team_template::Template};
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("source.db");
        let db = Workspace::open(&source)?;
        let (id, _) = db.create_bot_with_profile(
            &ProfilePatch {
                name: Some("Star".into()),
                mascot_body: Some("star".into()),
                color: Some("purple".into()),
                ..Default::default()
            },
            None,
        )?;
        let package = db.bot_profile_package(id)?;
        let look = &package["package"]["agents"][0]["appearance"];
        assert_eq!(look["mascotBody"], "star");
        assert_eq!(look["color"], "purple");
        let installed = dir.path().join("installed.db");
        Workspace::open(&installed)?.import_team(&Template::from_document(&package)?)?;
        let installed_db = Workspace::open(&installed)?;
        let installed_id = installed_db.bots()?[0].0;
        assert_eq!(installed_db.mascot_body(installed_id)?, "star");
        assert_eq!(installed_db.bot_color(installed_id)?, "purple");
        let backup = serde_json::from_slice(&Workspace::backup_at(&source, "Studio")?)?;
        let restored = dir.path().join("restored.db");
        Workspace::open(&restored)?.restore_team_backup(&Backup::parse(backup)?)?;
        let restored_db = Workspace::open(&restored)?;
        let restored_id = restored_db.bots()?[0].0;
        assert_eq!(restored_db.mascot_body(restored_id)?, "star");
        assert_eq!(restored_db.bot_color(restored_id)?, "purple");
        Ok(())
    }

    #[test]
    fn v1_backup_exports_interval_cadence_without_changing_source() -> BackupResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source.sqlite");
        let db = Workspace::open(&path)?;
        let owner = db.create_bot("Planner")?;
        let schedule = json!({"type":"interval","everyMinutes":60,"anchorAt":60000,
            "weekdays":[1,4],"window":{"start":"09:00","end":"17:00"},"endsAt":1893456000000_i64});
        db.save_routine(None, serde_json::from_value(json!({
            "botId":owner.to_string(),"name":"Review","prompt":"Review notes","enabled":false,"schedule":schedule
        }))?,1000)?;
        let file: Value = serde_json::from_slice(&Workspace::backup_at(&path, "Team")?)?;
        let cadence = json!({"type":"interval","everyMinutes":60,"anchorAt":60000});
        assert_eq!(file["routines"][0]["schedule"], cadence);
        let restored = Workspace::open(&dir.path().join("restored.sqlite"))?
            .restore_team_backup(&Backup::parse(file)?)?;
        assert_eq!(restored["routines"][0]["enabled"], false);
        assert_eq!(restored["routines"][0]["schedule"], cadence);
        assert_eq!(db.routines()?["routines"][0]["schedule"], schedule);
        Ok(())
    }

    #[test]
    fn restore_collision_branches_room_replies_and_recover_memory() -> BackupResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.sqlite3");
        let mut db = Workspace::open(&path)?;
        let owner = db.create_bot("Mira")?;
        let peer = db.create_bot("Jules")?;
        let room = db.create_channel(&Channel {
            name: "Desk".into(),
            instructions: "Welcome".into(),
            folder: "".into(),
            members: vec![owner, peer],
        })?;
        let task = db.create_task(owner, "Decision", true)?;
        db.send_text(Thread::Bot(task), "original", None)?;
        let first = db.latest_message(Thread::Bot(task))?.unwrap();
        db.save_anchored_reply(task, Some(first), "first way")?;
        let fork = db.edit_bot_text(task, first, "revised")?;
        db.save_anchored_reply(task, Some(fork), "next way")?;
        db.0.execute("INSERT INTO peer_thread_openers(target,sender,name,origin,standing,at) VALUES(?,?,'Jules',?,1,42)",
            params![task, peer, peer])?;
        let side = db.create_room_thread(room, "Review", true)?;
        db.send_channel(side, "Hello")?;
        db.save_room_reply(side, peer, "Reviewed")?;
        db.write_memory(peer, "memory/topic.md", Some("green"), None, "api")?;
        db.archive_bot(peer).map_err(|e| e.to_string())?;
        let original: Value = serde_json::from_slice(&Workspace::backup_at(&path, "team")?)?;
        assert_eq!(
            original["bots"][0]["tasks"][1]["openedBy"],
            json!({"botId":peer.to_string(),"name":"Jules","kind":"work","at":42})
        );
        let mut file = original.clone();
        file["bots"][0]["tasks"][1]["activeLeafId"] =
            file["bots"][0]["tasks"][1]["messages"][1]["id"].clone();
        file["bots"][0]["tasks"][1]["messages"][0]["replyToId"] =
            file["bots"][0]["tasks"][1]["messages"][3]["id"].clone();
        file["bots"][0]["tasks"][1]["messages"][3]["from"] =
            original["groups"][0]["tasks"][1]["messages"][1]["from"].clone();
        file["bots"][0]["playbooks"] = json!([{"key":"tip","name":"Review","summary":"quality","instructions":"Check counts","triggers":["review"]}]);
        file["bots"][0]["section"] = json!("Signal Desk");
        file["bots"][0]["chiefOfStaff"] = json!(true);
        file["routines"] = json!([{"name":"Report","prompt":"Daily report","botId":owner.to_string(),"runOn":"maus","target":"bot","schedule":{"type":"interval","everyMinutes":10,"anchorAt":60000},"durationMinutes":8,"timeoutMinutes":15}]);
        let mut solo = file["routines"][0].clone();
        solo["target"] = json!("room-goal");
        solo["name"] = json!("Solo goal");
        let mut shared = solo.clone();
        shared["name"] = json!("Room goal");
        shared["groupId"] = file["groups"][0]["key"].clone();
        file["routines"]
            .as_array_mut()
            .unwrap()
            .extend([solo, shared]);
        let mut orphan = file.clone();
        orphan["routines"][2]["groupId"] = json!("absent");
        assert!(Backup::parse(orphan).is_err());
        file["routines"][0]["schedule"]["weekdays"] = json!([1, 4]);
        file["routines"][0]["schedule"]["window"] = json!({"start":"09:00","end":"17:00"});
        file["routines"][0]["schedule"]["endsAt"] = json!(1893456000000_i64);
        let mut cron = file.clone();
        cron["routines"][0]["schedule"] =
            json!({"type":"cron","expression":"0 9 * * 1","timeZone":"UTC"});
        assert!(Backup::parse(cron).is_err());
        let parsed = Backup::parse(file.clone())?;
        db.0.execute_batch("CREATE TEMP TRIGGER fail_restore BEFORE INSERT ON channel_messages BEGIN SELECT RAISE(ABORT,'fail midway'); END;")?;
        assert!(db.restore_team_backup(&parsed).is_err());
        let snap = || -> BackupResult<Value> {
            Ok(serde_json::from_slice(&Workspace::backup_at(
                &path, "team",
            )?)?)
        };
        for k in ["bots", "groups", "routines"] {
            assert_eq!(snap()?[k], original[k]);
        }
        assert_eq!(
            db.0.query_row("SELECT COUNT(*) FROM restore_memory", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        db.0.execute_batch("DROP TRIGGER fail_restore;
            CREATE TEMP TRIGGER fail_goal BEFORE INSERT ON routine_goal_rooms BEGIN SELECT RAISE(ABORT,'fail on final goal'); END;")?;
        assert!(db.restore_team_backup(&parsed).is_err());
        for field in ["bots", "groups", "routines"] {
            assert_eq!(snap()?[field], original[field]);
        }
        db.0.execute_batch("DROP TRIGGER fail_goal")?;
        let mut invalid = file.clone();
        invalid["bots"][0]["tasks"][1]["messages"][0]["parentId"] =
            invalid["bots"][0]["tasks"][1]["messages"][0]["id"].clone();
        assert!(Backup::parse(invalid).is_err());
        let mut bad = file;
        bad["groups"][0]["memberIds"] = json!(["missing"]);
        assert!(Backup::parse(bad).is_err());
        for index in 1..=2 {
            let added = db.restore_team_backup(&parsed)?;
            assert_eq!(added["warnings"], json!([]));
            assert_eq!(added["routines"][0]["enabled"], false);
            assert_eq!(
                added["routines"][0]["schedule"],
                json!({"type":"interval","everyMinutes":10,"anchorAt":60000})
            );
            let key = added["bots"][0]["id"].as_str().unwrap();
            let other = added["bots"][1]["id"].as_str().unwrap();
            assert_ne!(key, owner.to_string());
            let after = snap()?;
            let bot = &after["bots"][2 * index];
            let room = &after["groups"][index];
            assert_eq!(bot["key"], key);
            assert_eq!(bot["chiefOfStaff"], true);
            assert_ne!(bot["name"], "Mira");
            assert_eq!(bot["playbooks"][0]["instructions"], "Check counts");
            if index == 2 {
                assert_ne!(bot["section"], after["bots"][2]["section"]);
            }
            let t = &bot["tasks"][1];
            let rows = &t["messages"];
            assert_eq!(t["key"], bot["activeTask"]);
            assert_ne!(t["key"], Thread::Bot(task).wire_id());
            assert_eq!(rows[1]["id"], t["activeLeafId"]);
            assert_eq!(rows[1]["parentId"], rows[0]["id"]);
            assert_eq!(rows[0]["replyToId"], rows[3]["id"]);
            assert_eq!(rows[3]["parentId"], rows[2]["id"]);
            assert_eq!(room["memberIds"], json!([key, other]));
            assert_eq!(room["tasks"][1]["key"], room["activeTask"]);
            assert_eq!(room["tasks"][1]["messages"][1]["from"]["botId"], other);
            let restored = added["routines"].as_array().unwrap();
            for plan in restored {
                assert_eq!(plan["enabled"], false);
                assert_eq!(plan["botId"], key);
                let exported = after["routines"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|r| r["botId"] == key && r["name"] == plan["name"])
                    .unwrap();
                assert_eq!(exported["timeoutMinutes"], 15);
                assert_eq!(exported["target"], plan["target"]);
                assert_eq!(exported.get("groupId"), plan.get("groupId"));
            }
            assert_eq!(restored[1]["target"], "room-goal");
            assert!(restored[1].get("groupId").is_none());
            assert_eq!(restored[2]["target"], "room-goal");
            assert_eq!(restored[2]["groupId"], room["key"]);
            let hidden = &after["bots"][2 * index + 1];
            assert_eq!(hidden["hidden"], true);
            assert_eq!(hidden["memory"]["topics"][0]["text"], "green");
            let id = key.parse::<i64>()?;
            db.0.execute(
                "INSERT INTO restore_memory VALUES(?,'MEMORY.md','pending after restart')",
                [id],
            )?;
            assert_eq!(
                snap()?["bots"][2 * index]["memory"]["file"],
                "pending after restart"
            );
            let reopened = Workspace::open(&path)?;
            let settings = reopened.task_settings(id)?;
            let imported = settings["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|task| task["threadId"] == t["key"])
                .unwrap();
            assert_eq!(
                imported["openedBy"],
                json!({"botId":other,"name":"Jules","kind":"work","at":42})
            );
            let thread = Thread::from_wire(t["key"].as_str().unwrap()).unwrap();
            let history = reopened.history(thread, None)?;
            let reply = &history.messages[0];
            assert_eq!(
                reply.quote.as_ref().unwrap().author.as_deref(),
                Some("Jules")
            );
            assert!(reply.model_text(true).contains("earlier message by Jules"));
            assert_eq!(rows[3]["from"]["botId"], other);
            reopened.flush_restored_memory(id)?;
            assert_eq!(
                snap()?["bots"][2 * index]["memory"]["file"],
                "pending after restart"
            );
        }
        Ok(())
    }

    #[test]
    fn large_memory_round_trip_respects_distinct_archive_editor_and_prompt_budgets()
    -> BackupResult<()> {
        use crate::memory_files::{BACKUP_TEXT_LIMIT, Error, INDEX};
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.sqlite3");
        let db = Workspace::open(&path)?;
        db.create_bot("Source")?;
        let mut archive: Value = serde_json::from_slice(&Workspace::backup_at(&path, "Private")?)?;
        let index = format!(
            "Orchid belongs to the bot.\n{}\nEND OF PRIVATE INDEX",
            "界".repeat(100_000)
        );
        let topic = "🪴".repeat(BACKUP_TEXT_LIMIT / 2);
        let log = format!("sk-syntheticsecret12345\n{}", "L".repeat(270_000));
        archive["bots"][0]["memory"] = json!({"file":index,"topics":[{"name":"plants.md","text":topic}],"logs":[{"name":"2026-11-27.md","text":log}]});
        let parsed = Backup::parse(archive.clone())?;
        let added = db.restore_team_backup(&parsed)?;
        assert_eq!(added["warnings"], json!([]));
        let id = added["bots"][0]["id"].as_str().unwrap().parse()?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(
            db.memory_file(id, "memory/plants.md")?["text"].as_str(),
            Some(topic.as_str())
        );
        let overview = db.memory_overview(id)?;
        assert_eq!(overview["text"].as_str(), Some(index.as_str()));
        assert_eq!(overview["truncated"], true);
        let prompt = db.shared_notes_prompt(id)?.unwrap();
        assert!(prompt.contains("Orchid") && !prompt.contains("END OF PRIVATE INDEX"));
        assert!(matches!(
            db.write_memory(id, INDEX, Some(&index), None, "editor"),
            Err(Error::TooLarge)
        ));
        let again: Value = serde_json::from_slice(&Workspace::backup_at(&path, "Restored")?)?;
        let memory = &again["bots"]
            .as_array()
            .unwrap()
            .iter()
            .find(|bot| bot["key"] == id.to_string())
            .unwrap()["memory"];
        assert_eq!(memory["topics"][0]["text"].as_str(), Some(topic.as_str()));
        assert_eq!(memory["file"].as_str(), Some(index.as_str()));
        let cleaned = crate::thread_notes::redact(&log);
        assert_ne!(cleaned, log);
        assert_eq!(memory["logs"][0]["text"].as_str(), Some(cleaned.as_str()));
        assert_eq!(
            db.memory_file(id, "memory/log/2026-11-27.md")?["text"].as_str(),
            Some(cleaned.as_str())
        );
        for pointer in [
            "/bots/0/memory/file",
            "/bots/0/memory/topics/0/text",
            "/bots/0/memory/logs/0/text",
        ] {
            let original = archive.pointer(pointer).unwrap().clone();
            *archive.pointer_mut(pointer).unwrap() = json!(topic);
            Backup::parse(archive.clone())?;
            *archive.pointer_mut(pointer).unwrap() = json!(format!("{topic}x"));
            assert!(Backup::parse(archive.clone()).is_err(), "{pointer}");
            *archive.pointer_mut(pointer).unwrap() = original;
        }
        assert_eq!(db.bots()?.len(), 2);
        Ok(())
    }
}
