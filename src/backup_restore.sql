CREATE TABLE IF NOT EXISTS restored_bots (
  bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
  folder TEXT NOT NULL UNIQUE CHECK(length(folder)=32 AND folder NOT GLOB '*[^a-f0-9]*'),
  appearance TEXT NOT NULL CHECK(json_valid(appearance))
);
CREATE TABLE IF NOT EXISTS restore_memory (
  bot INTEGER NOT NULL REFERENCES restored_bots(bot) ON DELETE CASCADE,
  path TEXT NOT NULL, body TEXT NOT NULL, PRIMARY KEY(bot,path)
);
CREATE TABLE IF NOT EXISTS restored_messages (
  dm INTEGER UNIQUE REFERENCES messages(id) ON DELETE CASCADE,
  room INTEGER UNIQUE REFERENCES channel_messages(id) ON DELETE CASCADE,
  assistant INTEGER NOT NULL,record INTEGER NOT NULL,metadata TEXT NOT NULL CHECK(json_valid(metadata)),
  CHECK ((dm IS NULL)<>(room IS NULL))
);
CREATE TABLE IF NOT EXISTS restored_tasks (
  dm INTEGER UNIQUE REFERENCES direct_threads(id) ON DELETE CASCADE,
  room INTEGER UNIQUE REFERENCES room_threads(id) ON DELETE CASCADE,
  metadata TEXT NOT NULL CHECK(json_valid(metadata)),CHECK ((dm IS NULL)<>(room IS NULL))
);
CREATE TABLE IF NOT EXISTS restored_routines (
  id INTEGER PRIMARY KEY REFERENCES routines(id) ON DELETE CASCADE,
  duration REAL NOT NULL, timeout INTEGER
);


CREATE TABLE IF NOT EXISTS restored_playbooks (
  id INTEGER PRIMARY KEY,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  position INTEGER NOT NULL,key TEXT NOT NULL,name TEXT NOT NULL,summary TEXT NOT NULL,instructions TEXT NOT NULL,triggers TEXT NOT NULL,
  UNIQUE(bot,position),UNIQUE(bot,key)
);
CREATE VIEW IF NOT EXISTS assigned_playbooks AS
SELECT p.id,b.bot,b.position,p.key,p.name,p.summary,p.instructions,p.triggers
FROM package_playbooks p JOIN bot_playbooks b ON b.book=p.id
UNION ALL SELECT -id,bot,position,key,name,summary,instructions,triggers FROM restored_playbooks;

