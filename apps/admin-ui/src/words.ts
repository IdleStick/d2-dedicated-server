// Everything the pages say about server codes, so that no raw code reaches the screen.
import type { ApiError, ErrorKind, Modes, Overview, PlayerEvent, Problem, Update } from './api'

const ERRORS: Record<ErrorKind, string> = {
  invalid_request: 'That was not accepted. Check what you entered.',
  not_allowed: 'Sanctuary refused this request. Reload the page and try again.',
  not_found: 'This no longer exists.',
  character_in_use: 'This character is in a game. Kick it or wait until it leaves, then try again.',
  backups_not_supported: 'Sanctuary makes no backups of your own database server.',
  backup_from_newer_version: 'This backup was made by a newer Sanctuary. Update Sanctuary first.',
  reset_running: 'A new ladder is already being started.',
  backup_confirmation_needed: 'Sanctuary makes no backup here. Confirm that you want to go on without one.',
  name_taken: 'Another character has this name now.',
  character_limit: 'This account has no room for another character.',
  shutdown_planned: 'All of Sanctuary is planned to restart or stop. Cancel that first.',
  shutdown_underway: 'This is happening already.',
  server_stopped: 'This game server is stopped. Start it first.',
  update_busy: 'Sanctuary is already looking for or downloading an update.',
  update_planned: 'An update is planned. Cancel it first.',
  no_update_ready: 'The update is not downloaded yet. Check for updates and download it first.',
  unavailable: 'Sanctuary cannot do this right now. Try again in a moment.',
  offline: 'Sanctuary is not answering. Check that it is running.',
  unexpected: 'Sanctuary gave an answer these pages do not understand. Restart Sanctuary.',
}

// Ladder 0 is the unofficial first ladder; the owner starts the official Ladder 1 by hand.
export const ladderName = (number: number) => `Ladder ${number}`

export const errorText = (error: ApiError) => ERRORS[error.kind]

type PortProblem = 'realm_port_taken' | 'game_port_taken'

const PROBLEMS: Record<Exclude<Problem, PortProblem>, { title: string; fix: string }> = {
  no_game_folder: {
    title: 'Sanctuary does not know where Diablo II is.',
    fix: 'Install Diablo II with Lord of Destruction on this computer, update it to 1.14d and restart Sanctuary, or choose its folder.',
  },
  game_folder_unusable: {
    title: 'The Diablo II folder cannot be used.',
    fix: 'Point it at a complete Diablo II 1.14d installation that Sanctuary is allowed to read.',
  },
  no_version_check_file: {
    title: 'CheckRevision.mpq was not found, so players cannot log in.',
    fix: 'On Windows: start your Diablo II once on this PC, pick one of Battle.net’s own gateways, click Battle.net and wait for the login screen (no login needed). Sanctuary then finds the file by itself. Or choose a folder that holds it.',
  },
  engine_missing: {
    title: 'The game engine is missing.',
    fix: 'Install Sanctuary again.',
  },
  engine_down: {
    title: 'The game engine is not running, so nobody can start a game.',
    fix: 'Restart Sanctuary. If that does not help, check the Diablo II folder.',
  },
  all_servers_stopped: {
    title: 'Every game server is stopped, so nobody can start a game.',
    fix: 'Start one under Game servers on the overview.',
  },
  no_public_address: {
    title: 'No public address is set.',
    fix: 'Friends outside your home network need it. If everyone plays at home, you can ignore this.',
  },
  backup_failing: {
    title: 'Backups cannot be made.',
    fix: 'Check that the backup folder can be written and that its drive is connected. The log says why.',
  },
  memory_limit_reached: {
    title: 'No new games can be opened: the next one would go over the memory limit for games.',
    fix: 'Raise the memory limit for games in Settings, or wait until a game ends.',
  },
}

// The ports Diablo II itself dials, whatever Sanctuary listens on.
export const CLIENT_REALM_PORT = 6112
export const CLIENT_GAME_PORT = 4000

const portTaken = (effect: string, port: number, clientPort: number) => ({
  title: `${effect}: another program on this computer uses TCP port ${port}.`,
  fix: `Close that program, often another Diablo II server. Sanctuary starts taking players by itself as soon as it is closed. Or choose another port in Settings and have your router send its public port ${clientPort} to it; players in your home network cannot use another port.`,
})

/** The overview names the ports that a problem may be about. */
export function problemText(problem: Problem, { realm_port, game_port }: Overview) {
  if (problem === 'realm_port_taken') return portTaken('Players cannot log in', realm_port, CLIENT_REALM_PORT)
  if (problem === 'game_port_taken') return portTaken('Players cannot join games', game_port, CLIENT_GAME_PORT)
  return PROBLEMS[problem]
}

/** Said wherever an update is offered or waited for. */
export const NOT_BEFORE_STOPPED = 'Nothing is installed until all game servers have stopped.'

export const UPDATE_PROBLEMS: Record<NonNullable<Update['problem']>, string> = {
  no_connection: 'Sanctuary could not reach GitHub. Check the internet connection and try again.',
  no_release: 'No release has been published yet.',
  bad_signature: 'The release is not signed with Sanctuary’s key, so it was not accepted.',
  wrong_file: 'The downloaded file is not the one the release describes, so it was thrown away. Check for updates again.',
  no_space: 'There is not enough free disk space for the update.',
  cannot_write: 'The update could not be written to disk. The log says why.',
}

const UPDATE_FAILURES: Record<NonNullable<Update['failure']>, string> = {
  servers_silent: 'a game server did not report in time that its games were saved',
  backup_failed: 'the backup could not be made',
  wrong_file: 'the downloaded files were changed or damaged',
  helper_missing: 'the update helper is not installed. Install the new version by hand',
  helper_failed: 'the update helper did not finish',
}

export const updateFailure = (failure: NonNullable<Update['failure']>) =>
  `The update was not installed: ${UPDATE_FAILURES[failure]}. Nothing was changed, and the game servers are open again.`

// The reasons the update helper gives, as its file spells them.
const HELPER_REASONS: Record<string, string> = {
  'no-download': 'the downloaded files could not be read',
  'bad-release': 'the release was not accepted',
  'bad-package': 'the installer is not the one the release describes',
  'not-newer': 'it is not newer than the version you have',
  'no-space': 'there is not enough free disk space',
  'cannot-copy': 'the program files could not be saved first',
  'installer-did-not-start': 'the installer did not start',
  'installer-failed': 'the installer reported an error',
  'installer-timed-out': 'the installer took too long',
  'new-version-silent': 'The new version was installed but does not answer. Restart this computer; if that does not help, see Update in docs/INSTALL.md.',
  'put-back-failed': 'The installer failed and the old program files could not all be put back. Install Sanctuary again by hand.',
  'old-version-silent': 'The old program files are back, but Sanctuary does not answer. Restart this computer.',
}

export function outcomeText({ from, to, result, reason }: NonNullable<Update['outcome']>) {
  const target = to === null ? 'The update' : `The update to ${to}`
  const why = HELPER_REASONS[reason ?? ''] ?? 'the reason is in the log'
  switch (result) {
    case 'installed':
      return `Sanctuary was updated from ${from}${to === null ? '' : ` to ${to}`}.`
    case 'nothing-changed':
      return `${target} was not installed: ${why}. Nothing was changed, and ${from} runs on.`
    case 'put-back':
      return `${target} failed: ${why}. The old version, ${from}, was put back and runs on.`
    case 'broken':
      return `${target} went wrong. ${why}`
    default:
      return `${target} did not finish. Check the version below.`
  }
}

export const PLAYER_EVENTS: Record<PlayerEvent['kind'], string> = {
  account_created: 'Created the account',
  login: 'Logged in',
  login_refused: 'Login refused',
  logout: 'Logged out',
  password_changed: 'Changed the password',
  password_change_refused: 'Password change refused',
  character_created: 'Created a character',
  character_deleted: 'Deleted a character',
  character_converted: 'Converted a character to Expansion',
  character_expired: 'Character expired (not played for too long)',
  game_created: 'Created a game',
  game_joined: 'Joined a game',
}

export const fileSize = (bytes: number) =>
  bytes < 1_000_000 ? `${Math.ceil(bytes / 1000)} KB` : `${(bytes / 1_000_000).toFixed(1)} MB`

const CLASSES = ['Amazon', 'Sorceress', 'Necromancer', 'Paladin', 'Barbarian', 'Druid', 'Assassin']
export const className = (value: number) => CLASSES[value] ?? 'Unknown class'

export const words = (code: string) => {
  const text = code.replace(/[._]+/g, ' ')
  return text.charAt(0).toUpperCase() + text.slice(1)
}

export const modeText = (modes: Modes) => [modes.edition, modes.progression, modes.character_mode].map(words).join(', ')

export const time = (value: string | null, none = 'Never') => (value === null ? none : new Date(value).toLocaleString())

const MINUTE_MS = 60_000
const MINUTES_PER_HOUR = 60
const HOURS_PER_DAY = 24

/** How long something has run, in the two largest units that matter. */
export function uptime(since: string, now = Date.now()) {
  const minutes = Math.max(0, Math.floor((now - new Date(since).getTime()) / MINUTE_MS))
  const hours = Math.floor(minutes / MINUTES_PER_HOUR)
  if (hours === 0) return minutes === 0 ? 'Less than a minute' : `${minutes} min`
  if (hours < HOURS_PER_DAY) return `${hours} h ${minutes % MINUTES_PER_HOUR} min`
  return `${Math.floor(hours / HOURS_PER_DAY)} d ${hours % HOURS_PER_DAY} h`
}
