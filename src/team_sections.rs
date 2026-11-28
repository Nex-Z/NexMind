use crate::{Workspace, history::Thread};
use rusqlite::{Connection, OptionalExtension, Result, Transaction, TransactionBehavior, params};
use std::collections::BTreeMap;

#[derive(Default, PartialEq, Eq)]
pub struct Sections {
    pub groups: BTreeMap<i64, Section>,
    pub owners: BTreeMap<Thread, i64>,
}
#[derive(PartialEq, Eq)]
pub struct Section {
    pub name: String,
    pub collapsed: bool,
}
pub struct TeamDetails {
    pub name: String,
    pub brief: String,
    pub leader: Option<String>,
    pub apps: Vec<(String, String)>,
}
#[derive(Debug, PartialEq, Eq)]
pub enum RenameRefusal {
    Missing,
    Invalid,
    Duplicate,
    Busy,
}

impl RenameRefusal {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Missing => "找不到该部门",
            Self::Invalid => "部门名限 1 到 60 个字符，不能含控制字符",
            Self::Duplicate => "已有同名部门",
            Self::Busy => "请先停止该部门正在进行的工作",
        }
    }
}

fn names(db: &Connection) -> Result<Vec<String>> {
    db.prepare_cached("SELECT section FROM departments ORDER BY id")?
        .query_map([], |r| r.get(0))?
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum DeleteRefusal {
    Missing,
    Busy,
    Chief,
}

impl DeleteRefusal {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Missing => "找不到该部门",
            Self::Busy => "请先停止该部门正在进行的工作",
            Self::Chief => "通用部门已有负责人，请先调整其中一位负责人的归属",
        }
    }
}

fn busy(tx: &Connection, id: i64) -> Result<bool> {
    tx.prepare_cached("SELECT 1 FROM job_runs j WHERE j.finished IS NULL AND (
                j.bot IN (SELECT bot FROM department_bots WHERE team=?1) OR
                j.thread IN (SELECT CASE WHEN r.id<0 THEN 'roomtask-'||(-r.id) ELSE 'channel-'||r.id END
                FROM room_threads r JOIN department_rooms c ON c.channel=r.room WHERE c.team=?1))")?.exists([id])
}

impl Workspace {
    pub fn department_names(&self) -> Result<Vec<String>> {
        names(&self.0)
    }

    pub fn rename_department(
        &self,
        from: &str,
        expected_id: Option<i64>,
        to: &str,
    ) -> Result<std::result::Result<Vec<String>, RenameRefusal>> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let candidate: Option<i64> = tx
            .query_row("SELECT id FROM departments WHERE section=?", [from], |r| {
                r.get(0)
            })
            .optional()?;
        let Some(id) = candidate.filter(|&id| expected_id.is_none_or(|v| v == id)) else {
            return Ok(Err(RenameRefusal::Missing));
        };
        let to = to.trim();
        if to.is_empty()
            || to.encode_utf16().count() > 60
            || to.chars().any(|c| c.is_ascii_control())
        {
            return Ok(Err(RenameRefusal::Invalid));
        }
        if from != to {
            if tx
                .prepare_cached("SELECT 1 FROM departments WHERE section=?")?
                .exists([to])?
            {
                return Ok(Err(RenameRefusal::Duplicate));
            }
            if busy(&tx, id)? {
                return Ok(Err(RenameRefusal::Busy));
            }
            tx.execute(
                "UPDATE departments SET section=? WHERE id=?",
                params![to, id],
            )?;
        }
        let sections = names(&tx)?;
        tx.commit()?;
        Ok(Ok(sections))
    }

    pub fn delete_department(
        &self,
        section: &str,
        expected_id: Option<i64>,
    ) -> Result<std::result::Result<Vec<String>, DeleteRefusal>> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let id: Option<i64> = tx
            .query_row(
                "SELECT id FROM departments WHERE section=?",
                [section],
                |r| r.get(0),
            )
            .optional()?;
        let Some(id) = id.filter(|id| expected_id.is_none_or(|expected| expected == *id)) else {
            return Ok(Err(DeleteRefusal::Missing));
        };
        if busy(&tx, id)? {
            return Ok(Err(DeleteRefusal::Busy));
        }
        if tx
            .prepare_cached(
                "SELECT 1 FROM department_bots WHERE team IS NULL AND chief=1 AND
                EXISTS(SELECT 1 FROM department_bots WHERE team=? AND chief=1)",
            )?
            .exists([id])?
        {
            return Ok(Err(DeleteRefusal::Chief));
        }
        tx.execute("DELETE FROM department_bots WHERE team=? AND chief=0", [id])?;
        tx.execute("UPDATE department_bots SET team=NULL WHERE team=?", [id])?;
        tx.execute("DELETE FROM departments WHERE id=?", [id])?;
        let sections = names(&tx)?;
        tx.commit()?;
        Ok(Ok(sections))
    }

    pub fn team_sections(&self) -> Result<Sections> {
        let tx = self.0.unchecked_transaction()?;
        let groups=tx.prepare_cached("SELECT t.id,section,EXISTS(SELECT 1 FROM collapsed_teams c WHERE c.team=t.id) FROM departments t ORDER BY id")?
            .query_map([],|r|Ok((r.get(0)?,Section{name:r.get(1)?,collapsed:r.get(2)?})))?.collect::<Result<_>>()?;
        let owners=tx.prepare_cached("SELECT 0,m.bot,m.team FROM department_bots m JOIN visible_bots b ON b.id=m.bot WHERE m.team IS NOT NULL UNION ALL SELECT 1,channel,team FROM department_rooms")?
            .query_map([],|r|{let id=r.get(1)?;Ok((if r.get::<_,bool>(0)?{Thread::Channel(id)}else{Thread::Bot(id)},r.get(2)?))})?.collect::<Result<_>>()?;
        tx.commit()?;
        Ok(Sections { groups, owners })
    }
    pub fn collapse_team(&self, id: i64, collapsed: bool) -> Result<()> {
        self.0
            .query_row("SELECT 1 FROM departments WHERE id=?", [id], |_| Ok(()))?;
        if collapsed {
            self.0.execute(
                "INSERT OR IGNORE INTO collapsed_teams(team) VALUES(?)",
                [id],
            )?;
        } else {
            self.0
                .execute("DELETE FROM collapsed_teams WHERE team=?", [id])?;
        }
        Ok(())
    }
    pub fn team_details(&self, id: i64) -> Result<TeamDetails> {
        let tx = self.0.unchecked_transaction()?;
        let mut details=tx.query_row("SELECT section,coalesce(s.body,''),b.name FROM departments t LEFT JOIN section_briefs s ON s.team=t.id LEFT JOIN department_bots m ON m.team=t.id AND m.chief=1 LEFT JOIN visible_bots b ON b.id=m.bot WHERE t.id=?",
            [id],|r|Ok(TeamDetails{name:r.get(0)?,brief:r.get(1)?,leader:r.get(2)?,apps:Vec::new()}))?;
        details.apps = tx
            .prepare_cached("SELECT label,reason FROM team_apps WHERE team=(SELECT package FROM departments WHERE id=?) ORDER BY label,key")?
            .query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_>>()?;
        tx.commit()?;
        Ok(details)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        jobs::End,
        room::{Policy, Turn},
        team_template::Template,
    };
    #[test]
    fn deletion_moves_conversations_keeps_installs_and_frees_the_name() -> crate::jobs::JobResult<()>
    {
        use crate::{departments::MemberAction, team_map::MapPosition};
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("delete.sqlite");
        let mut db = Workspace::open(&file)?;
        let t = Template::from_text(
            include_str!("../tests/fixtures/team/legacy-botmrr.v1.md"),
            None,
        )?;
        let a = db.import_team(&t)?;
        let b = db.import_team(&t)?;
        let chief = a["bots"][0]["id"].as_str().unwrap().parse::<i64>()?;
        let archived = a["bots"][1]["id"].as_str().unwrap().parse::<i64>()?;
        let second = b["bots"][0]["id"].as_str().unwrap().parse::<i64>()?;
        let room = a["groups"][0]["id"].as_str().unwrap().parse::<i64>()?;
        let team = a["teamId"].as_str().unwrap().parse::<i64>()?;
        let name = a["section"].as_str().unwrap();
        db.send(chief, "Private history")?;
        db.send_channel(room, "Room history")?;
        db.collapse_team(team, true)?;
        db.set_map_position(team, MapPosition { x: 33., y: 66. })?;
        db.save_section_context("", "General context")?;
        db.save_section_context(name, "Section context")?;
        db.set_scoped_model(chief, "local", "preferred")?;
        db.archive_bot(archived).map_err(|s| s.to_string())?;
        let run = db.start_turn(Thread::Bot(chief), Turn::single(chief))?;
        assert_eq!(db.delete_department(name, None)?, Err(DeleteRefusal::Busy));
        db.end_turn(run, None, End::Stopped, "")?;
        db.change_department_members("", &[second], &[], MemberAction::Assign)?
            .unwrap();
        assert_eq!(db.delete_department(name, None)?, Err(DeleteRefusal::Chief));
        assert_eq!(db.section_context(name)?.text, "Section context");
        db.change_department_members("Other", &[second], &[], MemberAction::Assign)?
            .unwrap();
        assert_eq!(
            db.delete_department(name, Some(team + 1))?,
            Err(DeleteRefusal::Missing)
        );
        assert!(db.delete_department(name, Some(team))?.is_ok());
        assert!(
            !db.team_sections()?
                .owners
                .contains_key(&Thread::Channel(room))
        );
        assert!(db.room_settings(room)?["section"].is_null());
        assert_eq!(db.section_context("")?.text, "General context");
        assert_eq!(db.team_map("")?[&0].members[0].id, chief);
        assert!(db.team_map("")?[&0].members[0].leader);
        assert_eq!(db.recent_channel(room)?, vec!["Room history"]);
        assert!(db.task_settings(chief)?["section"].is_null());
        assert_eq!(
            db.0.query_row(
                "SELECT model FROM provider_models WHERE bot=? AND endpoint='local'",
                [chief],
                |r| r.get::<_, String>(0)
            )?,
            "preferred"
        );
        for table in [
            "collapsed_teams",
            "map_positions",
            "section_briefs",
            "department_rooms",
            "department_bots",
        ] {
            assert!(
                !db.0
                    .prepare(&format!("SELECT 1 FROM {table} WHERE team=?"))?
                    .exists([team])?
            );
        }
        assert!(
            db.0.prepare("SELECT 1 FROM bot_playbooks WHERE bot=?")?
                .exists([chief])?
        );
        assert!(
            db.0.prepare("SELECT 1 FROM archived_bots WHERE bot=?")?
                .exists([archived])?
        );
        assert!(
            db.0.prepare("SELECT 1 FROM messages WHERE bot=? AND body='Private history'")?
                .exists([chief])?
        );
        drop(db);
        let db = Workspace::open(&file)?;
        let fresh = db.import_team(&t)?;
        assert_eq!(fresh["section"], name);
        assert_ne!(fresh["teamId"], a["teamId"]);
        assert_ne!(db.section_context(name)?.text, "Section context");
        assert!(!db.0.prepare("PRAGMA foreign_key_check")?.exists([])?);
        Ok(())
    }
    #[test]
    fn populated_team_keeps_its_identity_across_rename() -> crate::jobs::JobResult<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("teams.sqlite");
        let mut db = Workspace::open(&file)?;
        let external = db.create_bot("Outside")?;
        let t = Template::from_text(
            include_str!("../tests/fixtures/team/legacy-botmrr.v1.md"),
            None,
        )?;
        let imported = db.import_team(&t)?;
        let team = imported["teamId"].as_str().unwrap().parse()?;
        let from = imported["section"].as_str().unwrap();
        let id = imported["bots"][0]["id"].as_str().unwrap().parse()?;
        let room = imported["groups"][0]["id"].as_str().unwrap().parse()?;
        let brief = db.save_section_context(from, "Keep for later")?;
        db.send(id, "Keep this chat")?;
        let other = db.import_team(&t)?;
        assert_eq!(
            db.rename_department(from, None, other["section"].as_str().unwrap())?,
            Err(RenameRefusal::Duplicate)
        );
        assert_eq!(
            db.rename_department(from, None, "break\nline")?,
            Err(RenameRefusal::Invalid)
        );
        assert_eq!(
            db.rename_department(from, Some(team + 1), "Wrong group")?,
            Err(RenameRefusal::Missing)
        );
        let run = db.start_turn(Thread::Bot(id), Turn::single(id))?;
        assert_eq!(
            db.rename_department(from, None, "Launch")?,
            Err(RenameRefusal::Busy)
        );
        assert!(db.rename_department(from, None, from)?.is_ok());
        db.end_turn(run, None, End::Stopped, "")?;
        db.update_channel(room, "", "", &[external, id], Policy::Member(external))?;
        let thread = db.create_room_thread(room, "Work with a guest", true)?;
        let run = db.start_turn(Thread::Channel(thread), Turn::single(external))?;
        assert_eq!(
            db.rename_department(from, None, "Launch")?,
            Err(RenameRefusal::Busy)
        );
        db.end_turn(run, None, End::Stopped, "")?;
        db.archive_bot(id).map_err(|s| s.to_string())?;
        assert!(
            db.rename_department(from, Some(team), "  Launch  ")?
                .unwrap()
                .iter()
                .any(|s| s == "Launch")
        );
        let updated = db.save_brief_by_id(brief.team_id, "Updated from open editor")?;
        assert_eq!(updated.section, "Launch");
        drop(db);
        let db = Workspace::open(&file)?;
        assert_eq!(
            db.section_context("Launch")?.text,
            "Updated from open editor"
        );
        assert!(db.section_context(from).is_err());
        assert_eq!(db.team_sections()?.owners[&Thread::Channel(room)], team);
        assert_eq!(db.team_details(team)?.name, "Launch");
        assert_eq!(
            db.0.query_row(
                "SELECT body FROM messages WHERE bot=? AND body='Keep this chat'",
                [id],
                |r| r.get::<_, String>(0)
            )?,
            "Keep this chat"
        );
        Ok(())
    }
}
