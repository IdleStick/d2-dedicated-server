-- Accounts the owner made chat moderators of the whole realm.
ALTER TABLE accounts ADD COLUMN chat_moderator boolean NOT NULL DEFAULT false;

CREATE OR REPLACE VIEW admin_accounts AS
    SELECT a.id, a.name_key, jsonb_build_object(
        'id', a.id,
        'name', a.name,
        'created_at', rfc3339(a.created_at),
        'online', false,
        'banned', EXISTS (SELECT 1 FROM active_bans b WHERE b.account_id = a.id),
        'characters', (SELECT count(*) FROM characters c
                       WHERE c.account_id = a.id AND c.deleted_at IS NULL),
        'chat_moderator', a.chat_moderator
    ) AS body
    FROM accounts a;
