use crate::{Workspace, history::Thread, pages::message_rows};
use rusqlite::{Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

pub(crate) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='task_times')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    tx.execute_batch("CREATE TABLE task_times(thread INTEGER PRIMARY KEY REFERENCES direct_threads(id) ON DELETE CASCADE,created INTEGER NOT NULL,updated INTEGER NOT NULL);
        INSERT INTO task_times SELECT t.id,coalesce(min(o.at_ms),CAST(unixepoch('subsec')*1000 AS INTEGER)),coalesce(max(o.at_ms),CAST(unixepoch('subsec')*1000 AS INTEGER)) FROM direct_threads t LEFT JOIN direct_messages m ON m.bot=t.id LEFT JOIN message_order o ON o.dm=m.id GROUP BY t.id;
        CREATE TRIGGER stamp_new_task AFTER INSERT ON direct_threads BEGIN INSERT INTO task_times VALUES(NEW.id,CAST(unixepoch('subsec')*1000 AS INTEGER),CAST(unixepoch('subsec')*1000 AS INTEGER)); END;
        CREATE TRIGGER stamp_direct_message AFTER INSERT ON messages BEGIN UPDATE task_times SET updated=max(updated,CAST(unixepoch('subsec')*1000 AS INTEGER)) WHERE thread=coalesce(NEW.task,NEW.bot); END;
        CREATE TRIGGER stamp_task_title AFTER UPDATE OF title ON direct_threads WHEN NEW.title IS NOT OLD.title BEGIN UPDATE task_times SET updated=max(updated,CAST(unixepoch('subsec')*1000 AS INTEGER)) WHERE thread=NEW.id; END;")
}

impl Workspace {
    pub fn task_settings(&self, bot: i64) -> Result<Value> {
        let (name,section,chief):(String,Option<String>,bool)=self.0.query_row(
            "SELECT b.name,d.section,coalesce(m.chief,0) FROM visible_bots b
             LEFT JOIN department_bots m ON m.bot=b.id LEFT JOIN departments d ON d.id=m.team WHERE b.id=?",
            [bot], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        let mut stmt=self.0.prepare("SELECT t.id,t.name,c.created,c.updated,t.id=coalesce(s.thread,t.bot),EXISTS(SELECT 1 FROM job_runs j WHERE j.thread=(CASE WHEN t.id>0 THEN 'bot-'||t.id ELSE 'task-'||(-t.id) END) AND j.finished IS NULL),f.source,f.anchor,p.project,coalesce(flags.pinned,0),flags.archived,flags.snoozed,pi.message,ot.stamp,coalesce(d.unread,0),d.cursor,d.held,h.actor,h.name,h.at,(SELECT id FROM routine_runs rr WHERE rr.thread=t.id),EXISTS(SELECT 1 FROM rewound_threads rw WHERE rw.thread=t.id),op.sender,op.name,op.origin,op.standing,op.at,json_extract(rt.metadata,'$.openedBy'),EXISTS(SELECT 1 FROM waiting_peer_origins WHERE origin=t.id),coalesce(am.mode,json_extract(rt.metadata,'$.approvalMode'),bm.mode) FROM visible_direct_threads t LEFT JOIN task_approval_modes am ON am.thread=t.id LEFT JOIN bot_approval_modes bm ON bm.bot=t.bot LEFT JOIN restored_tasks rt ON rt.dm=t.id LEFT JOIN peer_thread_openers op ON op.target=t.id LEFT JOIN thread_closures h ON h.thread=t.id LEFT JOIN direct_reads d ON d.thread=t.id LEFT JOIN task_flags flags ON flags.thread=t.id LEFT JOIN bot_pins pi ON pi.owner=t.id LEFT JOIN task_order_time ot ON ot.thread=t.id JOIN task_times c ON c.thread=t.id LEFT JOIN task_projects p ON p.thread=t.id LEFT JOIN task_origins f ON f.thread=t.id LEFT JOIN task_selection s ON s.bot=t.bot WHERE t.bot=? ORDER BY t.id")?;
        let mut rows = stmt.query([bot])?;
        let mut tasks = Vec::new();
        let mut selected = Thread::Bot(bot).wire_id();
        let mut selected_waiting = false;
        while let Some(r) = rows.next()? {
            let wire = Thread::Bot(r.get(0)?).wire_id();
            if r.get::<_, bool>(4)? {
                selected = wire.clone();
            }
            let busy = r.get::<_, bool>(5)?;
            let waiting = !busy && r.get::<_, bool>(28)?;
            if selected == wire {
                selected_waiting = waiting;
            }
            let mut entry = json!({"waitingForTeammates":waiting,"threadId":wire,"title":r.get::<_,String>(1)?,"createdAt":r.get::<_,i64>(2)?,"updatedAt":r.get::<_,i64>(3)?,"busy":busy,"activity":if busy {"working"}else{"idle"}});
            if r.get::<_, bool>(21)? {
                entry["rewound"] = json!(true);
            }
            if let Some(source) = r.get::<_, Option<i64>>(6)? {
                entry["origin"] = json!({"threadId":Thread::Bot(source).wire_id(),"messageId":Thread::Bot(source).message_id(r.get(7)?)});
            }
            if let Some(p) = r.get::<_, Option<i64>>(8)? {
                entry["projectId"] = json!(p.to_string());
            }
            if r.get::<_, bool>(9)? {
                entry["pinned"] = json!(true);
            }
            for (index, key) in [(10, "archivedAt"), (11, "snoozedUntil")] {
                if let Some(n) = r.get::<_, Option<f64>>(index)? {
                    entry[key] = json!(n);
                }
            }
            if let Some(m) = r.get::<_, Option<i64>>(12)? {
                let t = Thread::Bot(r.get(0)?);
                entry["pinnedMessageId"] = json!(t.message_id(self.public_message_number(t, m)?));
            }
            if let Some(n) = r.get::<_, Option<i64>>(13)? {
                entry["lastThreadOrderAt"] = json!(n);
            }
            if r.get::<_, bool>(14)? {
                entry["unread"] = json!(true);
            }
            let t = Thread::Bot(r.get(0)?);
            for (index, key) in [(15, "lastReadMessageId"), (16, "heldUnread")] {
                if let Some(m) = r.get::<_, Option<i64>>(index)? {
                    entry[key] = json!(if m == 0 {
                        String::new()
                    } else {
                        t.message_id(self.public_message_number(t, m)?)
                    });
                }
            }
            if let Some(actor) = r.get::<_, Option<i64>>(17)? {
                entry["closedBy"] = json!({"botId":actor.to_string(),"name":r.get::<_,String>(18)?,"at":r.get::<_,i64>(19)?});
            }
            if let Some(id) = r.get::<_, Option<i64>>(20)? {
                entry["routineRunId"] = json!(id.to_string());
            }
            if let Some(sender) = r.get::<_, Option<i64>>(22)? {
                let mut opener = json!({"botId":sender.to_string(),"name":r.get::<_,String>(23)?,
                    "threadId":Thread::Bot(r.get(24)?).wire_id(),"at":r.get::<_,i64>(26)?});
                if r.get::<_, bool>(25)? {
                    opener["kind"] = json!("work");
                } else {
                    opener["oneShot"] = json!(true);
                }
                entry["openedBy"] = opener;
            } else if let Some(raw) = r.get::<_, Option<String>>(27)? {
                entry["openedBy"] = serde_json::from_str(&raw).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        27,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })?;
            }
            if let Some(mode) = r.get::<_, Option<String>>(29)? {
                entry["autoApprove"] = json!(mode == "auto");
                entry["approvalMode"] = mode.into();
            }
            tasks.push(entry);
        }
        let projects = self
            .0
            .prepare("SELECT id,name,emoji FROM projects WHERE bot=? ORDER BY position,id")?
            .query_map([bot], |r| {
                let mut item =
                    json!({"id":r.get::<_,i64>(0)?.to_string(),"name":r.get::<_,String>(1)?});
                if let Some(emoji) = r.get::<_, Option<String>>(2)? {
                    item["emoji"] = json!(emoji);
                }
                Ok(item)
            })?
            .collect::<Result<Vec<_>>>()?;
        let mut result = json!({"id":bot.to_string(),"name":name,"color":self.bot_color(bot)?,"mascotBody":self.mascot_body(bot)?,"memoryEnabled":self.memory_enabled(bot)?,"threadId":selected,"waitingForTeammates":selected_waiting,
            "mainThreadId":Thread::Bot(self.main_thread_id(bot)?).wire_id(),"tasks":tasks,"projects":projects});
        if let Some(mode) = self.0.query_row(
            "SELECT (SELECT mode FROM bot_approval_modes WHERE bot=?)",
            [bot],
            |r| r.get::<_, Option<String>>(0),
        )? {
            result["autoApprove"] = json!(mode == "auto");
            result["approvalMode"] = mode.into();
        }
        result["memoryUpkeep"] = json!(self.memory_upkeep_preference(bot)?);
        if let Some(selection) = self.memory_model(bot)? {
            result["memoryModel"] = selection;
        }
        result["replyStyle"] = json!(if self.conversational_replies(bot)? {
            "conversational"
        } else {
            "default"
        });
        if let Some(voice) = self.voice(bot)? {
            result["voice"] = json!(voice);
        }
        if let Some(section) = section {
            result["section"] = json!(section);
        }
        if chief {
            result["chiefOfStaff"] = json!(true);
        }
        Ok(result)
    }

    pub fn switch_task_response(&self, bot: i64, id: i64, size: Option<usize>) -> Result<Value> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        self.select_task(bot, id)?;
        let mut response = self.task_settings(bot)?;
        let tasks = response["tasks"]
            .as_array()
            .ok_or(rusqlite::Error::InvalidQuery)?;
        let busy = tasks.iter().any(|task| task["busy"] == true);
        let unread = tasks.iter().any(|task| task["unread"] == true);
        response["busy"] = busy.into();
        response["unread"] = unread.into();
        response["activity"] = json!(if busy { "working" } else { "idle" });
        if size != Some(0) {
            let thread = Thread::Bot(id);
            let count = match size {
                Some(n) => n.min(200),
                None => tx.query_row(
                    "SELECT count(*) FROM direct_messages WHERE bot=?",
                    params![id],
                    |r| r.get(0),
                )?,
            };
            let page = self.read_page(thread, None, count, false)?;
            response["hasMore"] = json!(page.earlier.is_some());
            response["messages"] = json!(message_rows(&tx, thread, page.messages)?);
            response["activeLeafId"] = json!(
                crate::branches::leaf(&tx, id)?
                    .map(|m| crate::forks::wire_number(&tx, thread, m))
                    .transpose()?
                    .map(|m| thread.message_id(m))
            );
        }
        tx.commit()?;
        Ok(json!({"bot":response}))
    }
}
