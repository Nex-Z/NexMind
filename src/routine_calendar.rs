use chrono::{
    DateTime, Datelike, Days, Duration, LocalResult, NaiveDate, NaiveTime, Offset, TimeZone,
};
use rusqlite::{Error, Result};

#[derive(Clone, Copy)]
pub(super) struct Daily {
    time: NaiveTime,
    mask: u8,
}
impl Daily {
    pub(super) fn parse(clock: &str, days: &[i64]) -> Result<Self> {
        if clock.len() != 5
            || !clock.as_bytes().iter().enumerate().all(|(i, b)| {
                if i == 2 {
                    *b == b':'
                } else {
                    b.is_ascii_digit()
                }
            })
        {
            return Err(Error::InvalidQuery);
        }
        let time = NaiveTime::parse_from_str(clock, "%H:%M").map_err(|_| Error::InvalidQuery)?;
        let mask = days
            .iter()
            .filter(|n| (0..7).contains(*n))
            .fold(0, |bits, n| bits | (1u8 << n));
        Ok(Self {
            time,
            mask: if mask == 0 { 127 } else { mask },
        })
    }
    pub(super) fn days(self) -> Vec<i64> {
        (0..7).filter(|n| self.mask & (1 << n) != 0).collect()
    }
    fn allows(self, date: NaiveDate) -> bool {
        self.mask & (1 << date.weekday().num_days_from_sunday()) != 0
    }
    fn on<T: TimeZone>(self, zone: &T, date: NaiveDate) -> Option<i64> {
        let local = date.and_time(self.time);
        resolve(zone, local)
    }
    pub(super) fn next<T: TimeZone>(self, zone: &T, after: i64) -> Option<i64> {
        let today = DateTime::from_timestamp_millis(after)?
            .with_timezone(zone)
            .date_naive();
        (0..=8)
            .filter_map(|n| today.checked_add_days(Days::new(n)))
            .filter(|d| self.allows(*d))
            .filter_map(|d| self.on(zone, d))
            .find(|&at| at > after)
    }
    pub(super) fn passed<T: TimeZone>(self, zone: &T, first: i64, now: i64) -> Result<(i64, i64)> {
        let local = |at| {
            DateTime::from_timestamp_millis(at)
                .map(|d| d.with_timezone(zone).date_naive())
                .ok_or(Error::InvalidQuery)
        };
        let today = local(now)?;
        let newest = (0..=8)
            .filter_map(|n| today.checked_sub_days(Days::new(n)))
            .filter(|d| self.allows(*d))
            .filter_map(|d| self.on(zone, d))
            .find(|&at| at <= now)
            .unwrap_or(first)
            .max(first);
        let start = local(first)?;
        let days = (local(newest)? - start).num_days().max(0);
        let weeks = days / 7;
        let mut older = weeks * i64::from(self.mask.count_ones());
        for delta in 1..=days % 7 {
            let day = start
                .checked_add_days(Days::new(delta as u64))
                .ok_or(Error::InvalidQuery)?;
            older += i64::from(self.allows(day));
        }
        Ok((newest, older))
    }
}

pub(crate) fn resolve<T: TimeZone>(zone: &T, local: chrono::NaiveDateTime) -> Option<i64> {
    let instant = match zone.from_local_datetime(&local) {
        LocalResult::Single(d) => d,
        LocalResult::Ambiguous(first, second) => first.min(second),
        LocalResult::None => {
            // Civil clocks inside a forward transition advance by that transition's offset change.
            let before = zone
                .from_local_datetime(&local.checked_sub_days(Days::new(2))?)
                .earliest()?;
            let after = zone
                .from_local_datetime(&local.checked_add_days(Days::new(2))?)
                .latest()?;
            let jump =
                after.offset().fix().local_minus_utc() - before.offset().fix().local_minus_utc();
            zone.from_local_datetime(&local.checked_add_signed(Duration::seconds(jump.into()))?)
                .earliest()?
        }
    };
    Some(instant.timestamp_millis())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Workspace,
        routines::{RoutinePatch, Schedule},
    };
    use chrono::{FixedOffset, Local};
    #[test]
    fn weekdays_stay_on_local_dates_and_skip_unselected_days() -> Result<()> {
        let zone = FixedOffset::east_opt(8 * 3600).unwrap();
        let at = |m, d, h, min| {
            zone.with_ymd_and_hms(2026, m, d, h, min, 0)
                .unwrap()
                .timestamp_millis()
        };
        let cal = Daily::parse("09:05", &[5, 1, 5, 8])?;
        assert_eq!(cal.days(), [1, 5]);
        assert_eq!(cal.next(&zone, at(11, 27, 8, 0)), Some(at(11, 27, 9, 5)));
        assert_eq!(cal.next(&zone, at(11, 27, 9, 5)), Some(at(11, 30, 9, 5)));
        assert_eq!(
            cal.passed(&zone, at(11, 27, 9, 5), at(12, 7, 9, 6))?,
            (at(12, 7, 9, 5), 3)
        );
        assert!(Daily::parse("9:05", &[]).is_err());
        assert_eq!(Daily::parse("00:00", &[])?.days().len(), 7);
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("weekly.db");
        let db = Workspace::open(&path)?;
        let bot = db.create_bot("Review")?;
        let local = |m, d, h, min| {
            Local
                .with_ymd_and_hms(2026, m, d, h, min, 0)
                .earliest()
                .unwrap()
                .timestamp_millis()
        };
        let start = local(11, 27, 8, 0);
        let daily = Schedule::Daily {
            time: "09:05".into(),
            weekdays: vec![5, 1, 5],
        };
        let item = db.save_routine(
            None,
            RoutinePatch {
                name: Some("Checks".into()),
                prompt: Some("Review".into()),
                bot_id: Some(bot.to_string()),
                schedule: Some(daily),
                ..Default::default()
            },
            start,
        )?;
        assert_eq!(item["schedule"]["weekdays"], serde_json::json!([1, 5]));
        drop(db);
        let db = Workspace::open(&path)?;
        db.dispatch_routine(local(12, 7, 9, 6))?;
        let view = db.routines()?;
        assert_eq!(view["runs"][1]["skippedCount"], 3);
        assert_eq!(view["runs"][0]["scheduledFor"], local(12, 7, 9, 5));
        assert_eq!(view["routines"][0]["nextRunAt"], local(12, 11, 9, 5));
        Ok(())
    }
}
