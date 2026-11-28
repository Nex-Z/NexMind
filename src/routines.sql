CREATE TABLE IF NOT EXISTS routines(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
    name TEXT NOT NULL,prompt TEXT NOT NULL, enabled INTEGER NOT NULL,
    anchor INTEGER NOT NULL,minutes INTEGER,next_at INTEGER,created INTEGER NOT NULL,updated INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS due_routines ON routines(next_at) WHERE enabled AND next_at IS NOT NULL;
CREATE TABLE IF NOT EXISTS routine_runs(
    id INTEGER PRIMARY KEY AUTOINCREMENT,routine INTEGER REFERENCES routines(id) ON DELETE SET NULL,
    bot INTEGER NOT NULL REFERENCES bots(id) ON DELETE CASCADE,name TEXT NOT NULL,prompt TEXT NOT NULL,
    trigger TEXT NOT NULL,scheduled INTEGER NOT NULL,created INTEGER NOT NULL,
    status TEXT NOT NULL,skipped INTEGER NOT NULL DEFAULT 0,
    thread INTEGER REFERENCES direct_threads(id) ON DELETE SET NULL,
    job INTEGER UNIQUE REFERENCES job_runs(id) ON DELETE SET NULL,
    finished INTEGER,seen INTEGER,output TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS one_scheduled_occurrence ON routine_runs(routine,scheduled) WHERE trigger='schedule';
CREATE INDEX IF NOT EXISTS routine_by_thread ON routine_runs(thread,id);
CREATE INDEX IF NOT EXISTS routine_recent ON routine_runs(created DESC,id DESC);
CREATE TABLE IF NOT EXISTS webhook_run_sources(
    run INTEGER PRIMARY KEY REFERENCES routine_runs(id) ON DELETE CASCADE,
    webhook TEXT NOT NULL, delivery TEXT NOT NULL, by_person INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS routine_cancellation_reasons(
    run INTEGER PRIMARY KEY REFERENCES routine_runs(id) ON DELETE CASCADE,
    reason TEXT NOT NULL
);
CREATE TRIGGER IF NOT EXISTS settle_routine AFTER UPDATE OF finished ON job_runs
WHEN OLD.finished IS NULL AND NEW.finished IS NOT NULL BEGIN
    UPDATE routine_runs SET status=CASE NEW.status WHEN 'completed' THEN 'completed' WHEN 'cancelled' THEN 'cancelled' ELSE 'failed' END,
        finished=NEW.finished,output=coalesce((SELECT body FROM messages WHERE id=NEW.dm),(SELECT body FROM channel_messages WHERE id=NEW.room)) WHERE job=NEW.id AND finished IS NULL;
END;

CREATE TRIGGER IF NOT EXISTS cancel_routine_line AFTER DELETE ON direct_sends WHEN OLD.line IS NOT NULL BEGIN
    UPDATE routine_runs SET status='cancelled',finished=CAST(unixepoch('subsec')*1000 AS INTEGER)
        WHERE thread=OLD.thread AND status='queued' AND OLD.send_id='routine_run_'||id;
END;
CREATE INDEX IF NOT EXISTS routine_active ON routine_runs(routine,status);

CREATE TABLE IF NOT EXISTS removed_routines(id INTEGER PRIMARY KEY REFERENCES routines(id) ON DELETE CASCADE);

CREATE TABLE IF NOT EXISTS routine_calendar(routine INTEGER PRIMARY KEY REFERENCES routines(id) ON DELETE CASCADE,
    clock TEXT NOT NULL,weekdays TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS routine_intervals(routine INTEGER PRIMARY KEY REFERENCES routines(id) ON DELETE CASCADE, restrictions TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS routine_cron(routine INTEGER PRIMARY KEY REFERENCES routines(id) ON DELETE CASCADE,expression TEXT NOT NULL,zone TEXT NOT NULL);

CREATE INDEX IF NOT EXISTS routine_fires ON routine_runs(routine,scheduled DESC,id DESC);
CREATE TABLE IF NOT EXISTS routine_actions(
    request TEXT PRIMARY KEY, run INTEGER NOT NULL REFERENCES job_runs(id) ON DELETE CASCADE,
    call TEXT NOT NULL, thread TEXT NOT NULL, routine INTEGER NOT NULL REFERENCES routines(id) ON DELETE CASCADE,
    dm INTEGER UNIQUE REFERENCES messages(id) ON DELETE CASCADE,
    room INTEGER UNIQUE REFERENCES channel_messages(id) ON DELETE CASCADE,
    card TEXT NOT NULL, undone INTEGER NOT NULL DEFAULT 0, receipt TEXT NOT NULL,
    UNIQUE(run,call), CHECK((dm IS NULL) <> (room IS NULL))
);
CREATE INDEX IF NOT EXISTS enabled_routine_owners ON routines(bot) WHERE enabled;
CREATE TABLE IF NOT EXISTS routine_card_copies(
    dm INTEGER UNIQUE REFERENCES messages(id) ON DELETE CASCADE,
    room INTEGER UNIQUE REFERENCES channel_messages(id) ON DELETE CASCADE,
    card TEXT NOT NULL, undone INTEGER NOT NULL, CHECK((dm IS NULL) <> (room IS NULL))
);

CREATE TABLE IF NOT EXISTS routine_solo_goals(routine INTEGER PRIMARY KEY REFERENCES routines(id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS routine_solo_goal_runs(run INTEGER PRIMARY KEY REFERENCES routine_runs(id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS solo_goal_anchors(
    run INTEGER PRIMARY KEY REFERENCES routine_solo_goal_runs(run) ON DELETE CASCADE,
    message INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE
);
INSERT OR IGNORE INTO solo_goal_anchors(run,message)
    SELECT g.run,min(s.message) FROM routine_solo_goal_runs g JOIN routine_runs r ON r.id=g.run
    JOIN direct_sends s ON s.thread=r.thread JOIN messages m ON m.id=s.message AND m.body=r.prompt
    WHERE NOT EXISTS(SELECT 1 FROM solo_goal_anchors a WHERE a.run=g.run)
    GROUP BY g.run;
CREATE TABLE IF NOT EXISTS solo_goal_assignments(
    job INTEGER PRIMARY KEY REFERENCES routine_steps(job) ON DELETE CASCADE,
    instruction_key TEXT NOT NULL,
    hit_turn_limit INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS solo_goal_outcomes(
    run INTEGER PRIMARY KEY REFERENCES routine_solo_goal_runs(run) ON DELETE CASCADE,
    decision TEXT NOT NULL CHECK(decision IN ('completed','blocked'))
);
CREATE VIEW IF NOT EXISTS solo_goal_terminal_states AS
    SELECT o.run, CASE WHEN a.hit_turn_limit THEN 'limit-reached' ELSE o.decision END AS state
    FROM solo_goal_outcomes o JOIN routine_runs r ON r.id=o.run
    LEFT JOIN solo_goal_assignments a ON a.job=r.job;
CREATE TABLE IF NOT EXISTS routine_goal_rooms(
    routine INTEGER PRIMARY KEY REFERENCES routines(id) ON DELETE CASCADE,
    room INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS routine_goal_runs(
    run INTEGER PRIMARY KEY REFERENCES routine_runs(id) ON DELETE CASCADE,
    room INTEGER NOT NULL, task INTEGER UNIQUE
);

CREATE TABLE IF NOT EXISTS routine_reports(
    run INTEGER PRIMARY KEY REFERENCES routine_runs(id) ON DELETE CASCADE,
    destination INTEGER REFERENCES direct_threads(id) ON DELETE SET NULL,
    message INTEGER UNIQUE REFERENCES messages(id) ON DELETE SET NULL,
    state TEXT NOT NULL CHECK(state IN ('pending','quiet','posted'))
);
CREATE TRIGGER IF NOT EXISTS skip_missing_report_destination BEFORE INSERT ON routine_reports
WHEN NEW.state='pending' AND NEW.destination IS NULL BEGIN
    SELECT RAISE(IGNORE);
END;
CREATE TRIGGER IF NOT EXISTS discard_missing_report_destination AFTER UPDATE OF destination ON routine_reports
WHEN NEW.state='pending' AND NEW.destination IS NULL BEGIN
    DELETE FROM routine_reports WHERE run=NEW.run;
END;
CREATE INDEX IF NOT EXISTS routine_pending_reports ON routine_reports(run) WHERE state='pending';
CREATE TABLE IF NOT EXISTS routine_destinations(
    routine INTEGER PRIMARY KEY REFERENCES routines(id) ON DELETE CASCADE,
    thread INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS routine_run_destinations(
    run INTEGER PRIMARY KEY REFERENCES routine_runs(id) ON DELETE CASCADE,
    thread INTEGER NOT NULL
);
DROP TRIGGER IF EXISTS queue_routine_report;
CREATE TRIGGER queue_routine_report AFTER UPDATE OF status ON routine_runs
WHEN (NEW.status='completed' OR (NEW.status='failed' AND NEW.thread IS NOT NULL)) AND OLD.status<>NEW.status AND ((NEW.trigger IN ('manual','schedule') AND NEW.routine IS NOT NULL)
 OR (NEW.trigger='webhook' AND EXISTS(SELECT 1 FROM routine_run_destinations WHERE run=NEW.id))) AND NOT EXISTS(SELECT 1 FROM routine_goal_runs WHERE run=NEW.id) AND NOT EXISTS(SELECT 1 FROM routine_solo_goal_runs WHERE run=NEW.id)
BEGIN
    INSERT OR IGNORE INTO routine_reports(run,destination,state) VALUES(NEW.id,
        (SELECT id FROM direct_threads WHERE id=coalesce((SELECT thread FROM routine_run_destinations WHERE run=NEW.id),NEW.bot)),'pending');
END;

CREATE TABLE IF NOT EXISTS routine_question_copies(
    question INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    message INTEGER UNIQUE NOT NULL REFERENCES messages(id) ON DELETE CASCADE
);
