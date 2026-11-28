use crate::Workspace;
use rusqlite::{Transaction, TransactionBehavior, params};
use std::collections::{HashMap, HashSet};

pub(crate) fn initialize(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='prepend_new_bot')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    tx.execute_batch("CREATE TABLE IF NOT EXISTS bot_positions(bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,slot INTEGER NOT NULL UNIQUE);
        DROP TRIGGER IF EXISTS position_new_bot;
        CREATE TRIGGER prepend_new_bot AFTER INSERT ON bots BEGIN
            INSERT INTO bot_positions(bot,slot) SELECT NEW.id,coalesce(min(slot),1)-1 FROM bot_positions;
        END;")?;
    // On first migration every existing bot receives its original slot.
    tx.execute(
        "INSERT INTO bot_positions(bot,slot) SELECT id,id FROM bots WHERE NOT EXISTS (SELECT 1 FROM bot_positions)",
        [],
    )?;
    Ok(())
}

#[derive(Debug)]
pub enum OrderError {
    Invalid,
    Unknown(i64),
    Storage(rusqlite::Error),
}
impl From<rusqlite::Error> for OrderError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Storage(e)
    }
}
impl std::fmt::Display for OrderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid => f.write_str("botIds must be a non-empty array of distinct bot ids"),
            Self::Unknown(id) => write!(f, "unknown bot: {id}"),
            Self::Storage(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for OrderError {}

impl Workspace {
    pub fn reorder_bots(&mut self, ids: &[i64]) -> Result<Vec<i64>, OrderError> {
        let named: HashSet<_> = ids.iter().copied().collect();
        if named.is_empty() || named.len() != ids.len() {
            return Err(OrderError::Invalid);
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let slots: HashMap<i64, i64> = tx
            .prepare("SELECT p.bot,p.slot FROM bot_positions p JOIN visible_bots b ON b.id=p.bot")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut positions = ids
            .iter()
            .map(|id| slots.get(id).copied().ok_or(OrderError::Unknown(*id)))
            .collect::<Result<Vec<_>, _>>()?;
        if !positions.is_sorted() {
            positions.sort_unstable();
            {
                let mut remove = tx.prepare_cached("DELETE FROM bot_positions WHERE bot=?")?;
                for id in ids {
                    remove.execute([id])?;
                }
            }
            let mut insert =
                tx.prepare_cached("INSERT INTO bot_positions(bot,slot) VALUES(?,?)")?;
            for (id, slot) in ids.iter().zip(positions) {
                insert.execute(params![id, slot])?;
            }
        }
        let order=tx.prepare("SELECT p.bot FROM bot_positions p JOIN visible_bots b ON b.id=p.bot ORDER BY p.slot")?
            .query_map([],|r|r.get(0))?.collect::<rusqlite::Result<_>>()?;
        tx.commit()?;
        Ok(order)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upgrading_keeps_custom_slots_and_prepends_the_next_bot() -> rusqlite::Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("upgrade.db");
        let db = Workspace::open(&path)?;
        let first = db.create_bot("First")?;
        let second = db.create_bot("Second")?;
        db.0.execute_batch(
            "DROP TRIGGER prepend_new_bot;
            UPDATE bot_positions SET slot=bot*10;
            CREATE TRIGGER position_new_bot AFTER INSERT ON bots BEGIN
                INSERT INTO bot_positions SELECT NEW.id,coalesce(max(slot),0)+1 FROM bot_positions;
            END;",
        )?;
        drop(db);
        let db = Workspace::open(&path)?;
        let new = db.create_bot("Next")?;
        let ids: Vec<_> = db.bots()?.into_iter().map(|b| b.0).collect();
        assert_eq!(ids, [new, first, second]);
        Ok(())
    }
    #[test]
    fn partial_order_keeps_unlisted_and_archived_slots() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("fleet.db");
        let mut db = Workspace::open(&path)?;
        for n in ["A", "B", "C", "D", "E"] {
            db.create_bot(n)?;
        }
        db.archive_bot(2)?;
        db.pin_bot(4, true)?;
        assert_eq!(db.reorder_bots(&[5, 1, 3])?, [5, 4, 1, 3]);
        assert!(db.reorder_bots(&[2, 3]).is_err());
        assert!(db.reorder_bots(&[3, 3]).is_err());
        db.restore_bots(&[2])?;
        drop(db);
        let db = Workspace::open(&path)?;
        let ids = db.bots()?.into_iter().map(|b| b.0).collect::<Vec<_>>();
        assert_eq!(ids, [4, 5, 1, 2, 3]);
        let f = db.create_bot("F")?;
        assert_eq!(db.bots()?[1].0, f);
        Ok(())
    }
}
