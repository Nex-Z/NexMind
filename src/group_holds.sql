CREATE TABLE IF NOT EXISTS group_member_holds (
    room INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    at INTEGER NOT NULL DEFAULT (CAST(unixepoch('subsec')*1000 AS INTEGER)),
    PRIMARY KEY(room,bot)
);
INSERT OR IGNORE INTO group_member_holds(room,bot)
SELECT t.room,h.bot FROM room_holds h JOIN room_threads t ON t.id=h.channel;
DELETE FROM room_holds;
CREATE VIEW IF NOT EXISTS thread_holds AS
SELECT t.id AS channel,h.bot FROM group_member_holds h JOIN room_threads t ON t.room=h.room;
CREATE TABLE IF NOT EXISTS held_interrupts (
    run INTEGER PRIMARY KEY REFERENCES job_runs(id) ON DELETE CASCADE
);
