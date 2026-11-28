#[path = "webhook_prompt.rs"]
mod event_prompt;
use crate::Workspace;
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Map, Value, json};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Definition {
    name: String,
    prompt: String,
    bot_id: String,
    #[serde(default)]
    run_on: Option<String>,
    delivery: Option<String>,
    group_id: Option<String>,
    enabled: Option<bool>,
    verification_pending: Option<bool>,
    #[serde(default)]
    event_types: Vec<String>,
    payload_filter: Option<Map<String, Value>>,
    max_pending_runs: Option<u8>,
    same_conversation: Option<bool>,
}

fn limit(s: &str, max: usize) -> String {
    let mut units = 0;
    s.trim()
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= max
        })
        .collect()
}

fn cancel_queued(tx: &rusqlite::Transaction, hook: &str, reason: &str) -> rusqlite::Result<()> {
    let mut stmt = tx.prepare("SELECT r.id,s.line FROM webhook_deliveries d
        JOIN routine_runs r ON r.id=d.run JOIN direct_sends s ON s.thread=r.thread AND s.send_id='routine_run_'||r.id
        WHERE d.webhook=? AND r.status='queued' AND s.line IS NOT NULL")?;
    let queued = stmt
        .query_map([hook], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (run, line) in queued {
        tx.execute(
            "INSERT INTO routine_cancellation_reasons VALUES(?,?)",
            params![run, reason],
        )?;
        tx.execute("DELETE FROM bot_queue WHERE id=?", [line])?;
    }
    Ok(())
}

impl Workspace {
    fn clean_webhook(&self, input: Value) -> Result<(i64, Value)> {
        let input: Definition = serde_json::from_value(input)?;
        let name = limit(&input.name, 80);
        if name.is_empty() {
            return Err("Give the webhook a name".into());
        }
        let bot: i64 = input.bot_id.trim().parse()?;
        let run_on = input.run_on.as_deref().unwrap_or("maus");
        if !matches!(run_on, "maus" | "cloud") {
            return Err("Choose where this webhook runs".into());
        }
        let enabled = input.enabled.unwrap_or(true);
        let mut definition = json!({"name":name,"prompt":limit(&input.prompt,20000),"botId":bot.to_string(),"runOn":run_on,"enabled":enabled,"verificationPending":!enabled && input.verification_pending.unwrap_or(false),"deliveryCount":0});
        if let Some(delivery) = input.delivery {
            if !matches!(delivery.as_str(), "run" | "post") {
                return Err("invalid delivery".into());
            }
            definition["delivery"] = json!(delivery);
        }
        if let Some(max) = input.max_pending_runs {
            if !(1..=50).contains(&max) {
                return Err("invalid pending run limit".into());
            }
            definition["maxPendingRuns"] = json!(max);
        }
        if input.same_conversation == Some(true) {
            definition["sameConversation"] = json!(true)
        }
        if input.event_types.len() > 20 {
            return Err("too many event types".into());
        }
        let mut events = Vec::new();
        for entry in input.event_types {
            let event = limit(&entry, 200);
            if !event.is_empty() && !events.contains(&event) {
                events.push(event)
            }
        }
        if !events.is_empty() {
            definition["eventTypes"] = json!(events)
        }
        if let Some(filter) = input.payload_filter {
            if filter.len() > 10 {
                return Err("too many payload filter fields".into());
            }
            let mut normalized = Map::new();
            for (key, value) in filter {
                let value = value.as_str().ok_or("invalid payload filter value")?;
                if key.encode_utf16().count() > 200 || value.encode_utf16().count() > 200 {
                    return Err("payload filter field too long".into());
                }
                if !key.trim().is_empty() && !value.trim().is_empty() {
                    normalized.insert(key.trim().into(), json!(value.trim()));
                }
            }
            if !normalized.is_empty() {
                definition["payloadFilter"] = Value::Object(normalized)
            }
        }
        self.0
            .query_row("SELECT id FROM visible_bots WHERE id=?", [bot], |_| Ok(()))?;
        if let Some(group) = input
            .group_id
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            if definition["delivery"] != "post" {
                return Err("a webhook room requires post delivery".into());
            }
            let room: i64 = group.parse()?;
            self.0.query_row(
                "SELECT bot FROM channel_members WHERE channel=? AND bot=?",
                params![room, bot],
                |_| Ok(()),
            )?;
            definition["groupId"] = json!(group);
        }
        Ok((bot, definition))
    }

    pub fn create_webhook(&self, input: Value) -> Result<(Value, String)> {
        let tx = self.0.unchecked_transaction()?;
        let (bot, mut definition) = self.clean_webhook(input)?;
        let (endpoint, secret) = self.create_webhook_credential(bot)?;
        let id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Utc::now().timestamp_millis();
        definition["id"] = json!(id);
        definition["endpointId"] = json!(endpoint);
        definition["createdAt"] = json!(now);
        definition["updatedAt"] = json!(now);
        tx.execute(
            "INSERT INTO webhook_definitions VALUES(?,?,?)",
            params![id, endpoint, definition.to_string()],
        )?;
        tx.commit()?;
        Ok((definition, secret))
    }

    pub fn update_webhook(&self, id: &str, patch: Value) -> Result<Option<Value>> {
        let tx = self.0.unchecked_transaction()?;
        let Some(raw) = tx
            .query_row(
                "SELECT definition FROM webhook_definitions WHERE id=?",
                [id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        else {
            return Ok(None);
        };
        let mut original: Value = serde_json::from_str(&raw)?;
        let changes = patch
            .as_object()
            .ok_or("expected webhook settings object")?;
        let mut merged = original.clone();
        for (key, value) in changes {
            if matches!(
                key.as_str(),
                "name"
                    | "prompt"
                    | "botId"
                    | "runOn"
                    | "delivery"
                    | "enabled"
                    | "verificationPending"
                    | "eventTypes"
                    | "sameConversation"
            ) && value.is_null()
            {
                return Err("webhook setting cannot be null".into());
            }
            merged[key] = value.clone();
        }
        let (bot, clean) = self.clean_webhook(merged)?;
        for key in [
            "name",
            "prompt",
            "botId",
            "runOn",
            "delivery",
            "groupId",
            "enabled",
            "verificationPending",
            "eventTypes",
            "payloadFilter",
            "maxPendingRuns",
            "sameConversation",
        ] {
            if let Some(value) = clean.get(key) {
                original[key] = value.clone()
            } else {
                original.as_object_mut().unwrap().remove(key);
            }
        }
        original["updatedAt"] = json!(chrono::Utc::now().timestamp_millis());
        if patch.get("enabled") == Some(&Value::Bool(false)) {
            cancel_queued(
                &tx,
                id,
                "The webhook was paused before this delivery started",
            )?;
        }
        tx.execute("UPDATE webhook_credentials SET bot=? WHERE endpoint=(SELECT endpoint FROM webhook_definitions WHERE id=?)",params![bot,id])?;
        tx.execute(
            "UPDATE webhook_definitions SET definition=? WHERE id=?",
            params![original.to_string(), id],
        )?;
        tx.commit()?;
        Ok(Some(original))
    }

    pub fn webhook_definitions(&self) -> rusqlite::Result<Vec<Value>> {
        let mut stmt = self
            .0
            .prepare("SELECT definition FROM webhook_definitions ORDER BY rowid DESC")?;
        stmt.query_map([], |r| r.get::<_, String>(0))?
            .map(|r| {
                serde_json::from_str(&r?).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })
            })
            .collect()
    }

    pub fn webhook_address(&self, id: &str, rotate: bool) -> Result<Option<(Value, String)>> {
        let tx = self.0.unchecked_transaction()?;
        let Some((endpoint, raw)) = tx
            .query_row(
                "SELECT endpoint,definition FROM webhook_definitions WHERE id=?",
                [id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
        else {
            return Ok(None);
        };
        let mut hook: Value = serde_json::from_str(&raw)?;
        let secret = if rotate {
            let secret = self.rotate_webhook_credential(&endpoint)?;
            hook["updatedAt"] = json!(chrono::Utc::now().timestamp_millis());
            tx.execute(
                "UPDATE webhook_definitions SET definition=? WHERE id=?",
                params![hook.to_string(), id],
            )?;
            secret
        } else {
            self.current_webhook_secret(&endpoint)?
        };
        tx.commit()?;
        Ok(Some((hook, secret)))
    }

    pub fn receive_webhook_delivery(
        &self,
        endpoint: &str,
        secret: &str,
        delivery: &crate::webhook_ingress::Delivery,
    ) -> Result<Value> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if !self.authorize_webhook(endpoint, secret)? {
            return Err("Invalid webhook URL or secret".into());
        }
        let raw: String = tx.query_row(
            "SELECT definition FROM webhook_definitions WHERE endpoint=?",
            [endpoint],
            |r| r.get(0),
        )?;
        Self::dispatch_webhook(tx, serde_json::from_str(&raw)?, delivery, false)
    }

    pub fn test_webhook(&self, id: &str, payload: Value) -> Result<Option<Value>> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let Some(raw) = tx
            .query_row(
                "SELECT definition FROM webhook_definitions WHERE id=?",
                [id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        else {
            return Ok(None);
        };
        let hook: Value = serde_json::from_str(&raw)?;
        if hook["delivery"] == "post" && hook["groupId"].is_string() {
            return Err("a room webhook posts through its webhook URL, not the test button".into());
        }
        let delivery = crate::webhook_ingress::Delivery {
            event_name: Some(
                hook["eventTypes"][0]
                    .as_str()
                    .unwrap_or("openmaus.test")
                    .to_owned(),
            ),
            delivery_id: Some(format!("test-{}", uuid::Uuid::new_v4())),
            content_type: "application/json".into(),
            user_agent: Some("NexMind webhook tester".into()),
            payload,
        };
        Self::dispatch_webhook(tx, hook, &delivery, true).map(Some)
    }

    fn dispatch_webhook(
        tx: rusqlite::Transaction<'_>,
        hook: Value,
        delivery: &crate::webhook_ingress::Delivery,
        by_person: bool,
    ) -> Result<Value> {
        let event = delivery.event_name.as_deref();
        let reason = if hook["eventTypes"]
            .as_array()
            .is_some_and(|types| !types.is_empty() && !types.iter().any(|v| v.as_str() == event))
        {
            Some(event.map_or_else(
                || "Event type is missing".into(),
                |name| format!("Event type “{name}” is not enabled"),
            ))
        } else if by_person {
            None
        } else {
            let fields = hook["payloadFilter"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect::<Vec<_>>();
            crate::webhook_filter::unmatched_field(&fields, &delivery.payload)
                .map(|field| format!("Field “{field}” does not match the payload filter"))
        };
        let id = delivery
            .delivery_id
            .as_deref()
            .map(|id| limit(id, 200))
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let text = match &delivery.payload {
            Value::String(text) => text.clone(),
            value => serde_json::to_string_pretty(value)?,
        };
        let preview = limit(&text.split_whitespace().collect::<Vec<_>>().join(" "), 2000);
        let now = chrono::Utc::now().timestamp_millis();
        let hook_id = hook["id"].as_str().ok_or("invalid webhook id")?;
        let mut attempt = json!({"id":uuid::Uuid::new_v4().to_string(),"webhookId":hook_id,
            "receivedAt":now,"statusCode":202,"deliveryId":id,"preview":preview});
        if let Some(event) = event {
            attempt["eventName"] = json!(limit(event, 200));
        }
        if !by_person && hook["enabled"] == false {
            let reason = "This webhook is paused";
            attempt["outcome"] = json!("rejected");
            attempt["statusCode"] = json!(409);
            attempt["reason"] = json!(reason);
            if delivery
                .delivery_id
                .as_deref()
                .is_none_or(|id| id.trim().is_empty())
            {
                attempt.as_object_mut().unwrap().remove("deliveryId");
            }
            Self::save_webhook_attempt(&tx, hook_id, &attempt)?;
            tx.commit()?;
            return Err(reason.into());
        }
        let mut receipt = json!({"deliveryId":id,"duplicate":false});
        if let Some(reason) = reason {
            attempt["outcome"] = json!("ignored");
            attempt["reason"] = json!(reason);
            receipt["ignored"] = json!(true);
        } else {
            tx.execute(
                "DELETE FROM webhook_deliveries WHERE received<? AND NOT EXISTS
                (SELECT 1 FROM routine_runs WHERE id=webhook_deliveries.run AND finished IS NULL)",
                [now - 604_800_000],
            )?;
            let existing = tx
                .query_row(
                    "SELECT run FROM webhook_deliveries WHERE webhook=? AND delivery=?",
                    params![hook_id, id],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?;
            let run = if let Some(run) = existing {
                receipt["duplicate"] = json!(true);
                attempt["outcome"] = json!("duplicate");
                attempt["reason"] = json!("Duplicate delivery ignored");
                run
            } else {
                if hook["runOn"] != "maus" || hook["delivery"] == "post" {
                    return Err("unsupported webhook destination".into());
                }
                let pending: i64 = tx.query_row(
                    "SELECT count(*) FROM webhook_deliveries d JOIN routine_runs r ON r.id=d.run
                    WHERE d.webhook=? AND r.finished IS NULL",
                    [hook_id],
                    |r| r.get(0),
                )?;
                if pending >= hook["maxPendingRuns"].as_i64().unwrap_or(3) {
                    return Err("webhook unfinished task limit reached".into());
                }
                let bot: i64 = hook["botId"]
                    .as_str()
                    .ok_or("invalid webhook bot")?
                    .parse()?;
                let name = hook["name"].as_str().ok_or("invalid webhook name")?;
                let recent: i64 = tx.query_row(
                    "SELECT count(*) FROM webhook_deliveries WHERE webhook=? AND received>?",
                    params![hook_id, now - 60_000],
                    |r| r.get(0),
                )?;
                if recent >= 10 {
                    return Err("Webhook rate limit exceeded".into());
                }
                let receipt_count: i64 = tx.query_row(
                    "SELECT count(*) FROM webhook_deliveries WHERE received>=?",
                    [now - 604_800_000],
                    |r| r.get(0),
                )?;
                if receipt_count >= 20_000 {
                    return Err("Webhook retry history is full; try again later".into());
                }
                let configured = hook["prompt"].as_str().unwrap_or("");
                let prompt = event_prompt::prompt(name, configured, delivery, &id, now, &text);
                let run = tx.query_row(
                    "INSERT INTO routine_runs(bot,name,prompt,trigger,scheduled,created,status)
                    VALUES(?1,?2,?3,'webhook',?4,?4,'queued') RETURNING id",
                    params![bot, name, prompt, now],
                    |r| r.get(0),
                )?;
                let previous = if hook["sameConversation"] == true {
                    tx.query_row("SELECT r.thread FROM webhook_run_sources s JOIN routine_runs r ON r.id=s.run
                        WHERE s.webhook=? AND r.bot=? ORDER BY r.id DESC LIMIT 1",params![hook_id,bot],|row|row.get::<_,Option<i64>>(0)).optional()?.flatten()
                } else {
                    None
                };
                let title = crate::tasks::task_title(&format!("{name} · Results"));
                let earlier = tx.query_row(
                    "SELECT d.thread FROM webhook_run_sources s JOIN routine_runs r ON r.id=s.run
                     JOIN routine_run_destinations d ON d.run=r.id WHERE s.webhook=? AND r.bot=?
                     ORDER BY r.id DESC LIMIT 1", params![hook_id,bot], |r|r.get::<_,i64>(0),
                ).optional()?;
                let kept = if let Some(thread) = earlier {
                    tx.query_row(
                        "SELECT id FROM direct_threads WHERE id=? AND bot=?
                        AND (title=? OR substr(title,-10)=' · Results')
                        AND NOT EXISTS(SELECT 1 FROM routine_runs WHERE thread=direct_threads.id)",
                        params![thread, bot, title],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?
                } else {
                    None
                };
                let destination = match kept {
                    Some(thread) => thread,
                    None => crate::tasks::insert_task(&tx, bot, &title)?,
                };
                tx.execute(
                    "INSERT INTO routine_run_destinations(run,thread) VALUES(?,?)",
                    params![run, destination],
                )?;
                crate::routines::queue_run(&tx, bot, name, &prompt, run, previous)?;
                tx.execute("INSERT INTO webhook_run_sources(run,webhook,delivery,by_person) VALUES(?,?,?,?)",
                    params![run,hook_id,id,by_person])?;
                tx.execute(
                    "INSERT INTO webhook_deliveries VALUES(?,?,?,?)",
                    params![hook_id, id, run, now],
                )?;
                tx.execute("UPDATE webhook_definitions SET definition=json_set(definition,'$.lastReceivedAt',?2,
                    '$.deliveryCount',json_extract(definition,'$.deliveryCount')+1) WHERE id=?1",params![hook_id,now])?;
                attempt["outcome"] = json!("accepted");
                run
            };
            receipt["runId"] = json!(run.to_string());
            attempt["runId"] = receipt["runId"].clone();
        }
        Self::save_webhook_attempt(&tx, hook_id, &attempt)?;
        tx.commit()?;
        Ok(receipt)
    }

    fn save_webhook_attempt(
        tx: &rusqlite::Transaction<'_>,
        hook_id: &str,
        attempt: &Value,
    ) -> rusqlite::Result<()> {
        tx.execute(
            "INSERT INTO webhook_attempts VALUES(?,?)",
            params![hook_id, attempt.to_string()],
        )?;
        tx.execute("DELETE FROM webhook_attempts WHERE rowid <= (SELECT rowid FROM webhook_attempts ORDER BY rowid DESC LIMIT 1 OFFSET 2000)",[])?;
        Ok(())
    }

    pub fn recent_webhook_calls(&self, id: &str) -> rusqlite::Result<Vec<Value>> {
        let mut stmt = self.0.prepare_cached(
            "SELECT attempt FROM webhook_attempts WHERE webhook=?
            ORDER BY json_extract(attempt,'$.receivedAt') DESC,rowid DESC LIMIT 30",
        )?;
        stmt.query_map([id], |r| r.get::<_, String>(0))?
            .map(|r| {
                serde_json::from_str(&r?).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })
            })
            .collect()
    }

    pub fn last_webhook_sample(&self, id: &str) -> rusqlite::Result<Option<(i64, String)>> {
        self.0.query_row("SELECT received,preview FROM (
            SELECT json_extract(attempt,'$.receivedAt') AS received,json_extract(attempt,'$.preview') AS preview,
                0 AS fallback,rowid AS sequence FROM webhook_attempts
            WHERE webhook=?1 AND json_extract(attempt,'$.outcome')!='rejected'
            UNION ALL SELECT json_extract(definition,'$.verificationSample.receivedAt'),
                json_extract(definition,'$.verificationSample.preview'),1,0 FROM webhook_definitions WHERE id=?1)
            WHERE length(preview)>0 ORDER BY fallback,received DESC,sequence LIMIT 1",
            [id], |row| Ok((row.get(0)?,row.get(1)?))).optional()
    }

    pub fn webhook_attempts(&self) -> Result<Vec<Value>> {
        let mut stmt = self
            .0
            .prepare("SELECT attempt FROM webhook_attempts ORDER BY rowid")?;
        stmt.query_map([], |r| r.get::<_, String>(0))?
            .map(|r| Ok(serde_json::from_str(&r?)?))
            .collect()
    }

    pub fn delete_webhook(&self, id: &str) -> rusqlite::Result<bool> {
        let tx = self.0.unchecked_transaction()?;
        let now = chrono::Utc::now().timestamp_millis();
        let moved = tx.execute(
            "INSERT INTO deleted_webhooks
            SELECT d.id,d.endpoint,c.bot,d.definition,c.digest,c.sealed,?2
            FROM webhook_definitions d JOIN webhook_credentials c USING(endpoint) WHERE d.id=?1",
            params![id, now],
        )?;
        if moved == 0 {
            return Ok(false);
        }
        cancel_queued(
            &tx,
            id,
            "The webhook was deleted before this delivery started",
        )?;
        tx.execute("DELETE FROM webhook_credentials WHERE endpoint=(SELECT endpoint FROM deleted_webhooks WHERE id=?)",[id])?;
        tx.execute(
            "DELETE FROM deleted_webhooks WHERE deleted_at < ? OR rowid NOT IN
            (SELECT rowid FROM deleted_webhooks ORDER BY deleted_at DESC,rowid DESC LIMIT 50)",
            [now - 604_800_000],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn restore_webhook(&self, id: &str) -> rusqlite::Result<bool> {
        let tx = self.0.unchecked_transaction()?;
        let now = chrono::Utc::now().timestamp_millis();
        let restored = tx.execute(
            "INSERT INTO webhook_credentials(endpoint,bot,digest,sealed)
            SELECT endpoint,bot,digest,sealed FROM deleted_webhooks
            WHERE id=?1 AND deleted_at>=?2 AND bot IN (SELECT id FROM visible_bots)",
            params![id, now - 604_800_000],
        )?;
        if restored == 0 {
            return Ok(false);
        }
        tx.execute("INSERT INTO webhook_definitions(id,endpoint,definition)
            SELECT id,endpoint,json_set(definition,'$.updatedAt',?2) FROM deleted_webhooks WHERE id=?1",params![id,now])?;
        tx.execute("DELETE FROM deleted_webhooks WHERE id=?", [id])?;
        tx.commit()?;
        Ok(true)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_sample_survives_more_than_thirty_rejections() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Workspace::open(&dir.path().join("samples.db"))?;
        let bot = db.create_bot("Reader")?;
        let (hook, _) =
            db.create_webhook(json!({"botId":bot.to_string(),"name":"Desk","prompt":"Review"}))?;
        let id = hook["id"].as_str().unwrap();
        db.0.execute(
            "UPDATE webhook_definitions SET definition=json_set(definition,'$.verificationSample',
            json_object('preview','example','receivedAt',1)) WHERE id=?",
            [id],
        )?;
        assert_eq!(db.last_webhook_sample(id)?, Some((1, "example".into())));
        let tx = db.0.unchecked_transaction()?;
        for at in 2..36 {
            let outcome = match at {
                2 => "accepted",
                3 => "duplicate",
                _ => "rejected",
            };
            Workspace::save_webhook_attempt(
                &tx,
                id,
                &json!({"receivedAt":at,"preview":at.to_string(),"outcome":outcome}),
            )?;
        }
        tx.commit()?;
        assert_eq!(db.recent_webhook_calls(id)?.len(), 30);
        assert_eq!(db.last_webhook_sample(id)?, Some((3, "3".into())));
        Ok(())
    }

    #[test]
    fn paused_receiver_records_rejection_but_person_test_runs() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("paused.db");
        let db = Workspace::open(&path)?;
        let bot = db.create_bot("Reader")?;
        let (hook, secret) = db.create_webhook(
            json!({"botId":bot.to_string(),"name":"Desk","prompt":"Review ticket",
            "enabled":false,"eventTypes":["desk.updated"],"payloadFilter":{"ticket":"42"}}),
        )?;
        let incoming = crate::webhook_ingress::Delivery {
            delivery_id: Some("retry".into()),
            event_name: Some("desk.updated".into()),
            content_type: "application/json".into(),
            user_agent: None,
            payload: json!({"ticket":"42"}),
        };
        let endpoint = hook["endpointId"].as_str().unwrap();
        let id = hook["id"].as_str().unwrap();
        assert_eq!(
            db.receive_webhook_delivery(endpoint, &secret, &incoming)
                .unwrap_err()
                .to_string(),
            "This webhook is paused"
        );
        drop(db);
        let db = Workspace::open(&path)?;
        let rejected = &db.webhook_attempts()?[0];
        assert_eq!(rejected["outcome"], "rejected");
        assert_eq!(rejected["statusCode"], 409);
        assert_eq!(rejected["deliveryId"], "retry");
        assert!(rejected.get("runId").is_none());
        let manual = db
            .test_webhook(id, json!({"event":"openmaus.test"}))?
            .unwrap();
        assert!(manual["runId"].is_string());
        assert_eq!(db.webhook_attempts()?[0]["eventName"], "desk.updated");
        assert_eq!(db.webhook_definitions()?[0]["enabled"], false);
        db.update_webhook(id, json!({"enabled":true}))?;
        let retried = db.receive_webhook_delivery(endpoint, &secret, &incoming)?;
        assert_eq!(retried["duplicate"], false);
        assert_ne!(retried["runId"], manual["runId"]);
        Ok(())
    }

    #[test]
    fn webhook_reports_reuse_results_until_the_person_renames_the_task() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("events.db");
        let db = Workspace::open(&path)?;
        let bot = db.create_bot("Reader")?;
        let (hook, secret) =
            db.create_webhook(json!({"botId":bot.to_string(),"name":"Door","prompt":"Review"}))?;
        drop(db);
        let mut targets = Vec::new();
        for i in 0..3 {
            let mut db = Workspace::open(&path)?;
            let event = crate::webhook_ingress::Delivery {
                delivery_id: Some(format!("event-{i}")),
                event_name: None,
                content_type: "application/json".into(),
                user_agent: None,
                payload: json!({"door":"open"}),
            };
            let receipt =
                db.receive_webhook_delivery(hook["endpointId"].as_str().unwrap(), &secret, &event)?;
            let (task,target) = db.0.query_row(
                "SELECT r.thread,d.thread FROM routine_runs r JOIN routine_run_destinations d ON d.run=r.id WHERE r.id=?",
                [receipt["runId"].as_str().unwrap()],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?)))?;
            assert_ne!(task, target);
            assert_eq!(
                db.visible_title(crate::history::Thread::Bot(target))?
                    .as_deref(),
                Some("Door · Results")
            );
            let crate::jobs::QueueClaim::Started(turn) = db.claim_direct_queue(task)? else {
                panic!("missing webhook turn")
            };
            let anchor = db.latest_message(crate::history::Thread::Bot(task))?;
            db.end_turn(turn, anchor, crate::jobs::End::Completed, "Door opened")?;
            db.routine_tick(5)?;
            assert_eq!(db.0.query_row("SELECT m.bot FROM routine_reports p JOIN direct_messages m ON m.id=p.message WHERE p.run=?",
                [receipt["runId"].as_str().unwrap()],|r|r.get::<_,i64>(0))?, target);
            assert_eq!(
                db.receive_webhook_delivery(hook["endpointId"].as_str().unwrap(), &secret, &event)?
                    ["duplicate"],
                true
            );
            if i == 1 {
                db.rename_task(bot, target, "My notes")?;
            }
            targets.push(target);
        }
        assert_eq!(targets[0], targets[1]);
        assert_ne!(targets[1], targets[2]);
        Ok(())
    }
    #[test]
    fn webhook_run_and_person_message_get_separate_turns() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Workspace::open(&dir.path().join("queue.sqlite"))?;
        let bot = db.create_bot("Writer")?;
        let (hook, secret) =
            db.create_webhook(json!({"name":"Door","botId":bot.to_string(),"prompt":"Review"}))?;
        let delivery = crate::webhook_ingress::Delivery {
            delivery_id: Some("first".into()),
            event_name: None,
            content_type: "application/json".into(),
            user_agent: None,
            payload: json!({}),
        };
        let receipt =
            db.receive_webhook_delivery(hook["endpointId"].as_str().unwrap(), &secret, &delivery)?;
        let thread: i64 = db.0.query_row(
            "SELECT thread FROM routine_runs WHERE id=?",
            [receipt["runId"].as_str().unwrap()],
            |row| row.get(0),
        )?;
        db.0.execute(
            "INSERT INTO bot_queue(bot,body) VALUES(?, 'personal follow-up')",
            [thread],
        )?;
        assert!(db.dispatch_bot_queue(thread)?);
        let pending: String =
            db.0.query_row("SELECT body FROM bot_queue WHERE bot=?", [thread], |row| {
                row.get(0)
            })?;
        assert_eq!(pending, "personal follow-up");
        Ok(())
    }

    #[test]
    fn ignored_attempts_survive_restart_and_are_removed_with_the_hook() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.sqlite3");
        let db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let (hook, secret) = db
            .create_webhook(json!({"name":"Door","prompt":"","botId":bot.to_string(),
            "eventTypes":["ring"],"payloadFilter":{"door.state":"open"}}))?;
        let endpoint = hook["endpointId"].as_str().unwrap();
        let mut delivery = crate::webhook_ingress::Delivery {
            event_name: None,
            delivery_id: Some("retry".into()),
            payload: json!({"door":{"state":"shut"}}),
            content_type: "application/json".into(),
            user_agent: None,
        };
        assert!(
            db.receive_webhook_delivery(endpoint, "wrong", &delivery)
                .is_err()
        );
        assert!(db.webhook_attempts()?.is_empty());
        assert_eq!(
            db.receive_webhook_delivery(endpoint, &secret, &delivery)?["ignored"],
            true
        );
        delivery.event_name = Some("ring".into());
        assert_eq!(
            db.receive_webhook_delivery(endpoint, &secret, &delivery)?["deliveryId"],
            "retry"
        );
        delivery.payload["door"]["state"] = json!("Open");
        let accepted = db.receive_webhook_delivery(endpoint, &secret, &delivery)?;
        assert_eq!(accepted["duplicate"], false);
        drop(db);
        let mut db = Workspace::open(&path)?;
        let rows = db.webhook_attempts()?;
        assert_eq!(rows.len(), 3);
        let retry = db.receive_webhook_delivery(endpoint, &secret, &delivery)?;
        assert_eq!(retry["duplicate"], true);
        assert_eq!(retry["runId"], accepted["runId"]);
        let count = || {
            db.0.query_row(
                "SELECT count(*) FROM routine_runs WHERE trigger='webhook'",
                [],
                |r| r.get::<_, i64>(0),
            )
        };
        assert_eq!(count()?, 1);
        let (other, other_secret) = db.create_webhook(
            json!({"botId":bot.to_string(),"name":"Other","prompt":"Review the event"}),
        )?;
        let separate = db.receive_webhook_delivery(
            other["endpointId"].as_str().unwrap(),
            &other_secret,
            &delivery,
        )?;
        assert_eq!(separate["duplicate"], false);
        assert_ne!(separate["runId"], accepted["runId"]);
        assert_eq!(count()?, 2);
        delivery.delivery_id = Some("already-running".into());
        let active = db.receive_webhook_delivery(endpoint, &secret, &delivery)?;
        let thread = db.0.query_row(
            "SELECT thread FROM routine_runs WHERE id=?",
            [active["runId"].as_str().unwrap()],
            |r| r.get::<_, i64>(0),
        )?;
        assert!(db.dispatch_bot_queue(thread)?);
        let run = db.start_turn(
            crate::history::Thread::Bot(thread),
            crate::room::Turn::single(bot),
        )?;
        let hook_id = hook["id"].as_str().unwrap();
        db.update_webhook(hook_id, json!({"enabled":false}))?;
        let history = db.routine_history(Default::default())?;
        let find = |id: &Value| {
            history["runs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == *id)
                .unwrap()
        };
        assert_eq!(find(&accepted["runId"])["status"], "cancelled");
        assert_eq!(
            find(&accepted["runId"])["error"],
            "The webhook was paused before this delivery started"
        );
        assert_eq!(find(&active["runId"])["status"], "running");
        assert_eq!(find(&separate["runId"])["status"], "queued");
        db.end_turn(run, Some(1), crate::jobs::End::Completed, "finished")?;
        assert_eq!(rows[0]["reason"], "Event type is missing");
        assert_eq!(
            rows[1]["reason"],
            "Field “door.state” does not match the payload filter"
        );
        db.delete_webhook(hook["id"].as_str().unwrap())?;
        assert_eq!(db.webhook_attempts()?.len(), 1);
        db.delete_webhook(other["id"].as_str().unwrap())?;
        let history = db.routine_history(Default::default())?;
        assert!(
            history["runs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["id"] == separate["runId"]
                    && r["error"] == "The webhook was deleted before this delivery started")
        );
        Ok(())
    }

    #[test]
    fn deletion_revokes_only_one_address_and_undo_preserves_it() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.sqlite3");
        let db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let input = json!({"botId":bot.to_string(),"name":"Delivery","prompt":""});
        let (hook, secret) = db.create_webhook(input.clone())?;
        let (other, other_secret) = db.create_webhook(input)?;
        let id = hook["id"].as_str().unwrap();
        let endpoint = hook["endpointId"].as_str().unwrap();
        assert!(db.delete_webhook(id)?);
        assert!(!db.delete_webhook(id)?);
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.webhook_definitions()?, vec![other.clone()]);
        assert!(!db.authorize_webhook(endpoint, &secret)?);
        assert!(db.authorize_webhook(other["endpointId"].as_str().unwrap(), &other_secret)?);
        assert!(db.restore_webhook(id)?);
        assert!(!db.restore_webhook(id)?);
        assert!(db.authorize_webhook(endpoint, &secret)?);
        assert!(db.delete_webhook(id)?);
        db.0.execute("UPDATE deleted_webhooks SET deleted_at=0", [])?;
        assert!(!db.restore_webhook(id)?);
        assert!(!db.authorize_webhook(endpoint, &secret)?);
        Ok(())
    }

    #[test]
    fn new_definition_and_secret_commit_together() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.sqlite3");
        let db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let input = json!({"name":" Doorbell ","botId":bot.to_string(),"prompt":" Read this ","eventTypes":[" issue ","issue"],"payloadFilter":{" z ":" ready ","a":"ok"}});
        db.0.execute_batch("CREATE TEMP TRIGGER reject_definition BEFORE INSERT ON webhook_definitions BEGIN SELECT raise(ABORT,'simulated write failure'); END;")?;
        assert!(db.create_webhook(input.clone()).is_err());
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM webhook_credentials", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        db.0.execute_batch("DROP TRIGGER reject_definition")?;
        let (created, secret) = db.create_webhook(input)?;
        let id = created["id"].as_str().unwrap();
        db.0.execute_batch("CREATE TEMP TRIGGER reject_rotation BEFORE UPDATE ON webhook_definitions BEGIN SELECT raise(ABORT,'simulated write failure'); END;")?;
        assert!(db.webhook_address(id, true).is_err());
        assert_eq!(db.webhook_address(id, false)?.unwrap().1, secret);
        db.0.execute_batch("DROP TRIGGER reject_rotation")?;
        assert_eq!(created["runOn"], "maus");
        assert_eq!(created["eventTypes"], json!(["issue"]));
        assert_eq!(
            created["payloadFilter"]
                .as_object()
                .unwrap()
                .keys()
                .next()
                .unwrap(),
            "z"
        );
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.webhook_definitions()?, vec![created.clone()]);
        assert!(db.authorize_webhook(created["endpointId"].as_str().unwrap(), &secret)?);
        Ok(())
    }
}
