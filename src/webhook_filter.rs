use serde_json::Value;

/// Filters are evaluated in configuration order so a rejected delivery can
/// identify the first field that failed.
pub fn unmatched_field<'a>(fields: &'a [(String, String)], payload: &Value) -> Option<&'a str> {
    fields.iter().find_map(|(field, expected)| {
        let path: Vec<_> = field.split('.').collect();
        let expected = expected.trim().to_lowercase();
        (!matches_path(payload, &path, &expected)).then_some(field.as_str())
    })
}

fn matches_path(value: &Value, path: &[&str], expected: &str) -> bool {
    let Some((step, rest)) = path.split_first() else {
        return match value {
            Value::Array(items) => items.iter().any(|item| matches_scalar(item, expected)),
            other => matches_scalar(other, expected),
        };
    };
    match value {
        Value::Array(items) if !step.is_empty() && step.bytes().all(|b| b.is_ascii_digit()) => step
            .parse::<usize>()
            .ok()
            .and_then(|i| items.get(i))
            .is_some_and(|item| matches_path(item, rest, expected)),
        Value::Array(items) => items.iter().any(|item| matches_path(item, path, expected)),
        Value::Object(map) => map
            .get(*step)
            .is_some_and(|item| matches_path(item, rest, expected)),
        _ => false,
    }
}

fn matches_scalar(value: &Value, expected: &str) -> bool {
    match value {
        Value::String(s) => s.trim().to_lowercase() == expected,
        Value::Number(n) => n.as_f64().is_some_and(|v| {
            if v == 0.0 {
                expected == "0"
            } else if (1e-6..1e21).contains(&v.abs()) {
                v.to_string() == expected
            } else {
                let scientific = format!("{v:e}");
                if v.abs() >= 1e21 {
                    scientific.replace('e', "e+") == expected
                } else {
                    scientific == expected
                }
            }
        }),
        Value::Bool(v) => v.to_string() == expected,
        Value::Null => expected == "null",
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn matches_delivery_fields_and_reports_first_mismatch() {
        let payload = json!({"action":" Opened ","pr":{"number":7,"draft":false},"labels":[{"name":"bug"},{"name":"ui"}],"tags":["a","b"]});
        let mut fields: Vec<_> = [
            ("action", "OPENED"),
            ("pr.number", "7"),
            ("pr.draft", "false"),
            ("labels.name", "ui"),
            ("labels.0.name", "bug"),
            ("tags", "b"),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .into();
        assert_eq!(unmatched_field(&fields, &payload), None);
        fields.extend([
            ("labels.1.name".into(), "bug".into()),
            ("missing".into(), "x".into()),
        ]);
        assert_eq!(unmatched_field(&fields, &payload), Some("labels.1.name"));
    }
}
