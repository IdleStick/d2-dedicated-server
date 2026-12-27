// Made-up data for the fake API and the tests.
import type {
  AccountDetails,
  AuditEntry,
  CharacterDetails,
  Game,
  Ladder,
  Metrics,
  LadderEntry,
  Overview,
  PlayerEvent,
  RemovedCharacter,
  Server,
  SettingsState,
  Update,
} from '../src/api'

const NOW = '2026-12-26T18:00:00Z'
const EARLIER = '2026-12-20T02:15:00Z'
const modes = { edition: 'expansion', progression: 'ladder', character_mode: 'softcore' } as const

export const overview: Overview = {
  version: '0.1.0',
  started_at: EARLIER,
  players_online: 2,
  players_in_game: 2,
  games: 1,
  servers_working: 1,
  servers_total: 2,
  game_memory_mb: 2004,
  memory_limit_mb: 2048,
  realm_port: 6112,
  game_port: 4000,
  problems: ['no_version_check_file', 'no_public_address', 'memory_limit_reached'],
  shutdowns: [],
}

/** A realm with nothing to fix. */
export const readyOverview: Overview = { ...overview, problems: [] }

export const update: Update = {
  supported: true,
  installable: true,
  current: '0.1.0',
  phase: 'available',
  available: { version: '0.4.0', notes: 'Notifications for what needs attention.', size: 12_000_000, files: ['Sanctuary-0.4.0-setup.exe'] },
  received: 0,
  problem: null,
  failure: null,
  installing: false,
  outcome: null,
}

export const servers: Server[] = [
  {
    gsid: 1,
    name: 'Home',
    healthy: true,
    accepting_games: true,
    stopped: false,
    games: 1,
    game_slots: 20,
    players: 2,
    engine: { name: 'd2-server', version: '0.3.0' },
    last_report_at: NOW,
    dclone: { total_sales: 71, sales_since_activation: 21, activations: 1, last_activation_at: EARLIER, threshold: 50 },
  },
  {
    gsid: 2,
    name: 'Second',
    healthy: false,
    accepting_games: false,
    stopped: false,
    games: 0,
    game_slots: 20,
    players: 0,
    engine: null,
    last_report_at: null,
    dclone: { total_sales: 0, sales_since_activation: 0, activations: 0, last_activation_at: null, threshold: null },
  },
]

export const games: Game[] = [
  {
    id: 'g1',
    gsid: 1,
    name: 'Baal runs',
    description: 'all welcome',
    modes,
    difficulty: 'hell',
    has_password: true,
    created_at: NOW,
    max_players: 8,
    players: [
      { character_id: 'c1', character_name: 'Frosty', class: 1, level: 87 },
      { character_id: 'c2', character_name: 'Hammerer', class: 3, level: 80 },
    ],
  },
]

export const character: CharacterDetails = {
  id: 'c1',
  name: 'Frosty',
  account_id: 'a1',
  account_name: 'alice',
  class: 1,
  level: 87,
  modes,
  highest_difficulty: 'hell',
  dead: false,
  in_game: null,
  banned: false,
  created_at: EARLIER,
  updated_at: NOW,
  bans: [],
  saves: [
    { version: 12, created_at: NOW, reason: 'leave_game', size: 4310 },
    { version: 11, created_at: EARLIER, reason: 'checkpoint', size: 4188 },
  ],
}

export const account: AccountDetails = {
  id: 'a1',
  name: 'alice',
  created_at: EARLIER,
  online: true,
  banned: false,
  characters: 1,
  chat_moderator: false,
  cd_keys: 2,
  character_list: [character],
  bans: [
    {
      id: 'b1',
      target: { kind: 'account', id: 'a1', name: 'alice' },
      reason: 'Spamming the channel',
      created_at: EARLIER,
      expires_at: EARLIER,
      lifted_at: null,
      cd_keys: 0,
    },
  ],
}

export const audit: AuditEntry[] = [
  {
    id: 1,
    occurred_at: NOW,
    action: 'account.password_reset',
    target_type: 'account',
    target_id: 'a1',
    target_name: 'alice',
    reason: 'Forgot it',
  },
]

const event = { account_id: 'a1', account_name: 'alice', character_name: null, game_name: null, address: '203.0.113.7' }

export const history: PlayerEvent[] = [
  { ...event, id: 4, occurred_at: NOW, kind: 'game_joined', character_name: 'Frosty', game_name: 'Baal runs' },
  { ...event, id: 3, occurred_at: NOW, kind: 'login' },
  {
    ...event,
    id: 2,
    occurred_at: EARLIER,
    kind: 'login_refused',
    account_id: null,
    account_name: null,
    address: '198.51.100.23',
  },
  { ...event, id: 1, occurred_at: EARLIER, kind: 'character_created', character_name: 'Frosty' },
]

export const settings: SettingsState = {
  settings: {
    realm_name: 'Sanctuary',
    realm_description: 'Our home realm',
    motd: 'Welcome.',
    allow_account_creation: true,
    max_characters_per_account: 8,
    player_history_days: 365,
    ladder_season_months: null,
    ladder_reset_without_backup: false,
    character_expiry_days: null,
    game_creations_per_hour: 20,
    game_dir: 'C:\\Games\\Diablo II',
    version_check_dir: null,
    check_game_version: true,
    check_cd_keys: false,
    advertised_address: null,
    realm_port: 6112,
    game_port: 4000,
    game_servers: 2,
    max_games: 40,
    soj_threshold: 100,
    players_command: false,
    memory_limit_mb: 2048,
    backup_folder: null,
    backup_keep: 7,
  },
  restart_needed: false,
  config_file: 'C:\\ProgramData\\Sanctuary\\sanctuary.toml',
  overridden: ['max_games'],
  included: [],
}

export const ladder: Ladder = {
  season: { number: 1, started_at: EARLIER },
  next_reset: null,
  running: false,
  last_reset: null,
  backups: true,
  past: [{ number: 0, started_at: '2026-06-01T00:00:00Z', ended_at: EARLIER }],
}

export const board: LadderEntry[] = [
  { rank: 1, name: 'Frosty', class: 1, level: 87, experience: 1_200_000_000, dead: false },
]

export const removed: RemovedCharacter[] = [
  { id: 'c3', name: 'Oldie', class: 4, level: 12, modes, dead: false, removed_at: EARLIER, expired: true, name_taken: false },
]

export const backups = {
  supported: true,
  folder: 'C:\\ProgramData\\Sanctuary\\data\\backups',
  keep: 7,
  items: [{ name: '2026-12-26_04-00-00', created_at: '2026-12-26T12:00:00Z', version: '0.1.0', size: 84_000, newer: false }],
  last_restore: null,
}

const SAMPLE_SECONDS = 10
const DAY_SECONDS = 24 * 3600
const RANGE_SECONDS = { '1h': 3600, '6h': 6 * 3600, '24h': DAY_SECONDS }

/** Made-up use over time, ending now: a slow wave plus some wobble, games unknown for the first minutes. */
export function metrics(range: keyof typeof RANGE_SECONDS, now = Date.now()): Metrics {
  const count = RANGE_SECONDS[range] / SAMPLE_SECONDS
  // Longer ranges are thinned to a few hundred points, as the real answer is.
  const stride = Math.max(1, Math.ceil(count / 360))
  const samples: Metrics['samples'] = []
  for (let i = count; i >= 0; i -= stride) {
    const t = (count - i) / count
    const wave = Math.sin(t * 9) * 0.5 + 0.5
    const wobble = Math.sin(i * 1.7) * 0.5 + Math.sin(i * 0.37) * 0.5
    const sanctuary = Math.max(1, 6 + wave * 14 + wobble * 4)
    samples.push({
      at: new Date(now - i * SAMPLE_SECONDS * 1000).toISOString(),
      cpu_percent: Math.min(100, sanctuary + 12 + wave * 10 + wobble * 3),
      sanctuary_cpu_percent: sanctuary,
      sanctuary_memory_mb: Math.round(900 + t * 500 + wobble * 30),
      games_memory_mb: t < 0.08 ? null : Math.round(600 + t * 1400 + wobble * 40),
      pc_memory_mb: Math.round(7000 + wave * 1500 + wobble * 120),
    })
  }
  return { interval_seconds: SAMPLE_SECONDS, pc_memory_total_mb: 16384, memory_limit_mb: 2048, samples }
}
