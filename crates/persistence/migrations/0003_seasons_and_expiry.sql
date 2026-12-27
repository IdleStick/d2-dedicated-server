-- Ladder seasons. The one without an end is the running one; `closed_at` is set while it is being
-- reset, and then the ladder takes no new characters, games or joins.
CREATE TABLE ladder_seasons (
    number integer CONSTRAINT ladder_seasons_pkey PRIMARY KEY,
    started_at timestamptz NOT NULL DEFAULT now(),
    ended_at timestamptz,
    closed_at timestamptz
);

CREATE UNIQUE INDEX ladder_seasons_one_running ON ladder_seasons ((true)) WHERE ended_at IS NULL;

INSERT INTO ladder_seasons (number) VALUES (1);

-- The boards of a finished season as they stood at its end. Names are copied: the characters go on
-- and may be renamed away, deleted or expire.
CREATE TABLE ladder_standings (
    season integer NOT NULL
        CONSTRAINT ladder_standings_season_fk REFERENCES ladder_seasons (number),
    edition text NOT NULL,
    character_mode text NOT NULL,
    rank integer NOT NULL,
    name text NOT NULL,
    class smallint NOT NULL,
    level smallint NOT NULL,
    experience bigint NOT NULL,
    dead boolean NOT NULL,
    title_progression smallint NOT NULL,
    CONSTRAINT ladder_standings_pkey PRIMARY KEY (season, edition, character_mode, rank)
);

-- When a character was last saved by a game, or created. For the characters there are, the last
-- change of their row is the nearest thing known.
ALTER TABLE characters ADD COLUMN last_played_at timestamptz NOT NULL DEFAULT now();
UPDATE characters SET last_played_at = updated_at;

-- Removed for not being played, as against deleted by the player.
ALTER TABLE characters ADD COLUMN expired boolean NOT NULL DEFAULT false;

-- The expiry in force: no row while it is off. Nobody expires sooner than `days` days after `since`.
-- `checked_at` is the last daily round: a long gap means that the realm was off.
CREATE TABLE expiry_policy (
    only_row boolean CONSTRAINT expiry_policy_pkey PRIMARY KEY DEFAULT true
        CONSTRAINT expiry_policy_one_row CHECK (only_row),
    days integer NOT NULL CONSTRAINT expiry_policy_days_check CHECK (days > 0),
    since timestamptz NOT NULL DEFAULT now(),
    checked_at timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE player_events DROP CONSTRAINT player_events_kind_check;
ALTER TABLE player_events ADD CONSTRAINT player_events_kind_check CHECK (kind IN (
    'account_created', 'login', 'login_refused', 'logout', 'password_changed',
    'password_change_refused', 'character_created', 'character_deleted',
    'character_converted', 'character_expired', 'game_created', 'game_joined'));
