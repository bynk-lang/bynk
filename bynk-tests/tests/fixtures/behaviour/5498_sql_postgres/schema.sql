CREATE TABLE items (
	id serial PRIMARY KEY,
	name text NOT NULL,
	qty bigint NOT NULL,
	live boolean NOT NULL,
	note text,
	meta jsonb
);
