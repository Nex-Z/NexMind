use super::{Error, Value};
use std::time::{Duration, Instant};

pub(super) async fn job(
    client: &reqwest::Client,
    url: &str,
    args: &Value,
) -> Result<(Value, bool), Error> {
    let deadline =
        Instant::now() + Duration::from_secs(args["timeout_seconds"].as_u64().unwrap_or(30));
    let after = args["after_version"].as_str().map(str::trim);
    let mut version = after.map(str::to_owned);
    let mut since = args["since_ms"].as_u64();
    loop {
        let mut request = client
            .get(url)
            .query(&[("scope", args["scope"].as_str().unwrap_or("job"))]);
        if let Some(since) = since {
            request = request.query(&[("since", since)]);
        }
        if let Some(v) = &version {
            let wait = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(5000);
            request = request
                .query(&[("version", v)])
                .query(&[("wait", wait as u64)]);
        }
        let view: Value = request.send().await?.error_for_status()?.json().await?;
        let current = view["version"].as_str().ok_or("invalid job version")?;
        if Some(current) != after
            && matches!(
                view["state"].as_str(),
                Some("needs-input" | "completed" | "failed" | "stalled" | "idle")
            )
        {
            return Ok((view, false));
        }
        if Instant::now() >= deadline {
            return Ok((view, true));
        }
        version = Some(current.to_owned());
        since = Some(view["since"].as_u64().ok_or("invalid job timestamp")?);
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::String(text) => !text.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::Array(_) | Value::Object(_) => true,
    }
}

pub(super) fn status(job: &Value, timed_out: bool, messages: &[Value]) -> &'static str {
    let open = |m: &Value, k: &str, closed: &[&str]| {
        m[k].is_object() && !closed.iter().any(|field| truthy(&m[k][*field]))
    };
    if job["state"] == "needs-input"
        || messages.iter().any(|m| {
            (open(m, "card", &["answered", "dismissed", "expired"])
                && truthy(&m["card"]["requestId"])
                && !truthy(&m["card"]["quotaSwitch"]))
                || (open(m, "connector", &["dismissed", "resumed"])
                    && m["connector"]["status"] != "connected")
                || open(m, "secret", &["provided", "dismissed", "superseded"])
                || open(
                    m,
                    "signIn",
                    &["done", "cancelled", "superseded", "answeredInChat"],
                )
        })
    {
        return "needs-user";
    }
    if timed_out {
        return "timed-out";
    }
    match job["conversation"]["activity"].as_str() {
        Some("dead") => return "failed",
        Some("no-signal") => return "stalled",
        _ => {}
    }
    let tail = &messages[messages
        .iter()
        .rposition(|m| m["role"] == "user")
        .map_or(0, |i| i + 1)..];
    let terminal = tail
        .iter()
        .any(|m| m["tool"]["terminal"] == true && m["tool"]["ok"] == false);
    let reply = tail.iter().any(|m| {
        m["role"] == "bot"
            && m["kind"] == "text"
            && m["text"].as_str().is_some_and(|s| !s.trim().is_empty())
    });
    let error = tail.iter().any(|m| {
        m["kind"] == "activity"
            && m["tool"]["ok"] == false
            && m["tool"]["name"].as_str().is_some_and(|s| {
                s.trim()
                    .get(..6)
                    .is_some_and(|p| p.eq_ignore_ascii_case("error:"))
            })
    });
    if terminal || (!reply && error) {
        "failed"
    } else {
        "settled"
    }
}
