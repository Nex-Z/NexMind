use crate::Workspace;
use rusqlite::{OptionalExtension, Result};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChatWidth {
    #[default]
    Standard,
    Wide,
    Full,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Appearance {
    #[default]
    System,
    Daylight,
    Midnight,
}

impl Appearance {
    fn id(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Daylight => "daylight",
            Self::Midnight => "midnight",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mascot {
    pub body: String,
    pub color: String,
    pub face: Option<String>,
}

#[cfg(test)]
mod starter_colors {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn new_and_copied_bots_use_unworn_colors_until_the_palette_is_exhausted() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("colors.sqlite");
        let mut db = Workspace::open(&path)?;
        let source = db.create_bot("Source")?;
        let mut colors = HashSet::from([db.bot_color(source)?]);
        for _ in 1..10 {
            let (copy, _) = db.duplicate_bot(source)?;
            assert!(colors.insert(db.bot_color(copy)?));
        }
        let extra = db.create_bot("Next")?;
        let selected = db.bot_color(extra)?;
        assert!(colors.contains(&selected));
        drop(db);
        let db = Workspace::open(&path)?;
        assert_eq!(db.mascots()?[&extra].color, selected);
        Ok(())
    }
}

impl Workspace {
    pub fn chat_width(&self) -> Result<ChatWidth> {
        Ok(self
            .0
            .query_row(
                "SELECT width FROM chat_width_preference WHERE id=1",
                [],
                |row| {
                    Ok(match row.get::<_, String>(0)?.as_str() {
                        "wide" => ChatWidth::Wide,
                        "full" => ChatWidth::Full,
                        _ => ChatWidth::Standard,
                    })
                },
            )
            .optional()?
            .unwrap_or_default())
    }
    pub fn set_chat_width(&self, width: ChatWidth) -> Result<()> {
        let value = match width {
            ChatWidth::Standard => "standard",
            ChatWidth::Wide => "wide",
            ChatWidth::Full => "full",
        };
        self.0.execute("INSERT INTO chat_width_preference VALUES(1,?) ON CONFLICT(id) DO UPDATE SET width=excluded.width", [value])?;
        Ok(())
    }
    pub fn advanced_mode(&self) -> Result<bool> {
        self.0.query_row(
            "SELECT advanced FROM interface_preference WHERE id=1",
            [],
            |r| r.get(0),
        )
    }
    pub fn set_advanced_mode(&self, advanced: bool) -> Result<()> {
        self.0.execute(
            "UPDATE interface_preference SET advanced=? WHERE id=1",
            [advanced],
        )?;
        Ok(())
    }
    pub fn mascots(&self) -> Result<std::collections::HashMap<i64, Mascot>> {
        self.0.prepare_cached("SELECT b.id, CASE WHEN json_extract(r.appearance,'$.mascotBodyColor') GLOB
            '#[0-9a-fA-F][0-9a-fA-F][0-9a-fA-F][0-9a-fA-F][0-9a-fA-F][0-9a-fA-F]'
            THEN lower(json_extract(r.appearance,'$.mascotBodyColor'))
            ELSE c.color END, coalesce(json_extract(r.appearance,'$.mascotBody'),'cursor'), json_extract(r.appearance,'$.mascotFaceColor') FROM bots b JOIN bot_appearance r ON r.bot=b.id
            JOIN bot_colors c ON c.bot=b.id
")?
            .query_map([], |r| Ok((r.get(0)?,Mascot { color:r.get(1)?,body:r.get(2)?,face:r.get::<_,Option<String>>(3)?.filter(|s| matches!(s.as_str(),"black"|"white")) })))?.collect()
    }
    pub fn colored_bubbles(&self) -> Result<bool> {
        self.0.query_row(
            "SELECT coalesce((SELECT colored FROM bubble_preference WHERE id=1),1)",
            [],
            |r| r.get(0),
        )
    }
    pub fn set_colored_bubbles(&self, enabled: bool) -> Result<()> {
        self.0.execute("INSERT INTO bubble_preference VALUES(1,?) ON CONFLICT(id) DO UPDATE SET colored=excluded.colored",[enabled])?;
        Ok(())
    }
    pub fn bot_color(&self, bot: i64) -> Result<String> {
        self.0
            .query_row("SELECT color FROM bot_colors WHERE bot=?", [bot], |r| {
                r.get(0)
            })
    }
    pub fn mascot_body(&self, bot: i64) -> Result<String> {
        self.0.query_row("SELECT coalesce(json_extract(appearance,'$.mascotBody'),'cursor') FROM bot_appearance WHERE bot=?", [bot], |r| r.get(0))
    }
    pub fn appearance(&self) -> Result<Appearance> {
        let id: Option<String> = self
            .0
            .query_row("SELECT skin FROM appearance WHERE id=1", [], |r| r.get(0))
            .optional()?;
        Ok(match id.as_deref() {
            Some("daylight") => Appearance::Daylight,
            Some("midnight") => Appearance::Midnight,
            _ => Appearance::System,
        })
    }
    pub fn set_appearance(&self, appearance: Appearance) -> Result<()> {
        self.0.execute("INSERT INTO appearance(id,skin) VALUES(1,?) ON CONFLICT(id) DO UPDATE SET skin=excluded.skin",[appearance.id()])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workspace_restores_its_skin_or_system_default() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("appearance.db");
        let db = Workspace::open(&path)?;
        assert_eq!(db.appearance()?, Appearance::System);
        assert!(!db.advanced_mode()?);
        assert!(db.colored_bubbles()?);
        assert_eq!(db.chat_width()?, ChatWidth::Standard);
        for width in [ChatWidth::Wide, ChatWidth::Full, ChatWidth::Standard] {
            db.set_chat_width(width)?;
            assert_eq!(Workspace::open(&path)?.chat_width()?, width);
        }
        db.set_colored_bubbles(false)?;
        db.set_appearance(Appearance::Midnight)?;
        drop(db);
        let db = Workspace::open(&path)?;
        assert!(!db.colored_bubbles()?);
        assert_eq!(db.appearance()?, Appearance::Midnight);
        assert!(!db.advanced_mode()?);
        db.set_advanced_mode(true)?;
        assert!(Workspace::open(&path)?.advanced_mode()?);
        db.set_appearance(Appearance::Daylight)?;
        assert_eq!(db.appearance()?, Appearance::Daylight);
        db.set_appearance(Appearance::System)?;
        assert_eq!(Workspace::open(&path)?.appearance()?, Appearance::System);
        Ok(())
    }
}
