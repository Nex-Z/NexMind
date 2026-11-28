use crate::{bot::BotProfile, playbooks::Playbook, routines::Schedule, thread_notes::redact};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

pub struct Template {
    pub(crate) name: String,
    pub(crate) section: String,
    pub(crate) key: String,
    pub(crate) release: String,
    pub(crate) brief: String,
    pub(crate) leader: Option<String>,
    pub(crate) bots: Vec<Member>,
    pub(crate) skills: BTreeMap<String, crate::bot_skills::Template>,
    pub(crate) offered_skills: Vec<String>,
    pub(crate) playbooks: BTreeMap<String, Playbook>,
    pub(crate) rooms: Vec<Room>,
    pub(crate) routines: Vec<Plan>,
    pub(crate) apps: Vec<Value>,
    pub(crate) details: Value,
}
pub(crate) struct Member {
    pub key: String,
    pub profile: BotProfile,
    pub playbooks: Vec<String>,
    pub skills: Vec<String>,
    pub color: String,
    pub appearance: Value,
}
pub(crate) struct Room {
    pub key: String,
    pub name: String,
    pub members: Vec<String>,
    pub bulletin: String,
    pub mode: String,
    pub lead: Option<String>,
}
pub(crate) struct Plan {
    pub room: Option<String>,
    pub name: String,
    pub owner: String,
    pub prompt: String,
    pub schedule: Schedule,
    pub duration_minutes: i64,
}
const MAX: usize = 4 * 1024 * 1024;
fn field(v: &Value, k: &str, limit: usize, required: bool) -> Result<String, String> {
    let s = match v.get(k) {
        None | Some(Value::Null) if !required => "",
        Some(Value::String(s)) => s.trim(),
        _ => return Err(format!("缺少文本字段 {k}")),
    };
    if (required && s.is_empty()) || s.encode_utf16().count() > limit {
        return Err(format!("字段 {k} 为空或过长"));
    }
    Ok(redact(s))
}
fn list<'a>(v: &'a Value, k: &str, limit: usize) -> Result<&'a [Value], String> {
    match v.get(k) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) if a.len() <= limit => Ok(a),
        _ => Err(format!("{k} 数量或格式无效")),
    }
}
fn key(v: &Value, n: &str) -> Result<String, String> {
    let key = field(v, n, 80, true)?;
    if !key.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        || !key
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
    {
        return Err(format!("无效的模板键 {key}"));
    }
    Ok(key)
}
fn unique(v: &Value, seen: &mut HashSet<String>) -> Result<String, String> {
    let k = key(v, "key")?;
    if !seen.insert(k.clone()) {
        return Err(format!("重复的模板键 {k}"));
    }
    Ok(k)
}
fn markdown(text: &str, slug: Option<&str>) -> Result<Value, String> {
    if text.len() > 1_000_000 {
        return Err("模板 Markdown 超过 1 MB".into());
    }
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let body = text.strip_prefix("---\n").ok_or("缺少 YAML frontmatter")?;
    let (yaml, rest) = body
        .split_once("\n---\n")
        .or_else(|| body.strip_suffix("\n---").map(|s| (s, "")))
        .ok_or("缺少 frontmatter 结束标记")?;
    let mut options = serde_saphyr::Options::default();
    options.budget =
        serde_saphyr::budget! {max_depth:48,max_events:100000,max_total_scalar_bytes:4_194_304};
    let mut p: Value =
        serde_saphyr::from_str_with_options(yaml, options).map_err(|_| "模板 YAML 格式无效")?;
    let version = p["botmrr"].as_i64().ok_or("缺少 BotMRR 版本")?;
    if version == 1 {
        for heading in [
            "Activation",
            "Mission",
            "Outcomes",
            "Connections",
            "Team",
            "Chief of Staff",
            "Completion rule",
        ] {
            if !rest
                .lines()
                .any(|line| line.trim_end() == format!("## {heading}"))
            {
                return Err(format!("缺少 {heading} 段落"));
            }
        }
    } else if version == 2 {
        if p.get("release").is_none() {
            p["release"] = json!("1.0.0");
        }
        if p.get("id").is_none() {
            p["id"] = json!(slug);
        }
    } else {
        return Err("不支持此 BotMRR 版本".into());
    }
    Ok(json!({"format":"openmaus.package","version":version,"package":p}))
}
impl Template {
    pub fn from_text(text: &str, slug: Option<&str>) -> Result<Self, String> {
        if text.len() > MAX {
            return Err("模板超过 4 MiB".into());
        }
        let text = text.trim_start_matches('\u{feff}');
        let doc = if text.starts_with("---") {
            markdown(text, slug)?
        } else {
            serde_json::from_str(text).map_err(|_| "文件不是 BotMRR Markdown 或模板 JSON")?
        };
        Self::from_document(&doc)
    }
    pub fn playbook_instructions(&self, key: &str) -> Option<&str> {
        self.playbooks.get(key).map(|b| b.instructions.as_str())
    }
    pub fn details(&self) -> &Value {
        &self.details
    }
    pub fn from_document(doc: &Value) -> Result<Self, String> {
        if doc.is_string() {
            return Self::from_text(doc.as_str().unwrap(), None);
        }
        if doc["format"] != "openmaus.package" || !matches!(doc["version"].as_i64(), Some(1..=3)) {
            return Err("不支持此模板格式或版本".into());
        }
        let p = &doc["package"];
        let name = field(p, "name", 100, true)?;
        let pkg = key(p, "id")?;
        let release = field(p, "release", 30, true)?;
        let version = doc["version"].as_i64().unwrap();
        let semver: Vec<_> = release.split('.').collect();
        if pkg.contains('_')
            || semver.len() != 3
            || semver.iter().any(|n| {
                n.is_empty()
                    || !n.bytes().all(|c| c.is_ascii_digit())
                    || (version > 1 && (n.len() > 6 || (n.len() > 1 && n.starts_with('0'))))
            })
        {
            return Err("模板标识或发布版本无效".into());
        }
        field(p, "category", 80, true)?;
        field(p, "license", 80, true)?;
        field(&p["author"], "name", 100, true)?;
        let outcomes = list(p, "outcomes", 12)?;
        if outcomes.is_empty()
            || outcomes.iter().any(|v| {
                v.as_str()
                    .is_none_or(|s| s.trim().is_empty() || s.encode_utf16().count() > 240)
            })
            || p["setupMinutes"]
                .as_u64()
                .is_none_or(|n| !(1..=240).contains(&n))
        {
            return Err("缺少有效的模板目标或设置时间".into());
        }
        let tagline = field(p, "tagline", 160, true)?;
        let summary = field(p, "summary", 2000, true)?;
        let team = &p["team"];
        let section = if team["name"].is_string() {
            field(team, "name", 60, true)?
        } else {
            name.clone()
        };
        let brief = field(team, "brief", crate::section_context::MAX_BYTES, false)?;
        if brief.len() > crate::section_context::MAX_BYTES {
            return Err("部门简报超过 24000 字节".into());
        }
        let leader = team
            .get("leader")
            .or_else(|| p.get("chiefOfStaff"))
            .filter(|v| !v.is_null())
            .map(|v| v.as_str().map(str::to_owned).ok_or("负责人键无效"))
            .transpose()?;
        let mut playbooks = BTreeMap::new();
        for v in list(p, "playbooks", 80)? {
            let id = key(v, "key")?;
            let mut triggers = Vec::new();
            for raw in list(v, "triggers", 30)? {
                let trigger = raw
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 100)
                    .ok_or("手册触发词无效")?;
                triggers.push(redact(trigger));
            }
            if triggers.is_empty() {
                return Err("手册缺少触发词".into());
            }
            let book = Playbook {
                name: field(v, "name", 100, true)?,
                summary: field(v, "summary", 300, true)?,
                instructions: field(v, "instructions", 24_000, true)?,
                triggers,
            };
            if playbooks.insert(id, book).is_some() {
                return Err("模板有重名的手册键".into());
            }
        }
        let mut skills = BTreeMap::new();
        let mut skill_names = HashSet::new();
        let mut skipped = Vec::new();
        let mut skill_details = Vec::new();
        for entry in list(&p["skills"], "entries", 120)? {
            let skill_name = field(entry, "name", 64, true)?;
            let description = field(entry, "description", 1024, true)?;
            if !skill_names.insert(skill_name.clone()) {
                return Err("模板有重名技能".into());
            }
            let text = entry["instructions"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 262144)
                .ok_or("SKILL.md 缺失或超过 256 KiB")?
                .to_owned();
            let source = entry
                .get("source")
                .and_then(Value::as_str)
                .map(redact)
                .unwrap_or_else(|| format!("package:{pkg}"));
            if entry["files"]
                .as_array()
                .is_some_and(|files| !files.is_empty())
            {
                skipped.push(json!({"part":format!("skills[{skill_name}]"),"reason":"此技能含随附文件，尚未安装"}));
                continue;
            }
            let skill = crate::bot_skills::Template {
                name: skill_name.clone(),
                description,
                text,
                source,
                enabled: false,
                warnings: vec![],
            };
            let (_, installed_description) = skill
                .checked_header()
                .map_err(|e| format!("技能 {skill_name}：{e}"))?;
            skill_details.push(json!({"name":skill_name,"description":installed_description}));
            skills.insert(skill_name, skill);
        }
        let mut keys = HashSet::new();
        let mut bots = Vec::new();
        let mut bot_details = Vec::new();
        for a in list(p, "agents", 200)? {
            let k = unique(a, &mut keys)?;
            let profile = BotProfile {
                name: field(a, "name", 100, true)?,
                title: field(a, "title", 200, false)?,
                description: field(a, "description", 4000, false)?,
                soul: field(a, "soul", 24000, false)?,
            };
            profile.validate()?;
            let color = field(&a["appearance"], "color", 40, true)?;
            if ![
                "green", "blue", "red", "orange", "purple", "cyan", "pink", "yellow", "teal",
                "coral", "silver", "chrome",
            ]
            .contains(&color.as_str())
            {
                return Err("未知的成员颜色".into());
            }
            let mut assigned = Vec::new();
            for raw in list(a, "playbooks", 40)? {
                let id = raw
                    .as_str()
                    .filter(|s| playbooks.contains_key(*s))
                    .ok_or("成员引用了未知工作手册")?
                    .to_owned();
                if !assigned.contains(&id) {
                    assigned.push(id);
                }
            }
            bot_details.push(json!({"key":k,"name":profile.name,"title":profile.title,"description":profile.description,"instructions":profile.soul,"color":color,"skills":list(a,"skills",30)?,"lead":leader.as_deref()==Some(&k)}));
            let mut appearance = json!({"color":color});
            for (name, limit) in [("mascotBody", 40), ("mascotExpression", 80)] {
                if a["appearance"].get(name).is_some() {
                    appearance[name] = json!(field(&a["appearance"], name, limit, false)?);
                }
            }
            bots.push(Member {
                key: k,
                profile,
                playbooks: assigned,
                skills: list(a, "skills", 30)?
                    .into_iter()
                    .map(|name| {
                        let name = name.as_str().ok_or("技能名称无效")?;
                        if !skill_names.contains(name) {
                            return Err(format!("模板引用了未知技能 {name}"));
                        }
                        Ok(name.to_owned())
                    })
                    .collect::<Result<_, String>>()?,
                color,
                appearance,
            });
        }
        let assigned_skills: HashSet<_> = bots
            .iter()
            .flat_map(|bot| bot.skills.iter().map(String::as_str))
            .collect();
        let offered_skills = list(&p["skills"], "entries", 120)?
            .iter()
            .filter_map(|entry| entry["name"].as_str())
            .filter(|name| !assigned_skills.contains(name))
            .map(str::to_owned)
            .collect();
        if bots.is_empty() {
            return Err("此模板未包含可导入的成员".into());
        }
        if leader.as_ref().is_some_and(|s| !keys.contains(s)) {
            return Err("负责人不是模板成员".into());
        }
        let mut room_keys = HashSet::new();
        let mut rooms = Vec::new();
        for v in list(p, "rooms", 30)? {
            let k = unique(v, &mut room_keys)?;
            let mut members = Vec::new();
            for value in list(v, "members", 200)? {
                let member = value
                    .as_str()
                    .filter(|s| keys.contains(*s))
                    .ok_or("频道引用了未知成员")?
                    .to_owned();
                if !members.contains(&member) {
                    members.push(member);
                }
            }
            if members.is_empty() {
                return Err("频道至少需要一名成员".into());
            }
            let responder = &v["defaultResponder"];
            let mode = match responder["kind"].as_str() {
                Some("agent") => "member",
                Some("everyone") => "everyone",
                Some("mentions") => "mentions",
                Some("auto") => "auto",
                _ => "member",
            };
            let lead = if mode == "member" && responder["kind"] != "agent" {
                members.first().cloned()
            } else {
                responder["agent"].as_str().map(str::to_owned)
            };
            if (mode == "member" && lead.is_none())
                || lead.as_ref().is_some_and(|k| !members.contains(k))
            {
                return Err("频道负责人不在频道中".into());
            }
            rooms.push(Room {
                key: k,
                name: field(v, "name", 100, true)?,
                bulletin: field(v, "bulletin", 12000, false)?,
                members,
                mode: mode.into(),
                lead,
            });
        }

        let mut routines = Vec::new();
        let mut routine_keys = HashSet::new();
        let mut planned = Vec::new();
        let names: BTreeMap<_, _> = bots.iter().map(|b| (&b.key, &b.profile.name)).collect();
        for v in list(p, "routines", 50)? {
            let k = unique(v, &mut routine_keys)?;
            let owner = key(v, "agent")?;
            if !keys.contains(&owner) {
                return Err("例程引用了未知成员".into());
            }
            let room = v.get("room").map(|_| key(v, "room")).transpose()?;
            if let Some(room_key) = &room {
                let target = rooms
                    .iter()
                    .find(|r| &r.key == room_key)
                    .ok_or("例程引用了未知频道")?;
                if !target.members.contains(&owner) {
                    return Err("例程负责人不在目标频道中".into());
                }
            }
            let title = field(v, "name", 80, true)?;
            let prompt = field(v, "prompt", 20000, true)?;
            let mut definition = v["schedule"].clone();
            if definition["type"] == "daily" {
                let raw = definition["weekdays"]
                    .as_array()
                    .ok_or("星期计划缺少日期")?;
                let mut days = Vec::new();
                let names = [
                    "sunday",
                    "monday",
                    "tuesday",
                    "wednesday",
                    "thursday",
                    "friday",
                    "saturday",
                ];
                for day in raw {
                    let n = day
                        .as_u64()
                        .filter(|n| *n <= 7)
                        .map(|n| n % 7)
                        .or_else(|| {
                            let text = day.as_str()?.trim().to_ascii_lowercase();
                            names
                                .iter()
                                .position(|n| *n == text || n[..3] == text)
                                .map(|i| i as u64)
                        })
                        .ok_or("无效的星期")?;
                    if !days.contains(&n) {
                        days.push(n);
                    }
                }
                if days.is_empty() {
                    return Err("至少需要一天".into());
                }
                definition["weekdays"] = json!(days);
            }
            let schedule: Schedule = serde_json::from_value(definition)
                .map_err(|_| format!("例程 {title} 的计划无效"))?;
            schedule
                .validate_definition()
                .map_err(|_| format!("例程 {title} 的时间或间隔无效"))?;
            if v["runOn"] != "maus"
                || v["continuity"] == true
                || v["overlap"] == "queue"
                || v["runOnStartup"] == true
                || v["timeoutMinutes"].is_number()
            {
                skipped.push(json!({"part":format!("routines[{k}]"),"reason":"当前运行器不支持此例程的执行设置"}));
                continue;
            }
            let duration_minutes = match v.get("durationMinutes") {
                None => 30,
                Some(value) => value
                    .as_i64()
                    .filter(|n| (5..=240).contains(n))
                    .ok_or_else(|| format!("例程 {title} 的预计时长须为 5 到 240 分钟的整数"))?,
            };
            planned.push(json!({"name":title,"bot":names[&owner],"prompt":prompt}));
            routines.push(Plan {
                room,
                name: title,
                owner,
                prompt,
                schedule,
                duration_minutes,
            });
        }
        let mut apps = BTreeMap::new();
        for (entries, idfield) in [
            (list(&p["requirements"], "apps", 100)?, "slug"),
            (list(p, "connections", 20)?, "key"),
        ] {
            for v in entries {
                let id = key(v, idfield)?;
                let label = field(v, "label", 100, true)?;
                let reason = field(v, "reason", 240, false)?;
                apps.insert(id.clone(), json!({"key":id,"label":label,"reason":reason}));
            }
        }
        let apps: Vec<_> = apps.into_values().collect();
        let groups:Vec<_>=rooms.iter().map(|r|json!({"name":r.name,"members":r.members.iter().map(|k|names[k]).collect::<Vec<_>>()})).collect();
        for k in ["presets"] {
            let value = &p[k];
            if value.as_array().is_some_and(|v| !v.is_empty())
                || value["entries"].as_array().is_some_and(|v| !v.is_empty())
            {
                skipped.push(json!({"part":k,"reason":"此类模板内容尚未支持"}));
            }
        }
        let details = json!({"scope":if !team.is_object()&&bots.len()==1&&rooms.is_empty(){"bot"}else{"department"},"name":name,"tagline":tagline,"summary":summary,"brief":brief,
            "bots":bot_details,"groupChats":groups,"routines":planned,"apps":apps,"skills":skill_details,"skipped":skipped});
        Ok(Self {
            name,
            section,
            key: pkg,
            release,
            brief,
            leader,
            bots,
            skills,
            offered_skills,
            playbooks,
            rooms,
            routines,
            apps,
            details,
        })
    }
}
const MANIFESTS: [&str; 4] = ["bot.md", "team.md", "botmrr.md", "team.mausteam.json"];
fn choose_file<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<String, String> {
    let known: HashSet<_> = names.into_iter().collect();
    if known.contains("bot.md") && known.contains("team.md") {
        return Err("文件夹同时包含 bot.md 和 team.md".into());
    }
    for key in MANIFESTS {
        if known.contains(key) {
            return Ok(key.into());
        }
    }
    let mut packages = known
        .into_iter()
        .filter(|s| s.ends_with(".openmaus.json") && !s.contains(['/', '\\']));
    let first = packages.next().ok_or("文件夹没有模板清单")?;
    if packages.next().is_some() {
        return Err("请选择要导入的 JSON 文件".into());
    }
    Ok(first.into())
}
impl Template {
    fn from_folder_manifest(
        filename: &str,
        text: &str,
        slug: Option<&str>,
        mut read: impl FnMut(&str) -> Result<String, String>,
    ) -> Result<Self, String> {
        let mut template = if !text.trim_start_matches('\u{feff}').starts_with("---") {
            Self::from_text(text, slug)?
        } else {
            let mut document = markdown(text, slug)?;
            if document["version"] == 2 && document["package"]["skills"].is_array() {
                let names = list(&document["package"], "skills", 120)?;
                let mut entries = Vec::new();
                let mut size = text.len();
                for item in names {
                    let name = item
                        .as_str()
                        .filter(|n| {
                            !n.is_empty()
                                && n.len() <= 64
                                && n.split('-').all(|s| {
                                    !s.is_empty()
                                        && s.bytes()
                                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                                })
                        })
                        .ok_or("技能目录名称无效")?;
                    let raw = read(&format!("skills/{name}/SKILL.md"))?;
                    size += raw.len();
                    if size > MAX {
                        return Err("模板超过 4 MiB".into());
                    }
                    let (actual, description) =
                        crate::bot_skills::fields(&raw).map_err(|e| e.to_string())?;
                    if actual != name {
                        return Err(format!("技能目录 {name} 与文件内名称不一致"));
                    }
                    entries.push(json!({"name":name,"description":description,"instructions":raw}));
                }
                document["package"]["skills"] = json!({"version":1,"entries":entries});
            }
            Self::from_document(&document)?
        };
        if MANIFESTS.contains(&filename) || filename.ends_with(".openmaus.json") {
            template.details["scope"] = json!(if filename == "bot.md" {
                "bot"
            } else {
                "department"
            });
        }
        Ok(template)
    }
    pub fn from_files(files: &serde_json::Map<String, Value>) -> Result<Self, String> {
        let name = choose_file(files.keys().map(String::as_str))?;
        Self::from_folder_manifest(
            &name,
            files[&name].as_str().ok_or("模板必须是 UTF-8 文本")?,
            None,
            |path| {
                files
                    .get(path)
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| format!("缺少 {path}"))
            },
        )
    }
    pub fn from_path(path: &std::path::Path) -> Result<Self, String> {
        use std::io::Read;
        let metadata = std::fs::metadata(path).map_err(|_| "无法打开选中的文件或文件夹")?;
        let (file, parent, filename) = if metadata.is_dir() {
            let dir = cap_std::fs::Dir::open_ambient_dir(path, cap_std::ambient_authority())
                .map_err(|_| "无法读取文件夹")?;
            let entries = dir.entries().map_err(|_| "无法读取文件夹")?;
            let mut names = Vec::new();
            for entry in entries {
                let entry = entry.map_err(|_| "无法读取目录项")?;
                let name = entry.file_name();
                if let Some(s) = name
                    .to_str()
                    .filter(|s| MANIFESTS.contains(s) || s.ends_with(".openmaus.json"))
                {
                    names.push(s.to_owned());
                }
            }
            let name = choose_file(names.iter().map(String::as_str))?;
            if !dir.metadata(&name).is_ok_and(|v| v.is_file()) {
                return Err("清单不是普通文件".into());
            }
            (
                dir.open(&name).map_err(|_| "无法打开清单")?.into_std(),
                Some(path),
                name,
            )
        } else if metadata.is_file() {
            (
                std::fs::File::open(path).map_err(|_| "无法打开模板文件")?,
                path.parent(),
                path.file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_owned(),
            )
        } else {
            return Err("请选择普通文件或含有清单的文件夹".into());
        };
        let mut text = String::new();
        file.take((MAX + 1) as u64)
            .read_to_string(&mut text)
            .map_err(|_| "模板不是有效的 UTF-8 文件")?;
        Self::from_folder_manifest(
            &filename,
            &text,
            parent.and_then(|p| p.file_name()).and_then(|s| s.to_str()),
            |relative| {
                let directory = cap_std::fs::Dir::open_ambient_dir(
                    parent.unwrap_or(std::path::Path::new(".")),
                    cap_std::ambient_authority(),
                )
                .map_err(|_| "无法打开模板目录")?;
                let f = directory
                    .open(relative)
                    .map_err(|_| format!("缺少 {relative}"))?;
                if !f.metadata().is_ok_and(|m| m.is_file()) {
                    return Err("技能必须是普通文件".into());
                }
                let mut raw = String::new();
                f.take(262145)
                    .read_to_string(&mut raw)
                    .map_err(|_| "技能必须是 UTF-8 文本")?;
                Ok(raw)
            },
        )
    }
}
