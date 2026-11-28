use super::*;
use nexmind::webhook_ingress::{credential, endpoint_path, read_delivery};

fn status(port: Option<u16>) -> Value {
    json!({"available":port.is_some(),"baseUrl":port.map(|p|format!("http://127.0.0.1:{p}")).unwrap_or_default()})
}

pub(super) async fn list(State(s): State<LocalState>) -> Result<Json<Value>, HttpError> {
    let ingress = status(s.ingress_port);
    tasks::database(s,move|db|{
        let conv=|_|rusqlite::Error::InvalidQuery;
        Ok(json!({"webhooks":db.webhook_definitions()?,"attempts":db.webhook_attempts().map_err(conv)?,"ingress":ingress}))
    }).await
}

pub(super) async fn create(
    State(s): State<LocalState>,
    Json(input): Json<Value>,
) -> Result<CredentialResponse, HttpError> {
    let port = s.ingress_port.ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Webhook receiver unavailable",
        )
    })?;
    let Json((hook, secret)) = tasks::database(s, move |db| {
        db.create_webhook(input)
            .map_err(|e| rusqlite::Error::InvalidParameterName(e.to_string()))
    })
    .await?;
    Ok(credential_response(StatusCode::CREATED, port, hook, secret))
}

type CredentialResponse = (
    StatusCode,
    [(header::HeaderName, &'static str); 1],
    Json<Value>,
);

pub(super) async fn address(
    State(s): State<LocalState>,
    Path(id): Path<String>,
) -> Result<CredentialResponse, HttpError> {
    address_response(s, id, false).await
}

pub(super) async fn rotate(
    State(s): State<LocalState>,
    Path(id): Path<String>,
) -> Result<CredentialResponse, HttpError> {
    address_response(s, id, true).await
}

async fn address_response(
    s: LocalState,
    id: String,
    rotate: bool,
) -> Result<CredentialResponse, HttpError> {
    let port = s.ingress_port.ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Webhook receiver unavailable",
        )
    })?;
    let db = s.store.lock_owned().await;
    let (hook, secret) = tokio::task::spawn_blocking(move || db.webhook_address(&id, rotate))
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Webhook worker stopped"))?
        .map_err(|_| {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not read or update webhook address",
            )
        })?
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no such webhook"))?;
    Ok(credential_response(StatusCode::OK, port, hook, secret))
}

fn credential_response(
    code: StatusCode,
    port: u16,
    hook: Value,
    secret: String,
) -> CredentialResponse {
    let endpoint = format!(
        "http://127.0.0.1:{port}/hooks/{}",
        hook["endpointId"].as_str().unwrap_or_default()
    );
    (
        code,
        [(header::CACHE_CONTROL, "no-store")],
        Json(
            json!({"webhook":hook,"ingress":status(Some(port)),"credential":{"endpointUrl":endpoint,"secret":secret,"url":format!("{endpoint}/{secret}")}}),
        ),
    )
}

pub(super) fn router(state: LocalState) -> Router {
    Router::new()
        .route(
            "/health",
            get(|| async { Json(json!({"app":"openmausbot-webhooks","ready":true})) }),
        )
        .fallback(receive)
        .layer(middleware::map_response(|mut r: Response| async move {
            r.headers_mut()
                .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
            r.headers_mut()
                .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
            r
        }))
        .with_state(state)
}

async fn receive(
    State(s): State<LocalState>,
    req: Request,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let (parts, body) = req.into_parts();
    let (endpoint, path_secret) = endpoint_path(parts.uri.path())
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "Unknown webhook endpoint"))?;
    if parts.method != axum::http::Method::POST {
        return Err(error(
            StatusCode::METHOD_NOT_ALLOWED,
            "Webhooks accept POST requests",
        ));
    }
    let endpoint = endpoint.to_owned();
    let secret = credential(path_secret.as_deref(), &parts.headers).to_owned();
    let (check_endpoint, check_secret) = (endpoint.clone(), secret.clone());
    if !tasks::database(s.clone(), move |db| {
        db.authorize_webhook(&check_endpoint, &check_secret)
    })
    .await?
    .0
    {
        return Err(error(
            StatusCode::UNAUTHORIZED,
            "Invalid webhook URL or secret",
        ));
    }
    let delivery = read_delivery(&parts.headers, body)
        .await
        .map_err(|(status, msg)| error(status, msg))?;
    let wake = s.direct_wake.clone();
    let db = s.store.lock_owned().await;
    let mut receipt = tokio::task::spawn_blocking(move || {
        db.receive_webhook_delivery(&endpoint, &secret, &delivery)
    })
    .await
    .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Webhook worker stopped"))?
    .map_err(delivery_error)?;
    if receipt["ignored"] != true && receipt["duplicate"] != true {
        let _ = wake.try_send(None);
    }
    receipt["accepted"] = json!(true);
    Ok((StatusCode::ACCEPTED, Json(receipt)))
}

fn delivery_error(e: Box<dyn std::error::Error + Send + Sync>) -> HttpError {
    let msg = e.to_string();
    let code = match msg.as_str() {
        "Invalid webhook URL or secret" => StatusCode::UNAUTHORIZED,
        "This webhook is paused" => StatusCode::CONFLICT,
        "webhook unfinished task limit reached"
        | "Webhook retry history is full; try again later"
        | "Webhook rate limit exceeded" => StatusCode::TOO_MANY_REQUESTS,
        "a room webhook posts through its webhook URL, not the test button" => {
            StatusCode::BAD_REQUEST
        }
        "unsupported webhook destination" => StatusCode::UNPROCESSABLE_ENTITY,
        _ => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not save webhook delivery",
            );
        }
    };
    error(code, &msg)
}
pub(super) async fn test(
    State(s): State<LocalState>,
    Path(id): Path<String>,
    Json(payload): Json<Value>,
) -> Result<(StatusCode, Json<Value>), HttpError> {
    let db = s.store.lock_owned().await;
    let receipt = tokio::task::spawn_blocking(move || db.test_webhook(&id, payload))
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Webhook worker stopped"))?
        .map_err(delivery_error)?
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "no such webhook"))?;
    let _ = s.direct_wake.try_send(None);
    Ok((StatusCode::ACCEPTED, Json(receipt)))
}
