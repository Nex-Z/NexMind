use super::Workspace;
use rusqlite::{Result, params};

pub const ROOM_GOAL_LEAD_CONFLICT: &str =
    "pause or reassign this room's team-goal routine before removing its lead";

#[derive(Debug, PartialEq)]
pub struct Channel {
    pub name: String,
    pub instructions: String,
    pub folder: String,
    pub members: Vec<i64>,
}

pub(crate) fn insert_channel(tx: &rusqlite::Transaction, channel: &Channel) -> Result<i64> {
    tx.execute(
        "INSERT INTO channels(name,instructions,folder) VALUES (?,?,?)",
        params![channel.name, channel.instructions, channel.folder],
    )?;
    let id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO room_policies(channel,mode) VALUES(?,'auto')",
        [id],
    )?;
    for member in &channel.members {
        tx.execute(
            "INSERT INTO channel_members(channel,bot) VALUES (?,?)",
            params![id, member],
        )?;
    }
    Ok(id)
}
fn replace_members(
    tx: &rusqlite::Transaction,
    id: i64,
    members: &[i64],
    policy: crate::room::Policy,
) -> Result<()> {
    use crate::room::Policy;
    let mut leads = tx.prepare_cached(
        "SELECT r.bot FROM routine_goal_rooms g JOIN routines r ON r.id=g.routine
         WHERE g.room=?1 AND r.enabled AND r.id NOT IN(SELECT id FROM removed_routines)
         UNION SELECT r.bot FROM routine_goal_runs g JOIN routine_runs r ON r.id=g.run
         WHERE g.room=?1 AND r.status IN ('queued','running','waiting')",
    )?;
    for lead in leads.query_map([id], |row| row.get::<_, i64>(0))? {
        if !members.contains(&lead?) {
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                Some(ROOM_GOAL_LEAD_CONFLICT.into()),
            ));
        }
    }
    tx.execute("DELETE FROM channel_members WHERE channel=?", [id])?;
    for member in members {
        tx.execute(
            "INSERT INTO channel_members(channel,bot) VALUES (?,?)",
            params![id, member],
        )?;
    }
    crate::holds::prune_members(tx, id)?;
    let (mode, lead) = match policy.normalize(members) {
        Policy::First => ("member", members.first().copied()),
        Policy::Member(id) => ("member", Some(id)),
        Policy::Auto(id) => ("auto", id),
        Policy::Everyone => ("everyone", None),
        Policy::Mentions => ("mentions", None),
    };
    let mode = if mode == "member" && lead.is_none() {
        "mentions"
    } else {
        mode
    };
    tx.execute("INSERT INTO room_policies(channel,mode,lead) VALUES(?,?,?) ON CONFLICT(channel) DO UPDATE SET mode=excluded.mode,lead=excluded.lead",params![id,mode,lead])?;
    Ok(())
}

impl Workspace {
    pub fn create_configured_channel(
        &self,
        channel: &Channel,
        section: Option<&str>,
        policy: crate::room::Policy,
    ) -> Result<serde_json::Value> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        for member in &channel.members {
            tx.query_row(
                "SELECT 1 FROM visible_bots WHERE id=?",
                [member],
                |_| Ok(()),
            )?;
        }
        let id = insert_channel(&tx, channel)?;
        replace_members(&tx, id, &channel.members, policy)?;
        if let Some(section) = section {
            tx.execute(
                "INSERT INTO departments(section) VALUES(?) ON CONFLICT(section) DO NOTHING",
                [section],
            )?;
            tx.execute("INSERT INTO department_rooms(channel,team) SELECT ?,id FROM departments WHERE section=?",params![id,section])?;
        }
        let result = self.mcp_channel(id, &Default::default())?;
        tx.commit()?;
        Ok(result)
    }
    pub fn patch_configured_channel(
        &self,
        id: i64,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        use crate::room::Policy;
        let invalid = || rusqlite::Error::InvalidParameterName("invalid channel setting".into());
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let current = self.channel_record(id)?;
        let live = self.live_runs()?;
        if ["member_ids", "default_responder", "bulletin"]
            .iter()
            .any(|key| args.get(*key).is_some())
        {
            for thread in live.keys() {
                if let crate::history::Thread::Channel(task) = *thread
                    && self.room_owner(task)? == id
                {
                    return Err(rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                        None,
                    ));
                }
            }
        }
        if let Some(v) = args.get("name") {
            let name = v.as_str().ok_or_else(invalid)?.trim();
            if name.is_empty()
                || name.encode_utf16().count() > 100
                || name
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
            {
                return Err(invalid());
            }
            tx.execute("UPDATE channels SET name=? WHERE id=?", params![name, id])?;
        }
        if let Some(v) = args.get("bulletin") {
            let text = v.as_str().ok_or_else(invalid)?;
            if text.encode_utf16().count() > 12000 {
                return Err(invalid());
            }
            tx.execute(
                "UPDATE channels SET instructions=? WHERE id=?",
                params![text, id],
            )?;
        }
        if let Some(v) = args.get("section") {
            tx.execute("DELETE FROM department_rooms WHERE channel=?", [id])?;
            if !v.is_null() {
                let section = v.as_str().ok_or_else(invalid)?.trim();
                if section.is_empty() || section.encode_utf16().count() > 60 {
                    return Err(invalid());
                }
                tx.execute(
                    "INSERT INTO departments(section) VALUES(?) ON CONFLICT(section) DO NOTHING",
                    [section],
                )?;
                tx.execute("INSERT INTO department_rooms(channel,team) SELECT ?,id FROM departments WHERE section=?",params![id,section])?;
            }
        }
        if args.get("member_ids").is_some() || args.get("default_responder").is_some() {
            let mut members = current.members;
            if let Some(ids) = args.get("member_ids") {
                members.clear();
                for item in ids.as_array().ok_or_else(invalid)? {
                    let member = item
                        .as_str()
                        .and_then(|s| s.trim().parse::<i64>().ok())
                        .ok_or_else(invalid)?;
                    if members.contains(&member) {
                        return Err(invalid());
                    }
                    tx.query_row(
                        "SELECT 1 FROM visible_bots WHERE id=?",
                        [member],
                        |_| Ok(()),
                    )?;
                    members.push(member);
                }
                if members.is_empty() {
                    return Err(invalid());
                }
            }
            let policy = match args.get("default_responder") {
                None => self.room_policy(id)?,
                Some(v) => match v["kind"].as_str() {
                    Some("everyone") => Policy::Everyone,
                    Some("mentions") => Policy::Mentions,
                    Some("member") => Policy::Member(
                        v["bot_id"]
                            .as_str()
                            .and_then(|s| s.trim().parse().ok())
                            .filter(|m| members.contains(m))
                            .ok_or_else(invalid)?,
                    ),
                    _ => return Err(invalid()),
                },
            };
            replace_members(&tx, id, &members, policy)?;
        }
        let result = self.mcp_channel(id, &live)?;
        tx.commit()?;
        Ok(result)
    }
    pub fn channels(&self) -> Result<Vec<(i64, String)>> {
        self.0
            .prepare("SELECT id,name FROM channels ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    }

    pub fn create_channel(&mut self, channel: &Channel) -> Result<i64> {
        let tx = self.0.transaction()?;
        let id = insert_channel(&tx, channel)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn save_room_members(&self, room: i64, opened: &[i64], picked: &[i64]) -> Result<()> {
        if picked.is_empty() {
            return Err(rusqlite::Error::InvalidParameterName(
                "请至少保留一位成员".into(),
            ));
        }
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if self.channel_record(room)?.members != opened {
            return Err(rusqlite::Error::InvalidParameterName(
                "成员已发生变化，请重新打开成员列表".into(),
            ));
        }
        if picked != opened {
            let mut visible =
                tx.prepare_cached("SELECT EXISTS(SELECT 1 FROM visible_bots WHERE id=?)")?;
            for id in picked.iter().filter(|id| !opened.contains(id)) {
                if !visible.query_row([id], |r| r.get::<_, bool>(0))? {
                    return Err(rusqlite::Error::InvalidParameterName(
                        "候选机器人已变化，请重新打开成员列表".into(),
                    ));
                }
            }
            replace_members(&tx, room, picked, self.room_policy(room)?)?;
        }
        tx.commit()
    }

    pub fn update_context(
        &mut self,
        id: i64,
        instructions: &str,
        folder: &str,
        members: &[i64],
    ) -> Result<()> {
        let policy = self.room_policy(id)?;
        self.update_channel(id, instructions, folder, members, policy)
    }

    pub fn update_channel(
        &mut self,
        id: i64,
        instructions: &str,
        folder: &str,
        members: &[i64],
        policy: crate::room::Policy,
    ) -> Result<()> {
        let id = self.room_owner(id)?;
        let tx = self.0.transaction()?;
        if tx.execute(
            "UPDATE channels SET instructions=?,folder=? WHERE id=?",
            params![instructions, folder, id],
        )? == 0
        {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        replace_members(&tx, id, members, policy)?;
        tx.commit()
    }

    pub fn channel(&self, id: i64) -> Result<Channel> {
        self.channel_record(self.room_owner(id)?)
    }
    pub(crate) fn channel_record(&self, id: i64) -> Result<Channel> {
        let mut channel = self.0.query_row(
            "SELECT name,instructions,folder FROM channels WHERE id=?",
            [id],
            |row| {
                Ok(Channel {
                    name: row.get(0)?,
                    instructions: row.get(1)?,
                    folder: row.get(2)?,
                    members: Vec::new(),
                })
            },
        )?;
        channel.members = self
            .0
            .prepare("SELECT bot FROM channel_members WHERE channel=? ORDER BY rowid")?
            .query_map([id], |r| r.get(0))?
            .collect::<Result<_>>()?;
        Ok(channel)
    }

    pub fn send_channel(&self, id: i64, body: &str) -> Result<()> {
        self.send_text(crate::history::Thread::Channel(id), body, None)
    }

    pub fn recent_channel(&self, id: i64) -> Result<Vec<String>> {
        self.0.prepare("SELECT body FROM (SELECT id,body FROM room_messages WHERE channel=? ORDER BY id DESC LIMIT 100) ORDER BY id")?
            .query_map([id],|r|r.get(0))?.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn room_goal_lead_survives_member_picker_and_channel_settings_edits() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Workspace::open(dir.path().join("goals.db").as_path())?;
        let lead = db.create_bot("Lead")?;
        let other = db.create_bot("Peer")?;
        let room = db.create_channel(&Channel {
            name: "Team".into(),
            instructions: "original".into(),
            folder: String::new(),
            members: vec![lead, other],
        })?;
        db.0.execute(
            "INSERT INTO routines(bot,name,prompt,enabled,anchor,created,updated)
                      VALUES(?,'Goal','Review',1,0,0,0)",
            [lead],
        )?;
        let routine = db.0.last_insert_rowid();
        db.0.execute(
            "INSERT INTO routine_goal_rooms VALUES(?,?)",
            params![routine, room],
        )?;
        assert!(
            db.save_room_members(room, &[lead, other], &[other])
                .is_err()
        );
        assert!(db.update_context(room, "changed", "", &[other]).is_err());
        assert_eq!(db.channel(room)?.instructions, "original");
        db.0.execute("UPDATE routines SET enabled=0 WHERE id=?", [routine])?;
        db.0.execute(
            "INSERT INTO routine_runs(routine,bot,name,prompt,trigger,scheduled,created,status)
                      VALUES(?,?,'Goal','Review','manual',0,0,'queued')",
            params![routine, lead],
        )?;
        let run = db.0.last_insert_rowid();
        db.0.execute(
            "INSERT INTO routine_goal_runs(run,room) VALUES(?,?)",
            params![run, room],
        )?;
        for status in ["queued", "running", "waiting"] {
            db.0.execute(
                "UPDATE routine_runs SET status=? WHERE id=?",
                params![status, run],
            )?;
            assert!(
                db.save_room_members(room, &[lead, other], &[other])
                    .is_err()
            );
            assert_eq!(db.channel(room)?.members, [lead, other]);
        }
        // The waiting run still belongs to the old lead after reassignment.
        db.0.execute(
            "UPDATE routines SET bot=?,enabled=1 WHERE id=?",
            params![other, routine],
        )?;
        assert!(
            db.save_room_members(room, &[lead, other], &[other])
                .is_err()
        );
        assert!(db.save_room_members(room, &[lead, other], &[lead]).is_err());
        db.0.execute(
            "UPDATE routine_runs SET status='completed' WHERE id=?",
            [run],
        )?;
        db.save_room_members(room, &[lead, other], &[other])?;
        assert_eq!(db.channel(room)?.members, [other]);
        Ok(())
    }

    #[test]
    fn archived_member_can_be_removed_but_not_added_from_a_stale_picker() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("members.db");
        let mut db = Workspace::open(&path)?;
        let first = db.create_bot("Writer")?;
        let second = db.create_bot("Review")?;
        let room = db.create_channel(&Channel {
            name: "Work".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![first, second],
        })?;
        let other = Workspace::open(&path)?;
        other.archive_bot(second).unwrap();
        db.save_room_members(room, &[first, second], &[first, second])?;
        db.save_room_members(room, &[first, second], &[first])?;
        assert!(
            db.save_room_members(room, &[first], &[first, second])
                .is_err()
        );
        assert_eq!(other.channel(room)?.members, [first]);
        Ok(())
    }

    #[test]
    fn channel_context_survives_restart_and_invalid_member_rolls_back() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("A")?;
        let one = Channel {
            name: "Work".into(),
            instructions: "Review".into(),
            folder: "work".into(),
            members: vec![bot],
        };
        let two = Channel {
            name: "Personal".into(),
            instructions: "Draft".into(),
            folder: "home".into(),
            members: vec![],
        };
        let a = db.create_channel(&one)?;
        let b = db.create_channel(&two)?;
        let other = Workspace::open(&path)?;
        other.save_room_members(b, &[], &[bot])?;
        assert!(db.save_room_members(b, &[], &[bot]).is_err());
        assert!(db.save_room_members(b, &[bot], &[]).is_err());
        assert_eq!(db.channel(b)?.members, [bot]);
        let invalid = Channel {
            name: "Invalid".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![bot, 999],
        };
        assert!(db.create_channel(&invalid).is_err());
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM channels", [], |r| r.get::<_, i64>(0))?,
            2
        );
        db.update_context(b, "Revised", "archive", &[bot])?;
        assert!(db.update_context(b, "Broken", "wrong", &[999]).is_err());
        let two = Channel {
            instructions: "Revised".into(),
            folder: "archive".into(),
            members: vec![bot],
            ..two
        };
        db.send_channel(a, "1")?;
        db.send_channel(b, "2")?;
        db.send_channel(a, "3")?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.channel(a)?, one);
        assert_eq!(db.channel(b)?, two);
        assert_eq!(db.recent_channel(a)?, ["1", "3"]);
        assert_eq!(db.recent_channel(b)?, ["2"]);
        Ok(())
    }
}
