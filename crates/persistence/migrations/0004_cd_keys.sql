-- CD keys are kept only as keyed digests, under a key that is not in the database.
CREATE TABLE account_cd_keys (
    account_id uuid NOT NULL
        CONSTRAINT account_cd_keys_account_fk REFERENCES accounts (id) ON DELETE CASCADE,
    digest bytea NOT NULL
        CONSTRAINT account_cd_keys_digest_check CHECK (octet_length(digest) = 32),
    last_used_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT account_cd_keys_pkey PRIMARY KEY (account_id, digest)
);

-- Keys banned along with an account: in force exactly as long as that ban is.
CREATE TABLE ban_cd_keys (
    ban_id uuid NOT NULL CONSTRAINT ban_cd_keys_ban_fk REFERENCES bans (id) ON DELETE CASCADE,
    digest bytea NOT NULL
        CONSTRAINT ban_cd_keys_digest_check CHECK (octet_length(digest) = 32),
    CONSTRAINT ban_cd_keys_pkey PRIMARY KEY (ban_id, digest)
);

CREATE INDEX ban_cd_keys_digest ON ban_cd_keys (digest);

-- A ban now says how many CD keys it covers.
CREATE OR REPLACE VIEW admin_bans AS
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
            'lifted_at', rfc3339(b.lifted_at),
            'cd_keys', (SELECT count(*) FROM ban_cd_keys k WHERE k.ban_id = b.id)
        ) AS body
    FROM bans b
    LEFT JOIN accounts a ON a.id = b.account_id
    LEFT JOIN characters c ON c.id = b.character_id;
