-- A logical game server the owner stopped stays stopped until the owner starts it.
ALTER TABLE logical_game_servers ADD COLUMN stopped boolean NOT NULL DEFAULT false;
