use regex::Regex;
use std::sync::LazyLock;

pub(crate) struct Entry<'a> {
    pub date: &'a str,
    pub body: &'a str,
    pub end: usize,
}

pub(crate) fn entry<'a>(lines: &[&'a str], start: usize) -> Option<Entry<'a>> {
    static DATED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^- (\d{4}-\d\d-\d\d) · (?:from [^·\n]* · )?(.*)$").unwrap());
    let head = lines[start].trim_end_matches(['\n', '\r']);
    let parts = DATED.captures(head)?;
    let mut open = head.matches("```").count() % 2 == 1;
    let mut end = start + 1;
    for (j, line) in lines[end..].iter().enumerate() {
        let line = line.trim_end_matches(['\n', '\r']);
        if DATED.is_match(line)
            || (!open && !line.starts_with([' ', '\t']) && !line.starts_with("```"))
        {
            break;
        }
        if line.matches("```").count() % 2 == 1 {
            open = !open;
        }
        if !open {
            end = start + 2 + j;
        }
    }
    Some(Entry {
        date: parts.get(1)?.as_str(),
        body: parts.get(2)?.as_str(),
        end,
    })
}

static MARKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?: · (?:updated|confirmed|until|expired|superseded|moved) [0-9]{4}-[0-9]{2}-[0-9]{2})+$",
    )
    .unwrap()
});
static UNTIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r" · until ([0-9]{4}-[0-9]{2}-[0-9]{2})(?: · |$)").unwrap());
fn live_entries<'a>(lines: &[&'a str]) -> Vec<(usize, Entry<'a>)> {
    let mut result = Vec::new();
    let mut n = 0;
    while n < lines.len() {
        let i = n;
        n += 1;
        if let Some(note) = entry(lines, i) {
            n = note.end;
            if !note.body.starts_with("~~") {
                result.push((i, note));
            }
        }
    }
    result
}
impl crate::Workspace {
    pub fn tidy_memory_entries(
        &self,
        bot: i64,
        today: &str,
    ) -> crate::memory_files::Result<(usize, usize)> {
        let mut total = self.tidy_memory_file(bot, crate::memory_files::INDEX, today)?;
        let topics = self.list_memory_files(bot, "memory")?;
        let mut paths: Vec<_> = topics
            .iter()
            .filter_map(|row| row["path"].as_str())
            .collect();
        paths.sort_unstable();
        for path in paths {
            if path == crate::memory_archive::PATH {
                continue;
            }
            let (duplicates, expired) = self.tidy_memory_file(bot, path, today)?;
            total.0 += duplicates;
            total.1 += expired;
        }
        Ok(total)
    }

    // Called on the version already cleaned of expired and duplicate lines.
    pub fn memory_contradiction_check(
        &self,
        bot: i64,
        path: &str,
    ) -> crate::memory_files::Result<Option<(String, String)>> {
        let doc = self.memory_file(bot, path)?;
        let text = doc["text"].as_str().unwrap();
        let lines: Vec<_> = text.split('\n').collect();
        let entries = live_entries(&lines);
        if entries.len()
            < if path == crate::memory_files::INDEX {
                5
            } else {
                2
            }
        {
            return Ok(None);
        }
        let mut prompt = String::from(
            "Identify direct contradictions among these dated notebook entries. Keep the newer fact unless the earlier entry is a correction. Preserve unrelated facts from the losing entry in remainder. Return JSON only: {\"pairs\":[{\"a\":0,\"b\":1,\"keep\":\"b\",\"remainder\":\"optional\"}]}. Use an empty pairs array if none conflict.\n",
        );
        for (n, (_, entry)) in entries.iter().take(200).enumerate() {
            use std::fmt::Write;
            writeln!(
                prompt,
                "[{n}] ({}) {}",
                entry.date,
                MARKS.replace(entry.body, "")
            )
            .unwrap();
        }
        Ok(Some((doc["hash"].as_str().unwrap().to_owned(), prompt)))
    }

    pub fn apply_memory_contradictions(
        &self,
        bot: i64,
        path: &str,
        expected: &str,
        answer: &str,
        today: &str,
    ) -> crate::memory_files::Result<(usize, usize)> {
        use crate::memory_files::{Error, INDEX};
        use std::collections::{HashMap, HashSet};
        let doc = self.memory_file(bot, path)?;
        let text = doc["text"].as_str().unwrap();
        if doc["hash"] != expected {
            return Err(Error::Conflict(text.to_owned()));
        }
        let lines: Vec<_> = text.split('\n').collect();
        let entries = live_entries(&lines);
        let budget = (entries.len() / 5).max(usize::from(path != INDEX));
        let mut replacements = HashMap::new();
        let mut used = HashSet::new();
        let mut seen = HashSet::new();
        let mut deferred = 0;
        static FENCE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?s)`{3}(?:json)?\s*(.*?)`{3}").unwrap());
        let fenced = FENCE.captures(answer);
        let candidate = fenced
            .as_ref()
            .and_then(|c| c.get(1))
            .map_or(answer, |m| m.as_str());
        let parsed = candidate
            .find('{')
            .zip(candidate.rfind('}'))
            .and_then(|(start, end)| candidate.get(start..=end))
            .and_then(|v| serde_json::from_str::<serde_json::Value>(v).ok());
        for pair in parsed
            .as_ref()
            .and_then(|p| p["pairs"].as_array())
            .into_iter()
            .flatten()
        {
            let (Some(a), Some(b)) = (pair["a"].as_u64(), pair["b"].as_u64()) else {
                continue;
            };
            if a == b || a.max(b) >= entries.len().min(200) as u64 {
                continue;
            }
            let loser = match pair["keep"].as_str() {
                Some("a") => b,
                Some("b") => a,
                _ => continue,
            };
            if !seen.insert((a.min(b), a.max(b))) || used.contains(&a) || used.contains(&b) {
                continue;
            }
            if replacements.len() >= budget {
                deferred += 1;
                continue;
            }
            used.extend([a, b]);
            let (line, entry) = &entries[loser as usize];
            let head = lines[*line].trim_end_matches('\r');
            let prefix = &head[..head.len() - entry.body.len()];
            let body = MARKS.replace(entry.body, "");
            let mut new = format!("{prefix}~~{}~~ · superseded {today}", body.trim());
            if let Some(rest) = pair["remainder"].as_str() {
                let rest = rest
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .replace("~~", "");
                let rest = rest.trim();
                let mut units = 0;
                let end = rest
                    .char_indices()
                    .find_map(|(i, c)| {
                        units += c.len_utf16();
                        (units > 300).then_some(i)
                    })
                    .unwrap_or(rest.len());
                let rest = &rest[..end];
                if !rest.is_empty() {
                    new.push_str(&format!("\n- {today} · from tidy-up · {rest}"));
                }
            }
            replacements.insert(*line, new);
        }
        let count = replacements.len();
        if count > 0 {
            let after = lines
                .iter()
                .enumerate()
                .map(|(i, line)| replacements.get(&i).map_or(*line, String::as_str))
                .collect::<Vec<_>>()
                .join("\n");
            self.write_memory(bot, path, Some(&after), Some(expected), "tidy")?;
        }
        Ok((count, deferred))
    }
    fn tidy_memory_file(
        &self,
        bot: i64,
        path: &str,
        today: &str,
    ) -> crate::memory_files::Result<(usize, usize)> {
        use std::collections::HashMap;
        let doc = self.memory_file(bot, path)?;
        let lines: Vec<_> = doc["text"].as_str().unwrap().split('\n').collect();
        let mut winners = HashMap::new();
        let mut removed = vec![false; lines.len()];
        let mut next = 0;
        let mut expired = 0;
        let mut archived = String::new();
        let mut duplicates = 0;
        while next < lines.len() {
            let index = next;
            next += 1;
            let Some(note) = entry(&lines, index) else {
                continue;
            };
            next = note.end;
            if note.body.starts_with("~~") {
                continue;
            }
            if UNTIL.captures(note.body).is_some_and(|m| &m[1] < today) {
                removed[index..next].fill(true);
                expired += 1;
                archived.push_str(lines[index].trim_end_matches('\r'));
                archived.push_str(" · expired ");
                archived.push_str(today);
                archived.push('\n');
                for continuation in &lines[index + 1..next] {
                    archived.push_str(continuation);
                    archived.push('\n');
                }
                continue;
            }
            let key = crate::about_me::fact_identity(
                MARKS.replace(note.body, "").trim().trim_end_matches("~~"),
            );
            if key.is_empty() {
                continue;
            }
            let current = (note.date, index);
            let winner = winners.entry(key).or_insert(current);
            if *winner != current {
                duplicates += 1;
                removed[current.min(*winner).1] = true;
                *winner = current.max(*winner);
            }
        }
        let count = removed.iter().filter(|&&v| v).count();
        if count > 0 {
            let clean = lines
                .into_iter()
                .zip(removed)
                .filter_map(|(line, drop)| (!drop).then_some(line))
                .collect::<Vec<_>>()
                .join("\n");
            self.save_memory(
                bot,
                path,
                Some(&clean),
                doc["hash"].as_str(),
                "tidy",
                None,
                &archived,
            )?;
        }
        Ok((duplicates, expired))
    }
}

#[cfg(test)]
mod tests {
    use crate::{Workspace, memory_files::INDEX};
    #[test]
    fn topic_check_preserves_external_changes_and_multilingual_remainders()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.sqlite3");
        let db = Workspace::open(&path)?;
        let editor = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let topic = "memory/travel.md";
        let body = "- 2025-01-01 · Lives in Paris\n- 2025-01-02 · Lives in Lyon\n";
        db.write_memory(bot, topic, Some(body), None, "ui")?;
        let (original, _) = db.memory_contradiction_check(bot, topic)?.unwrap();
        let edited = format!("旅行记录\n{body}");
        editor.write_memory(bot, topic, Some(&edited), Some(&original), "ui")?;
        let prefix = format!("{}🌲", "茶".repeat(298));
        let answer = serde_json::json!({"pairs":[{"a":0,"b":1,"keep":"b","remainder":format!("{prefix}余")}]}).to_string();
        assert!(matches!(
            db.apply_memory_contradictions(bot, topic, &original, &answer, "2025-01-03"),
            Err(crate::memory_files::Error::Conflict(_))
        ));
        assert_eq!(editor.memory_file(bot, topic)?["text"], edited);
        let (current, _) = db.memory_contradiction_check(bot, topic)?.unwrap();
        assert_eq!(
            db.apply_memory_contradictions(bot, topic, &current, &answer, "2025-01-03")?,
            (1, 0)
        );
        assert_eq!(
            editor.memory_file(bot, topic)?["text"],
            format!(
                "旅行记录\n- 2025-01-01 · ~~Lives in Paris~~ · superseded 2025-01-03\n- 2025-01-03 · from tidy-up · {prefix}\n- 2025-01-02 · Lives in Lyon\n"
            )
        );
        Ok(())
    }
    #[test]
    fn contradiction_pairs_preserve_remainders_and_reject_stale_indices()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let db = Workspace::open(&dir.path().join("workspace.sqlite3"))?;
        let bot = db.create_bot("Writer")?;
        let body = "- 2025-01-01 · from Chat · Lives in Paris and plays piano\n- 2025-01-02 · Lives in Lyon\n- 2025-01-03 · Office is blue\n- 2025-01-04 · Office is green\n- 2025-01-05 · Likes tea\n";
        db.write_memory(bot, INDEX, Some(body), None, "ui")?;
        let (hash, prompt) = db.memory_contradiction_check(bot, INDEX)?.unwrap();
        assert!(prompt.contains("[0] (2025-01-01) Lives in Paris and plays piano"));
        let answer = r#"{"pairs":[{"a":-1,"b":1,"keep":"b"},{"a":0,"b":1,"keep":"b","remainder":"Plays   piano"},{"a":1,"b":0,"keep":"a"},{"a":2,"b":3,"keep":"b"}]}"#;
        assert_eq!(
            db.apply_memory_contradictions(bot, INDEX, &hash, answer, "2025-01-06")?,
            (1, 1)
        );
        let text = db.memory_file(bot, INDEX)?["text"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(text.starts_with("- 2025-01-01 · from Chat · ~~Lives in Paris and plays piano~~ · superseded 2025-01-06\n- 2025-01-06 · from tidy-up · Plays piano\n"));
        assert!(matches!(
            db.apply_memory_contradictions(bot, INDEX, &hash, answer, "2025-01-06"),
            Err(crate::memory_files::Error::Conflict(_))
        ));
        assert_eq!(db.memory_file(bot, INDEX)?["text"], text);
        Ok(())
    }
    #[test]
    fn tidy_duplicates_keeps_newest_live_fact_and_handwritten_lines()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.sqlite");
        let db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let kept = "Manual text\n- 2025-02-03 · from Chat · Café.\n- 2025-01-01 · C++\n- 2025-01-01 · C\n- 2025-01-01 · ~~Café~~\n- 2025-02-01 · today · until 2025-02-03\n";
        let body = format!(
            "- 2025-02-03 · Cafe\u{301}\n{kept}- 2025-01-01 · expired · until 2025-02-02\n  continuation\n- 2025-01-01 · Café · confirmed 2025-01-02\n"
        );
        db.write_memory(bot, INDEX, Some(&body), None, "ui")?;
        assert_eq!(db.tidy_memory_entries(bot, "2025-02-03")?, (2, 1));
        let reopened = Workspace::open(&path)?;
        assert_eq!(reopened.memory_file(bot, INDEX)?["text"], kept);
        assert_eq!(reopened.tidy_memory_entries(bot, "2025-02-03")?, (0, 0));
        assert_eq!(
            reopened.memory_file(bot, crate::memory_archive::PATH)?["text"],
            "- 2025-01-01 · expired · until 2025-02-02 · expired 2025-02-03\n  continuation\n"
        );
        Ok(())
    }
}
