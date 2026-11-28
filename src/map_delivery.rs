use crate::{Workspace, team_map::MapTeam};
use rusqlite::{Result, Transaction, TransactionBehavior};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone)]
pub struct Address {
    pub name: String,
    pub detail: String,
    pub bots: Vec<i64>,
    everyone: bool,
}

pub struct AddressBook {
    pub choices: Vec<Address>,
    matches: Vec<usize>,
    chief: Option<i64>,
}

#[derive(Default, Clone, PartialEq, Eq, Debug)]
pub struct Delivery {
    pub bots: Vec<i64>,
    pub chief: Option<i64>,
    pub text: String,
}

impl AddressBook {
    pub fn new(teams: &BTreeMap<i64, MapTeam>, bots: &[(i64, String)]) -> Self {
        let all: Vec<i64> = bots.iter().map(|b| b.0).collect();
        let mut choices = vec![Address {
            name: "everyone".into(),
            detail: format!("全部 {} 名成员", all.len()),
            bots: all,
            everyone: true,
        }];
        let mut chiefs = Vec::new();
        let mut titles = BTreeMap::new();
        for (&id, team) in teams {
            let members: HashSet<_> = team.members.iter().map(|b| b.id).collect();
            for b in &team.members {
                if b.leader {
                    chiefs.push((id, b.id));
                }
                titles.insert(b.id, b.title.clone());
            }
            let label = if id == 0 { "通用" } else { &team.name };
            choices.push(Address {
                name: label.into(),
                detail: format!("部门 · {} 名成员", members.len()),
                bots: bots
                    .iter()
                    .filter(|b| members.contains(&b.0))
                    .map(|b| b.0)
                    .collect(),
                everyone: false,
            });
        }
        let person_start = choices.len();
        for (bot, name) in bots {
            choices.push(Address {
                name: name.clone(),
                detail: titles.remove(bot).unwrap_or_default(),
                bots: vec![*bot],
                everyone: false,
            });
        }
        let mut matches: Vec<_> = (person_start..choices.len())
            .chain(1..person_start)
            .chain([0])
            .collect();
        matches.sort_by_key(|&i| std::cmp::Reverse(choices[i].name.encode_utf16().count()));
        let chief = chiefs
            .iter()
            .find(|(team, _)| *team == 0)
            .map(|p| p.1)
            .or_else(|| {
                bots.iter()
                    .find(|b| chiefs.iter().any(|p| p.1 == b.0))
                    .map(|b| b.0)
            });
        Self {
            choices,
            matches,
            chief,
        }
    }

    pub fn delivery(&self, text: &str, sending: bool) -> Delivery {
        let mut tags = Vec::new();
        let mut plain = String::new();
        let mut end = 0;
        for (at, _) in text.match_indices('@') {
            if at < end || !crate::room::mention_boundary(text, at) {
                continue;
            }
            let rest = &text[at + 1..];
            if let Some((address, len)) = self.matches.iter().find_map(|&i| {
                let tag = &self.choices[i];
                matched_name(rest, &tag.name).map(|len| (tag, len))
            }) {
                tags.push(address);
                plain.push_str(&text[end..at]);
                end = at + 1 + len;
            }
        }
        plain.push_str(&text[end..]);
        let chief = tags
            .iter()
            .any(|t| t.everyone)
            .then_some(self.chief)
            .flatten();
        let words = plain.split_whitespace().collect::<Vec<_>>().join(" ");
        let stop = sending
            && chief.is_some()
            && words.encode_utf16().count() <= 2000
            && crate::stop_words::classify(&words, None).is_some();
        let via = chief.filter(|_| !stop);
        let mut seen = HashSet::new();
        let bots = via
            .into_iter()
            .chain(
                tags.into_iter()
                    .filter(|t| via.is_none() || !t.everyone)
                    .flat_map(|t| t.bots.iter().copied()),
            )
            .filter(|id| seen.insert(*id))
            .collect();
        Delivery {
            bots,
            chief: via,
            text: if stop { words } else { text.trim().into() },
        }
    }
}

fn matched_name(rest: &str, name: &str) -> Option<usize> {
    if name.is_empty() {
        return None;
    }
    let mut units = 0;
    let mut end = 0;
    let length = name.encode_utf16().count();
    for c in rest.chars() {
        units += c.len_utf16();
        end += c.len_utf8();
        if units >= length {
            break;
        }
    }
    if units != length || rest[..end].to_lowercase() != name.to_lowercase() {
        return None;
    }
    crate::room::named(&rest[end..], "").then_some(end)
}

impl Workspace {
    pub fn send_map_text(&self, text: &str, scope: &str) -> Result<Delivery> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let roster = AddressBook::new(&Self::team_map_in(&tx, scope)?, &self.bots()?);
        let delivery = roster.delivery(text, true);
        for &bot in &delivery.bots {
            let token: String =
                tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
            self.accept_direct_in(&tx, bot, None, &delivery.text, Some(&token), None)?
                .ok_or(rusqlite::Error::InvalidQuery)?;
        }
        tx.commit()?;
        Ok(delivery)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{history::Thread, team_map::MapMember};
    #[test]
    fn longest_complete_tag_dispatches_once_and_prefers_general_chief() {
        let bots = vec![
            (4, "Eli Browne".into()),
            (7, "Eli".into()),
            (8, "Faye".into()),
        ];
        let member = |id, name: &str, leader| MapMember {
            id,
            name: name.into(),
            title: String::new(),
            leader,
            model: None,
            waiting: false,
            working: false,
        };
        let teams = BTreeMap::from([
            (
                0,
                MapTeam {
                    position: None,
                    name: String::new(),
                    members: vec![member(7, "Eli", true)],
                },
            ),
            (
                3,
                MapTeam {
                    position: None,
                    name: "Bird Desk".into(),
                    members: vec![member(4, "Eli Browne", true), member(8, "Faye", false)],
                },
            ),
        ]);
        let book = AddressBook::new(&teams, &bots);
        assert_eq!(
            book.delivery("@Faye @Bird Desk @everyone ask", false).bots,
            [7, 8, 4]
        );
        assert_eq!(
            book.delivery("please @Eli Browne and @Eli", true).bots,
            [4, 7]
        );
        assert_eq!(
            book.delivery("a@Eli /@Eli 【@FAYE】 @Faye2", true).bots,
            [8]
        );
        assert_eq!(
            book.delivery("@everyone @Bird Desk stop now", true),
            Delivery {
                bots: vec![4, 7, 8],
                chief: None,
                text: "stop now".into()
            }
        );
        assert!(book.delivery("@Nobody", true).bots.is_empty());
    }
    #[test]
    fn send_is_atomic_and_retains_selected_thread_drafts() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Workspace::open(&dir.path().join("map.db"))?;
        let first = db.create_bot("A")?;
        let second = db.create_bot("B")?;
        let selected = db.create_task(first, "Delivery task", true)?;
        let text = "@everyone feed";
        db.set_draft(Thread::Bot(selected), text)?;
        db.0.execute_batch("CREATE TEMP TRIGGER fail_second BEFORE INSERT ON direct_sends WHEN (SELECT count(*) FROM direct_sends)>0 BEGIN SELECT RAISE(ABORT,'failure');END;")?;
        assert!(db.send_map_text(text, "local").is_err());
        assert!(db.waiting_lines()?.is_empty());
        db.0.execute_batch("DROP TRIGGER fail_second")?;
        assert_eq!(db.send_map_text(text, "local")?.bots.len(), 2);
        let pending = db.pending_api_threads()?;
        assert!(pending.contains(&Thread::Bot(selected)) && pending.contains(&Thread::Bot(second)));
        assert_eq!(db.draft(Thread::Bot(selected))?, text);
        assert_eq!(
            db.0.query_row(
                "SELECT count(DISTINCT send_id) FROM direct_sends",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            2
        );
        Ok(())
    }
}
