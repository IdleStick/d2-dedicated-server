// The only place that talks to the server. Contract: docs/ADMIN_API.md.
import { bool, either, list, nullable, num, oneOf, shape, str, type Guard, type Infer } from './shape'

const TIMEOUT_MS = 10_000
/** A backup of a large database takes a while. */
const BACKUP_TIMEOUT_MS = 300_000
/** A check for updates waits for the release server, twice. */
const CHECK_TIMEOUT_MS = 70_000
/** How much of an account's history its page shows. */
const RECENT_ENTRIES = '10'

const ERROR_KINDS = [
  'invalid_request',
  'not_allowed',
  'not_found',
  'character_in_use',
  'backups_not_supported',
  'backup_from_newer_version',
  'reset_running',
  'backup_confirmation_needed',
  'name_taken',
  'character_limit',
  'shutdown_planned',
  'shutdown_underway',
  'server_stopped',
  'update_busy',
  'update_planned',
  'no_update_ready',
  'unavailable',
  // Not sent by the server: no answer, and an answer that does not fit the contract.
  'offline',
  'unexpected',
] as const
export type ErrorKind = (typeof ERROR_KINDS)[number]

export class ApiError extends Error {
  readonly kind: ErrorKind
  readonly field: string | undefined
  constructor(kind: ErrorKind, field?: string) {
    super(kind)
    this.kind = kind
    this.field = field
  }
}

const difficulty = oneOf('normal', 'nightmare', 'hell')
const modes = shape({
  edition: oneOf('classic', 'expansion'),
  progression: oneOf('ladder', 'non_ladder'),
  character_mode: oneOf('softcore', 'hardcore'),
})
const problem = oneOf(
  'no_game_folder',
  'game_folder_unusable',
  'no_version_check_file',
  'engine_missing',
  'engine_down',
  'no_public_address',
  'realm_port_taken',
  'game_port_taken',
  'memory_limit_reached',
  'backup_failing',
  'all_servers_stopped',
)
const timing = oneOf('now', 'at', 'wait')
const planned = shape({
  gsid: nullable(num),
  action: oneOf('restart', 'stop', 'update'),
  version: nullable(str),
  when: timing,
  at: str,
  underway: bool,
  games: num,
  players: num,
})
const overview = shape({
  version: str,
  started_at: str,
  players_online: num,
  players_in_game: num,
  games: num,
  servers_working: num,
  servers_total: num,
  game_memory_mb: nullable(num),
  memory_limit_mb: num,
  realm_port: num,
  game_port: num,
  problems: list(problem),
  shutdowns: list(planned),
})
export const METRIC_RANGES = ['1h', '6h', '24h'] as const
const metrics = shape({
  interval_seconds: num,
  pc_memory_total_mb: num,
  memory_limit_mb: num,
  samples: list(
    shape({
      at: str,
      cpu_percent: num,
      sanctuary_cpu_percent: num,
      sanctuary_memory_mb: num,
      games_memory_mb: nullable(num),
      pc_memory_mb: num,
    }),
  ),
})
const server = shape({
  gsid: num,
  name: str,
  healthy: bool,
  accepting_games: bool,
  stopped: bool,
  games: num,
  game_slots: num,
  players: num,
  engine: nullable(shape({ name: str, version: str })),
  last_report_at: nullable(str),
  dclone: shape({ total_sales: num, sales_since_activation: num, activations: num, last_activation_at: nullable(str), threshold: nullable(num) }),
})
const game = shape({
  id: str,
  gsid: num,
  name: str,
  description: str,
  modes,
  difficulty,
  has_password: bool,
  created_at: str,
  max_players: num,
  players: list(shape({ character_id: str, character_name: str, class: num, level: num })),
})
const accountFields = { id: str, name: str, created_at: str, online: bool, banned: bool, characters: num, chat_moderator: bool }
const account = shape(accountFields)
const characterFields = {
  id: str,
  name: str,
  account_id: str,
  account_name: str,
  class: num,
  level: num,
  modes,
  highest_difficulty: difficulty,
  dead: bool,
  in_game: nullable(str),
  banned: bool,
}
const character = shape(characterFields)
const ban = shape({
  id: str,
  target: either(shape({ kind: oneOf('account', 'character'), id: str, name: str }), shape({ kind: oneOf('ip'), network: str })),
  reason: str,
  created_at: str,
  expires_at: nullable(str),
  lifted_at: nullable(str),
  cd_keys: num,
})
const accountDetails = shape({ ...accountFields, cd_keys: num, character_list: list(character), bans: list(ban) })
const characterDetails = shape({
  ...characterFields,
  created_at: str,
  updated_at: str,
  bans: list(ban),
  saves: list(shape({ version: num, created_at: str, reason: str, size: num })),
})
const auditEntry = shape({
  id: num,
  occurred_at: str,
  action: str,
  target_type: str,
  target_id: str,
  target_name: nullable(str),
  reason: nullable(str),
})
const playerEvent = shape({
  id: num,
  occurred_at: str,
  kind: oneOf(
    'account_created',
    'login',
    'login_refused',
    'logout',
    'password_changed',
    'password_change_refused',
    'character_created',
    'character_deleted',
    'character_converted',
    'character_expired',
    'game_created',
    'game_joined',
  ),
  account_id: nullable(str),
  account_name: nullable(str),
  character_name: nullable(str),
  game_name: nullable(str),
  address: nullable(str),
})
const settings = shape({
  realm_name: str,
  realm_description: str,
  motd: str,
  allow_account_creation: bool,
  max_characters_per_account: num,
  player_history_days: num,
  ladder_season_months: nullable(num),
  ladder_reset_without_backup: bool,
  character_expiry_days: nullable(num),
  game_creations_per_hour: num,
  game_dir: nullable(str),
  version_check_dir: nullable(str),
  check_game_version: bool,
  check_cd_keys: bool,
  advertised_address: nullable(str),
  realm_port: num,
  game_port: num,
  game_servers: num,
  max_games: num,
  soj_threshold: num,
  players_command: bool,
  memory_limit_mb: num,
  backup_folder: nullable(str),
  backup_keep: num,
})
const ladderState = shape({
  season: shape({ number: num, started_at: str }),
  next_reset: nullable(str),
  running: bool,
  last_reset: nullable(shape({ at: str, failed: nullable(str) })),
  backups: bool,
  past: list(shape({ number: num, started_at: str, ended_at: str })),
})
const ladderEntry = shape({ rank: num, name: str, class: num, level: num, experience: num, dead: bool })
const removedCharacter = shape({
  id: str,
  name: str,
  class: num,
  level: num,
  modes,
  dead: bool,
  removed_at: str,
  expired: bool,
  name_taken: bool,
})
const settingsState = shape({
  settings,
  restart_needed: bool,
  config_file: str,
  overridden: list(str),
  included: list(shape({ setting: str, folder: str, found_on_pc: bool })),
})
const startup = shape({ supported: bool, enabled: bool })
const backup = shape({ name: str, created_at: str, version: str, size: num, newer: bool })
const backups = shape({
  supported: bool,
  folder: str,
  keep: num,
  items: list(backup),
  last_restore: nullable(shape({ name: str, at: str, failed: bool })),
})

const update = shape({
  supported: bool,
  installable: bool,
  current: str,
  phase: oneOf('idle', 'checking', 'up_to_date', 'available', 'downloading', 'ready'),
  available: nullable(shape({ version: str, notes: str, size: nullable(num), files: list(str) })),
  received: num,
  problem: nullable(oneOf('no_connection', 'no_release', 'bad_signature', 'wrong_file', 'no_space', 'cannot_write')),
  failure: nullable(oneOf('servers_silent', 'backup_failed', 'wrong_file', 'helper_missing', 'helper_failed')),
  installing: bool,
  outcome: nullable(shape({ from: str, to: nullable(str), result: str, reason: nullable(str), at: str })),
})

export type Modes = Infer<typeof modes>
export type Problem = Infer<typeof problem>
export type Overview = Infer<typeof overview>
export type Metrics = Infer<typeof metrics>
export type MetricRange = (typeof METRIC_RANGES)[number]
export type When = Infer<typeof timing>
export type Shutdown = Infer<typeof planned>
export type Server = Infer<typeof server>
export type Game = Infer<typeof game>
export type Account = Infer<typeof account>
export type AccountDetails = Infer<typeof accountDetails>
export type Character = Infer<typeof character>
export type CharacterDetails = Infer<typeof characterDetails>
export type Ban = Infer<typeof ban>
export type AuditEntry = Infer<typeof auditEntry>
export type PlayerEvent = Infer<typeof playerEvent>
export type Ladder = Infer<typeof ladderState>
export type LadderEntry = Infer<typeof ladderEntry>
export type RemovedCharacter = Infer<typeof removedCharacter>
export type Settings = Infer<typeof settings>
export type SettingsState = Infer<typeof settingsState>
export type Startup = Infer<typeof startup>
export type Backup = Infer<typeof backup>
export type Backups = Infer<typeof backups>
export type Update = Infer<typeof update>
export type Page<T> = { items: T[]; next: string | null }
export type BanTarget = { kind: 'account' | 'character'; id: string } | { kind: 'ip'; network: string }

async function send(method: string, path: string, body?: unknown, timeout = TIMEOUT_MS): Promise<Response> {
  const headers: Record<string, string> = {}
  if (method !== 'GET') headers['X-Sanctuary'] = '1'
  if (body !== undefined) headers['Content-Type'] = 'application/json'
  let response: Response
  try {
    response = await fetch(path, {
      method,
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(timeout),
    })
  } catch (error) {
    console.warn(`${method} ${path} got no answer`, error)
    throw new ApiError('offline')
  }
  if (response.ok) return response
  throw await failureOf(response)
}

const errorBody = shape({ error: oneOf(...ERROR_KINDS) })

async function failureOf(response: Response): Promise<ApiError> {
  const body: unknown = await response.json().catch((error: unknown) => {
    console.warn('error answer is not JSON', error)
    return null
  })
  if (errorBody(body)) {
    const field = (body as { field?: unknown }).field
    return new ApiError(body.error, str(field) ? field : undefined)
  }
  // A server error without our body comes from whatever stands in front of a stopped server.
  return new ApiError(response.status >= 500 ? 'offline' : 'unexpected')
}

async function get<T>(guard: Guard<T>, path: string, method = 'GET', body?: unknown, timeout?: number): Promise<T> {
  const response = await send(method, path, body, timeout)
  const answer: unknown = await response.json().catch((error: unknown) => {
    console.warn(`${path} did not answer with JSON`, error)
    throw new ApiError('unexpected')
  })
  if (guard(answer)) return answer
  console.warn(`${path} answered in an unexpected shape`)
  throw new ApiError('unexpected')
}

// For changes whose answer the pages do not need: they reload instead.
async function change(path: string, body: unknown = {}, method = 'POST'): Promise<void> {
  await send(method, path, body)
}

function paged<T>(item: Guard<T>, path: string, query: Record<string, string | null>): Promise<Page<T>> {
  const params = new URLSearchParams()
  for (const [name, value] of Object.entries(query)) if (value) params.set(name, value)
  const page: Guard<Page<T>> = shape({ items: list(item), next: nullable(str) })
  return get(page, `${path}?${params}`)
}

const id = encodeURIComponent

export const api = {
  overview: () => get(overview, '/api/overview'),
  metrics: (range: MetricRange) => get(metrics, `/api/metrics?range=${range}`),
  servers: () => get(list(server), '/api/servers'),
  games: () => get(list(game), '/api/games'),
  accounts: (search: string, after: string | null) => paged(account, '/api/accounts', { search, after }),
  account: (accountId: string) => get(accountDetails, `/api/accounts/${id(accountId)}`),
  characters: (search: string, after: string | null) => paged(character, '/api/characters', { search, after }),
  character: (characterId: string) => get(characterDetails, `/api/characters/${id(characterId)}`),
  bans: (active: boolean, after: string | null) => paged(ban, '/api/bans', { active: active ? 'true' : null, after }),
  audit: (after: string | null) => paged(auditEntry, '/api/audit', { after }),
  playerHistory: (search: string, after: string | null) =>
    paged(playerEvent, '/api/player-history', { search, after }),
  recentActivity: (accountId: string) =>
    paged(playerEvent, '/api/player-history', { account: accountId, limit: RECENT_ENTRIES }),

  kick: (target: { account_id: string } | { character_id: string }, reason: string) =>
    change('/api/kicks', { ...target, reason }),
  ban: (target: BanTarget, reason: string, expiresAt: string | null, cdKeys: boolean) =>
    change('/api/bans', { target, reason, expires_at: expiresAt, cd_keys: cdKeys }),
  liftBan: (banId: string, reason: string) => change(`/api/bans/${id(banId)}/lift`, { reason }),
  setChatModerator: (accountId: string, moderator: boolean) =>
    change(`/api/accounts/${id(accountId)}/chat-moderator`, { moderator }),
  setGamePassword: (accountId: string, password: string, reason: string) =>
    change(`/api/accounts/${id(accountId)}/password`, { password, reason }),
  restore: (characterId: string, version: number, reason: string) =>
    change(`/api/characters/${id(characterId)}/restore`, { version, reason }),
  renameServer: (gsid: number, name: string) => change(`/api/servers/${gsid}/name`, { name }),

  ladder: () => get(ladderState, '/api/ladder'),
  /** Without a season, the running one. */
  ladderBoard: (season: number | null, edition: Modes['edition'], mode: Modes['character_mode']) =>
    get(
      list(ladderEntry),
      `/api/ladder/board?${new URLSearchParams({ ...(season === null ? {} : { season: String(season) }), edition, mode })}`,
    ),
  resetLadder: (withoutBackup: boolean) => change('/api/ladder/reset', { without_backup: withoutBackup }),
  removedCharacters: (accountId: string) =>
    get(list(removedCharacter), `/api/accounts/${id(accountId)}/removed`),
  bringBack: (characterId: string, reason: string) =>
    change(`/api/characters/${id(characterId)}/bring-back`, { reason }),
  settings: () => get(settingsState, '/api/settings'),
  saveSettings: (next: Settings) => get(settingsState, '/api/settings', 'PUT', next),
  /** The join file and the address it downloads from. */
  joinFile: async (address: string, name: string) => {
    const path = `/api/join-file?${new URLSearchParams({ address, name })}`
    const response = await send('GET', path)
    return { path, content: await response.text() }
  },
  startup: () => get(startup, '/api/startup'),
  setStartup: (enabled: boolean) => get(startup, '/api/startup', 'PUT', { enabled }),
  backups: () => get(backups, '/api/backups'),
  createBackup: () => get(backups, '/api/backups', 'POST', {}, BACKUP_TIMEOUT_MS),
  restoreBackup: (name: string) => change(`/api/backups/${id(name)}/restore`),
  update: () => get(update, '/api/update'),
  /** The only thing that makes Sanctuary ask the release server. */
  checkForUpdates: () => get(update, '/api/update/check', 'POST', {}, CHECK_TIMEOUT_MS),
  downloadUpdate: () => get(update, '/api/update/download', 'POST', {}),
  dismissUpdate: () => change('/api/update/dismiss', {}),
  /** Without a GSID, all of Sanctuary. */
  shutdown: (plan: { gsid?: number; action: 'restart' | 'stop' | 'start' | 'update'; when?: When; at?: string }) =>
    change('/api/shutdown', plan),
  cancelShutdown: (gsid?: number) => change('/api/shutdown', { gsid }, 'DELETE'),
}
