use super::calendar::resolve;
use chrono::{DateTime, Datelike, Timelike};
use chrono_tz::Tz;
use croner::Cron;
use rusqlite::{Error, Result};
use serde::Deserialize;
use std::{str::FromStr, sync::Arc};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    expression: String,
    time_zone: String,
}

#[derive(Clone, Deserialize)]
#[serde(try_from = "Input")]
pub struct CronPlan {
    pub(super) expression: String,
    pub(super) zone: Tz,
    pattern: Arc<Cron>,
}
impl TryFrom<Input> for CronPlan {
    type Error = Error;
    fn try_from(input: Input) -> Result<Self> {
        Self::parse(&input.expression, &input.time_zone)
    }
}
impl CronPlan {
    pub fn parse(expression: &str, zone: &str) -> Result<Self> {
        let expression = expression.split_whitespace().collect::<Vec<_>>().join(" ");
        let zone = zone.trim();
        if expression.len() > 256
            || expression.split(' ').count() != 5
            || expression.contains('@')
            || zone.len() > 128
            || (zone != "UTC" && !zone.contains('/'))
        {
            return Err(Error::InvalidQuery);
        }
        let zone = Tz::from_str(zone).map_err(|_| Error::InvalidQuery)?;
        let pattern = Cron::from_str(&expression).map_err(|_| Error::InvalidQuery)?;
        Ok(Self {
            expression,
            zone,
            pattern: Arc::new(pattern),
        })
    }
    fn occurrence(&self, at: i64, forward: bool) -> Option<i64> {
        let at_local = DateTime::from_timestamp_millis(at)?.with_timezone(&self.zone);
        let mut cursor = at_local.naive_local().with_nanosecond(0)?;
        let mut inclusive = !forward;
        // During a backward transition several successive civil minutes can map before the cursor.
        for _ in 0..=1440 {
            let civil = if forward {
                self.pattern.find_next_occurrence(&cursor, inclusive)
            } else {
                self.pattern.find_previous_occurrence(&cursor, inclusive)
            }
            .ok()?;
            if civil.year() > 3000 {
                return None;
            }
            let instant = resolve(&self.zone, civil)?;
            if (forward && instant > at) || (!forward && instant <= at) {
                return Some(instant);
            }
            cursor = civil;
            inclusive = false;
        }
        None
    }
    pub(super) fn next(&self, after: i64) -> Option<i64> {
        self.occurrence(after, true)
    }
    pub fn preview(&self, after: i64, count: usize) -> Result<Vec<DateTime<Tz>>> {
        if !(1..=1000).contains(&count) {
            return Err(Error::InvalidQuery);
        }
        let mut cursor = after;
        let mut dates = Vec::new();
        for _ in 0..count {
            let Some(next) = self.next(cursor) else {
                break;
            };
            let d = DateTime::from_timestamp_millis(next).ok_or(Error::InvalidQuery)?;
            dates.push(d.with_timezone(&self.zone));
            cursor = next;
        }
        Ok(dates)
    }
    pub(super) fn passed(&self, first: i64, now: i64) -> (i64, i64) {
        let mut at = first;
        for count in 0..2000 {
            match self.next(at) {
                Some(next) if next <= now => at = next,
                _ => return (at, count),
            }
        }
        let latest = self.occurrence(now, false).unwrap_or(at).max(at);
        let average = (at - first).max(1) as f64 / 2000.0;
        (
            latest,
            2000 + ((latest - at) as f64 / average).round() as i64,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Workspace, routines::RoutinePatch};
    use chrono::TimeZone;
    use serde_json::json;
    fn utc(m: u32, d: u32, h: u32, min: u32) -> i64 {
        chrono::Utc
            .with_ymd_and_hms(2026, m, d, h, min, 0)
            .unwrap()
            .timestamp_millis()
    }
    #[test]
    fn calendar_handles_month_end_and_new_york_clock_changes() -> Result<()> {
        let monthly = CronPlan::parse("  0  9  L * * ", "America/New_York")?;
        assert_eq!(monthly.next(utc(2, 1, 0, 0)), Some(utc(2, 28, 14, 0)));
        let feb = chrono::Utc.with_ymd_and_hms(2028, 2, 1, 0, 0, 0).unwrap();
        let leap = chrono::Utc.with_ymd_and_hms(2028, 2, 29, 14, 0, 0).unwrap();
        assert_eq!(
            monthly.next(feb.timestamp_millis()),
            Some(leap.timestamp_millis())
        );
        let forward = CronPlan::parse("30 2 * * *", "America/New_York")?;
        assert_eq!(forward.next(utc(3, 8, 5, 0)), Some(utc(3, 8, 7, 30)));
        let backward = CronPlan::parse("30 1 * * *", "America/New_York")?;
        assert_eq!(backward.next(utc(11, 1, 4, 0)), Some(utc(11, 1, 5, 30)));
        assert_eq!(backward.next(utc(11, 1, 5, 30)), Some(utc(11, 2, 6, 30)));
        assert_eq!(backward.next(utc(11, 1, 6, 20)), Some(utc(11, 2, 6, 30)));
        let minute = CronPlan::parse("* * * * *", "Asia/Kolkata")?;
        let first = utc(1, 1, 0, 0);
        let last = first + 4999 * 60000;
        assert_eq!(minute.passed(first, last + 100), (last, 4999));
        assert!(minute.preview(first, 0).is_err());
        assert!(CronPlan::parse("0 9 31 2 *", "UTC")?.next(first).is_none());
        Ok(())
    }

    #[test]
    fn stored_rule_survives_reopen_and_invalid_updates_roll_back() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cron.db");
        let db = Workspace::open(&path)?;
        let bot = db.create_bot("Review")?;
        let rule = json!({"type":"cron","expression":"0 9 L * *","timeZone":"America/New_York"});
        let patch = |v| serde_json::from_value::<RoutinePatch>(v).unwrap();
        let now = utc(2, 1, 0, 0);
        let r=db.save_routine(None,patch(json!({"botId":bot.to_string(),"name":"Month end","prompt":"Summarize","schedule":rule})),now)?;
        assert_eq!(r["schedule"], rule);
        assert_eq!(r["nextRunAt"], utc(2, 28, 14, 0));
        drop(db);
        let db = Workspace::open(&path)?;
        for (k, v) in [
            ("timeZone", json!("+08:00")),
            ("expression", json!("@daily")),
            ("expression", json!("* * * * * *")),
            ("endsAt", json!(0)),
        ] {
            let mut invalid = rule.clone();
            invalid[k] = v;
            assert!(serde_json::from_value::<RoutinePatch>(json!({"schedule":invalid})).is_err());
        }
        let mut impossible = rule.clone();
        impossible["expression"] = json!("0 9 31 2 *");
        assert!(
            db.save_routine(
                Some(1),
                patch(json!({"enabled":false,"schedule":impossible})),
                now
            )
            .is_err()
        );
        assert_eq!(db.routines()?["routines"][0], r);
        db.dispatch_routine(utc(4, 30, 13, 1))?;
        let list = db.routines()?;
        assert_eq!(list["runs"][1]["skippedCount"], 2);
        assert_eq!(list["runs"][0]["scheduledFor"], utc(4, 30, 13, 0));
        assert_eq!(list["routines"][0]["nextRunAt"], utc(5, 31, 13, 0));
        Ok(())
    }
}
