CREATE TABLE IF NOT EXISTS bot_starter_colors (
    bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
    color TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS bot_body_choices (
    bot INTEGER PRIMARY KEY REFERENCES bots(id) ON DELETE CASCADE,
    body TEXT NOT NULL
);
CREATE VIEW IF NOT EXISTS bot_appearance AS
SELECT b.id AS bot, json_patch(coalesce(r.appearance,'{}'),
    CASE WHEN c.body IS NULL THEN '{}' ELSE json_object('mascotBody',c.body) END) AS appearance
FROM bots b LEFT JOIN restored_bots r ON r.bot=b.id
LEFT JOIN bot_body_choices c ON c.bot=b.id;
CREATE VIEW IF NOT EXISTS bot_colors AS
SELECT b.id AS bot, coalesce(json_extract(r.appearance,'$.color'), nullif(m.color,''), s.color, 'blue') AS color
FROM bots b
LEFT JOIN restored_bots r ON r.bot=b.id
LEFT JOIN team_members m ON m.bot=b.id
LEFT JOIN bot_starter_colors s ON s.bot=b.id;

CREATE TRIGGER IF NOT EXISTS choose_bot_starter_color AFTER INSERT ON bots BEGIN
    INSERT INTO bot_starter_colors(bot,color)
    SELECT NEW.id, value
    FROM json_each('["green","blue","red","orange","purple","cyan","pink","yellow","teal","coral"]')
    ORDER BY value IN (SELECT color FROM bot_colors WHERE bot<>NEW.id), random()
    LIMIT 1;
END;
