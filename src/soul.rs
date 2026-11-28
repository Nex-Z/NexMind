use crate::{
    Workspace,
    memory_files::{self, Error, Result, hash},
};
use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::io::{self, Read, Write};

const FILE: &str = "SOUL.md";
pub const LIMIT: usize = 24_000;

fn read_file(dir: &Dir) -> Result<Option<String>> {
    match dir.symlink_metadata(FILE) {
        Ok(meta) if !meta.is_file() => return Err(Error::Path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
        _ => {}
    }
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    let file = dir.open_with(FILE, &options)?;
    let mut bytes = Vec::new();
    file.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err(Error::TooLarge);
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

impl Workspace {
    pub fn soul_status(&self, bot: i64) -> Result<Value> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let result = self.soul_snapshot(bot, &tx)?;
        tx.commit()?;
        Ok(result)
    }
    pub fn resolve_soul_file(
        &self,
        bot: i64,
        revision: Option<&str>,
        reviewed: Option<&str>,
        apply: bool,
    ) -> Result<Value> {
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let status = self.soul_snapshot(bot, &tx)?;
        if status["revision"].as_str() != revision {
            return Err(Error::Conflict(
                "This bot's profile changed; reload and look again".into(),
            ));
        }
        let text = status["fileText"]
            .as_str()
            .filter(|_| status["drift"] == true)
            .ok_or_else(|| {
                Error::Conflict("SOUL.md matches the record; nothing to apply".into())
            })?;
        if Some(text) != reviewed {
            return Err(Error::Conflict(
                "SOUL.md changed since you read it; reload and look again".into(),
            ));
        }
        let dir = Self::open_memory_dir(&self.memory_root(bot)?, "", false)?.ok_or(Error::Path)?;
        if read_file(&dir)?.as_deref() != Some(text) {
            return Err(Error::Conflict(
                "SOUL.md changed since you read it; reload and look again".into(),
            ));
        }
        if apply {
            if text.len() > LIMIT {
                return Err(Error::TooLarge);
            }
            tx.execute("INSERT INTO bot_profiles(bot,title,description,soul) VALUES(?,'','',?) ON CONFLICT(bot) DO UPDATE SET soul=excluded.soul",params![bot,text])?;
        } else {
            memory_files::replace_file(
                &dir,
                FILE,
                Some(status["soul"].as_str().unwrap_or_default()),
            )?;
        }
        let p = self.bot_profile(bot)?;
        tx.execute("INSERT INTO soul_mirrors(bot,hash) VALUES(?,?) ON CONFLICT(bot) DO UPDATE SET hash=excluded.hash",params![bot,hash(&p.soul)])?;
        let mut result = self.task_settings(bot)?;
        result["name"] = p.name.into();
        result["title"] = p.title.into();
        result["description"] = p.description.into();
        result["soul"] = p.soul.into();
        tx.commit()?;
        Ok(json!({"bot":result}))
    }

    fn soul_snapshot(&self, bot: i64, tx: &Transaction) -> Result<Value> {
        let root = self.memory_root(bot)?;
        let dir = Self::open_memory_dir(&root, "", true)?.ok_or(Error::Path)?;
        let profile = self.bot_profile(bot)?;
        let revision=hash(&json!({"name":profile.name,"title":profile.title,"description":profile.description,"soul":profile.soul,"cwd":"","notifications":true,"speakReplies":false,"lastProfileRequestId":""}).to_string());
        let saved_hash = hash(&profile.soul);
        let disk = match read_file(&dir)? {
            Some(text) => text,
            None => {
                let mut opts = OpenOptions::new();
                opts.create_new(true).write(true).follow(FollowSymlinks::No);
                #[cfg(unix)]
                {
                    use cap_std::fs::OpenOptionsExt;
                    opts.mode(0o600);
                }
                match dir.open_with(FILE, &opts) {
                    Ok(mut file) => {
                        file.write_all(profile.soul.as_bytes())?;
                        file.sync_all()?;
                        profile.soul.clone()
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        read_file(&dir)?.ok_or(Error::Path)?
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        };
        let mut drift = disk != profile.soul;
        if drift {
            let previous: Option<String> = tx
                .query_row("SELECT hash FROM soul_mirrors WHERE bot=?", [bot], |r| {
                    r.get(0)
                })
                .optional()?;
            if previous.as_deref() == Some(hash(&disk).as_str()) {
                memory_files::replace_file(&dir, FILE, Some(&profile.soul))?;
                drift = false;
            }
        }
        if !drift {
            tx.execute("INSERT INTO soul_mirrors(bot,hash) VALUES(?,?) ON CONFLICT(bot) DO UPDATE SET hash=excluded.hash WHERE hash<>excluded.hash",params![bot,saved_hash])?;
        }
        let mut result = json!({"soul":profile.soul,"revision":revision,"bytes":profile.soul.len(),"limit":LIMIT,"file":root.join(FILE),"drift":drift});
        if drift {
            result["fileText"] = disk.into();
        }
        Ok(result)
    }
}
