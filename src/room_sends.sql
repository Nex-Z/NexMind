CREATE TABLE IF NOT EXISTS room_sends (
    thread INTEGER NOT NULL REFERENCES room_threads(id) ON DELETE CASCADE,
    send_id TEXT, requested_reply INTEGER,
    line INTEGER UNIQUE REFERENCES channel_queue(id) ON DELETE SET NULL,
    message INTEGER UNIQUE REFERENCES channel_messages(id) ON DELETE CASCADE,
    UNIQUE(thread, send_id)
);
CREATE INDEX IF NOT EXISTS pending_room_sends ON room_sends(thread,line) WHERE line IS NOT NULL;
CREATE TRIGGER IF NOT EXISTS discard_unidentified_room_send BEFORE DELETE ON channel_queue BEGIN
    DELETE FROM room_sends WHERE line=OLD.id AND send_id IS NULL;
END;
CREATE TABLE IF NOT EXISTS room_service_plans (
    thread INTEGER PRIMARY KEY REFERENCES room_threads(id) ON DELETE CASCADE,
    plan TEXT NOT NULL CHECK(json_valid(plan)),
    scope TEXT, accepted INTEGER NOT NULL DEFAULT(CAST(unixepoch('subsec')*1000 AS INTEGER))
);


CREATE TABLE IF NOT EXISTS room_api_messages (
    message INTEGER PRIMARY KEY REFERENCES channel_messages(id) ON DELETE CASCADE
);
CREATE TRIGGER IF NOT EXISTS room_send_origin AFTER INSERT ON room_sends WHEN NEW.message IS NOT NULL BEGIN
    INSERT OR IGNORE INTO room_api_messages VALUES(NEW.message);
END;
CREATE TRIGGER IF NOT EXISTS queued_room_send_origin AFTER UPDATE OF message ON room_sends WHEN NEW.message IS NOT NULL BEGIN
    INSERT OR IGNORE INTO room_api_messages VALUES(NEW.message);
END;

