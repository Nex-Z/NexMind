use crate::{Workspace, history::Thread, inbox::InboxRow};
use rusqlite::Result;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Pinned,
    Active,
    Finished,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Working,
    Queued,
    TeammatesWorking,
    Waiting,
    Unread,
    Read,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Filter {
    pub owner: Option<Thread>,
    pub status: Option<Status>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Working,
    Waiting,
    Finished,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Conversation {
    pub thread: Thread,
    pub owner_name: String,
    pub title: String,
    pub updated: i64,
    pub activity: Activity,
    pub section: Section,
}
#[derive(Default, PartialEq)]
pub struct ConversationList {
    pub owners: Vec<(Thread, String)>,
    pub sidebar: Vec<Conversation>,
    pub rows: Vec<Conversation>,
}

impl Workspace {
    pub fn attention_pinned(&self) -> Result<bool> {
        self.0
            .query_row("SELECT EXISTS(SELECT 1 FROM sidebar_attention)", [], |r| {
                r.get(0)
            })
    }
    pub fn set_attention_pinned(&self, pinned: bool) -> Result<()> {
        let sql = if pinned {
            "INSERT OR IGNORE INTO sidebar_attention VALUES(1)"
        } else {
            "DELETE FROM sidebar_attention"
        };
        self.0.execute(sql, [])?;
        Ok(())
    }
    pub fn inbox_conversations(
        &self,
        items: &[InboxRow],
        filter: Filter,
    ) -> Result<ConversationList> {
        let mut asked = HashSet::new();
        let mut news = HashMap::new();
        for item in items {
            match item {
                InboxRow::Ask(a) => {
                    asked.insert(a.thread);
                }
                InboxRow::News(n) => {
                    *news.entry(n.thread).or_insert(true) &= n.seen || n.done;
                }
            }
        }
        let mut list = ConversationList::default();
        let mut owners = BTreeMap::new();
        let mut finished = 0;
        let mut stmt = self.0.prepare_cached(include_str!("inbox_threads.sql"))?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let kind = if r.get::<_, bool>(0)? {
                Thread::Channel
            } else {
                Thread::Bot
            };
            let thread = kind(r.get(1)?);
            let owner = kind(r.get(2)?);
            let pinned = r.get::<_, bool>(6)?;
            let unread = r.get::<_, bool>(7)? && !news.get(&thread).copied().unwrap_or(false);
            let activity = if asked.contains(&thread) {
                if !pinned {
                    continue;
                }
                Activity::Waiting
            } else if r.get::<_, bool>(10)? {
                Activity::Working
            } else if r.get::<_, bool>(11)? {
                Activity::TeammatesWorking
            } else if r.get::<_, bool>(9)? {
                Activity::Queued
            } else if unread {
                Activity::Unread
            } else {
                Activity::Read
            };
            let section = if pinned {
                Section::Pinned
            } else if activity != Activity::Read {
                Section::Active
            } else if r.get::<_, bool>(8)? {
                Section::Finished
            } else {
                continue;
            };
            let owner_name: String = r.get(3)?;
            owners.entry(owner).or_insert_with(|| owner_name.clone());
            let status = match activity {
                Activity::Waiting | Activity::TeammatesWorking => Status::Waiting,
                Activity::Working | Activity::Queued => Status::Working,
                _ => Status::Finished,
            };
            if activity != Activity::Read && !asked.contains(&thread) {
                list.sidebar.push(Conversation {
                    thread,
                    owner_name: owner_name.clone(),
                    title: r.get(4)?,
                    updated: r.get(5)?,
                    activity,
                    section,
                });
            }
            if filter.owner.is_some_and(|id| id != owner)
                || filter.status.is_some_and(|s| s != status)
            {
                continue;
            }
            if section == Section::Finished {
                if finished >= 10 {
                    continue;
                }
                finished += 1;
            }
            list.rows.push(Conversation {
                thread,
                owner_name,
                title: r.get(4)?,
                updated: r.get(5)?,
                activity,
                section,
            });
        }
        list.owners = owners.into_iter().collect();
        list.owners
            .sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
        Ok(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{channel::Channel, task_state::TaskPatch};
    #[test]
    fn sections_filter_before_limit_and_keep_rooms_separate() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Workspace::open(&dir.path().join("inbox.db"))?;
        let bot = db.create_bot("Review")?;
        let room = db.create_channel(&Channel {
            name: "Work".into(),
            members: vec![bot],
            instructions: String::new(),
            folder: String::new(),
        })?;
        db.send_text(Thread::Channel(room), "minutes", None)?;
        db.read_room_thread(room)?;
        for i in 0..13 {
            let id = db.create_task(bot, &format!("Report {i}"), false)?;
            db.send(id, "delivered")?;
            db.0.execute(
                "UPDATE task_times SET updated=2000000000000+? WHERE thread=?",
                rusqlite::params![i, id],
            )?;
        }
        let fresh = db.create_task(bot, "Unused", false)?;
        let queue = db.create_task(bot, "Queue", false)?;
        db.enqueue_text(Thread::Bot(queue), "next", None, &[])?;
        let archived = db.create_task(bot, "Archived", false)?;
        db.save_reply(archived, "reply")?;
        db.update_task(
            bot,
            archived,
            TaskPatch {
                archived: Some(Some(1.)),
                ..Default::default()
            },
        )?;
        db.update_task(
            bot,
            -1,
            TaskPatch {
                pinned: Some(true),
                ..Default::default()
            },
        )?;
        db.save_reply(bot, "update")?;
        let list = db.inbox_conversations(&[], Filter::default())?;
        assert_eq!(
            list.rows
                .iter()
                .filter(|r| r.section == Section::Finished)
                .count(),
            10
        );
        assert_eq!(
            list.rows
                .iter()
                .find(|r| r.section == Section::Finished)
                .unwrap()
                .title,
            "Report 12"
        );
        assert!(
            list.rows
                .iter()
                .any(|r| r.section == Section::Pinned && r.thread == Thread::Bot(-1))
        );
        assert!(
            list.rows
                .iter()
                .any(|r| r.section == Section::Active && r.activity == Activity::Unread)
        );
        assert!(
            list.rows
                .iter()
                .all(|r| r.thread != Thread::Bot(fresh) && r.thread != Thread::Bot(archived))
        );
        let rooms = db.inbox_conversations(
            &[],
            Filter {
                owner: Some(Thread::Channel(room)),
                status: Some(Status::Finished),
            },
        )?;
        assert!(!db.attention_pinned()?);
        db.set_attention_pinned(true)?;
        let second = Workspace::open(&dir.path().join("inbox.db"))?;
        assert!(second.attention_pinned()?);
        second.set_attention_pinned(false)?;
        assert!(!db.attention_pinned()?);
        assert!(rooms.sidebar.iter().any(|r| r.thread == Thread::Bot(queue)));
        assert_eq!(rooms.rows.len(), 1);
        assert_eq!(rooms.rows[0].section, Section::Finished);
        let active = db.inbox_conversations(
            &[],
            Filter {
                owner: None,
                status: Some(Status::Working),
            },
        )?;
        assert_eq!(active.rows.len(), 1);
        assert_eq!(active.rows[0].thread, Thread::Bot(queue));
        Ok(())
    }
}
