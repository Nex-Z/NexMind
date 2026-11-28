use super::{Schedule, trigger_info::DAYS};
use serde_json::{Value, json};

type Input<T> = Result<T, &'static str>;

fn timestamp(v: &Value) -> Input<i64> {
    v.as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s.trim()).ok())
        .map(|d| d.timestamp_millis())
        .ok_or("Use an RFC3339 date-time with an explicit timezone offset.")
}
fn days(v: &Value) -> Input<Vec<i64>> {
    let mut result = Vec::new();
    for day in v
        .as_array()
        .ok_or("Provide weekdays as a list of weekday names.")?
    {
        let lower = day.as_str().unwrap_or("").trim().to_ascii_lowercase();
        let canonical = match lower.as_str() {
            "tues" => "tue",
            "thur" | "thurs" => "thu",
            name => name,
        };
        let idx = DAYS
            .iter()
            .position(|d| *d == canonical || &d[..3] == canonical)
            .ok_or("Unknown weekday name.")? as i64;
        if !result.contains(&idx) {
            result.push(idx);
        }
    }
    result.sort_unstable();
    Ok(result)
}
fn interval(v: &Value, now: i64) -> Input<(Value, bool)> {
    let val = |a: &str, b: &str| v.get(a).or_else(|| v.get(b));
    let minutes = val("every_minutes", "everyMinutes")
        .and_then(|n| n.as_i64().or_else(|| n.as_str()?.parse().ok()))
        .filter(|n| (5..=1440).contains(n))
        .ok_or("Set every_minutes to a whole number from 5 to 1440.")?;
    let anchor = val("starts_at", "anchorAt").map(timestamp).transpose()?;
    let mut out =
        json!({"type":"interval","anchorAt":anchor.unwrap_or(now),"everyMinutes":minutes});
    for key in ["every_day", "all_day", "never_ends"] {
        if v.get(key).is_some_and(|v| !v.is_boolean() && !v.is_null()) {
            return Err("Interval flags must be boolean.");
        }
    }
    if let Some(value) = v.get("weekdays") {
        let list = days(value)?;
        if list.is_empty() || v["every_day"] == true {
            return Err("Choose nonempty weekdays or every_day.");
        }
        out["weekdays"] = json!(list);
    }
    if v.get("window").is_some_and(|w| {
        w.as_object().is_none_or(|o| {
            o.keys().any(|k| k != "start" && k != "end")
                || !w["start"].is_string()
                || !w["end"].is_string()
        })
    }) {
        return Err("The window requires start and end in HH:MM.");
    }
    let start = v.get("window_start").or_else(|| v["window"].get("start"));
    let end = v.get("window_end").or_else(|| v["window"].get("end"));
    if start.is_some() || end.is_some() {
        if v["all_day"] == true {
            return Err("Choose a time window or all_day.");
        }
        out["window"] = json!({"start":start.and_then(Value::as_str).ok_or("Missing window start.")?,"end":end.and_then(Value::as_str).ok_or("Missing window end.")?});
    }
    if let Some(date) = val("ends_at", "endsAt") {
        if v["never_ends"] == true {
            return Err("Choose ends_at or never_ends.");
        }
        out["endsAt"] = json!(timestamp(date)?);
    }
    Ok((out, anchor.is_none()))
}
pub(super) fn parse(value: &Value, now: i64) -> Input<(Schedule, bool)> {
    let decoded;
    let v = if let Some(text) = value.as_str() {
        decoded = serde_json::from_str(text).map_err(|_| "Invalid schedule JSON.")?;
        &decoded
    } else {
        value
    };
    let kind = v["type"].as_str().unwrap_or("").trim().to_ascii_lowercase();
    let keys: &[&str] = match kind.as_str() {
        "once" => &["at"],
        "weekly" | "daily" => &["time", "weekdays"],
        "cron" => &["expression", "timeZone"],
        "interval" => &[
            "every_minutes",
            "everyMinutes",
            "starts_at",
            "anchorAt",
            "ends_at",
            "endsAt",
            "weekdays",
            "window",
            "window_start",
            "window_end",
            "every_day",
            "all_day",
            "never_ends",
        ],
        _ => return Err("Choose once, daily, weekly, interval, or cron for the schedule."),
    };
    if v.as_object()
        .is_none_or(|o| o.keys().any(|k| k != "type" && !keys.contains(&k.as_str())))
    {
        return Err("Unsupported field for this schedule type.");
    }
    let (wire, implicit) = match kind.as_str() {
        "once" => {
            let at = timestamp(&v["at"])?;
            if at <= now {
                return Err("Choose a future time.");
            }
            (json!({"type":"once","at":at}), false)
        }
        "weekly" | "daily" => {
            let list = v.get("weekdays").map(days).transpose()?.unwrap_or_default();
            if list.is_empty() && kind == "weekly" {
                return Err("Provide weekdays for a weekly schedule.");
            }
            (
                json!({"type":"daily","time":v["time"].as_str().unwrap_or("").trim(),"weekdays":list}),
                false,
            )
        }
        "interval" => interval(v, now)?,
        _ => (
            json!({"type":"cron","expression":v["expression"],"timeZone":v["timeZone"]}),
            false,
        ),
    };
    Ok((
        serde_json::from_value(wire).map_err(|_| "Invalid clock, cron expression or timezone.")?,
        implicit,
    ))
}
