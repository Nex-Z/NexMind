use crate::{Workspace, history::Thread};
use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::sync::OnceLock;

pub(crate) fn initialize(tx: &Transaction) -> Result<()> {
    for (table, messages) in [
        ("dm_questions", "messages"),
        ("room_questions", "channel_messages"),
    ] {
        tx.execute_batch(&format!("CREATE TABLE IF NOT EXISTS {table}(
            message INTEGER PRIMARY KEY REFERENCES {messages}(id) ON DELETE CASCADE,
            request TEXT NOT NULL,suggestion TEXT,answer TEXT,state TEXT NOT NULL DEFAULT 'open',copied INTEGER NOT NULL DEFAULT 0,
            created INTEGER NOT NULL DEFAULT(CAST(unixepoch('subsec')*1000 AS INTEGER)),CHECK(state IN ('open','answered','dismissed','replaced')))"))?;
        if !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?) WHERE name='question_request')",
            [table],
            |row| row.get::<_, bool>(0),
        )? {
            tx.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN question_request TEXT CHECK(question_request IS NULL OR json_valid(question_request))"))?;
        }
    }
    tx.execute_batch("CREATE INDEX IF NOT EXISTS questions_by_request ON dm_questions(request);
        CREATE INDEX IF NOT EXISTS open_questions ON dm_questions(message) WHERE state='open' AND copied=0;
        CREATE INDEX IF NOT EXISTS room_questions_by_request ON room_questions(request);
        CREATE INDEX IF NOT EXISTS open_room_questions ON room_questions(message) WHERE state='open' AND copied=0;
        CREATE TABLE IF NOT EXISTS provider_questions(run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,call TEXT NOT NULL,dm INTEGER UNIQUE REFERENCES dm_questions(message) ON DELETE CASCADE,room INTEGER UNIQUE REFERENCES room_questions(message) ON DELETE CASCADE,PRIMARY KEY(run,call),CHECK((dm IS NULL)<>(room IS NULL)));
        CREATE TABLE IF NOT EXISTS queued_question_answers(line INTEGER PRIMARY KEY REFERENCES bot_queue(id) ON DELETE CASCADE,message INTEGER NOT NULL REFERENCES dm_questions(message) ON DELETE CASCADE);
        CREATE TABLE IF NOT EXISTS channel_answer_queue(line INTEGER PRIMARY KEY REFERENCES channel_queue(id) ON DELETE CASCADE,bot INTEGER NOT NULL REFERENCES bots(id));
        CREATE TABLE IF NOT EXISTS service_room_answers(line INTEGER PRIMARY KEY REFERENCES channel_answer_queue(line) ON DELETE CASCADE);")
}

#[derive(Clone)]
pub struct Question {
    pub question_request: Option<Value>,
    pub request: String,
    pub suggestion: Option<String>,
    pub answer: Option<String>,
    pub state: String,
    pub copied: bool,
}
const ANSWER_PREAMBLE: &str = "The user answered your questions.\n\n";
const JSON_ANSWERS: &str = "Answers (JSON):\n";

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AskOption {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AskQuestion {
    pub question: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub multi_select: bool,
    pub options: Vec<AskOption>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom: Option<bool>,
}

fn capped_text(value: &Value, limit: usize) -> Option<String> {
    let text = value.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    let mut remaining = limit;
    let end = text
        .char_indices()
        .find_map(|(i, ch)| {
            if ch.len_utf16() > remaining {
                Some(i)
            } else {
                remaining -= ch.len_utf16();
                None
            }
        })
        .unwrap_or(text.len());
    Some(text[..end].trim_end().to_owned())
}

/// Normalize the provider's ask tool arguments before storing or displaying them.
pub fn parse_ask_questions(input: &Value) -> Vec<AskQuestion> {
    let Some(rows) = input["questions"].as_array() else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let question = capped_text(&row["question"], 8000)?;
            let mut options = Vec::<AskOption>::new();
            for item in row["options"].as_array().into_iter().flatten() {
                let Some(label) = capped_text(
                    if item.is_string() {
                        item
                    } else {
                        &item["label"]
                    },
                    120,
                ) else {
                    continue;
                };
                if options.iter().any(|o| o.label == label) {
                    continue;
                }
                options.push(AskOption {
                    label,
                    description: capped_text(&item["description"], 400),
                });
                if options.len() == 12 {
                    break;
                }
            }
            Some(AskQuestion {
                question,
                header: capped_text(&row["header"], 120),
                multi_select: row["multiSelect"] == true,
                custom: (!options.is_empty() && row["custom"] == false).then_some(false),
                options,
            })
        })
        .take(6)
        .collect()
}

/// Encode a card submission in display order for the provider's tool result.
pub fn format_question_answers<'a>(
    questions: impl IntoIterator<Item = (&'a str, &'a [String])>,
) -> String {
    let pairs: Vec<_> = questions
        .into_iter()
        .filter_map(|(question, values)| {
            let answer = values
                .iter()
                .map(|v| v.trim())
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            (!answer.is_empty()).then_some((question, answer))
        })
        .collect();
    if pairs.is_empty() {
        return String::new();
    }
    if pairs
        .iter()
        .any(|(q, a)| q.contains(['\r', '\n']) || a.contains(['\r', '\n']))
    {
        return format!(
            "{ANSWER_PREAMBLE}{JSON_ANSWERS}{}",
            serde_json::to_string(&pairs).expect("strings serialize")
        );
    }
    let blocks = pairs
        .iter()
        .map(|(q, a)| format!("Q: {q}\nA: {a}"))
        .collect::<Vec<_>>()
        .join("\n\n");
    format!("{ANSWER_PREAMBLE}{blocks}")
}

/// Recover answers for each question in card order. Repeated prompts cannot
/// identify an individual slot in either wire representation.
pub fn answers_by_question(questions: &[&str], answer: &str) -> Vec<Option<String>> {
    let mut slots = vec![None; questions.len()];
    let mut assign = |asked: &str, value: &str| {
        let mut matches = questions.iter().enumerate().filter(|(_, q)| **q == asked);
        if let Some((index, _)) = matches.next()
            && matches.next().is_none()
            && !value.trim().is_empty()
        {
            slots[index] = Some(value.to_owned());
        }
    };
    let body = answer.strip_prefix(ANSWER_PREAMBLE).unwrap_or(answer);
    if let Some(payload) = answer
        .strip_prefix(ANSWER_PREAMBLE)
        .and_then(|s| s.strip_prefix(JSON_ANSWERS))
    {
        if let Ok(pairs) = serde_json::from_str::<Vec<[String; 2]>>(payload) {
            for [q, a] in pairs {
                assign(&q, &a);
            }
        }
        return slots;
    }
    let mut structured = false;
    for (i, block) in body.split("\n\nQ: ").enumerate() {
        let block = if i == 0 {
            let Some(block) = block.strip_prefix("Q: ") else {
                continue;
            };
            block
        } else {
            block
        };
        if let Some((q, a)) = block.split_once("\nA: ") {
            structured = true;
            assign(q.trim(), a.trim());
        }
    }
    if !structured && slots.len() == 1 && !body.trim().is_empty() {
        slots[0] = Some(body.trim().to_owned());
    }
    slots
}

impl Question {
    pub fn answer_summary(question: &str, answer: &str) -> String {
        let values = answers_by_question(&[question], answer);
        values[0]
            .as_deref()
            .unwrap_or_else(|| answer.strip_prefix(ANSWER_PREAMBLE).unwrap_or(answer))
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }
    pub fn open(&self) -> bool {
        self.state == "open" && !self.copied
    }
    pub fn wire(&self, text: &str) -> Value {
        let mut v = json!({"title":"Your bot has a question","subtitle":text,"options":self.suggestion.iter().collect::<Vec<_>>(),
            "requestId":self.request,"requestType":"question"});
        if let Some(data) = &self.question_request {
            v["questionRequest"] = data.clone();
            let questions = parse_ask_questions(data);
            v["options"] = match questions.as_slice() {
                [q] if !q.multi_select && q.options.len() >= 2 => {
                    json!(q.options.iter().map(|o| &o.label).collect::<Vec<_>>())
                }
                _ => json!([]),
            };
        }
        match self.state.as_str() {
            "answered" | "dismissed" => {
                v["answered"] = json!("answer");
                v["answeredText"] = json!(self.answer);
                if self.state == "dismissed" {
                    v["dismissed"] = json!(true);
                }
            }
            "replaced" => {
                v["answered"] = json!("unavailable");
                v["dismissed"] = json!(true);
            }
            _ => {}
        }
        v
    }
}
pub(crate) struct Asked<'a> {
    pub before: &'a str,
    pub question: &'a str,
    pub suggestion: Option<&'a str>,
}
pub(crate) fn parse(body: &str) -> Option<Asked<'_>> {
    let body = body.trim_end();
    let last = body.rsplit('\n').next()?.trim();
    let head = if last
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("Default:"))
    {
        body.strip_suffix(last)?.trim_end()
    } else {
        body
    };
    let marker = head.rsplit('\n').next()?.trim_start();
    if !marker.get(..12)?.eq_ignore_ascii_case("NEEDS INPUT:") {
        return None;
    }
    let pos = head.len() - marker.len();
    let remaining = body[pos + 12..].trim();
    static DEFAULT: OnceLock<regex::Regex> = OnceLock::new();
    let pattern =
        DEFAULT.get_or_init(|| regex::Regex::new(r"(?i)\bdefault:\s*(\S[^\r\n]*)").unwrap());
    let (question, suggestion) = match pattern.captures(remaining) {
        Some(m) if m.get(0)?.start() > 0 => (
            remaining[..m.get(0)?.start()].trim(),
            Some(m.get(1)?.as_str().trim()),
        ),
        _ => (remaining, None),
    };
    let absent = question
        .trim_end_matches(['.', '!', '。', '！'])
        .to_lowercase();
    if [
        "",
        "none",
        "nothing",
        "n/a",
        "nil",
        "-",
        "—",
        "无",
        "無",
        "没有",
        "沒有",
        "无需",
        "暂无",
        "なし",
        "없음",
        "нет",
        "ninguna",
        "ninguno",
        "nada",
        "aucune",
        "aucun",
        "rien",
        "keine",
        "nichts",
        "nenhuma",
        "nenhum",
        "không",
        "ไม่มี",
    ]
    .contains(&absent.as_str())
    {
        return None;
    }
    Some(Asked {
        before: body[..pos].trim_end(),
        question,
        suggestion,
    })
}
pub(crate) fn record_reply(
    tx: &Transaction,
    thread: i64,
    anchor: Option<i64>,
    body: &str,
) -> Result<i64> {
    let append = |parent, text| crate::branches::insert_anchored_reply(tx, thread, parent, text);
    let Some(asked) = parse(body) else {
        return append(anchor, body);
    };
    record_question(tx, thread, anchor, asked)
}

pub(crate) fn record_question(
    tx: &Transaction,
    thread: i64,
    anchor: Option<i64>,
    asked: Asked<'_>,
) -> Result<i64> {
    let append = |parent, text| crate::branches::insert_anchored_reply(tx, thread, parent, text);
    let parent = if asked.before.is_empty() {
        anchor
    } else {
        Some(append(anchor, asked.before)?)
    };
    let message = append(parent, asked.question)?;
    tx.execute("UPDATE dm_questions SET state='replaced' WHERE copied=0 AND state='open'
        AND message IN (WITH RECURSIVE ancestors(id) AS (SELECT ? UNION ALL SELECT e.parent FROM ancestors a JOIN dm_edges e ON e.message=a.id WHERE e.parent IS NOT NULL) SELECT id FROM ancestors)",[message])?;
    tx.execute("INSERT INTO dm_questions(message,request,suggestion) VALUES(?,'needs-input-'||lower(hex(randomblob(16))),?)",params![message,asked.suggestion])?;
    Ok(message)
}

impl Workspace {
    pub fn open_run_question(&mut self, run: i64, call: &str, arguments: &Value) -> Result<String> {
        let questions = parse_ask_questions(arguments);
        let first = questions
            .first()
            .filter(|_| !call.trim().is_empty())
            .ok_or(rusqlite::Error::InvalidQuery)?;
        let summary = match questions.len() {
            1 => first.question.clone(),
            2 => format!("{} (+1 more question)", first.question),
            n => format!("{} (+{} more questions)", first.question, n - 1),
        };
        let data = json!({"version":1,"questions":questions}).to_string();
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (wire,bot):(String,i64)=tx.query_row("SELECT j.thread,j.bot FROM job_runs j JOIN visible_bots b ON b.id=j.bot WHERE j.id=?1 AND j.finished IS NULL AND NOT EXISTS(SELECT 1 FROM run_stops WHERE run=?1)",[run],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let thread = Thread::from_wire(&wire).ok_or(rusqlite::Error::InvalidQuery)?;
        let request = format!("ask-{run}-{call}");
        let table = thread.question_table();
        if let Some(previous)=tx.query_row(&format!("SELECT q.question_request FROM provider_questions p JOIN {table} q ON q.message=coalesce(p.dm,p.room) WHERE p.run=? AND p.call=?"),params![run,call],|r|r.get::<_,String>(0)).optional()? {
            return if previous==data {Ok(request)} else {Err(rusqlite::Error::InvalidQuery)};
        }
        let (dm, room) = crate::person_messages::insert_tool_message(&tx, thread, bot, &summary)?;
        tx.execute(
            &format!("INSERT INTO {table}(message,request,question_request) VALUES(?,?,?)"),
            params![dm.or(room), request, data],
        )?;
        tx.execute(
            "INSERT INTO provider_questions(run,call,dm,room) VALUES(?,?,?,?)",
            params![run, call, dm, room],
        )?;
        tx.commit()?;
        Ok(request)
    }
    /// Append an ask-tool card on the same branch as its invoking message.
    pub fn append_tool_question(
        &mut self,
        thread: i64,
        anchor: Option<i64>,
        request: &str,
        arguments: &Value,
    ) -> Result<i64> {
        let questions = parse_ask_questions(arguments);
        let first = questions
            .first()
            .filter(|_| !request.trim().is_empty())
            .ok_or(rusqlite::Error::InvalidQuery)?;
        let summary = match questions.len() {
            1 => first.question.clone(),
            2 => format!("{} (+1 more question)", first.question),
            n => format!("{} (+{} more questions)", first.question, n - 1),
        };
        let data = json!({"version":1,"questions":questions}).to_string();
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some((message, previous)) = tx.query_row(
            "SELECT q.message,q.question_request FROM dm_questions q JOIN messages m ON m.id=q.message WHERE q.request=? AND coalesce(m.task,m.bot)=? AND NOT q.copied",
            params![request,thread], |r|Ok((r.get(0)?,r.get::<_,Option<String>>(1)?))).optional()? {
            return if previous.as_deref() == Some(&data) {Ok(message)} else {Err(rusqlite::Error::InvalidQuery)};
        }
        let message = crate::branches::insert_anchored_reply(&tx, thread, anchor, &summary)?;
        tx.execute(
            "INSERT INTO dm_questions(message,request,question_request) VALUES(?,?,?)",
            params![message, request, data],
        )?;
        tx.commit()?;
        Ok(message)
    }
}

pub(crate) fn typed_target(
    tx: &Transaction,
    thread: i64,
    text: &str,
    quote: Option<i64>,
) -> Result<Option<i64>> {
    let text = text.trim();
    if text.is_empty()
        || text.starts_with('/')
        || text.contains("<attached-file")
        || text.contains("<attached-image")
        || matches!(
            text.to_lowercase().as_str(),
            "stop" | "cancel" | "pause" | "停止" | "暂停"
        )
    {
        return Ok(None);
    }
    tx.query_row("SELECT q.message FROM dm_questions q
        WHERE q.state='open' AND q.copied=0 AND EXISTS(SELECT 1 FROM dm_active a WHERE a.bot=?1 AND a.id=q.message) AND (?2=q.message OR (?2 IS NULL AND q.created+1500<=CAST(unixepoch('subsec')*1000 AS INTEGER)))
        ORDER BY q.message DESC LIMIT 1",params![thread,quote],|r|r.get(0)).optional()
}
pub(crate) fn settle_batch(tx: &Transaction, thread: i64, last: i64) -> Result<()> {
    tx.execute("WITH answers AS MATERIALIZED (SELECT a.message,q.body,row_number() OVER(PARTITION BY a.message ORDER BY q.id) AS n
        FROM bot_queue q JOIN queued_question_answers a ON a.line=q.id WHERE q.bot=? AND q.id<=?)
        UPDATE dm_questions SET state='answered',answer=trim(answers.body) FROM answers
        WHERE dm_questions.message=answers.message AND answers.n=1 AND dm_questions.state='open'",params![thread,last])?;
    Ok(())
}

/// A running ask cannot wait for the next turn to drain its own desktop answer.
pub(crate) fn receive_typed_answer(
    db: &mut rusqlite::Connection,
    run: i64,
    request: &str,
) -> Result<()> {
    let pending = "SELECT q.id,q.bot,q.body,p.dm FROM provider_questions p
        JOIN job_runs j ON j.id=p.run AND j.finished IS NULL
        JOIN dm_questions d ON d.message=p.dm AND d.state='open'
        JOIN queued_question_answers a ON a.message=d.message
        JOIN bot_queue q ON q.id=a.line 
        JOIN dm_active path ON path.bot=q.bot AND path.id=d.message
        WHERE (EXISTS(SELECT 1 FROM desktop_draft_lines WHERE line=q.id) OR EXISTS(SELECT 1 FROM direct_sends WHERE line=q.id)) AND p.run=?1 AND d.request=?2 AND NOT EXISTS(SELECT 1 FROM run_stops WHERE run=p.run)
        ORDER BY q.id LIMIT 1";
    let params = params![run, request];
    if db
        .query_row(pending, params, |_| Ok(()))
        .optional()?
        .is_none()
    {
        return Ok(());
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some((line, bot, body, card)) = tx
        .query_row(pending, params, |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })
        .optional()?
    {
        crate::replies::insert_text(&tx, Thread::Bot(bot), &body, Some(card))?;
        let message = tx.last_insert_rowid();
        tx.execute(
            "UPDATE direct_sends SET line=NULL,message=? WHERE line=?",
            params![message, line],
        )?;
        tx.execute(
            "INSERT INTO desktop_draft_messages SELECT ? WHERE EXISTS(SELECT 1 FROM desktop_draft_lines WHERE line=?)",
            params![message,line],
        )?;
        tx.execute(
            "UPDATE dm_questions SET state='answered',answer=? WHERE message=?",
            params![body.trim(), card],
        )?;
        tx.execute("DELETE FROM bot_queue WHERE id=?", [line])?;
    }
    tx.commit()?;
    Ok(())
}

pub const DISMISS_MESSAGE: &str =
    "The user closed this question without answering. Use your best judgment and continue.";
impl Thread {
    pub(crate) fn question_table(self) -> &'static str {
        match self {
            Self::Bot(_) => "dm_questions",
            Self::Channel(_) => "room_questions",
        }
    }
}
fn question_origin(tx: &Transaction, thread: Thread, request: &str) -> Result<Thread> {
    let Thread::Bot(id) = thread else {
        return Ok(thread);
    };
    let source = tx.query_row(
        "SELECT original.bot FROM routine_question_copies c JOIN dm_questions q ON q.message=c.question
         JOIN direct_messages original ON original.id=q.message JOIN dm_active copy ON copy.id=c.message
         JOIN visible_direct_threads t ON t.id=copy.bot WHERE copy.bot=? AND q.request=?",
        params![id,request],|r|r.get::<_,i64>(0),
    ).optional()?;
    Ok(source.map(Thread::Bot).unwrap_or(thread))
}
fn owned_card(
    tx: &Transaction,
    thread: Thread,
    request: &str,
) -> Result<(i64, String, Option<String>)> {
    let (rows, col, id) = thread.history_storage(true);
    let table = thread.question_table();
    let owners = match thread {
        Thread::Bot(_) => "visible_direct_threads",
        Thread::Channel(_) => "room_threads",
    };
    tx.query_row(
        &format!(
            "SELECT q.message,q.state,q.answer FROM {table} q JOIN {rows} m ON m.id=q.message
        JOIN {owners} t ON t.id=m.{col} WHERE t.id=? AND q.request=? AND q.copied=0"
        ),
        params![id, request],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
}
impl Workspace {
    pub fn dismiss_question(&self, thread: Thread, request: &str) -> Result<bool> {
        let table = thread.question_table();
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let thread = question_origin(&tx, thread, request)?;
        let (message, state, _) = owned_card(&tx, thread, request)?;
        if state != "answered" {
            return Ok(false);
        }
        tx.execute(
            &format!("UPDATE {table} SET state='dismissed' WHERE message=?"),
            [message],
        )?;
        tx.commit()?;
        Ok(true)
    }
    pub fn refresh_questions(
        &self,
        thread: Thread,
        page: &mut crate::history::Page,
    ) -> Result<bool> {
        let mut changed = false;
        let key = if matches!(thread, Thread::Bot(_)) {
            "coalesce((SELECT question FROM routine_question_copies WHERE message=?1),?1)"
        } else {
            "?1"
        };
        let mut stmt = self.0.prepare_cached(&format!(
            "SELECT state,answer FROM {} WHERE message={key}",
            thread.question_table()
        ))?;
        for m in &mut page.messages {
            if let Some(q) = &mut m.question
                && !q.copied
                && matches!(q.state.as_str(), "open" | "answered")
            {
                if let Some((state, answer)) = stmt
                    .query_row([m.id], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                    })
                    .optional()?
                {
                    changed |= q.state != state;
                    q.state = state;
                    q.answer = answer;
                }
            }
        }
        Ok(changed)
    }
    pub fn answer_question(&self, thread: Thread, request: &str, text: &str) -> Result<Value> {
        self.record_answer(thread, request, text, false)
    }
    pub fn answer_via_service(&self, thread: Thread, request: &str, text: &str) -> Result<Value> {
        self.record_answer(thread, request, text, true)
    }
    fn record_answer(
        &self,
        thread: Thread,
        request: &str,
        text: &str,
        service: bool,
    ) -> Result<Value> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let result = answer_in_transaction(&tx, thread, request, text, service)?;
        tx.commit()?;
        Ok(result)
    }
}
pub(crate) fn answer_in_transaction(
    tx: &Transaction,
    thread: Thread,
    request: &str,
    text: &str,
    service: bool,
) -> Result<Value> {
    let text = text.trim();
    if text.is_empty() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let table = thread.question_table();
    let origin = question_origin(tx, thread, request)?;
    let forwarded = thread != origin;
    let service = service || forwarded;
    let thread = origin;
    let (message, state, previous) = owned_card(tx, thread, request)?;
    // Tool answers echo the question text, all picked labels and the user's
    // free text. A multiline reply can also include JSON escape sequences.
    if text.len() > 8000 && text.encode_utf16().take(8001).count() > 8000 {
        let data: Option<String> = tx.query_row(
            &format!("SELECT question_request FROM {table} WHERE message=?"),
            [message],
            |r| r.get(0),
        )?;
        let data = data.ok_or(rusqlite::Error::InvalidQuery)?;
        let questions = parse_ask_questions(
            &serde_json::from_str(&data).map_err(|_| rusqlite::Error::InvalidQuery)?,
        );
        let prompts: Vec<_> = questions.iter().map(|q| q.question.as_str()).collect();
        let answers = answers_by_question(&prompts, text);
        if !text.starts_with(ANSWER_PREAMBLE)
            || prompts.is_empty()
            || questions.iter().zip(&answers).any(|(q, answer)| {
                let limit = 2000
                    + q.options
                        .iter()
                        .map(|o| o.label.encode_utf16().count() + 2)
                        .sum::<usize>();
                answer
                    .as_ref()
                    .is_none_or(|value| value.encode_utf16().take(limit + 1).count() > limit)
            })
            || format_question_answers(
                prompts
                    .iter()
                    .zip(&answers)
                    .map(|(q, a)| (*q, a.as_slice())),
            ) != text
        {
            return Err(rusqlite::Error::InvalidQuery);
        }
    }
    let result = if state == "open" {
        tx.execute(
            &format!("UPDATE {table} SET state='answered',answer=? WHERE message=?"),
            params![text, message],
        )?;
        let key = if matches!(thread, Thread::Bot(_)) {
            "dm"
        } else {
            "room"
        };
        let live=tx.query_row(&format!("SELECT EXISTS(SELECT 1 FROM provider_questions p JOIN job_runs j ON j.id=p.run WHERE p.{key}=? AND j.finished IS NULL AND NOT EXISTS(SELECT 1 FROM run_stops s WHERE s.run=j.id))"),[message],|r|r.get::<_,bool>(0))?;
        if live {
            crate::replies::insert_text(tx, thread, text, Some(message))?;
            return Ok(json!({"ok":true,"outcome":"answered","late":false,"queued":false}));
        }
        match thread {
            Thread::Bot(id) => {
                tx.execute(
                    "INSERT INTO bot_queue(bot,body,reply_to) VALUES(?,?,?)",
                    params![id, text, message],
                )?;
                if service {
                    tx.execute(
                        "INSERT INTO direct_sends(thread,line) VALUES(?,?)",
                        params![id, tx.last_insert_rowid()],
                    )?;
                }
            }
            Thread::Channel(id) => {
                let line = crate::room_questions::enqueue(tx, id, message, text)?;
                if service {
                    tx.execute("INSERT INTO service_room_answers(line) VALUES(?)", [line])?;
                }
            }
        }
        let mut receipt = json!({"ok":true,"outcome":"answered","late":true,"queued":true});
        if forwarded {
            receipt["executionThreadId"] = json!(origin.wire_id());
        }
        receipt
    } else if matches!(state.as_str(), "answered" | "dismissed")
        && previous.as_deref() == Some(text)
    {
        json!({"ok":true,"outcome":"answered"})
    } else {
        json!({"ok":true,"outcome":"unavailable"})
    };
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        forks::Anchor,
        jobs::{End, QueueClaim},
        pages::Cursor,
        room::Turn,
    };
    #[test]
    fn settled_summary_matches_the_named_question_and_preserves_multiline_answer_content() {
        assert_eq!(
            Question::answer_summary(
                "When?",
                "The user answered your questions.\n\nQ: Where?\nA: Here\n\nQ: When?\nA: Next week"
            ),
            "Next week"
        );
        assert_eq!(
            Question::answer_summary(
                "When?",
                "The user answered your questions.\n\nAnswers (JSON):\n[[\"When?\",\"Next week\\n\\nQ: literal text\"]]"
            ),
            "Next week Q: literal text"
        );
        assert_eq!(
            Question::answer_summary("When?", "Free\nform answer"),
            "Free form answer"
        );
    }
    #[test]
    fn long_tool_reply_queues_every_answer_and_rejects_extra_blocks() -> crate::jobs::JobResult<()>
    {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("answers.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let prompts: Vec<_> = (0..6).map(|i| format!("Question {i}?")).collect();
        let args =
            json!({"questions":prompts.iter().map(|q|json!({"question":q})).collect::<Vec<_>>()});
        db.append_tool_question(bot, None, "batch", &args)?;
        let value = vec![format!("{}\nend", "文".repeat(1996))];
        let reply = format_question_answers(prompts.iter().map(|q| (q.as_str(), value.as_slice())));
        assert!(reply.encode_utf16().count() > 8000);
        assert!(
            db.answer_question(Thread::Bot(bot), "batch", &format!("{reply}junk"))
                .is_err()
        );
        assert_eq!(
            db.answer_question(Thread::Bot(bot), "batch", &reply)?["queued"],
            true
        );
        drop(db);
        let db = Workspace::open(&path)?;
        let stored:(String,String)=db.0.query_row("SELECT q.answer,b.body FROM dm_questions q JOIN bot_queue b ON b.reply_to=q.message WHERE q.request='batch'",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
        assert_eq!(stored, (reply.clone(), reply));
        Ok(())
    }
    #[test]
    fn tool_question_round_trips_inbox_history_and_fork() -> crate::jobs::JobResult<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("asks.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let args = json!({"questions":[{"question":"Where?","options":["A","B"],"custom":false},{"question":"When?"}]});
        let id = db.append_tool_question(bot, None, "req", &args)?;
        assert_eq!(db.append_tool_question(bot, None, "req", &args)?, id);
        let copy = db.fork_task(bot, bot, Anchor::Latest)?;
        drop(db);
        let db = Workspace::open(&path)?;
        let asks = db.inbox_asks()?;
        assert_eq!(asks.len(), 1);
        let expected = json!({"version":1,"questions":[{"question":"Where?","options":[{"label":"A"},{"label":"B"}],"custom":false},{"question":"When?","options":[]}]});
        assert_eq!(asks[0].question().wire("")["questionRequest"], expected);
        for thread in [bot, copy] {
            let page = db.history(Thread::Bot(thread), None)?;
            let card = page.messages.last().unwrap().question.as_ref().unwrap();
            assert_eq!(card.copied, thread == copy);
            assert_eq!(card.wire("")["questionRequest"], expected);
        }
        Ok(())
    }
    #[test]
    fn provider_questions_keep_only_distinct_valid_options_and_cap_rows() {
        let mut rows = vec![
            json!(null),
            json!({"question":"  "}),
            json!({
                "question":" Where? ","header":"Place", "multiSelect":true, "custom":false,
                "options":[null," A ",{"label":"A"},{"label":"B","description":" second "},42]
            }),
        ];
        rows.extend((0..8).map(|n| json!({"question":n.to_string(),"custom":false})));
        let parsed = parse_ask_questions(&json!({"questions":rows}));
        assert_eq!(parsed.len(), 6);
        assert_eq!(
            json!(parsed[0]),
            json!({"question":"Where?","header":"Place","multiSelect":true,"custom":false,"options":[{"label":"A"},{"label":"B","description":"second"}]})
        );
        assert_eq!(json!(parsed[5]), json!({"question":"4","options":[]}));
    }
    #[test]
    fn multiple_answers_round_trip_without_guessing_ambiguous_prompts() {
        let picks = vec![" one ".to_owned(), "two".to_owned()];
        let free = vec!["line 1\n\nQ: inside".to_owned()];
        let empty = Vec::new();
        let encoded = format_question_answers([
            ("Where?", picks.as_slice()),
            ("When?", &free),
            ("Who?", &empty),
        ]);
        assert!(encoded.starts_with(&format!("{ANSWER_PREAMBLE}{JSON_ANSWERS}")));
        assert_eq!(
            answers_by_question(&["When?", "Who?", "Where?"], &encoded),
            vec![Some(free[0].clone()), None, Some("one, two".into())]
        );
        let plain = format_question_answers([("Where?", picks.as_slice())]);
        assert_eq!(plain, format!("{ANSWER_PREAMBLE}Q: Where?\nA: one, two"));
        assert_eq!(
            answers_by_question(&["Where?", "Where?"], &plain),
            vec![None, None]
        );
        assert_eq!(
            answers_by_question(&["Where?"], "Q: When?\nA: noon"),
            vec![None]
        );
    }
    #[test]
    fn concurrent_question_answers_enqueue_only_the_persisted_reply() -> crate::jobs::JobResult<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("questions.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let thread = Thread::Bot(bot);
        db.send(bot, "Choose a quarter")?;
        let anchor = db.latest_message(thread)?.unwrap();
        let run = db.start_turn(thread, Turn::single(bot))?;
        db.end_turn(
            run,
            Some(anchor),
            End::Completed,
            "NEEDS INPUT: Which quarter?\nDefault: Q4",
        )?;
        let history = db.history(thread, None)?;
        let request = &history
            .messages
            .last()
            .unwrap()
            .question
            .as_ref()
            .unwrap()
            .request;
        let other = Workspace::open(&path)?;
        let barrier = std::sync::Barrier::new(2);
        let (one, two) = std::thread::scope(|scope| -> rusqlite::Result<_> {
            let start = &barrier;
            let worker = scope.spawn(move || {
                start.wait();
                other.answer_question(thread, request, "Q1")
            });
            barrier.wait();
            let two = db.answer_question(thread, request, "Q2")?;
            Ok((worker.join().unwrap()?, two))
        })?;
        let (answer, winner, loser) = if one["queued"] == true {
            ("Q1", one, two)
        } else {
            ("Q2", two, one)
        };
        assert_eq!(winner["outcome"], "answered");
        assert_eq!(winner["queued"], true);
        assert_eq!(loser["outcome"], "unavailable");
        assert!(loser.get("queued").is_none());
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(
            db.history(thread, None)?
                .messages
                .last()
                .unwrap()
                .question
                .as_ref()
                .unwrap()
                .answer
                .as_deref(),
            Some(answer)
        );
        assert!(
            db.answer_question(thread, request, answer)?
                .get("queued")
                .is_none()
        );
        let queued: Vec<String> =
            db.0.prepare("SELECT body FROM bot_queue WHERE bot=?")?
                .query_map([bot], |r| r.get(0))?
                .collect::<Result<_>>()?;
        assert_eq!(queued, [answer]);
        Ok(())
    }
    #[test]
    fn markers_only_at_the_end_and_optional_suggestion() {
        let q = parse("Intro\r\n\r\nNEEDS INPUT: Which season?\n Default: Winter\n").unwrap();
        assert_eq!(
            (q.before, q.question, q.suggestion),
            ("Intro", "Which season?", Some("Winter"))
        );
        assert!(parse("NEEDS INPUT: 无。").is_none());
        assert!(parse("NEEDS INPUT: Which season?\nOther text").is_none());
        assert_eq!(
            parse("needs input: 保存吗？ Default: 好")
                .unwrap()
                .suggestion,
            Some("好")
        );
    }
    #[test]
    fn questions_restore_keep_scope_and_queue_only_one_continuation()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("questions.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let t = Thread::Bot(bot);
        db.send(bot, "prepare report")?;
        let run = db.start_turn(t, Turn::single(bot))?;
        db.end_turn(
            run,
            Some(1),
            End::Completed,
            "Draft prepared.\nNEEDS INPUT: Which quarter?\nDefault: Q4",
        )?;
        let copy = db.fork_task(bot, bot, Anchor::Latest)?;
        drop(db);
        let mut db = Workspace::open(&path)?;
        let rows = db.wire_page(t, Cursor::Tail, 10)?.unwrap()["messages"].clone();
        assert_eq!(rows[1]["text"], "Draft prepared.");
        assert_eq!(rows[2]["kind"], "options");
        assert_eq!(rows[2]["card"]["options"], json!(["Q4"]));
        let req = rows[2]["card"]["requestId"].as_str().unwrap();
        assert!(
            db.answer_question(Thread::Bot(copy), req, "forged")
                .is_err()
        );
        assert!(db.answer_question(t, req, "   ").is_err());
        let queued = db.enqueue_text(t, "Q3", Some(3), &[])?;
        db.cancel_waiting(t, queued)?;
        assert!(
            db.history(t, None)?
                .messages
                .last()
                .unwrap()
                .question
                .as_ref()
                .unwrap()
                .open()
        );
        assert_eq!(db.answer_question(t, req, "Q2")?["queued"], true);
        assert!(db.answer_question(t, req, "Q2")?.get("queued").is_none());
        assert_eq!(db.answer_question(t, req, "Q1")?["outcome"], "unavailable");
        let QueueClaim::Started(run) = db.claim_direct_queue(bot)? else {
            panic!("one queued answer")
        };
        assert_eq!(
            db.history(t, None)?
                .messages
                .last()
                .unwrap()
                .quote
                .as_ref()
                .unwrap()
                .id,
            3
        );
        let last = db.latest_message(t)?;
        db.end_turn(run, last, End::Completed, "NEEDS INPUT: What title?")?;
        db.enqueue_text(t, "Annual report", db.latest_message(t)?, &[])?;
        let QueueClaim::Started(run) = db.claim_direct_queue(bot)? else {
            panic!("typed answer")
        };
        let last = db.latest_message(t)?;
        db.end_turn(run, last, End::Completed, "Ready")?;
        assert_eq!(
            db.wire_page(t, Cursor::Tail, 10)?.unwrap()["messages"][4]["card"]["answeredText"],
            "Annual report"
        );
        assert!(db.waiting_lines()?.is_empty());
        Ok(())
    }
}
