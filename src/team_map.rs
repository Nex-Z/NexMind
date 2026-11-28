use crate::Workspace;
use rusqlite::{Result, Transaction, TransactionBehavior, params};
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq)]
pub struct MapMember {
    pub id: i64,
    pub name: String,
    pub title: String,
    pub leader: bool,
    pub model: Option<String>,
    pub waiting: bool,
    pub working: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapPosition {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, PartialEq)]
pub struct MapTeam {
    pub position: Option<MapPosition>,
    pub name: String,
    pub members: Vec<MapMember>,
}

#[derive(Clone, Copy)]
pub enum MapOrder {
    Offset(isize),
    Anchor { bot: i64, after: bool },
    Edge { last: bool },
}

impl Workspace {
    pub fn arrange_map_bot(&self, team: i64, bot: i64, order: MapOrder) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let mut ids=tx.prepare_cached("SELECT b.id FROM visible_bots b JOIN bot_positions p ON p.bot=b.id
            LEFT JOIN department_bots m ON m.bot=b.id LEFT JOIN map_member_order o ON o.team=?1 AND o.bot=b.id
            WHERE coalesce(m.team,0)=?1 AND coalesce(m.chief,0)=0 ORDER BY o.slot IS NULL,o.slot,p.slot")?
            .query_map([team],|r|r.get::<_,i64>(0))?.collect::<Result<Vec<_>>>()?;
        let from = ids
            .iter()
            .position(|v| *v == bot)
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        ids.remove(from);
        let to = match order {
            MapOrder::Offset(delta) => from.saturating_add_signed(delta).min(ids.len()),
            MapOrder::Anchor { bot, after } => {
                ids.iter()
                    .position(|v| *v == bot)
                    .ok_or(rusqlite::Error::QueryReturnedNoRows)?
                    + usize::from(after)
            }
            MapOrder::Edge { last } => {
                if last {
                    ids.len()
                } else {
                    0
                }
            }
        };
        if to != from {
            ids.insert(to, bot);
            tx.execute("DELETE FROM map_member_order WHERE team=?", [team])?;
            let mut write =
                tx.prepare_cached("INSERT INTO map_member_order(team,bot,slot) VALUES(?,?,?)")?;
            for (slot, id) in ids.into_iter().enumerate() {
                write.execute(params![team, id, slot])?;
            }
        }
        tx.commit()
    }

    pub fn set_map_position(&self, team: i64, at: MapPosition) -> Result<()> {
        let changed = self.0.execute(
            "INSERT INTO map_positions(team,x,y) SELECT ?1,?2,?3 WHERE
             (?1=0 OR EXISTS(SELECT 1 FROM departments WHERE id=?1))
             ON CONFLICT(team) DO UPDATE SET x=excluded.x,y=excluded.y",
            params![team, at.x, at.y],
        )?;
        if changed == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }

    pub fn team_map(&self, scope: &str) -> Result<BTreeMap<i64, MapTeam>> {
        let tx = self.0.unchecked_transaction()?;
        let groups = Self::team_map_in(&tx, scope)?;
        tx.commit()?;
        Ok(groups)
    }
    pub(crate) fn team_map_in(tx: &Transaction<'_>, scope: &str) -> Result<BTreeMap<i64, MapTeam>> {
        let mut groups: BTreeMap<i64, MapTeam> = tx
            .prepare_cached("WITH groups(id,section) AS (
                SELECT id,section FROM departments UNION ALL SELECT 0,'' WHERE EXISTS (
                SELECT 1 FROM visible_bots b WHERE NOT EXISTS (SELECT 1 FROM department_bots m WHERE m.bot=b.id AND m.team IS NOT NULL)))
                SELECT g.id,g.section,p.x,p.y FROM groups g LEFT JOIN map_positions p ON p.team=g.id ORDER BY g.id")?
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    MapTeam {
                        name: r.get(1)?,
                        position: r.get::<_, Option<f32>>(2)?.zip(r.get(3)?)
                            .map(|(x,y)| MapPosition { x,y }),
                        members: Vec::new(),
                    },
                ))
            })?
            .collect::<Result<_>>()?;
        let mut statement = tx.prepare_cached(
            "WITH waiting AS (SELECT DISTINCT author FROM inbox_asks),
            working AS (SELECT DISTINCT bot FROM job_runs WHERE finished IS NULL)
            SELECT coalesce(m.team,0),b.id,b.name,coalesce(p.title,''),coalesce(m.chief,0),
            CASE WHEN e.scope IS NULL AND ?1='http://127.0.0.1:11434/v1' THEN o.model ELSE s.model END,
            w.author IS NOT NULL,j.bot IS NOT NULL
            FROM visible_bots b JOIN bot_positions pos ON pos.bot=b.id
            LEFT JOIN department_bots m ON m.bot=b.id
            LEFT JOIN bot_profiles p ON p.bot=b.id LEFT JOIN bot_models o ON o.bot=b.id
            JOIN bot_engine_scopes e ON e.bot=b.id
            LEFT JOIN provider_models s ON s.bot=b.id AND s.endpoint=coalesce(e.scope,?1)
            LEFT JOIN waiting w ON w.author=b.id LEFT JOIN working j ON j.bot=b.id
            LEFT JOIN map_member_order rank ON rank.team=coalesce(m.team,0) AND rank.bot=b.id
            ORDER BY coalesce(m.team,0),coalesce(m.chief,0) DESC,rank.slot IS NULL,rank.slot,pos.slot",
        )?;
        for row in statement.query_map(params![scope], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                MapMember {
                    id: r.get(1)?,
                    name: r.get(2)?,
                    title: r.get(3)?,
                    leader: r.get(4)?,
                    model: r.get(5)?,
                    waiting: r.get(6)?,
                    working: r.get(7)?,
                },
            ))
        })? {
            let (team, member) = row?;
            let group = groups
                .get_mut(&team)
                .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            group.members.push(member);
        }
        Ok(groups)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{history::Thread, jobs::End, room::Turn, team_template::Template};
    #[test]
    fn card_order_is_private_to_the_map_and_department() -> crate::jobs::JobResult<()> {
        use crate::departments::{MemberAction, MemberRefusal};
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("ordered.sqlite");
        let mut db = Workspace::open(&file)?;
        let a = db.create_bot("One")?;
        let b = db.create_bot("Two")?;
        let c = db.create_bot("Three")?;
        db.reorder_bots(&[a, b, c])?;
        let sidebar = db.bots()?;
        let order = |db: &Workspace, dept: i64| {
            db.team_map("").unwrap()[&dept]
                .members
                .iter()
                .map(|b| b.id)
                .collect::<Vec<_>>()
        };
        db.arrange_map_bot(
            0,
            c,
            MapOrder::Anchor {
                bot: a,
                after: false,
            },
        )?;
        assert_eq!(order(&db, 0), vec![c, a, b]);
        db.arrange_map_bot(0, a, MapOrder::Offset(1))?;
        assert_eq!(order(&db, 0), vec![c, b, a]);
        assert!(
            db.arrange_map_bot(
                0,
                b,
                MapOrder::Anchor {
                    bot: 9999,
                    after: true
                }
            )
            .is_err()
        );
        assert_eq!(db.bots()?, sidebar);
        let r = db
            .change_department_members("Research", &[], &[], MemberAction::Create)?
            .unwrap();
        assert_eq!(r["section"], "Research");
        let team = *db.team_sections()?.groups.keys().next().unwrap();
        db.change_department_members(
            "Research",
            &[b],
            &[],
            MemberAction::Transfer { from: 0, to: team },
        )?
        .unwrap();
        assert_eq!(
            db.change_department_members("", &[b], &[], MemberAction::Transfer { from: 0, to: 0 })?,
            Err(MemberRefusal::Changed)
        );
        assert_eq!(
            db.change_department_members(
                "Gone",
                &[b],
                &[],
                MemberAction::Transfer {
                    from: team,
                    to: team
                }
            )?,
            Err(MemberRefusal::Changed)
        );
        assert!(
            db.arrange_map_bot(0, b, MapOrder::Edge { last: true })
                .is_err()
        );
        drop(db);
        let db = Workspace::open(&file)?;
        assert_eq!(order(&db, 0), vec![c, a]);
        assert_eq!(order(&db, team), vec![b]);
        db.arrange_map_bot(0, c, MapOrder::Edge { last: true })?;
        assert_eq!(order(&db, 0), vec![a, c]);
        Ok(())
    }
    #[test]
    fn positions_survive_reopen_and_invalid_writes_are_atomic() -> crate::jobs::JobResult<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("map.sqlite");
        let db = Workspace::open(&file)?;
        db.create_bot("General member")?;
        let at = MapPosition {
            x: -320.5,
            y: 704.25,
        };
        db.set_map_position(0, at)?;
        assert!(db.set_map_position(10000, at).is_err());
        for value in [f32::NAN, f32::INFINITY, -100_000.] {
            assert!(
                db.set_map_position(0, MapPosition { x: value, ..at })
                    .is_err()
            );
        }
        drop(db);
        assert_eq!(Workspace::open(&file)?.team_map("")?[&0].position, Some(at));
        Ok(())
    }

    #[test]
    fn roster_tracks_model_scope_visibility_and_current_work() -> crate::jobs::JobResult<()> {
        let temp = tempfile::tempdir()?;
        let mut db = Workspace::open(&temp.path().join("map.sqlite"))?;
        let independent = db.create_bot("Coordinator")?;
        let t = Template::from_text(
            include_str!("../tests/fixtures/team/legacy-botmrr.v1.md"),
            None,
        )?;
        let result = db.import_team(&t)?;
        let id = result["teamId"].as_str().unwrap().parse::<i64>()?;
        let bot = result["bots"][0]["id"].as_str().unwrap().parse::<i64>()?;
        let endpoint = "https://example.test/v1";
        db.set_scoped_model(bot, endpoint, "member-default")?;
        let map = db.team_map(endpoint)?;
        assert_eq!(map[&0].members[0].id, independent);
        let chief = &map[&id].members[0];
        assert!(chief.leader && !chief.waiting && !chief.working);
        assert_eq!(chief.title, "Researcher");
        assert_eq!(chief.model.as_deref(), Some("member-default"));
        assert!(db.team_map("other")?[&id].members[0].model.is_none());
        db.select_local_cli(bot, Some(crate::codex::SCOPE))?;
        assert!(db.team_map(endpoint)?[&id].members[0].model.is_none());
        db.set_scoped_model(bot, crate::codex::SCOPE, "cli-default")?;
        assert_eq!(
            db.team_map(endpoint)?[&id].members[0].model.as_deref(),
            Some("cli-default")
        );
        db.select_local_cli(bot, None)?;
        assert_eq!(
            db.team_map(endpoint)?[&id].members[0].model.as_deref(),
            Some("member-default")
        );
        let run = db.start_turn(Thread::Bot(bot), Turn::single(bot))?;
        assert!(db.team_map(endpoint)?[&id].members[0].working);
        db.end_turn(run, None, End::Completed, "NEEDS INPUT: Which date?")?;
        let changed = db.team_map(endpoint)?;
        assert!(changed[&id].members[0].waiting && !changed[&id].members[0].working);
        db.archive_bot(bot).map_err(|e| e.to_string())?;
        assert!(
            db.team_map(endpoint)?[&id]
                .members
                .iter()
                .all(|b| b.id != bot)
        );
        Ok(())
    }
}
