use super::*;
use nexmind::team_template::Template;
use std::path::PathBuf;

async fn parse(body: Value, folder: bool) -> Result<Template, HttpError> {
    tokio::task::spawn_blocking(move || {
        if !folder {
            return Template::from_document(&body);
        }
        if let Some(files) = body["files"].as_object() {
            return Template::from_files(files);
        }
        if let Some(path) = body["path"].as_str().filter(|s| !s.trim().is_empty()) {
            return Template::from_path(&PathBuf::from(path));
        }
        Err("请选择本地文件夹或提供模板文件".into())
    })
    .await
    .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "读取模板失败"))?
    .map_err(|s| error(StatusCode::BAD_REQUEST, &s))
}
pub(super) async fn share(
    State(state): State<LocalState>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    if ["library", "path", "files", "url"]
        .iter()
        .filter(|key| body.get(**key).is_some())
        .count()
        != 1
    {
        return Err(tasks::invalid("请选择一种模板来源"));
    }
    if let Some(value) = body.get("library") {
        let slug = value.as_str().unwrap_or_default();
        if !(1..=48).contains(&slug.len())
            || slug.starts_with('-')
            || !slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(tasks::invalid("请选择有效的团队模板"));
        }
        return Err(no_library());
    }
    if body.get("path").is_some_and(|v| {
        v.as_str()
            .is_none_or(|s| !std::path::Path::new(s).is_absolute())
    }) {
        return Err(tasks::invalid("请选择本机的绝对路径"));
    }
    let template = parse(body, true).await?;
    if query.get("preview").is_some_and(|s| s == "1") {
        let Json(details) = tasks::database(state, move |db| db.preview_team(&template)).await?;
        return Ok((StatusCode::OK, Json(json!({"details":details}))));
    }
    Ok((
        StatusCode::CREATED,
        tasks::database(state, move |db| db.import_team(&template)).await?,
    ))
}
pub(super) async fn import(
    State(state): State<LocalState>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    if query.get("mode").is_some_and(|s| s != "add") {
        return Err(tasks::invalid("本地团队导入仅支持追加"));
    }
    if body["format"] == "openmaus.backup" {
        let path = state
            .store
            .lock()
            .await
            .search_path()
            .ok_or_else(|| tasks::invalid("找不到数据库"))?;
        let restored =
            tokio::task::spawn_blocking(move || -> nexmind::team_backup::BackupResult<Value> {
                let backup = nexmind::backup_file::Backup::parse(body)?;
                Workspace::open(&path)?.restore_team_backup(&backup)
            })
            .await
            .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "恢复已中断"))?
            .map_err(|e| tasks::invalid(&e.to_string()))?;
        return Ok((StatusCode::CREATED, Json(restored)));
    }
    let template = parse(body, false).await?;
    Ok((
        StatusCode::CREATED,
        tasks::database(state, move |db| db.import_team(&template)).await?,
    ))
}

fn section_name(query: HashMap<String, String>) -> Result<String, HttpError> {
    let name = query
        .get("section")
        .ok_or_else(|| tasks::invalid("section is required"))?
        .trim();
    if name.encode_utf16().count() > 60 {
        return Err(tasks::invalid("section must be at most 60 characters"));
    }
    Ok(name.to_owned())
}
pub(super) async fn brief(
    State(state): State<LocalState>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<Value>, HttpError> {
    let name = section_name(q)?;
    tasks::database(state, move |db| Ok(json!(db.section_context(&name)?))).await
}
pub(super) async fn save_brief(
    State(state): State<LocalState>,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, HttpError> {
    let name = section_name(q)?;
    let text = body["text"]
        .as_str()
        .ok_or_else(|| tasks::invalid("text must be a string"))?;
    if text.len() > nexmind::section_context::MAX_BYTES {
        return Err(tasks::invalid("section context is capped at 24KB"));
    }
    let text = text.to_owned();
    tasks::database(state, move |db| {
        let mut result = json!(db.save_section_context(&name, &text)?);
        result["ok"] = json!(true);
        Ok(result)
    })
    .await
}

pub(super) async fn departments(State(state): State<LocalState>) -> Result<Json<Value>, HttpError> {
    tasks::database(state, |db| Ok(json!({"sections": db.department_names()?}))).await
}
pub(super) async fn rename(
    State(state): State<LocalState>,
    Query(q): Query<HashMap<String, String>>,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    use nexmind::team_sections::RenameRefusal;
    let from = section_name(q)?;
    if from.is_empty() {
        return Err(tasks::invalid("Choose a named department"));
    }
    let invalid_name = || {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": "Department name must be 1 to 60 characters", "errorKey": "serverError.department.nameLength"
            })),
        )
    };
    let body = body.map_err(|_| invalid_name())?.0;
    let to = body
        .as_object()
        .filter(|obj| obj.len() == 1)
        .and_then(|obj| obj.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 60)
        .ok_or_else(invalid_name)?
        .to_owned();
    let Json(result) =
        tasks::database(state, move |db| db.rename_department(&from, None, &to)).await?;
    match result {
        Ok(sections) => Ok(Json(json!({"sections":sections}))),
        Err(refused) => {
            let (status, key) = match refused {
                RenameRefusal::Missing => (StatusCode::NOT_FOUND, "notFound"),
                RenameRefusal::Duplicate => (StatusCode::CONFLICT, "duplicate"),
                RenameRefusal::Invalid => (StatusCode::CONFLICT, "nameRule"),
                RenameRefusal::Busy => (StatusCode::CONFLICT, "renameBusy"),
            };
            Err((
                status,
                Json(
                    json!({"error":refused.message(),"errorKey":format!("serverError.department.{key}")}),
                ),
            ))
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Assignment {
    name: String,
    #[serde(default)]
    bot_ids: Vec<String>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Changes {
    add_bot_ids: Vec<String>,
    remove_bot_ids: Vec<String>,
}

fn bot_ids(ids: Vec<String>) -> Result<Vec<i64>, HttpError> {
    if ids.len() > 100
        || ids.iter().any(|id| {
            id.is_empty()
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
    {
        return Err(tasks::invalid("Provide up to 100 valid bot IDs"));
    }
    Ok(ids
        .iter()
        .map(|id| {
            id.parse::<i64>()
                .ok()
                .filter(|n| n.to_string() == *id && *n > 0)
                .unwrap_or(0)
        })
        .collect())
}

async fn members_response(
    state: LocalState,
    name: String,
    add: Vec<String>,
    remove: Vec<String>,
    action: nexmind::departments::MemberAction,
) -> Result<Json<Value>, HttpError> {
    use nexmind::departments::{MemberAction, MemberRefusal};
    let add = bot_ids(add)?;
    let remove = bot_ids(remove)?;
    let Json(result) = tasks::database(state, move |db| {
        db.change_department_members(&name, &add, &remove, action)
    })
    .await?;
    match result {
        Ok(mut value) => {
            if matches!(action, MemberAction::Edit { .. }) {
                value.as_object_mut().unwrap().remove("section");
            }
            Ok(Json(value))
        }
        Err(e) => {
            let (status, key) = match e {
                MemberRefusal::Missing => (StatusCode::NOT_FOUND, None),
                MemberRefusal::Invalid => (StatusCode::BAD_REQUEST, None),
                MemberRefusal::Changed => (StatusCode::CONFLICT, Some("membershipChanged")),
                MemberRefusal::Chief => (
                    StatusCode::CONFLICT,
                    Some(if matches!(action, MemberAction::Edit { .. }) {
                        "moveChiefConflict"
                    } else {
                        "oneChief"
                    }),
                ),
                MemberRefusal::Duplicate => (StatusCode::CONFLICT, Some("duplicate")),
            };
            let mut body = json!({"error":e.message()});
            if let Some(key) = key {
                body["errorKey"] = json!(format!("serverError.department.{key}"));
            }
            Err((status, Json(body)))
        }
    }
}
pub(super) async fn assign(
    State(state): State<LocalState>,
    body: Result<Json<Assignment>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let Json(b) =
        body.map_err(|_| tasks::invalid("Provide a department name and up to 100 valid botIds"))?;
    members_response(
        state,
        b.name,
        b.bot_ids,
        Vec::new(),
        nexmind::departments::MemberAction::Assign,
    )
    .await
}
pub(super) async fn edit_members(
    State(state): State<LocalState>,
    Query(query): Query<HashMap<String, String>>,
    body: Result<Json<Changes>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>, HttpError> {
    let name = query
        .get("section")
        .map(String::as_str)
        .unwrap_or("")
        .trim();
    if name.is_empty() {
        return Err(error(StatusCode::NOT_FOUND, "No such department"));
    }
    let Json(b) = body.map_err(|_| tasks::invalid("Provide addBotIds and removeBotIds"))?;
    members_response(
        state,
        name.into(),
        b.add_bot_ids,
        b.remove_bot_ids,
        nexmind::departments::MemberAction::Edit { expected_id: None },
    )
    .await
}

pub(super) async fn delete_department(
    State(state): State<LocalState>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<Value>, HttpError> {
    use nexmind::team_sections::DeleteRefusal;
    let section = section_name(q)?;
    if section.is_empty() {
        return Err(tasks::invalid("Choose a named department"));
    }
    let Json(result) =
        tasks::database(state, move |db| db.delete_department(&section, None)).await?;
    match result {
        Ok(sections) => Ok(Json(json!({"sections":sections}))),
        Err(refusal) => {
            let (status, key) = match refusal {
                DeleteRefusal::Missing => (StatusCode::NOT_FOUND, "notFound"),
                DeleteRefusal::Busy => (StatusCode::CONFLICT, "deleteBusy"),
                DeleteRefusal::Chief => (StatusCode::CONFLICT, "generalChief"),
            };
            Err((
                status,
                Json(
                    json!({"error":refusal.message(),"errorKey":format!("serverError.department.{key}")}),
                ),
            ))
        }
    }
}

pub(super) async fn export_backup(
    State(state): State<LocalState>,
    Json(body): Json<Value>,
) -> Result<Response, HttpError> {
    use axum::response::IntoResponse;
    if body["format"] != "backup" {
        return Err(tasks::invalid("只支持私有团队备份格式"));
    }
    let name = body["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("My OpenMaus Team")
        .to_owned();
    let path = state
        .store
        .lock()
        .await
        .search_path()
        .ok_or_else(|| tasks::invalid("找不到数据库"))?;
    let permit = state
        .read_jobs
        .acquire_owned()
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "备份服务已关闭"))?;
    let bytes = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        Workspace::backup_at(&path, &name)
    })
    .await
    .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "备份读取中断"))?
    .map_err(|e| tasks::invalid(&e.to_string()))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

pub(super) async fn export_bot(
    State(state): State<LocalState>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let card = tasks::database(state, move |db| {
        let id = if let Some(raw) = body["botId"].as_str() {
            let bot = raw
                .parse::<i64>()
                .map_err(|_| rusqlite::Error::QueryReturnedNoRows)?;
            db.save_bot_template(bot)?
        } else {
            let section = body["department"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    rusqlite::Error::InvalidParameterName("Choose a department to share.".into())
                })?;
            db.save_department_template(section)?
        };
        Ok(db.local_template_details(&id)?["card"].take())
    })
    .await?;
    Ok((StatusCode::CREATED, card))
}

pub(super) async fn draft(
    State(state): State<LocalState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, HttpError> {
    tasks::database(state, move |db| db.local_template_details(&id)).await
}

pub(super) async fn download_draft(
    State(state): State<LocalState>,
    Path(id): Path<String>,
) -> Result<Response, HttpError> {
    use axum::response::IntoResponse;
    let Json((slug, bytes)) = tasks::database(state, move |db| db.template_zip(&id)).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip".to_owned()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{slug}.zip\""),
            ),
        ],
        bytes,
    )
        .into_response())
}

pub(super) async fn delete_draft(
    State(state): State<LocalState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, HttpError> {
    tasks::database(state, move |db| {
        db.delete_shared_template(&id)?;
        Ok(json!({"ok":true}))
    })
    .await
}

pub(super) async fn publish_draft(
    State(state): State<LocalState>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, HttpError> {
    if let Some(author) = body.get("author").filter(|a| !a.is_null()) {
        let invalid = || tasks::invalid("发布署名须为姓名，不能使用邮箱地址");
        let name = author.as_str().ok_or_else(invalid)?;
        let normalized = icu_normalizer::ComposingNormalizer::new_nfkc().normalize(name);
        let words: String = normalized
            .chars()
            .map(
                |ch| match unicode_general_category::get_general_category(ch) {
                    unicode_general_category::GeneralCategory::Control
                    | unicode_general_category::GeneralCategory::Format => ' ',
                    _ => ch,
                },
            )
            .collect();
        let credit = words.split_whitespace().collect::<Vec<_>>().join(" ");
        if credit
            .encode_utf16()
            .take(100)
            .any(|unit| unit == u16::from(b'@'))
        {
            return Err(invalid());
        }
    }
    // Local OSS workspaces have no community-submission service configured.
    tasks::database(state, move |db| {
        Ok(db.local_template_details(&id)?["card"].take())
    })
    .await
}

pub(super) async fn publish_repo(
    State(state): State<LocalState>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, HttpError> {
    let Json(()) =
        tasks::database(state, move |db| db.local_template_details(&id).map(|_| ())).await?;
    let invalid_repo = || tasks::invalid("请按 owner/repo 格式填写仓库");
    let mut repo = body["repo"].as_str().ok_or_else(invalid_repo)?.trim();
    let prefix = "https://github.com/";
    if repo
        .get(..prefix.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
    {
        repo = &repo[prefix.len()..];
    }
    if repo
        .get(repo.len().saturating_sub(4)..)
        .is_some_and(|s| s.eq_ignore_ascii_case(".git"))
    {
        repo = &repo[..repo.len() - 4];
    }
    let (owner, name) = repo
        .trim_end_matches('/')
        .split_once('/')
        .ok_or_else(invalid_repo)?;
    let valid_char = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-');
    if !(1..=39).contains(&owner.len())
        || !owner.as_bytes()[0].is_ascii_alphanumeric()
        || !owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || !(1..=100).contains(&name.len())
        || matches!(name, "." | "..")
        || !name.bytes().all(valid_char)
    {
        return Err(invalid_repo());
    }
    let parts = body["folder"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .split('/')
        .filter(|s| !s.is_empty());
    if parts
        .enumerate()
        .any(|(i, s)| i >= 6 || s.len() > 100 || s.starts_with('.') || !s.bytes().all(valid_char))
    {
        return Err(tasks::invalid("仓库内的目录须由普通名称组成，以 / 分隔"));
    }
    Err((
        StatusCode::CONFLICT,
        Json(json!({"error":"请先在应用中连接 GitHub","code":"github_not_connected"})),
    ))
}

fn no_library() -> HttpError {
    error(StatusCode::NOT_FOUND, "团队模板库仅在 Team Cloud 中提供")
}

pub(super) async fn local_library() -> HttpError {
    no_library()
}

pub(super) async fn add_to_library(
    State(state): State<LocalState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, HttpError> {
    let Json(()) =
        tasks::database(state, move |db| db.local_template_details(&id).map(|_| ())).await?;
    Err(no_library())
}
pub(super) async fn save_draft_folder(
    State(state): State<LocalState>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, HttpError> {
    let parent = body["path"]
        .as_str()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| tasks::invalid("请选择本机的绝对目录路径"))?;
    let Json((slug, files)) = tasks::database(state, move |db| db.template_files(&id)).await?;
    let path = tokio::task::spawn_blocking(move || {
        let parent = parent
            .canonicalize()
            .map_err(|_| error(StatusCode::NOT_FOUND, "无法打开所选目录"))?;
        if !parent.is_dir() {
            return Err(tasks::invalid("请选择目录"));
        }
        Workspace::write_template_folder(&parent, slug, files).map_err(|msg| tasks::invalid(&msg))
    })
    .await
    .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "保存模板中断"))??;
    Ok(Json(json!({"path":path})))
}
