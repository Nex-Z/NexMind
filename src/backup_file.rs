use crate::team_backup::{BackupResult, MAX_BYTES};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashSet, io::Read, path::Path};

// The v1 interval record carries only its cadence and anchor.
pub(crate) fn project_interval(schedule: &mut Value) {
    if schedule["type"] == "interval"
        && let Some(fields) = schedule.as_object_mut()
    {
        fields.retain(|key, _| matches!(key.as_str(), "type" | "everyMinutes" | "anchorAt"));
    }
}

fn read_schedule<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<crate::routines::Schedule, D::Error> {
    let mut schedule = Value::deserialize(input)?;
    project_interval(&mut schedule);
    serde_json::from_value(schedule).map_err(serde::de::Error::custom)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    pub(crate) format: String,
    version: u32,
    exported_at: f64,
    #[serde(default)]
    warnings: Vec<String>,
    pub name: String,
    pub(crate) bots: Vec<Bot>,
    pub(crate) groups: Vec<Room>,
    pub(crate) routines: Vec<Routine>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Owner {
    pub key: String,
    pub name: String,
    pub section: Option<String>,
    pub active_task: String,
    pub tasks: Vec<Task>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Bot {
    #[serde(flatten)]
    pub owner: Owner,
    pub title: String,
    pub description: String,
    pub soul: Option<String>,
    pub color: String,
    pub chief_of_staff: bool,
    pub hidden: bool,
    pub playbooks: Vec<Book>,
    pub memory: Option<Memory>,
    pub helper_model: Option<bool>,
    pub tool_scope: Option<Value>,
    pub mascot_expression: Option<String>,
    pub mascot_body: Option<String>,
    pub mascot_face_color: Option<String>,
    pub mascot_body_color: Option<String>,
    pub mascot_material: Option<String>,
}
#[derive(Deserialize)]
pub(crate) struct Book {
    pub key: String,
    pub name: String,
    pub summary: String,
    pub instructions: String,
    pub triggers: Vec<String>,
}
#[derive(Deserialize)]
pub(crate) struct Memory {
    pub file: String,
    pub topics: Vec<Note>,
    pub logs: Vec<Note>,
}
#[derive(Deserialize)]
pub(crate) struct Note {
    pub name: String,
    pub text: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Room {
    #[serde(flatten)]
    pub owner: Owner,
    pub member_ids: Vec<String>,
    pub dm: bool,
    pub bulletin: String,
    pub default_responder: Responder,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Responder {
    pub kind: String,
    pub bot_id: Option<String>,
    pub fallback_bot_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Routine {
    pub name: String,
    pub prompt: String,
    pub bot_id: String,
    pub target: String,
    pub group_id: Option<String>,
    pub run_on: String,
    #[serde(deserialize_with = "read_schedule")]
    pub schedule: crate::routines::Schedule,
    pub duration_minutes: f64,
    pub timeout_minutes: Option<u16>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Task {
    pub key: String,
    pub title: String,
    pub created_at: i64,
    #[serde(deserialize_with = "Option::deserialize")]
    pub active_leaf_id: Option<String>,
    pub messages: Vec<Line>,
    #[serde(default)]
    pub pinned: bool,
    pub turn_timeout_minutes: Option<u16>,
    #[serde(default)]
    pub outside: bool,
    pub opened_by: Option<Actor>,
    pub closed_by: Option<Actor>,
    #[serde(default)]
    pub title_from_first_message: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Actor {
    pub bot_id: String,
    pub name: String,
    pub at: i64,
    pub kind: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Line {
    pub id: String,
    pub role: String,
    pub text: String,
    pub at: i64,
    #[serde(deserialize_with = "Option::deserialize")]
    pub parent_id: Option<String>,
    pub reply_to_id: Option<String>,
    pub from: Option<Speaker>,
    #[serde(default)]
    pub server_card: bool,
    pub text_code: Option<String>,
    pub text_params: Option<Value>,
    pub peer_post: Option<Value>,
    pub via: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Speaker {
    pub bot_id: String,
    pub name: String,
    pub color: String,
}

fn fits(s: &str, n: usize) -> bool {
    s.encode_utf16().take(n + 1).count() <= n
}
fn key(s: &str) -> bool {
    !s.trim().is_empty() && fits(s, 200)
}
fn require(condition: bool, message: &str) -> BackupResult<()> {
    if !condition {
        return Err(message.to_owned().into());
    }
    Ok(())
}
fn unique<'a>(keys: impl Iterator<Item = &'a String>) -> BackupResult<HashSet<&'a str>> {
    let mut found = HashSet::new();
    for k in keys {
        require(
            key(k) && found.insert(k.as_str()),
            "备份中有重复或无效的标识",
        )?;
    }
    Ok(found)
}

impl Backup {
    pub fn from_file(path: &Path) -> BackupResult<Self> {
        let mut data = Vec::new();
        std::fs::File::open(path)?
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut data)?;
        require(data.len() <= MAX_BYTES, "备份超出 50 MiB")?;
        let b: Self = serde_json::from_slice(&data)?;
        b.validate()?;
        Ok(b)
    }
    pub fn parse(value: Value) -> BackupResult<Self> {
        let b: Self = serde_json::from_value(value)?;
        b.validate()?;
        Ok(b)
    }
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
    pub fn counts(&self) -> (usize, usize, usize) {
        (self.bots.len(), self.groups.len(), self.routines.len())
    }
    pub(crate) fn validate(&self) -> BackupResult<()> {
        require(
            self.format == "openmaus.backup" && self.version == 1 && key(&self.name),
            "无法识别团队备份格式或名称",
        )?;
        require(
            (1..=200).contains(&self.bots.len())
                && self.groups.len() <= 2000
                && self.routines.len() <= 2000,
            "备份成员、频道或例程数量超出限制",
        )?;
        require(
            self.exported_at.is_finite()
                && self.exported_at >= 0.
                && self.warnings.len() <= 4000
                && self.warnings.iter().all(|s| fits(s, 2000)),
            "备份时间或警告列表无效",
        )?;
        let ids = unique(self.bots.iter().map(|b| &b.owner.key))?;
        unique(self.groups.iter().map(|g| &g.owner.key))?;
        let mut chiefs = HashSet::new();
        for b in &self.bots {
            b.owner.validate(false)?;
            require(
                !b.chief_of_staff
                    || (!b.hidden
                        && chiefs.insert(b.owner.section.as_deref().unwrap_or("").trim())),
                "一个部门只能有一名可见负责人",
            )?;
            require(
                fits(&b.title, 2000)
                    && fits(&b.description, 200000)
                    && b.soul.as_deref().unwrap_or("").len() <= 24000
                    && [
                        "green", "blue", "red", "orange", "purple", "cyan", "pink", "yellow",
                        "teal", "coral", "silver", "chrome",
                    ]
                    .contains(&b.color.as_str()),
                "备份的成员资料无效",
            )?;
            require(
                b.tool_scope.is_none() && b.helper_model != Some(false),
                "此备份要求受限的工具或辅助模型设置，当前工作区无法保留该限制",
            )?;
            require(
                b.mascot_expression.as_ref().is_none_or(|s| fits(s, 80))
                    && b.mascot_body.as_ref().is_none_or(|s| fits(s, 40))
                    && b.mascot_face_color
                        .as_deref()
                        .is_none_or(|s| matches!(s, "white" | "black"))
                    && b.mascot_material
                        .as_deref()
                        .is_none_or(|s| matches!(s, "fluffy" | "matte" | "metallic"))
                    && b.mascot_body_color.as_deref().is_none_or(|s| {
                        s.len() == 7
                            && s.starts_with('#')
                            && s[1..].bytes().all(|c| c.is_ascii_hexdigit())
                    }),
                "成员头像设置无效",
            )?;
            require(b.playbooks.len() <= 200, "工作手册过多")?;
            unique(b.playbooks.iter().map(|p| &p.key))?;
            for p in &b.playbooks {
                require(
                    key(&p.name)
                        && fits(&p.summary, 24000)
                        && fits(&p.instructions, 200000)
                        && p.triggers.len() <= 100
                        && p.triggers.iter().all(|s| fits(s, 2000)),
                    "工作手册无效",
                )?;
            }
            if let Some(m) = &b.memory {
                m.validate()?;
            }
        }
        for g in &self.groups {
            g.owner.validate(true)?;
            require(
                !g.dm,
                "此备份含机器人间私密会话，当前工作区无法保留其可见性",
            )?;
            let members = unique(g.member_ids.iter())?;
            require(
                members.iter().all(|b| ids.contains(b))
                    && members.len() <= 200
                    && fits(&g.bulletin, 200000),
                "频道的成员或公告无效",
            )?;
            let r = &g.default_responder;
            require(
                match r.kind.as_str() {
                    "member" => r.bot_id.as_deref().is_some_and(|s| members.contains(s)),
                    "auto" => r
                        .fallback_bot_id
                        .as_deref()
                        .is_none_or(|s| members.contains(s)),
                    _ => true,
                },
                "频道负责人必须属于该频道",
            )?;
        }
        for r in &self.routines {
            require(
                ids.contains(r.bot_id.as_str())
                    && key(&r.name)
                    && !r.prompt.trim().is_empty()
                    && fits(&r.prompt, 200000)
                    && r.duration_minutes.is_finite()
                    && r.duration_minutes > 0.,
                "例程无效",
            )?;
            require(
                r.run_on == "maus" && matches!(r.target.as_str(), "bot" | "room-goal"),
                "此例程的运行方式无效",
            )?;
            require(
                r.target != "room-goal"
                    || r.group_id.as_ref().is_none_or(|id| {
                        self.groups
                            .iter()
                            .any(|g| &g.owner.key == id && g.member_ids.contains(&r.bot_id))
                    }),
                "目标例程的负责人必须属于备份中的目标频道",
            )?;
            require(
                r.timeout_minutes.is_none_or(|m| (5..=1440).contains(&m)),
                "例程时限无效",
            )?;
            use crate::routines::Schedule;
            require(
                match &r.schedule {
                    Schedule::Once { .. } => true,
                    Schedule::Interval(p) => {
                        (5..=1440).contains(&p.every_minutes)
                            && p.weekdays.is_none()
                            && p.window.is_none()
                            && p.ends_at.is_none()
                    }
                    Schedule::Daily { weekdays, .. } => (1..=7).contains(&weekdays.len()),
                    Schedule::Cron(_) => false,
                },
                "例程计划不符合 v1 备份格式",
            )?;
            r.schedule.validate_definition()?;
        }
        Ok(())
    }
}

impl Memory {
    fn validate(&self) -> BackupResult<()> {
        require(
            fits(&self.file, crate::memory_files::BACKUP_TEXT_LIMIT)
                && self.topics.len() <= 1000
                && self.logs.len() <= 10000,
            "记忆文件超出本机大小或数量限制",
        )?;
        for (sub, list) in [("memory", &self.topics), ("memory/log", &self.logs)] {
            let mut seen = HashSet::new();
            for note in list {
                let path = format!("{sub}/{}", note.name);
                require(
                    crate::memory_files::allowed(&path)
                        && !note.name.contains('/')
                        && note.name.is_ascii()
                        && seen.insert(note.name.to_ascii_lowercase())
                        && fits(&note.text, crate::memory_files::BACKUP_TEXT_LIMIT),
                    "备份记忆包含无效、重复或过大的文件",
                )?;
                if sub == "memory/log" {
                    require(
                        note.name.len() == 13
                            && note
                                .name
                                .as_bytes()
                                .iter()
                                .take(10)
                                .enumerate()
                                .all(|(i, b)| {
                                    if i == 4 || i == 7 {
                                        *b == b'-'
                                    } else {
                                        b.is_ascii_digit()
                                    }
                                }),
                        "记忆日志必须以日期命名",
                    )?;
                }
            }
        }
        Ok(())
    }
}
impl Owner {
    fn validate(&self, room: bool) -> BackupResult<()> {
        require(
            key(&self.name)
                && self.section.as_deref().is_none_or(|s| fits(s, 200))
                && (1..=10000).contains(&self.tasks.len()),
            "成员、部门或任务列表无效",
        )?;
        let tasks = unique(self.tasks.iter().map(|t| &t.key))?;
        require(
            tasks.contains(self.active_task.as_str()),
            "选中的会话不属于该成员或频道",
        )?;
        for t in &self.tasks {
            require(
                !t.outside,
                "此任务要求外部输入隔离，当前工作区无法保持这一条件",
            )?;
            require(
                fits(&t.title, 2000)
                    && t.created_at >= 0
                    && t.messages.len() <= 100000
                    && t.turn_timeout_minutes
                        .is_none_or(|v| (1..=1440).contains(&v)),
                "备份任务标题、时间或消息数量无效",
            )?;
            for a in [&t.opened_by, &t.closed_by].into_iter().flatten() {
                require(
                    key(&a.bot_id)
                        && key(&a.name)
                        && a.at >= 0
                        && a.kind
                            .as_deref()
                            .is_none_or(|s| matches!(s, "pair" | "work")),
                    "任务发起者或结束者无效",
                )?;
            }
            let ids = unique(t.messages.iter().map(|m| &m.id))?;
            require(
                t.active_leaf_id.as_deref().is_none_or(|s| ids.contains(s)),
                "活动分支不存在",
            )?;
            let mut seen = HashSet::new();
            let mut previous = None;
            for m in &t.messages {
                require(
                    m.at >= 0
                        && fits(&m.text, 2_000_000)
                        && matches!(m.role.as_str(), "user" | "bot"),
                    "消息文本、角色或时间无效",
                )?;
                require(
                    m.parent_id.as_deref().is_none_or(|s| seen.contains(s))
                        && m.reply_to_id.as_deref().is_none_or(|s| ids.contains(s)),
                    "消息父节点或引用目标无效",
                )?;
                if room {
                    require(
                        m.parent_id.as_deref() == previous,
                        "当前频道无法保留非线性分支",
                    )?;
                }
                require(
                    m.via
                        .as_deref()
                        .is_none_or(|s| s == "api" && room && m.role == "user"),
                    "无法恢复该消息来源",
                )?;
                if let Some(post) = &m.peer_post {
                    require(
                        post.is_object() && post.get("unattended").is_none_or(Value::is_boolean),
                        "同伴消息元数据无效",
                    )?;
                }
                if let Some(s) = &m.from {
                    require(
                        key(&s.bot_id) && key(&s.name) && fits(&s.color, 40),
                        "发言者无效",
                    )?;
                }
                if let Some(code) = &m.text_code {
                    require(
                        code.strip_prefix("chat.notice.exportedGoal.")
                            .is_some_and(|x| {
                                matches!(
                                    x,
                                    "working"
                                        | "completed"
                                        | "needs-input"
                                        | "blocked"
                                        | "limit-reached"
                                        | "paused"
                                        | "stopped"
                                        | "failed"
                                )
                            })
                            && m.role == "bot",
                        "无效的目标历史记录",
                    )?;
                }
                if let Some(p) = &m.text_params {
                    require(
                        ["before", "content"]
                            .iter()
                            .all(|k| p[k].as_str().is_some_and(|s| fits(s, 2_000_000))),
                        "目标历史记录参数无效",
                    )?;
                }
                seen.insert(m.id.as_str());
                previous = Some(m.id.as_str());
            }
            if room {
                require(
                    t.active_leaf_id.as_deref() == previous,
                    "当前频道无法保留非末尾的活动分支",
                )?;
            }
        }
        Ok(())
    }
}
