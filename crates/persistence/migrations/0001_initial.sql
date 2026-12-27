-- Assumptions of this schema:
--  * Account names are unique across the realm, and so are character names (not per account).
--  * The application supplies name_key, the normalised form used for uniqueness. Original
--    Battle.net name and case rules are UNVERIFIED.

CREATE TABLE accounts (
    id uuid CONSTRAINT accounts_pkey PRIMARY KEY,
    name text NOT NULL,
    name_key text NOT NULL CONSTRAINT accounts_name_key_unique UNIQUE,
    credential_scheme text NOT NULL,
    credential bytea NOT NULL,
    status text NOT NULL DEFAULT 'active'
        CONSTRAINT accounts_status_check CHECK (status IN ('active', 'disabled')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE characters (
    id uuid CONSTRAINT characters_pkey PRIMARY KEY,
    account_id uuid NOT NULL CONSTRAINT characters_account_fk REFERENCES accounts (id),
    name text NOT NULL,
    name_key text NOT NULL,
    class smallint NOT NULL CONSTRAINT characters_class_check CHECK (class BETWEEN 0 AND 6),
    level smallint NOT NULL CONSTRAINT characters_level_check CHECK (level BETWEEN 1 AND 99),
    edition text NOT NULL
        CONSTRAINT characters_edition_check CHECK (edition IN ('classic', 'expansion')),
    progression text NOT NULL
        CONSTRAINT characters_progression_check CHECK (progression IN ('ladder', 'non_ladder')),
    character_mode text NOT NULL
        CONSTRAINT characters_mode_check CHECK (character_mode IN ('hardcore', 'softcore')),
    highest_difficulty text NOT NULL CONSTRAINT characters_difficulty_check
        CHECK (highest_difficulty IN ('normal', 'nightmare', 'hell')),
    dead boolean NOT NULL DEFAULT false,
    -- The portrait bytes of the newest save, so that listing characters reads no save.
    appearance bytea NOT NULL
        CONSTRAINT characters_appearance_check CHECK (octet_length(appearance) = 32),
    experience bigint NOT NULL DEFAULT 0
        CONSTRAINT characters_experience_check CHECK (experience BETWEEN 0 AND 4294967295),
    -- When the experience last changed: of two equal characters the earlier one ranks higher.
    experience_at timestamptz NOT NULL DEFAULT now(),
    -- Acts completed over all difficulties, which gives the title.
    title_progression smallint NOT NULL DEFAULT 0
        CONSTRAINT characters_title_check CHECK (title_progression BETWEEN 0 AND 31),
    save_version bigint NOT NULL DEFAULT 0,
    deleted_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- A deleted character frees its name; its row and saves stay for recovery.
CREATE UNIQUE INDEX characters_name_key_unique ON characters (name_key) WHERE deleted_at IS NULL;

CREATE INDEX characters_account ON characters (account_id, created_at, id) WHERE deleted_at IS NULL;

-- The ladder boards: overall, and one class.
CREATE INDEX characters_ladder ON characters (edition, character_mode, experience DESC, experience_at, id)
    WHERE deleted_at IS NULL AND progression = 'ladder';
CREATE INDEX characters_class_ladder
    ON characters (edition, character_mode, class, experience DESC, experience_at, id)
    WHERE deleted_at IS NULL AND progression = 'ladder';

CREATE TABLE logical_game_servers (
    gsid integer CONSTRAINT logical_game_servers_pkey PRIMARY KEY
        CONSTRAINT logical_game_servers_gsid_check CHECK (gsid > 0),
    name text NOT NULL,
    enabled boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- Heartbeats are runtime state and live in memory.
CREATE TABLE workers (
    id uuid CONSTRAINT workers_pkey PRIMARY KEY,
    os text NOT NULL,
    engine_name text NOT NULL,
    engine_version text NOT NULL,
    client_version text NOT NULL,
    capabilities jsonb NOT NULL,
    registered_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE worker_gsids (
    worker_id uuid NOT NULL CONSTRAINT worker_gsids_worker_fk REFERENCES workers (id),
    gsid integer NOT NULL CONSTRAINT worker_gsids_gsid_fk REFERENCES logical_game_servers (gsid),
    CONSTRAINT worker_gsids_pkey PRIMARY KEY (worker_id, gsid)
);

-- The game password is runtime state and is deliberately not stored here.
CREATE TABLE games (
    id uuid CONSTRAINT games_pkey PRIMARY KEY,
    gsid integer NOT NULL CONSTRAINT games_gsid_fk REFERENCES logical_game_servers (gsid),
    worker_id uuid NOT NULL CONSTRAINT games_worker_fk REFERENCES workers (id),
    name text NOT NULL,
    name_key text NOT NULL,
    edition text NOT NULL
        CONSTRAINT games_edition_check CHECK (edition IN ('classic', 'expansion')),
    progression text NOT NULL
        CONSTRAINT games_progression_check CHECK (progression IN ('ladder', 'non_ladder')),
    character_mode text NOT NULL
        CONSTRAINT games_mode_check CHECK (character_mode IN ('hardcore', 'softcore')),
    difficulty text NOT NULL CONSTRAINT games_difficulty_check
        CHECK (difficulty IN ('normal', 'nightmare', 'hell')),
    max_players smallint NOT NULL
        CONSTRAINT games_max_players_check CHECK (max_players BETWEEN 1 AND 8),
    created_at timestamptz NOT NULL DEFAULT now(),
    ended_at timestamptz
);

CREATE UNIQUE INDEX games_open_name_key_unique ON games (name_key) WHERE ended_at IS NULL;

-- Append-only save history.
CREATE TABLE character_saves (
    character_id uuid NOT NULL
        CONSTRAINT character_saves_character_fk REFERENCES characters (id),
    version bigint NOT NULL,
    fencing_token bigint NOT NULL,
    format text NOT NULL,
    payload bytea NOT NULL,
    reason text NOT NULL CONSTRAINT character_saves_reason_check
        CHECK (reason IN ('checkpoint', 'clean_leave', 'disconnect', 'shutdown')),
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT character_saves_pkey PRIMARY KEY (character_id, version)
);

-- Rows are never deleted, so that fencing_token only ever increases.
CREATE TABLE character_leases (
    character_id uuid CONSTRAINT character_leases_pkey PRIMARY KEY
        CONSTRAINT character_leases_character_fk REFERENCES characters (id),
    worker_id uuid NOT NULL CONSTRAINT character_leases_worker_fk REFERENCES workers (id),
    game_id uuid CONSTRAINT character_leases_game_fk REFERENCES games (id),
    fencing_token bigint NOT NULL,
    acquired_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    released_at timestamptz
);

CREATE TABLE dclone_progress (
    gsid integer CONSTRAINT dclone_progress_pkey PRIMARY KEY
        CONSTRAINT dclone_progress_gsid_fk REFERENCES logical_game_servers (gsid),
    sales_since_activation bigint NOT NULL DEFAULT 0,
    total_sales bigint NOT NULL DEFAULT 0,
    activations bigint NOT NULL DEFAULT 0,
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT dclone_progress_counters_check
        CHECK (sales_since_activation >= 0 AND total_sales >= 0 AND activations >= 0)
);

-- game_id and worker_id are not foreign keys: a late event must still be recorded.
CREATE TABLE event_inbox (
    event_id uuid CONSTRAINT event_inbox_pkey PRIMARY KEY,
    event_type text NOT NULL,
    gsid integer NOT NULL CONSTRAINT event_inbox_gsid_fk REFERENCES logical_game_servers (gsid),
    game_id uuid NOT NULL,
    worker_id uuid NOT NULL,
    occurred_at timestamptz NOT NULL,
    payload_version integer NOT NULL,
    payload jsonb NOT NULL,
    received_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE event_outbox (
    id uuid CONSTRAINT event_outbox_pkey PRIMARY KEY,
    topic text NOT NULL,
    payload jsonb NOT NULL,
    causation_event_id uuid,
    created_at timestamptz NOT NULL DEFAULT now(),
    published_at timestamptz
);

CREATE INDEX event_outbox_unpublished ON event_outbox (created_at, id)
    WHERE published_at IS NULL;

CREATE TABLE bans (
    id uuid CONSTRAINT bans_pkey PRIMARY KEY,
    account_id uuid CONSTRAINT bans_account_fk REFERENCES accounts (id),
    character_id uuid CONSTRAINT bans_character_fk REFERENCES characters (id),
    ip_network cidr,
    reason text NOT NULL,
    created_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz,
    lifted_at timestamptz,
    lifted_by text,
    CONSTRAINT bans_one_target_check
        CHECK (num_nonnulls(account_id, character_id, ip_network) = 1),
    CONSTRAINT bans_lift_check CHECK ((lifted_at IS NULL) = (lifted_by IS NULL))
);

CREATE INDEX bans_account ON bans (account_id) WHERE account_id IS NOT NULL;

CREATE TABLE admin_audit_log (
    id bigint GENERATED ALWAYS AS IDENTITY CONSTRAINT admin_audit_log_pkey PRIMARY KEY,
    occurred_at timestamptz NOT NULL DEFAULT now(),
    actor text NOT NULL,
    action text NOT NULL,
    target_type text NOT NULL,
    target_id text NOT NULL,
    reason text,
    expires_at timestamptz,
    metadata jsonb NOT NULL
);

CREATE FUNCTION reject_audit_log_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'admin_audit_log is append-only' USING ERRCODE = 'restrict_violation';
END;
$$;

CREATE TRIGGER admin_audit_log_immutable
    BEFORE UPDATE OR DELETE OR TRUNCATE ON admin_audit_log
    FOR EACH STATEMENT EXECUTE FUNCTION reject_audit_log_change();

-- Who did what and from where. Rows are deleted when they get old, so there is no trigger.
CREATE TABLE player_events (
    id bigint GENERATED ALWAYS AS IDENTITY CONSTRAINT player_events_pkey PRIMARY KEY,
    occurred_at timestamptz NOT NULL DEFAULT now(),
    kind text NOT NULL CONSTRAINT player_events_kind_check CHECK (kind IN (
        'account_created', 'login', 'login_refused', 'logout', 'password_changed',
        'password_change_refused', 'character_created', 'character_deleted',
        'character_converted', 'game_created', 'game_joined')),
    account_id uuid CONSTRAINT player_events_account_fk REFERENCES accounts (id),
    character_name text,
    game_name text,
    address inet
);

-- Newest of one account.
CREATE INDEX player_events_account ON player_events (account_id, id DESC);

CREATE VIEW active_bans AS
    SELECT * FROM bans WHERE lifted_at IS NULL AND (expires_at IS NULL OR expires_at > now());

-- The views below give the rows of the admin API as docs/ADMIN_API.md describes them.

CREATE FUNCTION rfc3339(moment timestamptz) RETURNS text LANGUAGE sql STABLE AS
    $$ SELECT to_char(moment AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"') $$;

CREATE VIEW admin_accounts AS
    SELECT a.id, a.name_key, jsonb_build_object(
        'id', a.id,
        'name', a.name,
        'created_at', rfc3339(a.created_at),
        'online', false,
        'banned', EXISTS (SELECT 1 FROM active_bans b WHERE b.account_id = a.id),
        'characters', (SELECT count(*) FROM characters c
                       WHERE c.account_id = a.id AND c.deleted_at IS NULL)
    ) AS body
    FROM accounts a;

CREATE VIEW admin_characters AS
    SELECT c.id, c.account_id, c.name_key, c.created_at, c.updated_at, jsonb_build_object(
        'id', c.id,
        'name', c.name,
        'account_id', c.account_id,
        'account_name', a.name,
        'class', c.class,
        'level', c.level,
        'modes', jsonb_build_object('edition', c.edition, 'progression', c.progression,
                                    'character_mode', c.character_mode),
        'highest_difficulty', c.highest_difficulty,
        'dead', c.dead,
        'in_game', NULL,
        'banned', EXISTS (SELECT 1 FROM active_bans b
                          WHERE b.account_id = c.account_id OR b.character_id = c.id)
    ) AS body
    FROM characters c JOIN accounts a ON a.id = c.account_id
    WHERE c.deleted_at IS NULL;

CREATE VIEW admin_bans AS
    SELECT b.id, b.account_id, b.character_id,
        b.lifted_at IS NULL AND (b.expires_at IS NULL OR b.expires_at > now()) AS active,
        jsonb_build_object(
            'id', b.id,
            'target', CASE
                WHEN b.account_id IS NOT NULL THEN
                    jsonb_build_object('kind', 'account', 'id', b.account_id, 'name', a.name)
                WHEN b.character_id IS NOT NULL THEN
                    jsonb_build_object('kind', 'character', 'id', b.character_id, 'name', c.name)
                ELSE jsonb_build_object('kind', 'ip', 'network', b.ip_network::text)
            END,
            'reason', b.reason,
            'created_at', rfc3339(b.created_at),
            'expires_at', rfc3339(b.expires_at),
            'lifted_at', rfc3339(b.lifted_at)
        ) AS body
    FROM bans b
    LEFT JOIN accounts a ON a.id = b.account_id
    LEFT JOIN characters c ON c.id = b.character_id;

CREATE VIEW admin_audit AS
    SELECT id, jsonb_build_object(
        'id', id,
        'occurred_at', rfc3339(occurred_at),
        'action', action,
        'target_type', target_type,
        'target_id', target_id,
        'target_name', metadata ->> 'target_name',
        'reason', reason
    ) AS body
    FROM admin_audit_log;

CREATE VIEW admin_player_history AS
    SELECT e.id, e.account_id, a.name AS account_name, e.character_name, e.game_name,
        host(e.address) AS address,
        jsonb_build_object(
            'id', e.id,
            'occurred_at', rfc3339(e.occurred_at),
            'kind', e.kind,
            'account_id', e.account_id,
            'account_name', a.name,
            'character_name', e.character_name,
            'game_name', e.game_name,
            'address', host(e.address)
        ) AS body
    FROM player_events e LEFT JOIN accounts a ON a.id = e.account_id;
