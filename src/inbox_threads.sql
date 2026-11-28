WITH threads AS (
    SELECT 0 AS room,t.id,t.bot AS owner,t.bot_name AS owner_name,t.name AS title,c.updated,
        coalesce(f.pinned,0) AS pinned,coalesce(d.unread,0) AS unread,
        (c.updated>c.created OR d.cursor IS NOT NULL OR o.source IS NOT NULL OR EXISTS(SELECT 1 FROM dm_active m WHERE m.bot=t.id)) AS started,
        EXISTS(SELECT 1 FROM bot_queue q WHERE q.bot=t.id) AS queued,
        CASE WHEN t.id>0 THEN 'bot-'||t.id ELSE 'task-'||(-t.id) END AS wire
    FROM visible_direct_threads t JOIN task_times c ON c.thread=t.id
    LEFT JOIN task_flags f ON f.thread=t.id LEFT JOIN direct_reads d ON d.thread=t.id LEFT JOIN task_origins o ON o.thread=t.id
    WHERE f.archived IS NULL AND NOT EXISTS(SELECT 1 FROM routine_runs rr WHERE rr.thread=t.id)
    UNION ALL
    SELECT 1,t.id,t.room,c.name,n.name,t.updated,t.pinned,coalesce(r.unread,0),
        (t.updated>t.created OR r.cursor IS NOT NULL OR o.source IS NOT NULL OR EXISTS(SELECT 1 FROM room_messages m WHERE m.channel=t.id)),
        EXISTS(SELECT 1 FROM channel_queue q WHERE q.channel=t.id),
        CASE WHEN t.id>0 THEN 'channel-'||t.id ELSE 'roomtask-'||(-t.id) END
    FROM room_threads t JOIN channels c ON c.id=t.room JOIN named_room_threads n ON n.id=t.id
    LEFT JOIN room_reads r ON r.thread=t.id LEFT JOIN room_origins o ON o.thread=t.id WHERE t.archived IS NULL
)
SELECT room,id,owner,owner_name,title,updated,pinned,unread,started,queued,
    EXISTS(SELECT 1 FROM job_runs j WHERE j.thread=t.wire AND j.finished IS NULL) AS busy,
    (t.room=0 AND EXISTS(SELECT 1 FROM waiting_peer_origins WHERE origin=t.id)) AS teammates_working
FROM threads t ORDER BY updated DESC, room,id
