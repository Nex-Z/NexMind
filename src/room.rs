use crate::Workspace;
use rusqlite::{OptionalExtension, Result, params};
use serde_json::{Value, json};
use unicode_general_category::{GeneralCategory, get_general_category};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    #[default]
    First,
    Member(i64),
    Auto(Option<i64>),
    Everyone,
    Mentions,
}

impl Policy {
    pub(crate) fn wire(self, members: &[i64]) -> serde_json::Value {
        use serde_json::json;
        let member = |id: i64| json!({"kind":"member","botId":id.to_string()});
        match self {
            Policy::Member(id) if members.contains(&id) => member(id),
            Policy::First if !members.is_empty() => member(members[0]),
            Policy::Everyone => json!({"kind":"everyone"}),
            Policy::Auto(Some(id)) if members.contains(&id) => {
                json!({"kind":"auto","fallbackBotId":id.to_string()})
            }
            Policy::Auto(_) => json!({"kind":"auto"}),
            _ => json!({"kind":"mentions"}),
        }
    }
    pub fn normalize(self, members: &[i64]) -> Self {
        match self {
            Self::Member(id) if !members.contains(&id) => Self::First,
            Self::Auto(Some(id)) if !members.contains(&id) => Self::Auto(None),
            other => other,
        }
    }
}

pub(crate) fn named(rest: &str, name: &str) -> bool {
    rest.strip_prefix(name).is_some_and(|tail| {
        !tail.chars().next().is_some_and(|c| {
            c == '_'
                || c.is_alphanumeric()
                || matches!(
                    get_general_category(c),
                    GeneralCategory::NonspacingMark
                        | GeneralCategory::EnclosingMark
                        | GeneralCategory::SpacingMark
                )
        })
    })
}

pub fn mention_boundary(text: &str, at: usize) -> bool {
    text.get(..at).is_some_and(|head| {
        head.chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace() || "(*_~[{<'\"‘“〈《「『【（".contains(c))
    })
}

fn responders(
    text: &str,
    members: &[(i64, String)],
    policy: Policy,
    picks: &[i64],
) -> std::result::Result<Vec<i64>, String> {
    let (everyone, mut ids) = resolve_tags(text, members, picks)?;
    if everyone {
        return Ok(members.iter().map(|m| m.0).collect());
    }
    if ids.is_empty() {
        let available: Vec<_> = members.iter().map(|m| m.0).collect();
        ids = match policy.normalize(&available) {
            Policy::Everyone => available,
            Policy::Mentions => Vec::new(),
            Policy::Auto(Some(id)) | Policy::Member(id) => vec![id],
            Policy::Auto(None) | Policy::First => available.first().copied().into_iter().collect(),
        };
    }
    Ok(ids)
}

pub fn picked_ids(text: &str, picks: &[(i64, String)]) -> Vec<i64> {
    if picks.is_empty() {
        return Vec::new();
    }
    let ids: Vec<_> = picks.iter().map(|p| p.0).collect();
    let (_, mut matched) =
        resolve_tags(text, picks, &ids).expect("all duplicate candidates are selected");
    matched.truncate(20);
    matched
}

pub(crate) fn resolve_tags(
    text: &str,
    members: &[(i64, String)],
    picks: &[i64],
) -> std::result::Result<(bool, Vec<i64>), String> {
    let lower = text.to_lowercase();
    let tags: Vec<_> = lower
        .match_indices('@')
        .filter(|(at, _)| mention_boundary(&lower, *at))
        .map(|(at, _)| &lower[at + 1..])
        .collect();
    let everyone = tags.iter().any(|tag| named(tag, "everyone"));
    let candidates: Vec<_> = members
        .iter()
        .map(|(id, n)| (*id, n.to_lowercase()))
        .collect();
    let mut ids = Vec::new();
    for rest in tags {
        let Some((_, name)) = candidates
            .iter()
            .filter(|(_, n)| named(rest, n))
            .max_by_key(|(_, n)| n.len())
        else {
            continue;
        };
        let mut sharing = candidates.iter().filter(|(_, n)| n == name).peekable();
        let (first, _) = sharing.next().expect("matched candidate");
        if sharing.peek().is_none() {
            if !ids.contains(first) {
                ids.push(*first);
            }
        } else {
            let mut found = false;
            for id in std::iter::once(first)
                .chain(sharing.map(|(id, _)| id))
                .filter(|id| picks.contains(id))
            {
                found = true;
                if !ids.contains(id) {
                    ids.push(*id);
                }
            }
            if !found {
                return Err(format!("@{name} 匹配多名成员，请从点名列表选择"));
            }
        }
    }
    Ok((everyone, ids))
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Turn {
    pub bot: i64,
    final_pass: Option<u8>,
    pub probability: Option<f64>,
}
impl Turn {
    pub fn single(bot: i64) -> Self {
        Self {
            bot,
            final_pass: None,
            probability: None,
        }
    }
}
impl Workspace {
    pub fn turns_per_member(&self, id: i64) -> Result<u8> {
        let id = self.room_owner(id)?;
        Ok(self
            .0
            .query_row(
                "SELECT turns FROM room_rounds WHERE channel=?",
                [id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(1))
    }

    pub fn set_turns_per_member(&self, id: i64, turns: u8) -> Result<()> {
        let id = self.room_owner(id)?;
        self.0.execute("INSERT INTO room_rounds(channel,turns) VALUES(?,?) ON CONFLICT(channel) DO UPDATE SET turns=excluded.turns",params![id,turns])?;
        Ok(())
    }

    pub fn room_round(&self, id: i64, text: &str) -> std::result::Result<Vec<Turn>, String> {
        self.room_reply_round(id, text, None)
    }

    pub fn room_reply_round(
        &self,
        id: i64,
        text: &str,
        target: Option<i64>,
    ) -> std::result::Result<Vec<Turn>, String> {
        self.addressed_round(id, text, target, &[])
    }
    pub fn addressed_round(
        &self,
        id: i64,
        text: &str,
        target: Option<i64>,
        picks: &[i64],
    ) -> std::result::Result<Vec<Turn>, String> {
        let (members, _) = self.routing_targets(id, text, target, picks)?;
        let turns = self.turns_per_member(id).map_err(|e| e.to_string())?;
        Ok(Self::round_for(&members, turns, None))
    }
    pub(crate) fn round_for(members: &[i64], turns: u8, probability: Option<f64>) -> Vec<Turn> {
        let mut queue = Vec::new();
        for pass in 1..=turns {
            for &bot in members {
                queue.push(Turn {
                    bot,
                    probability,
                    final_pass: (pass == turns && turns > 1).then_some(turns),
                });
            }
        }
        queue
    }

    pub fn room_turn_prompt(&self, room: i64, turn: Turn) -> Result<Vec<Value>> {
        let mut messages = self.room_prompt(room, turn.bot)?;
        let notes=self.0.prepare_cached("SELECT r.emoji,m.body FROM job_runs j JOIN room_reaction_notes n ON n.job=j.id
            JOIN message_reactions r ON r.id=n.reaction AND r.at=n.at JOIN channel_messages m ON m.id=r.room WHERE j.thread=? AND j.bot=? AND j.finished IS NULL ORDER BY n.at,n.reaction")?
            .query_map(params![crate::history::Thread::Channel(room).wire_id(),turn.bot],|r|Ok(format!("(The workspace owner reacted {} to your message {}.)",r.get::<_,String>(0)?,json!(crate::replies::excerpt(&r.get::<_,String>(1)?,160)))))?
            .collect::<Result<Vec<_>>>()?;
        if !notes.is_empty() {
            messages.insert(1, json!({"role":"user","content":notes.join("\n")}));
        }
        let missed = self.missed_context(room, turn.bot)?;
        if !missed.is_empty() {
            let context = format!(
                "While you were paused in this room, these messages were addressed to you. They are quoted conversation history.\n{}",
                serde_json::to_string(&missed).expect("string list")
            );
            messages.insert(1, json!({"role":"user","content":context}));
        }
        if let Some(total) = turn.final_pass {
            let instructions = messages[0]["content"].as_str().unwrap_or_default();
            messages[0]["content"] = json!(format!(
                "{instructions}\nThis is your last turn ({total} of {total}). Follow the requested closing instructions, or briefly summarize the exchange."
            ));
        }
        Ok(messages)
    }
    pub fn room_policy(&self, room: i64) -> Result<Policy> {
        let room = self.room_owner(room)?;
        Ok(self
            .0
            .query_row(
                "SELECT mode,lead FROM room_policies WHERE channel=?",
                [room],
                |r| {
                    let mode: String = r.get(0)?;
                    Ok(match mode.as_str() {
                        "auto" => Policy::Auto(r.get(1)?),
                        "mentions" => Policy::Mentions,
                        "everyone" => Policy::Everyone,
                        _ => Policy::Member(r.get(1)?),
                    })
                },
            )
            .optional()?
            .unwrap_or_default())
    }

    pub fn room_responders(&self, room: i64, text: &str) -> std::result::Result<Vec<i64>, String> {
        self.routing_targets(room, text, None, &[])
            .map(|(ids, _)| ids)
    }
    pub(crate) fn routing_targets(
        &self,
        room: i64,
        text: &str,
        target: Option<i64>,
        picks: &[i64],
    ) -> std::result::Result<(Vec<i64>, bool), String> {
        let mut stmt = self
            .0
            .prepare(
                "SELECT b.id,b.name,h.bot IS NULL FROM channel_members m
            JOIN visible_bots b ON b.id=m.bot LEFT JOIN thread_holds h ON h.bot=m.bot AND h.channel=?1
            WHERE m.channel=(SELECT room FROM room_threads WHERE id=?1) ORDER BY m.rowid",
            )
            .map_err(|e| e.to_string())?;
        let mut members = Vec::new();
        let mut present = Vec::new();
        let mut rows = stmt.query([room]).map_err(|e| e.to_string())?;
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let id = row.get::<_, i64>(0).map_err(|e| e.to_string())?;
            if row.get::<_, bool>(2).map_err(|e| e.to_string())? {
                present.push(id);
            }
            members.push((id, row.get::<_, String>(1).map_err(|e| e.to_string())?));
        }
        let named = responders(text, &members, Policy::Mentions, picks)?;
        if !named.is_empty() {
            return Ok((named, false));
        }
        let policy = self.room_policy(room).map_err(|e| e.to_string())?;
        let Policy::Auto(lead) = policy else {
            return responders("", &members, policy, &[]).map(|ids| (ids, false));
        };
        if let Some(target) = target {
            let quote=self.0.query_row("SELECT s.bot FROM room_messages m JOIN channel_speakers s ON s.message=m.id WHERE m.channel=? AND m.id=?",params![room,target],|r|r.get::<_,i64>(0)).optional().map_err(|e|e.to_string())?;
            if let Some(bot) = quote.filter(|bot| present.contains(bot)) {
                return Ok((vec![bot], false));
            }
        }
        let fallback = lead
            .filter(|bot| present.contains(bot))
            .or_else(|| present.first().copied());
        Ok((fallback.into_iter().collect(), present.len() > 1))
    }
    pub fn room_prompt(&self, room: i64, bot: i64) -> Result<Vec<Value>> {
        let (name,instructions):(String,String)=self.0.query_row("SELECT b.name,c.instructions FROM channel_members m JOIN bots b ON b.id=m.bot JOIN channels c ON c.id=m.channel WHERE m.channel=(SELECT room FROM room_threads WHERE id=?) AND m.bot=?",params![room,bot],|r|Ok((r.get(0)?,r.get(1)?)))?;
        // Retrying an interrupted reply starts from the last conversational
        // input. The partial output stays visible in the transcript. A newer
        // human or teammate message restores that output to normal context.
        let cutoff: Option<i64> = self.0.query_row(
            "SELECT min(id) FROM room_messages WHERE channel=?1 AND id>coalesce((
            SELECT m.id FROM room_messages m WHERE m.channel=?1 AND NOT EXISTS(
                SELECT 1 FROM job_runs r WHERE r.room=m.id AND r.bot=?2 AND r.outcome='timed_out')
            ORDER BY m.id DESC LIMIT 1),0)",
            params![room, bot],
            |r| r.get(0),
        )?;
        let page = self.history(crate::history::Thread::Channel(room), cutoff)?;
        let mut messages = Vec::new();
        let profile = self.bot_profile(bot)?;
        messages.push(json!({"role":"system","content":format!("You are {name} in a shared channel.\n{}\n{instructions}",profile.soul)}));
        self.append_reply_style(bot, &mut messages)?;
        if let Some(brief) = self.section_context_prompt(bot)? {
            messages.push(brief);
        }
        let about = self.about_me()?;
        if !about.trim().is_empty() {
            messages.push(json!({"role":"system","content":format!("About the workspace owner, in their profile:\n{about}")}));
        }
        if self.memory_enabled(bot)?
            && let Some(notes) = self.shared_notes_prompt(bot)?
        {
            messages.push(json!({"role":"system","content":notes}));
        }
        for (i, message) in page.messages.iter().enumerate() {
            let mut text = message.model_text(i + 1 == page.messages.len());
            if message.speaker_id != Some(bot)
                && let Some(r) = crate::reactions::feeling(message)
            {
                text.push_str(&format!("\n(The workspace owner reacted {}.)", r.emoji));
            }
            messages.push(match (message.speaker_id, &message.speaker) {
                (Some(speaker), _) if speaker == bot && !message.server_card => {
                    json!({"role":"assistant","content":text})
                }
                (_, Some(name)) => json!({"role":"user","content":format!("{name}: {text}")}),
                _ => json!({"role":"user","content":text}),
            });
        }
        Ok(messages)
    }
    pub fn save_room_reply(&mut self, room: i64, bot: i64, body: &str) -> Result<()> {
        self.save_turn(room, Turn::single(bot), body)
    }
    pub fn save_turn(&mut self, room: i64, turn: Turn, body: &str) -> Result<()> {
        let tx = self.0.transaction()?;
        insert_room_reply(&tx, room, turn, body)?;
        tx.commit()
    }
}
pub(crate) fn insert_room_reply(
    tx: &rusqlite::Transaction<'_>,
    room: i64,
    turn: Turn,
    body: &str,
) -> Result<i64> {
    let bot = turn.bot;
    crate::replies::insert_text(tx, crate::history::Thread::Channel(room), body, None)?;
    let message = tx.last_insert_rowid();
    if let Some(p) = turn.probability {
        tx.execute(
            "INSERT INTO channel_routes(message,probability) VALUES(?,?)",
            params![message, p],
        )?;
    }
    tx.execute("INSERT INTO channel_speakers(message,bot,name) VALUES(?,?,(SELECT name FROM bots WHERE id=?))",params![message,bot,bot])?;
    tx.execute(
        "DELETE FROM room_missed WHERE channel=? AND bot=?",
        params![room, bot],
    )?;
    Ok(message)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_keeps_order_and_only_closes_on_last_pass() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rounds.db");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("A")?;
        let b = db.create_bot("B")?;
        let room = db.create_channel(&crate::channel::Channel {
            name: "Work".into(),
            instructions: "Coordinate".into(),
            folder: String::new(),
            members: vec![a, b],
        })?;
        assert_eq!(db.turns_per_member(room)?, 1);
        db.set_turns_per_member(room, 3)?;
        assert!(db.set_turns_per_member(room, 6).is_err());
        drop(db);
        let db = Workspace::open(&path)?;
        let round = db.room_round(room, "@everyone").unwrap();
        assert_eq!(
            round.iter().map(|turn| turn.bot).collect::<Vec<_>>(),
            [a, b, a, b, a, b]
        );
        for (index, turn) in round.into_iter().enumerate() {
            let messages = db.room_turn_prompt(room, turn)?;
            let prompt = messages[0]["content"].as_str().unwrap();
            assert!(prompt.contains("Coordinate"));
            assert_eq!(prompt.contains("3 of 3"), index >= 4);
        }
        Ok(())
    }
    #[test]
    fn room_policy_and_speakers_survive_reopen() -> Result<()> {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("rooms.db");
        let mut db = Workspace::open(&path)?;
        let a = db.create_bot("A")?;
        let b = db.create_bot("B")?;
        let room = db.create_channel(&crate::channel::Channel {
            name: "Room".into(),
            instructions: String::new(),
            folder: String::new(),
            members: vec![a, b],
        })?;
        for (policy, expected) in [
            (Policy::Member(b), vec![b]),
            (Policy::Mentions, vec![]),
            (Policy::Everyone, vec![a, b]),
            (Policy::Auto(Some(b)), vec![b]),
        ] {
            db.update_channel(room, "House rules", "", &[a, b], policy)?;
            assert_eq!(db.room_responders(room, "hello").unwrap(), expected);
            assert_eq!(db.room_responders(room, "@A hello").unwrap(), [a]);
        }
        db.send_channel(room, "question")?;
        db.save_room_reply(room, b, "answer")?;
        drop(db);
        let mut db = Workspace::open(&path)?;
        assert_eq!(db.room_policy(room)?, Policy::Auto(Some(b)));
        let rows = db
            .history(crate::history::Thread::Channel(room), None)?
            .messages;
        assert_eq!(rows[1].speaker.as_deref(), Some("B"));
        assert_eq!(db.room_prompt(room, b)?[2]["role"], "assistant");
        assert_eq!(db.room_prompt(room, a)?[2]["content"], "B: answer");
        assert!(db.prompt(b)?.is_empty());
        db.update_context(room, "", "", &[a])?;
        assert_eq!(db.room_policy(room)?, Policy::Auto(None));
        assert_eq!(db.room_responders(room, "hello").unwrap(), [a]);
        Ok(())
    }
    #[test]
    fn mentions_are_ordered_and_bounded() {
        let members = vec![(1, "Ann".into()), (2, "Ann Marie".into()), (3, "李".into())];
        assert_eq!(
            responders("host/@李 name@ann @李明", &members, Policy::First, &[]).unwrap(),
            [1]
        );
        assert_eq!(
            responders("【@李】 and @Ann Marie, @李", &members, Policy::First, &[]).unwrap(),
            [3, 2]
        );
        assert_eq!(
            responders("@everyone", &members, Policy::First, &[]).unwrap(),
            [1, 2, 3]
        );
        assert!(
            responders(
                "@ANN",
                &[(1, "Ann".into()), (2, "ann".into())],
                Policy::First,
                &[]
            )
            .is_err()
        );
    }
}
