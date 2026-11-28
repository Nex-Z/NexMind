use axum::{
    body::Body,
    http::{HeaderMap, StatusCode},
};
use futures_util::StreamExt;
use serde_json::{Value, json};

const MAX_BODY: usize = 256 * 1024;

/// Match the receiver's raw URL path before consuming the request body.
pub fn endpoint_path(path: &str) -> Option<(&str, Option<String>)> {
    let mut parts = path.strip_prefix("/hooks/")?.split('/');
    let endpoint = parts.next()?;
    let suffix = endpoint.strip_prefix("wh_")?;
    if suffix.is_empty()
        || !suffix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    let raw = parts.next();
    if raw == Some("") || parts.next().is_some() {
        return None;
    }
    let secret = raw.map(|s| {
        let bytes = s.as_bytes();
        if bytes.iter().enumerate().any(|(i, &b)| {
            b == b'%'
                && !bytes
                    .get(i + 1..i + 3)
                    .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit))
        }) {
            return String::new();
        }
        percent_encoding::percent_decode_str(s)
            .decode_utf8()
            .map(|v| v.into_owned())
            .unwrap_or_default()
    });
    Some((endpoint, secret))
}

fn first_header<'a>(headers: &'a HeaderMap, names: &[&str]) -> Option<&'a str> {
    names
        .iter()
        .find_map(|key| headers.get(*key))?
        .to_str()
        .ok()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub struct Delivery {
    pub user_agent: Option<String>,
    pub payload: Value,
    pub content_type: String,
    pub delivery_id: Option<String>,
    pub event_name: Option<String>,
}

pub fn credential<'a>(path_secret: Option<&'a str>, headers: &'a HeaderMap) -> &'a str {
    if let Some(secret) = path_secret {
        return secret;
    }
    if let Some(auth) = first_header(headers, &["authorization"])
        && let Some((kind, secret)) = auth.split_once(char::is_whitespace)
        && kind.eq_ignore_ascii_case("bearer")
        && !secret.trim().is_empty()
    {
        return secret.trim();
    }
    first_header(headers, &["x-openmaus-secret"]).unwrap_or("")
}

/// Called only after verifying the capability in the request path or headers.
pub async fn read_delivery(
    headers: &HeaderMap,
    body: Body,
) -> Result<Delivery, (StatusCode, &'static str)> {
    let mut stream = body.into_data_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| (StatusCode::BAD_REQUEST, "Could not read webhook body"))?;
        if chunk.len() > MAX_BODY - bytes.len() {
            return Err((StatusCode::PAYLOAD_TOO_LARGE, "Webhook body is too large"));
        }
        bytes.extend_from_slice(&chunk);
    }
    let raw = String::from_utf8_lossy(&bytes);
    let content_type = first_header(headers, &["content-type"])
        .unwrap_or("text/plain")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let payload = if raw.is_empty() {
        json!({})
    } else if content_type.contains("application/json") || content_type.contains("+json") {
        serde_json::from_str(&raw)
            .map_err(|_| (StatusCode::BAD_REQUEST, "Invalid JSON webhook body"))?
    } else if content_type.contains("application/x-www-form-urlencoded") {
        let form = form_urlencoded::parse(raw.strip_prefix('?').unwrap_or(&raw).as_bytes())
            .map(|(k, v)| (k.into_owned(), Value::String(v.into_owned())))
            .collect();
        Value::Object(form)
    } else {
        Value::String(raw.into_owned())
    };
    Ok(Delivery {
        user_agent: first_header(headers, &["user-agent"]).map(str::to_owned),
        payload,
        content_type,
        delivery_id: first_header(
            headers,
            &[
                "idempotency-key",
                "x-webhook-id",
                "x-github-delivery",
                "webhook-id",
            ],
        )
        .map(str::to_owned),
        event_name: first_header(
            headers,
            &[
                "x-github-event",
                "x-webhook-event",
                "x-event-type",
                "ce-type",
            ],
        )
        .map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognizes_only_webhook_capability_paths() {
        assert_eq!(
            endpoint_path("/hooks/wh_a-b_c/%61%2Fb"),
            Some(("wh_a-b_c", Some("a/b".into())))
        );
        assert_eq!(endpoint_path("/hooks/wh_a"), Some(("wh_a", None)));
        for invalid in [
            "/api/webhooks",
            "/hooks/wh_",
            "/hooks/wh_a/",
            "/hooks/wh_a/b/c",
            "/hooks/wh_a.b",
        ] {
            assert!(endpoint_path(invalid).is_none());
        }
    }
    #[tokio::test]
    async fn reads_provider_formats_and_limits_stream() {
        let mut h = HeaderMap::new();
        h.insert(
            "content-type",
            "Application/CloudEvents+JSON; charset=utf-8"
                .parse()
                .unwrap(),
        );
        h.insert("authorization", "Bearer sample".parse().unwrap());
        h.insert("x-github-delivery", "lower".parse().unwrap());
        h.insert("idempotency-key", "first".parse().unwrap());
        assert_eq!(credential(Some("path"), &h), "path");
        assert_eq!(credential(None, &h), "sample");
        let read = read_delivery(&h, Body::from(r#"{"event":true}"#))
            .await
            .unwrap();
        assert_eq!(read.delivery_id.as_deref(), Some("first"));
        assert_eq!(read.payload, json!({"event":true}));
        assert_eq!(
            read_delivery(&h, Body::from("{")).await.err().unwrap().0,
            StatusCode::BAD_REQUEST
        );
        h.insert(
            "content-type",
            "application/x-www-form-urlencoded".parse().unwrap(),
        );
        assert_eq!(
            read_delivery(&h, Body::from("item=1&item=a+b&name=%E5%90%8D"))
                .await
                .unwrap()
                .payload,
            json!({"item":"a b","name":"名"})
        );
        let chunks = vec![Ok::<_, std::io::Error>(vec![b'a'; MAX_BODY]), Ok(vec![1])];
        assert_eq!(
            read_delivery(&h, Body::from_stream(futures_util::stream::iter(chunks)))
                .await
                .err()
                .unwrap()
                .0,
            StatusCode::PAYLOAD_TOO_LARGE
        );
        assert_eq!(
            read_delivery(&h, Body::empty()).await.unwrap().payload,
            json!({})
        );
    }
}
