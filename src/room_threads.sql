CREATE TABLE room_threads (
  id INTEGER PRIMARY KEY,
  room INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
  title TEXT, closed INTEGER, pinned INTEGER NOT NULL DEFAULT 0, archived REAL,
  created INTEGER NOT NULL DEFAULT (CAST(unixepoch('subsec')*1000 AS INTEGER)),
  updated INTEGER NOT NULL DEFAULT (CAST(unixepoch('subsec')*1000 AS INTEGER)),
  CHECK(id=room OR id<0)
);
CREATE INDEX threads_in_room ON room_threads(room,id);
INSERT INTO room_threads(id,room) SELECT id,id FROM channels;
CREATE TRIGGER main_room_thread AFTER INSERT ON channels BEGIN
  INSERT INTO room_threads(id,room) VALUES(NEW.id,NEW.id);
END;
CREATE TABLE room_thread_selection(room INTEGER PRIMARY KEY REFERENCES channels(id),thread INTEGER NOT NULL REFERENCES room_threads(id));
CREATE TABLE room_thread_sequence(last INTEGER NOT NULL);
INSERT INTO room_thread_sequence VALUES(0);
CREATE VIEW named_room_threads AS SELECT t.id,t.room,coalesce(t.title,c.name) AS name
FROM room_threads t JOIN channels c ON c.id=t.room;
ALTER TABLE channel_messages ADD COLUMN task INTEGER REFERENCES room_threads(id);
CREATE INDEX room_messages_by_thread ON channel_messages(coalesce(task,channel),id);
CREATE VIEW room_messages AS SELECT id,coalesce(task,channel) AS channel,body,reply_to FROM channel_messages;
CREATE TRIGGER valid_room_message BEFORE INSERT ON channel_messages WHEN
  NEW.task IS NOT NULL AND NOT EXISTS(SELECT 1 FROM room_threads WHERE id=NEW.task AND room=NEW.channel AND id<0)
BEGIN SELECT RAISE(ABORT,'unknown room thread'); END;
CREATE TRIGGER stamp_room_message AFTER INSERT ON channel_messages BEGIN
  UPDATE room_threads SET updated=CAST(unixepoch('subsec')*1000 AS INTEGER) WHERE id=coalesce(NEW.task,NEW.channel);
END;

CREATE TABLE new_channel_drafts(owner INTEGER PRIMARY KEY REFERENCES room_threads(id) ON DELETE CASCADE,body TEXT NOT NULL);
INSERT INTO new_channel_drafts SELECT * FROM channel_drafts;
DROP TABLE channel_drafts;
ALTER TABLE new_channel_drafts RENAME TO channel_drafts;
CREATE TABLE new_channel_pins(owner INTEGER PRIMARY KEY REFERENCES room_threads(id) ON DELETE CASCADE,message INTEGER NOT NULL REFERENCES channel_messages(id) ON DELETE CASCADE);
INSERT INTO new_channel_pins SELECT * FROM channel_pins;
DROP TABLE channel_pins;
ALTER TABLE new_channel_pins RENAME TO channel_pins;
CREATE TABLE new_room_holds(channel INTEGER NOT NULL REFERENCES room_threads(id) ON DELETE CASCADE,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,PRIMARY KEY(channel,bot));
INSERT INTO new_room_holds SELECT * FROM room_holds;
DROP TABLE room_holds;
ALTER TABLE new_room_holds RENAME TO room_holds;
CREATE TABLE new_room_missed(channel INTEGER NOT NULL REFERENCES room_threads(id) ON DELETE CASCADE,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,message INTEGER NOT NULL REFERENCES channel_messages(id) ON DELETE CASCADE,PRIMARY KEY(channel,bot,message));
INSERT INTO new_room_missed SELECT * FROM room_missed;
DROP TABLE room_missed;
ALTER TABLE new_room_missed RENAME TO room_missed;

CREATE TABLE new_channel_queue(id INTEGER PRIMARY KEY AUTOINCREMENT,channel INTEGER NOT NULL REFERENCES room_threads(id) ON DELETE CASCADE,body TEXT NOT NULL CHECK(length(trim(body))>0),reply_to INTEGER REFERENCES channel_messages(id) ON DELETE SET NULL,queued_at INTEGER NOT NULL DEFAULT (CAST(unixepoch('subsec')*1000 AS INTEGER)));
INSERT INTO new_channel_queue SELECT * FROM channel_queue;
UPDATE sqlite_sequence SET seq=max(seq,coalesce((SELECT seq FROM sqlite_sequence WHERE name='channel_queue'),0)) WHERE name='new_channel_queue';
CREATE TEMP TABLE saved_picks AS SELECT * FROM queue_mentions;
DROP TABLE queue_mentions;
DROP TABLE channel_queue;
ALTER TABLE new_channel_queue RENAME TO channel_queue;
CREATE INDEX queue_by_channel ON channel_queue(channel,id);
CREATE TABLE queue_mentions(line INTEGER NOT NULL REFERENCES channel_queue(id) ON DELETE CASCADE,bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,PRIMARY KEY(line,bot));
INSERT INTO queue_mentions SELECT * FROM saved_picks;
DROP TABLE saved_picks;
