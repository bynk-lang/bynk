-- #5390: named by the group's directory (`core`), as the deploy names the database.
CREATE TABLE notes (id TEXT PRIMARY KEY, body TEXT NOT NULL);
INSERT INTO notes (id, body) VALUES ('seed', 'seeded');
