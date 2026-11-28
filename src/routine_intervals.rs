use super::*;
use chrono::{Datelike, Local, TimeZone, Timelike};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WindowHours {
    pub start: String,
    pub end: String,
}
fn explicit<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}
#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IntervalPattern {
    pub anchor_at: i64,
    pub every_minutes: i64,
    #[serde(default, deserialize_with = "explicit")]
    pub weekdays: Option<Option<Vec<i64>>>,
    #[serde(default, deserialize_with = "explicit")]
    pub window: Option<Option<WindowHours>>,
    #[serde(default, deserialize_with = "explicit")]
    pub ends_at: Option<Option<i64>>,
}
fn minute(s: &str) -> Result<u32> {
    let t =
        chrono::NaiveTime::parse_from_str(s, "%H:%M").map_err(|_| rusqlite::Error::InvalidQuery)?;
    if t.format("%H:%M").to_string() != s {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(t.hour() * 60 + t.minute())
}
#[derive(Clone, Copy)]
pub(super) struct Interval {
    pub anchor: i64,
    pub minutes: i64,
    days: u8,
    start: u32,
    end: u32,
    until: i64,
}
impl IntervalPattern {
    pub(super) fn inherit(&mut self, old: &Value) -> Result<()> {
        if old["type"] != "interval" {
            return Ok(());
        }
        let prev: Schedule =
            serde_json::from_value(old.clone()).map_err(|_| rusqlite::Error::InvalidQuery)?;
        if let Schedule::Interval(p) = prev {
            if self.weekdays.is_none() {
                self.weekdays = p.weekdays;
            }
            if self.window.is_none() {
                self.window = p.window;
            }
            if self.ends_at.is_none() {
                self.ends_at = p.ends_at;
            }
        }
        Ok(())
    }
    pub(super) fn validated(&self) -> Result<Interval> {
        let anchor = self.anchor_at;
        let minutes = self.every_minutes;
        if !(0..=MAX_DATE).contains(&anchor) || !(5..=1440).contains(&minutes) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let mut days = 127u8;
        if let Some(Some(week)) = &self.weekdays {
            days = 0;
            for &d in week {
                if !(0..7).contains(&d) || days & (1 << d) != 0 {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                days |= 1 << d;
            }
            if days == 0 {
                return Err(rusqlite::Error::InvalidQuery);
            }
        }
        let (start, end) = match &self.window {
            Some(Some(w)) => {
                let start = minute(&w.start)?;
                let end = minute(&w.end)?;
                if end.saturating_sub(start) < minutes as u32 {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                (start, end)
            }
            _ => (0, 1440),
        };
        let until = self.ends_at.flatten().unwrap_or(MAX_DATE);
        if !(anchor..=MAX_DATE).contains(&until) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        Ok(Interval {
            anchor,
            minutes,
            days,
            start,
            end,
            until,
        })
    }
    pub(super) fn restrictions(&self) -> Result<Value> {
        let i = self.validated()?;
        let mut v = json!({});
        if i.days != 127 {
            v["weekdays"] = json!(
                (0..7)
                    .filter(|n| i.days & (1 << n) != 0)
                    .collect::<Vec<_>>()
            );
        }
        if let Some(Some(w)) = &self.window {
            v["window"] = json!(w);
        }
        if let Some(Some(at)) = self.ends_at {
            v["endsAt"] = json!(at);
        }
        Ok(v)
    }
}
impl Interval {
    fn allows<T: TimeZone>(self, zone: &T, at: i64) -> bool {
        if self.days == 127 && self.start == 0 && self.end == 1440 {
            return true;
        }
        let Some(d) = chrono::DateTime::from_timestamp_millis(at) else {
            return false;
        };
        let local = d.with_timezone(zone);
        let clock = local.hour() * 60 + local.minute();
        self.days & (1 << local.weekday().num_days_from_sunday()) != 0
            && (self.start..self.end).contains(&clock)
    }
    fn walk(self, zone: &impl TimeZone, start: i64, step: i64) -> Option<i64> {
        let mut at = start;
        for _ in 0..=(16 * 1440 / self.minutes + 2) {
            if at < self.anchor || at > self.until {
                return None;
            }
            if self.allows(zone, at) {
                return Some(at);
            }
            at = at.checked_add(step)?;
        }
        None
    }
    pub(super) fn next(self, after: i64) -> Option<i64> {
        self.walk(
            &Local,
            super::next(self.anchor, Some(self.minutes), after)?,
            self.minutes * 60_000,
        )
    }
    pub(super) fn passed(self, first: i64, now: i64) -> (i64, i64) {
        let step = self.minutes * 60_000;
        let ceiling = now.min(self.until);
        let aligned = self.anchor + ((ceiling - self.anchor) / step) * step;
        let latest = self
            .walk(&Local, aligned, -step)
            .unwrap_or(first)
            .max(first);
        if self.days == 127 && self.start == 0 && self.end == 1440 {
            return (latest, (latest - first) / step);
        }
        let mut count = 0;
        let mut seen = first;
        while seen < latest && count < 2000 {
            let Some(candidate) = self.next(seen) else {
                break;
            };
            seen = candidate;
            count += 1;
        }
        if seen < latest && seen > first {
            count +=
                ((latest - seen) as f64 / ((seen - first) as f64 / count as f64)).round() as i64;
        }
        (latest, count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(day: u32, h: u32, m: u32) -> i64 {
        Local
            .with_ymd_and_hms(2026, 11, day, h, m, 0)
            .single()
            .unwrap()
            .timestamp_millis()
    }

    #[test]
    fn window_filters_anchor_aligned_occurrences_and_includes_the_deadline() -> Result<()> {
        let spec = IntervalPattern {
            anchor_at: at(26, 8, 53),
            every_minutes: 10,
            weekdays: Some(Some(vec![1, 5])),
            window: Some(Some(WindowHours {
                start: "09:00".into(),
                end: "09:23".into(),
            })),
            ends_at: Some(Some(at(30, 9, 13))),
        };
        let interval = spec.validated()?;
        assert_eq!(interval.next(at(26, 8, 0)), Some(at(27, 9, 3)));
        assert_eq!(interval.next(at(27, 9, 3)), Some(at(27, 9, 13)));
        assert_eq!(interval.next(at(27, 9, 13)), Some(at(30, 9, 3)));
        assert_eq!(interval.next(at(30, 9, 3)), Some(at(30, 9, 13)));
        assert_eq!(interval.next(at(30, 9, 13)), None);
        assert_eq!(
            interval.passed(at(27, 9, 3), at(30, 11, 0)),
            (at(30, 9, 13), 3)
        );
        for fields in [
            json!({"weekdays":[]}),
            json!({"weekdays":[2,2]}),
            json!({"weekdays":[7]}),
            json!({"endsAt":0}),
            json!({"window":{"start":"9:00","end":"09:30"}}),
            json!({"window":{"start":"09:00","end":"09:09"}}),
        ] {
            let mut raw = json!({"anchorAt":1,"everyMinutes":10});
            raw.as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            assert!(
                serde_json::from_value::<IntervalPattern>(raw)
                    .unwrap()
                    .validated()
                    .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn interval_patch_preserves_omitted_limits_and_clears_explicit_nulls() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("limits.db");
        let db = Workspace::open(&path)?;
        let bot = db.create_bot("Review")?;
        let base = json!({"type":"interval","anchorAt":at(26,8,53),"everyMinutes":10});
        let mut schedule = base.clone();
        schedule["weekdays"] = json!([5, 1]);
        schedule["window"] = json!({"start":"09:00","end":"09:23"});
        schedule["endsAt"] = json!(at(30, 9, 13));
        let patch = |v| serde_json::from_value::<RoutinePatch>(v).unwrap();
        let saved=db.save_routine(None,patch(json!({"botId":bot.to_string(),"name":"Packing","prompt":"Report","schedule":schedule})),at(26,8,0))?;
        assert_eq!(saved["nextRunAt"], at(27, 9, 3));
        drop(db);
        let db = Workspace::open(&path)?;
        let kept = db.save_routine(Some(1), patch(json!({"schedule":base})), at(26, 8, 0))?;
        assert_eq!(kept["schedule"], saved["schedule"]);
        assert_eq!(kept["schedule"]["weekdays"], json!([1, 5]));
        db.dispatch_routine(at(30, 10, 0))?;
        let snapshot = db.routines()?;
        assert!(snapshot["routines"][0]["nextRunAt"].is_null());
        assert_eq!(snapshot["runs"][1]["skippedCount"], 3);
        assert_eq!(snapshot["runs"][0]["scheduledFor"], at(30, 9, 13));
        let mut cleared = base.clone();
        for key in ["weekdays", "window", "endsAt"] {
            cleared[key] = Value::Null;
        }
        let unrestricted = db.save_routine(
            Some(1),
            patch(json!({"schedule":cleared,"enabled":true})),
            at(30, 10, 0),
        )?;
        assert_eq!(unrestricted["schedule"], base);
        assert_eq!(unrestricted["nextRunAt"], at(30, 10, 3));
        Ok(())
    }
}
