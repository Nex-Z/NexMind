use crate::Workspace;
use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::collections::HashSet;

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    if !tx
        .prepare_cached("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='departments'")?
        .exists([])?
    {
        tx.execute_batch(include_str!("departments.sql"))?;
    }
    tx.execute_batch("CREATE TABLE IF NOT EXISTS map_member_order(
        team INTEGER NOT NULL,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,slot INTEGER NOT NULL,
        PRIMARY KEY(team,bot),UNIQUE(team,slot));
        CREATE TRIGGER IF NOT EXISTS clear_map_member_order AFTER DELETE ON departments BEGIN
        DELETE FROM map_member_order WHERE team=OLD.id; END;")?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberRefusal {
    Invalid,
    Missing,
    Changed,
    Chief,
    Duplicate,
}
impl MemberRefusal {
    pub fn message(self) -> &'static str {
        match self {
            Self::Invalid => "请输入有效部门名和成员",
            Self::Missing => "部门或机器人已不可用",
            Self::Changed => "成员归属已变化，请重新打开后再试",
            Self::Chief => "同一部门只能有一名负责人",
            Self::Duplicate => "已有同名部门",
        }
    }
}

#[derive(Clone, Copy)]
pub enum MemberAction {
    Create,
    Assign,
    Transfer { from: i64, to: i64 },
    Edit { expected_id: Option<i64> },
}
impl Workspace {
    pub fn change_department_members(
        &self,
        section: &str,
        add: &[i64],
        remove: &[i64],
        action: MemberAction,
    ) -> Result<std::result::Result<Value, MemberRefusal>> {
        let section = section.trim();
        if section.encode_utf16().count() > 60
            || section.chars().any(|c| c.is_ascii_control())
            || add.len() > 100
            || remove.len() > 100
            || (section.is_empty()
                && (add.is_empty()
                    || !matches!(action, MemberAction::Assign | MemberAction::Transfer { .. })))
            || (!remove.is_empty() && !matches!(action, MemberAction::Edit { .. }))
        {
            return Ok(Err(MemberRefusal::Invalid));
        }
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let existing: Option<i64> = tx
            .query_row(
                "SELECT id FROM departments WHERE section=?",
                [section],
                |r| r.get(0),
            )
            .optional()?;
        if let MemberAction::Transfer { to, .. } = action {
            if existing.unwrap_or(0) != to || (to == 0 && !section.is_empty()) {
                return Ok(Err(MemberRefusal::Changed));
            }
        }
        let team = match (action, existing) {
            (MemberAction::Create, Some(_)) => return Ok(Err(MemberRefusal::Duplicate)),
            (MemberAction::Edit { expected_id }, Some(id))
                if expected_id.is_some_and(|v| v != id) =>
            {
                return Ok(Err(MemberRefusal::Changed));
            }
            (MemberAction::Edit { .. }, None) => return Ok(Err(MemberRefusal::Missing)),
            (_, Some(id)) => Some(id),
            (_, None) if section.is_empty() => None,
            _ => Some(tx.query_row(
                "INSERT INTO departments(section) VALUES(?) RETURNING id",
                [section],
                |r| r.get(0),
            )?),
        };
        let adding: HashSet<_> = add.iter().copied().collect();
        if remove.iter().any(|id| adding.contains(id)) {
            return Ok(Err(MemberRefusal::Changed));
        }
        let mut changes = Vec::new();
        let mut seen = HashSet::new();
        for &bot in add.iter().chain(remove) {
            if !seen.insert(bot) {
                continue;
            }
            let current:Option<(Option<i64>,bool)>=tx.query_row(
                "SELECT m.team,coalesce(m.chief,0) FROM visible_bots b LEFT JOIN department_bots m ON m.bot=b.id WHERE b.id=?",
                [bot],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            let Some((before, chief)) = current else {
                return Ok(Err(MemberRefusal::Missing));
            };
            if let MemberAction::Transfer { from, .. } = action {
                if before.unwrap_or(0) != from {
                    return Ok(Err(MemberRefusal::Changed));
                }
            }
            let target = if adding.contains(&bot) {
                team
            } else {
                if before != team {
                    return Ok(Err(MemberRefusal::Changed));
                }
                None
            };
            changes.push((bot, before, target, chief));
        }
        // Remove the old assignments first so two chiefs can exchange departments atomically.
        for &(bot, before, target, _) in &changes {
            if before != target {
                tx.execute("DELETE FROM department_bots WHERE bot=?", [bot])?;
            }
        }
        for &(bot, before, target, chief) in &changes {
            if before == target || (target.is_none() && !chief) {
                continue;
            }
            if chief
                && tx
                    .prepare_cached("SELECT 1 FROM department_bots WHERE team IS ? AND chief=1")?
                    .exists([target])?
            {
                return Ok(Err(MemberRefusal::Chief));
            }
            tx.execute(
                "INSERT INTO department_bots(bot,team,chief) VALUES(?,?,?)",
                params![bot, target, chief],
            )?;
        }
        let bots = changes
            .iter()
            .map(|(bot, ..)| self.task_settings(*bot))
            .collect::<Result<Vec<_>>>()?;
        let sections = self.department_names()?;
        tx.commit()?;
        Ok(Ok(
            json!({"section":section,"sections":sections,"bots":bots}),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{history::Thread, team_template::Template};
    #[test]
    fn assignments_keep_chiefs_books_and_conversations_and_rollback_on_conflict()
    -> crate::jobs::JobResult<()> {
        use MemberAction::{Assign, Create, Edit};
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("departments.sqlite");
        let db = Workspace::open(&path)?;
        let outside = db.create_bot("Observer")?;
        let t = Template::from_text(
            include_str!("../tests/fixtures/team/legacy-botmrr.v1.md"),
            None,
        )?;
        let a = db.import_team(&t)?;
        let b = db.import_team(&t)?;
        let chief = |v: &Value| v["bots"][0]["id"].as_str().unwrap().parse::<i64>().unwrap();
        let (first, second) = (chief(&a), chief(&b));
        let team = a["section"].as_str().unwrap();
        let id = a["teamId"].as_str().unwrap().parse()?;
        let edit = Edit {
            expected_id: Some(id),
        };
        db.send(first, "Original notes")?;
        assert!(
            db.change_department_members("", &[second], &[], Assign)?
                .is_ok()
        );
        assert_eq!(
            db.change_department_members(team, &[outside, second], &[], Assign)?,
            Err(MemberRefusal::Chief)
        );
        assert!(db.task_settings(outside)?["section"].is_null());
        let swapped = db
            .change_department_members(team, &[second], &[first], edit)?
            .unwrap();
        assert_eq!(swapped["bots"][0]["section"], team);
        assert_eq!(swapped["bots"][1]["chiefOfStaff"], true);
        assert!(swapped["bots"][1]["section"].is_null());
        assert_eq!(
            db.change_department_members(team, &[outside], &[first], edit)?,
            Err(MemberRefusal::Changed)
        );
        assert_eq!(
            db.change_department_members(team, &[outside], &[outside], edit)?,
            Err(MemberRefusal::Changed)
        );
        assert!(
            db.change_department_members("New Team", &[first], &[], Create)?
                .is_ok()
        );
        assert_eq!(
            db.change_department_members("New Team", &[outside], &[], Create)?,
            Err(MemberRefusal::Duplicate)
        );
        assert!(
            db.change_department_members("Unused", &[999999], &[], Create)?
                .is_err()
        );
        assert!(!db.department_names()?.iter().any(|v| v == "Unused"));
        db.save_section_context("New Team", "New room number KITE")?;
        assert!(
            db.section_context_prompt(first)?
                .unwrap()
                .to_string()
                .contains("KITE")
        );
        assert!(
            !db.section_context_prompt(second)?
                .is_some_and(|v| v.to_string().contains("KITE"))
        );
        let installed: i64 =
            db.0.query_row("SELECT team FROM team_members WHERE bot=?", [first], |r| {
                r.get(0)
            })?;
        assert_eq!(installed, id);
        let books: i64 = db.0.query_row(
            "SELECT count(*) FROM bot_playbooks WHERE bot=?",
            [first],
            |r| r.get(0),
        )?;
        assert!(books > 0);
        db.archive_bot(outside).map_err(|s| s.to_string())?;
        assert_eq!(
            db.change_department_members(team, &[outside], &[], edit)?,
            Err(MemberRefusal::Missing)
        );
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.task_settings(first)?["section"], "New Team");
        assert_eq!(db.team_map("")?[&id].members[0].id, second);
        assert!(db.team_sections()?.owners.contains_key(&Thread::Bot(first)));
        assert_eq!(
            db.0.query_row("SELECT body FROM messages WHERE bot=?", [first], |r| r
                .get::<_, String>(
                0
            ))?,
            "Original notes"
        );
        Ok(())
    }
}
