CREATE TABLE departments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    section TEXT NOT NULL UNIQUE,
    package INTEGER UNIQUE REFERENCES imported_teams(id) ON DELETE SET NULL
);
INSERT INTO departments(id,section,package) SELECT id,section,id FROM imported_teams;

CREATE TABLE department_bots (
    bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
    team INTEGER REFERENCES departments(id),
    chief INTEGER NOT NULL CHECK(chief IN (0,1))
);
CREATE UNIQUE INDEX department_chief ON department_bots(coalesce(team,0)) WHERE chief=1;
CREATE INDEX department_roster ON department_bots(team);
INSERT INTO department_bots SELECT m.bot,m.team,coalesce(t.leader=m.bot,0)
    FROM team_members m JOIN imported_teams t ON t.id=m.team;

CREATE TABLE department_rooms (
    channel INTEGER PRIMARY KEY REFERENCES channels(id) ON DELETE CASCADE,
    team INTEGER NOT NULL REFERENCES departments(id) ON DELETE CASCADE
);
INSERT INTO department_rooms SELECT channel,team FROM team_channels;

ALTER TABLE collapsed_teams RENAME TO old_collapsed_teams;
CREATE TABLE collapsed_teams(team INTEGER PRIMARY KEY REFERENCES departments(id) ON DELETE CASCADE);
INSERT INTO collapsed_teams SELECT team FROM old_collapsed_teams;
DROP TABLE old_collapsed_teams;

ALTER TABLE section_briefs RENAME TO old_section_briefs;
CREATE TABLE section_briefs (
    id INTEGER PRIMARY KEY,
    team INTEGER UNIQUE REFERENCES departments(id) ON DELETE CASCADE,
    body TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK(id=coalesce(team,0))
);
INSERT INTO section_briefs SELECT id,team,body,updated_at FROM old_section_briefs;
DROP TABLE old_section_briefs;

DROP TRIGGER IF EXISTS map_positions_cleanup;
CREATE TRIGGER map_positions_cleanup AFTER DELETE ON departments BEGIN
    DELETE FROM map_positions WHERE team=OLD.id;
END;
