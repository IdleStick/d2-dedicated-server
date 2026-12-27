-- The first ladder season is "Ladder 0", an unofficial one; the owner starts the official Ladder 1
-- by hand. A realm that has never reset still has only season 1, running and without standings
-- (only a finished season has any): that one becomes 0. A realm that reset before keeps its numbers.
UPDATE ladder_seasons SET number = 0
WHERE number = 1 AND ended_at IS NULL
  AND NOT EXISTS (SELECT 1 FROM ladder_seasons other WHERE other.number <> 1)
  AND NOT EXISTS (SELECT 1 FROM ladder_standings WHERE season = 1);
