use crate::{Workspace, ollama::ReplyEvent};
use rusqlite::{Connection, OpenFlags, Result, params};
use std::{path::PathBuf, time::Duration};
use tokio::{runtime::Handle, sync::mpsc, time::Instant};

#[derive(Default)]
pub struct LiveText {
    run: Option<i64>,
    sequence: i64,
    pub text: String,
}

impl Workspace {
    pub fn refresh_live_text(&self, run: Option<i64>, out: &mut LiveText) -> Result<bool> {
        let changed = out.run != run;
        if changed {
            *out = LiveText {
                run,
                ..Default::default()
            };
        }
        let Some(run) = run else {
            return Ok(changed);
        };
        let before = out.sequence;
        let mut statement = self
            .0
            .prepare_cached("SELECT id,body,frame IS NOT NULL FROM run_output LEFT JOIN output_resets ON frame=id WHERE run=? AND id>? ORDER BY id")?;
        let mut parts = statement.query(params![run, out.sequence])?;
        while let Some(row) = parts.next()? {
            if row.get::<_, bool>(2)? {
                out.text.clear();
            }
            out.text.push_str(row.get_ref(1)?.as_str()?);
            out.sequence = row.get(0)?;
        }
        Ok(changed || before != out.sequence)
    }
}

const FLUSH_INTERVAL: Duration = Duration::from_millis(450);

/// Keep provisional output outside message history and coalesce token-sized updates.
pub fn publish(
    runtime: &Handle,
    path: Option<PathBuf>,
    run: i64,
    mut source: mpsc::Receiver<ReplyEvent>,
) -> mpsc::Receiver<ReplyEvent> {
    let Some(path) = path.filter(|p| !p.as_os_str().is_empty()) else {
        return source;
    };
    let (out, rx) = mpsc::channel(16);
    runtime.spawn(async move{
        let opened=tokio::task::spawn_blocking(move|| {
            let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            conn.pragma_update(None, "foreign_keys", true)?;
            Ok::<_, rusqlite::Error>(conn)
        }).await;
        let mut writer=opened.ok().and_then(Result::ok);
        let mut buffer=String::new();
        let mut reset=false;
        let mut deadline=Instant::now();
        loop{
            tokio::select!{
                biased;
                _=out.closed()=>break,
                _=tokio::time::sleep_until(deadline), if !buffer.is_empty()=>{},
                event=source.recv()=>match event {
                    Some(ReplyEvent::Text(delta))=>{
                        if writer.is_some(){buffer.push_str(&delta);}
                        if out.send(ReplyEvent::Text(delta)).await.is_err(){break;}
                        if buffer.is_empty() || (Instant::now()<deadline && buffer.len()<32*1024){continue;}
                    }
                    Some(ReplyEvent::ReplaceText(body))=>{
                        if writer.is_some(){ buffer=body.clone(); reset=true; }
                        if out.send(ReplyEvent::ReplaceText(body)).await.is_err(){break;}
                    }
                    Some(event)=>{let _=out.send(event).await;break;}
                    None=>break,
                }
            }
            if let Some(mut conn)=writer.take(){
                let chunk=std::mem::take(&mut buffer);
                let replace=std::mem::take(&mut reset);
                let result=tokio::task::spawn_blocking(move||{
                    let tx=conn.transaction()?;
                    let inserted=tx.execute("INSERT INTO run_output(run,body) SELECT id,?2 FROM job_runs WHERE id=?1 AND finished IS NULL",params![run,chunk])?;
                    if replace && inserted == 1 {
                        // Allocate the replacement before pruning so existing readers advance past their cursor.
                        let frame = tx.last_insert_rowid();
                        tx.execute("INSERT INTO output_resets(frame) VALUES(?)", [frame])?;
                        tx.execute("DELETE FROM run_output WHERE run=? AND id<?", params![run, frame])?;
                    }
                    tx.commit()?;
                    Ok::<_,rusqlite::Error>(conn)
                }).await;
                match result{
                    Ok(Ok(conn))=>writer=Some(conn),
                    _=>eprintln!("无法保存本次回复的跨窗口预览"),
                }
                deadline=Instant::now()+FLUSH_INTERVAL;
            }
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{history::Thread, jobs::End, room::Turn};

    #[tokio::test]
    async fn two_readers_resume_without_duplicating_fragments_and_finish_cleanly()
    -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("preview.db");
        let mut db = Workspace::open(&path)?;
        let bot = db.create_bot("Writer")?;
        let run = db.start_turn(Thread::Bot(bot), Turn::single(bot))?;
        let id = run.id();
        let reader = Workspace::open(&path)?;
        let (send, source) = mpsc::channel(3);
        let mut stream = publish(&Handle::current(), Some(path), id, source);
        assert!(send.send(ReplyEvent::Text("松".into())).await.is_ok());
        assert!(matches!(stream.recv().await, Some(ReplyEvent::Text(_))));
        let mut view = LiveText::default();
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                reader.refresh_live_text(Some(id), &mut view).unwrap();
                if view.text == "松" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        assert!(!reader.refresh_live_text(Some(id), &mut view)?);
        assert!(send.send(ReplyEvent::Text(" 🌲".into())).await.is_ok());
        assert!(matches!(stream.recv().await, Some(ReplyEvent::Text(_))));
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                reader.refresh_live_text(Some(id), &mut view).unwrap();
                if view.text == "松 🌲" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        assert!(
            send.send(ReplyEvent::ReplaceText("draft".into()))
                .await
                .is_ok()
        );
        assert!(matches!(
            stream.recv().await,
            Some(ReplyEvent::ReplaceText(_))
        ));
        assert!(
            send.send(ReplyEvent::ReplaceText("corrected".into()))
                .await
                .is_ok()
        );
        assert!(matches!(
            stream.recv().await,
            Some(ReplyEvent::ReplaceText(_))
        ));
        tokio::time::timeout(Duration::from_secs(3), async {
            while view.text != "corrected" {
                reader.refresh_live_text(Some(id), &mut view).unwrap();
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        let mut late = LiveText::default();
        reader.refresh_live_text(Some(id), &mut late)?;
        assert_eq!(view.text, late.text);
        assert_eq!(
            reader
                .0
                .query_row("SELECT count(*) FROM run_output WHERE run=?", [id], |row| {
                    row.get::<_, i64>(0)
                })?,
            1
        );
        assert!(db.recent(bot)?.is_empty());
        assert!(send.send(ReplyEvent::End(Ok(()))).await.is_ok());
        assert!(matches!(stream.recv().await, Some(ReplyEvent::End(Ok(())))));
        db.end_turn(run, None, End::Completed, &view.text)?;
        reader.refresh_live_text(None, &mut view)?;
        assert!(view.text.is_empty());
        assert_eq!(db.recent(bot)?, ["corrected"]);
        assert_eq!(
            reader
                .0
                .query_row("SELECT count(*) FROM output_resets", [], |row| row
                    .get::<_, i64>(0))?,
            0
        );
        assert_eq!(
            reader
                .0
                .query_row("SELECT count(*) FROM run_output", [], |r| r
                    .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }
}
