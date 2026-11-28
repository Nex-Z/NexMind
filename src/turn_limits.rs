use crate::Workspace;
use rusqlite::{Connection, OptionalExtension, Result, params};

pub const DEFAULT_MINUTES: u16 = 5;
pub(crate) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS room_default_limit(singleton INTEGER PRIMARY KEY CHECK(singleton=1), minutes INTEGER NOT NULL CHECK(minutes BETWEEN 1 AND 1440));
        CREATE TABLE IF NOT EXISTS room_task_limits(thread INTEGER PRIMARY KEY REFERENCES room_threads(id) ON DELETE CASCADE,minutes INTEGER NOT NULL CHECK(minutes BETWEEN 1 AND 1440));
        CREATE INDEX IF NOT EXISTS partial_room_stalls ON job_runs(room,bot) WHERE outcome='timed_out';
        CREATE TABLE IF NOT EXISTS room_stalls(run INTEGER PRIMARY KEY REFERENCES job_runs(id) ON DELETE CASCADE,minutes INTEGER NOT NULL CHECK(minutes BETWEEN 1 AND 1440));")
}

impl Workspace {
    pub fn room_stalls(
        &self,
    ) -> Result<std::collections::HashMap<crate::history::Thread, (i64, u16)>> {
        let mut query=self.0.prepare_cached("SELECT r.thread,r.bot,s.minutes FROM room_stalls s JOIN job_runs r ON r.id=s.run
            WHERE NOT EXISTS (SELECT 1 FROM job_runs newer WHERE newer.thread=r.thread AND newer.id>r.id)")?;
        query
            .query_map([], |r| {
                let wire: String = r.get(0)?;
                let thread = crate::history::Thread::from_wire(&wire)
                    .ok_or(rusqlite::Error::InvalidQuery)?;
                Ok((thread, (r.get(1)?, r.get(2)?)))
            })?
            .collect()
    }
    pub fn default_room_limit(&self) -> Result<u16> {
        Ok(self
            .0
            .query_row(
                "SELECT minutes FROM room_default_limit WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(DEFAULT_MINUTES))
    }
    pub fn room_limit(&self, thread: i64) -> Result<u16> {
        self.0.query_row("SELECT coalesce(l.minutes,(SELECT minutes FROM room_default_limit WHERE singleton=1),?2) FROM room_threads t LEFT JOIN room_task_limits l ON l.thread=t.id WHERE t.id=?1",params![thread,DEFAULT_MINUTES],|r|r.get(0))
    }
    pub fn set_default_room_limit(&self, minutes: u16) -> Result<()> {
        validate(minutes)?;
        self.0.execute("INSERT INTO room_default_limit VALUES(1,?) ON CONFLICT(singleton) DO UPDATE SET minutes=excluded.minutes",[minutes])?;
        Ok(())
    }
}
fn validate(minutes: u16) -> Result<()> {
    if (1..=1440).contains(&minutes) {
        Ok(())
    } else {
        Err(rusqlite::Error::InvalidQuery)
    }
}
pub(crate) fn set_override(db: &Connection, thread: i64, minutes: Option<u16>) -> Result<()> {
    match minutes {
        None => {
            db.execute("DELETE FROM room_task_limits WHERE thread=?", [thread])?;
        }
        Some(value) => {
            validate(value)?;
            db.execute("INSERT INTO room_task_limits VALUES(?,?) ON CONFLICT(thread) DO UPDATE SET minutes=excluded.minutes",params![thread,value])?;
        }
    }
    Ok(())
}
