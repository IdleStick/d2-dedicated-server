import { useEffect, useId, useState } from 'react'
import { api, type ApiError, type Settings, type SettingsState, type Startup } from '../api'
import { ConnectPlayers } from '../connect'
import { Power } from '../power'
import { asApiError, Field, Form, Loaded, text, useLoad } from '../ui'
import { Updates } from '../update'
import { errorText, problemText } from '../words'


type Key = keyof Settings

// How each setting is typed back from what the form holds.
const optional = (value: string) => value.trim() || null
const optionalNumber = (value: string) => (value.trim() ? Number(value) : null)
const PARSE: { [K in Key]: (value: string) => Settings[K] } = {
  realm_name: (v) => v,
  realm_description: (v) => v,
  motd: (v) => v,
  allow_account_creation: (v) => v === 'on',
  max_characters_per_account: Number,
  player_history_days: Number,
  ladder_season_months: optionalNumber,
  ladder_reset_without_backup: (v) => v === 'on',
  character_expiry_days: optionalNumber,
  game_creations_per_hour: Number,
  game_dir: optional,
  version_check_dir: optional,
  check_game_version: (v) => v === 'on',
  check_cd_keys: (v) => v === 'on',
  advertised_address: optional,
  realm_port: Number,
  game_port: Number,
  game_servers: Number,
  max_games: Number,
  soj_threshold: Number,
  players_command: (v) => v === 'on',
  memory_limit_mb: Number,
  backup_folder: optional,
  backup_keep: Number,
}

const FIELDS: Record<Key, { label: string; hint?: string; type?: string; required?: boolean; min?: number; max?: number; folder?: FolderAccess }> = {
  game_dir: {
    label: 'Diablo II folder',
    folder: 'read',
    hint: 'Type or paste the folder of your Diablo II 1.14d installation, as it is on the computer running Sanctuary. For example C:\\Program Files (x86)\\Diablo II. Empty means Sanctuary’s own copy, in the game folder beside its programs.',
  },
  version_check_dir: {
    label: 'Folder with CheckRevision.mpq',
    folder: 'read',
    hint: 'The folder on the computer running Sanctuary that holds your copy of this file. Diablo II cannot log in without it, even when the version check below is off. Empty means Sanctuary’s own copy, in the game folder beside its programs.',
  },
  check_game_version: {
    label: 'Only let in the original 1.14d game',
    hint: 'Battle.net did this too. Off also lets in players whose game files were changed. Older game versions may still not work.',
    type: 'checkbox',
  },
  check_cd_keys: {
    label: 'CD key check',
    hint: 'Players must send CD keys that look real, and each key works for one player at a time. It cannot tell genuine keys from made-up ones. People who copied one Diablo II folder share a key, so only one of them can play at a time. After a lost connection a key can stay in use for a few minutes. Banned keys are refused even when this is off.',
    type: 'checkbox',
  },
  advertised_address: { label: 'Public address', hint: 'Your IPv4 address as the internet sees it, or empty (see above).' },
  realm_port: { label: 'Realm port', type: 'number', required: true, min: 1, max: 65535 },
  game_port: {
    label: 'Game port',
    hint: 'Diablo II itself always connects to ports 6112 and 4000. Other ports work only if your router sends its public ports 6112 and 4000 to them; players in the same home network cannot use them.',
    type: 'number',
    required: true,
    min: 1,
    max: 65535,
  },
  realm_name: { label: 'Realm name', required: true },
  realm_description: { label: 'Realm description' },
  motd: { label: 'Message of the day', hint: 'Shown to players when they log in.' },
  allow_account_creation: { label: 'Players may create their own accounts', type: 'checkbox' },
  max_characters_per_account: { label: 'Characters per account', type: 'number', required: true, min: 1 },
  player_history_days: {
    label: 'Keep player history for (days)',
    hint: 'Logins, characters and games with the address they came from. Older entries are deleted.',
    type: 'number',
    required: true,
    min: 1,
  },
  ladder_season_months: {
    label: 'Start the next ladder every … months',
    hint: 'Leave empty to start one only by hand, on the Ladder page. A new ladder turns every ladder character into a non-ladder one. If the date has already passed, it happens right after the restart.',
    type: 'number',
    min: 1,
    max: 1200,
  },
  ladder_reset_without_backup: {
    label: 'Start ladders by the clock without a backup',
    hint: 'Only matters with your own database server, which Sanctuary cannot back up. Without this tick, the clock does not start a ladder there.',
    type: 'checkbox',
  },
  character_expiry_days: {
    label: 'Remove characters nobody has played for … days',
    hint: 'Leave empty to keep every character. Battle.net used 90 days, and 10 for newly made characters; Sanctuary uses one number for all. Nothing is removed sooner than this many days after you switch it on, or after Sanctuary was off for a week or more. A removed character can be brought back on its account page.',
    type: 'number',
    min: 1,
    max: 36500,
  },
  game_creations_per_hour: {
    label: 'Games one address may create per hour',
    hint: 'Protects a public realm from one address filling the game slots. 0 means no limit, for a private realm.',
    type: 'number',
    required: true,
    min: 0,
  },
  game_servers: {
    label: 'Game servers',
    hint: 'How many game servers run, numbered 1 upwards. Each has its own Diablo Clone progress, which is kept when you lower the number and raise it again. One server hosts up to 64 games.',
    type: 'number',
    required: true,
    min: 1,
  },
  max_games: {
    label: 'Games at once',
    hint: 'In total, shared out over the game servers. Each server hosts at most 64, so 100 games need 2 servers. The memory limit below decides how many games really fit.',
    type: 'number',
    required: true,
    min: 1,
  },
  memory_limit_mb: {
    label: 'Memory limit for games (MB)',
    hint: 'A game with one player takes about 15 MB at first and 30 MB after an hour; more players take more. No new game is opened when the next one would not fit; running games are not ended.',
    type: 'number',
    required: true,
    min: 256,
  },
  soj_threshold: {
    label: 'Stone of Jordan sales that summon Diablo Clone',
    hint: '0 turns Diablo Clone off. The number 100 is a placeholder: no figure from Blizzard is known, so choose your own.',
    type: 'number',
    required: true,
    min: 0,
  },
  players_command: {
    label: 'Allow the /players command',
    hint: 'Any player can then make a game harder with better rewards by typing /players in its chat. The original Battle.net did not allow this.',
    type: 'checkbox',
  },
  backup_folder: {
    label: 'Backup folder',
    folder: 'change',
    hint: 'A folder on the computer running Sanctuary, best on another drive, because a backup on the same disk is lost with it. Empty means Sanctuary’s own folder. Not used with your own database server.',
  },
  backup_keep: {
    label: 'Backups to keep',
    hint: 'A backup is made every day, and the oldest are deleted. Not used with your own database server.',
    type: 'number',
    required: true,
    min: 1,
  },
}

export function PublicAddressHelp() {
  return (
    <div className="help">
      <p>
        <strong>Friends over the internet:</strong> in your router, forward <strong>TCP port 6112</strong> and{' '}
        <strong>TCP port 4000</strong> to the computer running Sanctuary. Then enter your public IPv4 address here (your
        router's status page shows it).
      </p>
      <p>
        <strong>Leave it empty</strong> if everyone plays on your home network, or if this computer has the public address
        itself (a rented server, no router in between). Players are then sent to the address they connected to.
      </p>
      <p className="hint">
        Some internet providers share one address between many homes (“CGNAT”). Port forwarding cannot work then: ask your
        provider for a public address, or use a tunnel or relay.
      </p>
    </div>
  )
}

/** Says where the files of a folder that is not asked for come from. */
function Included({ included, choose }: { included: SettingsState['included'][number]; choose: () => void }) {
  const { setting, folder, found_on_pc } = included
  return (
    <p className="hint">
      {setting === 'game_dir'
        ? `Diablo II: ${folder} (${found_on_pc ? 'found on this PC' : 'came with Sanctuary'})`
        : `CheckRevision.mpq: ${found_on_pc ? 'taken from the Diablo II on this PC' : 'came with Sanctuary'}`}{' '}
      <button type="button" onClick={choose}>
        {setting === 'game_dir' ? 'Choose another Diablo II folder' : 'Choose another folder for CheckRevision.mpq'}
      </button>
    </p>
  )
}

function SettingsForm({
  state,
  keys,
  saved,
  sources,
}: {
  state: SettingsState
  keys: Key[]
  saved: (next: SettingsState) => void
  /** Also name where the files come from that are not asked for. */
  sources?: boolean
}) {
  const [wrong, setWrong] = useState<string>()
  const [done, setDone] = useState(false)
  const [chosen, setChosen] = useState<string[]>([])
  // Sanctuary has these files already. Unnamed here, their settings are saved back unchanged.
  const hidden = state.included.filter(({ setting }) => !chosen.includes(setting))
  const shown = keys.filter((key) => !hidden.some(({ setting }) => setting === key))
  return (
    <Form
      label="Save"
      submit={async (data) => {
        setWrong(undefined)
        setDone(false)
        const next: Record<string, unknown> = { ...state.settings }
        for (const key of shown) {
          // An unchecked box is absent from the data; a fixed field keeps its value.
          if (!state.overridden.includes(key)) next[key] = PARSE[key](text(data, key))
        }
        try {
          saved(await api.saveSettings(next as Settings))
          setDone(true)
        } catch (error) {
          setWrong(asApiError(error).field)
          throw error
        }
      }}
    >
      {shown.map((key) => {
        const { hint, type = 'text', folder, ...field } = FIELDS[key]
        const value = state.settings[key]
        const fixed = state.overridden.includes(key)
        return (
          <div key={key}>
            {key === 'advertised_address' && <PublicAddressHelp />}
            <Field
              {...field}
              name={key}
              type={type}
              disabled={fixed}
              hint={fixed ? 'Fixed by an environment variable on the server, so it cannot be changed here.' : hint}
              error={wrong === key ? 'Sanctuary did not accept this value.' : undefined}
              {...(type === 'checkbox'
                ? { defaultChecked: value === true }
                : { defaultValue: Array.isArray(value) ? value.join(', ') : String(value ?? '') })}
            />
            {folder && !fixed && <ChooseFolder name={key} access={folder} />}
          </div>
        )
      })}
      {sources &&
        hidden.map((included) => (
          <Included
            key={included.setting}
            included={included}
            choose={() => setChosen([...chosen, included.setting])}
          />
        ))}
      {done && <p role="status">Saved.</p>}
    </Form>
  )
}

// Applies at once, so it is not part of the settings form.
function StartWithWindows() {
  const state = useLoad(api.startup)
  const [saved, setSaved] = useState<Startup>()
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState<ApiError>()
  return (
    <Loaded state={state}>
      {(loaded) => {
        const { supported, enabled } = saved ?? loaded
        return (
          <Field
            label="Start with Windows"
            type="checkbox"
            checked={enabled}
            disabled={!supported || busy}
            hint={
              supported
                ? 'Sanctuary and its game servers start by themselves after the computer restarts, even before anyone signs in.'
                : 'Available when Sanctuary is installed as a Windows service.'
            }
            error={failure && errorText(failure)}
            onChange={(event) => {
              setBusy(true)
              setFailure(undefined)
              api
                .setStartup(event.target.checked)
                .then(setSaved, (error: unknown) => setFailure(asApiError(error)))
                .finally(() => setBusy(false))
            }}
          />
        )
      }}
    </Loaded>
  )
}

// What Sanctuary needs to do with a chosen folder, as the app window names it, and what is true of it.
const FOLDER_ACCESS = {
  read: {
    note: 'Sanctuary will be allowed to read this folder, and changes nothing in it.',
    tick: 'leave “Read & execute” ticked',
  },
  change: {
    note: 'Sanctuary will be allowed to change what is in this folder, to write and delete its files there.',
    tick: 'tick “Modify”',
  },
}
type FolderAccess = keyof typeof FOLDER_ACCESS

// Why Sanctuary may not be able to use a chosen folder, as the app window names it.
const FOLDER_PROBLEMS = {
  too_broad: () =>
    'This folder is too broad to open to Sanctuary, so its rights were left as they are. Choose a folder that holds only these files.',
  not_granted: (access: FolderAccess) =>
    `Sanctuary could not be given access to this folder. To do it yourself: right-click the folder, choose Properties, Security, Edit, Add, enter NT SERVICE\\Sanctuary, ${FOLDER_ACCESS[access].tick} and press OK.`,
}

// What the app window answers with (apps/window/src/folders.rs).
interface FolderAnswer {
  path: string | null
  problem: keyof typeof FOLDER_PROBLEMS | null
}

// Only the app window can open the computer's folder dialog, so a browser gets no button.
function ChooseFolder({ name, access }: { name: Key; access: FolderAccess }) {
  const [asking, setAsking] = useState<HTMLInputElement>()
  const [problem, setProblem] = useState<FolderAnswer['problem']>(null)
  useEffect(() => {
    if (!asking) return
    const answered = ({ detail }: CustomEvent<FolderAnswer>) => {
      setAsking(undefined)
      // No path means the dialog was cancelled.
      if (detail.path === null) return
      asking.value = detail.path
      setProblem(detail.problem)
    }
    window.addEventListener('sanctuary-folder', answered)
    return () => window.removeEventListener('sanctuary-folder', answered)
  }, [asking])

  if (!window.sanctuaryWindow) return null
  return (
    <div className="field folder">
      <div className="row">
        <button
          type="button"
          onClick={(event) => {
            const input = event.currentTarget.form?.elements.namedItem(name)
            if (!(input instanceof HTMLInputElement)) return
            setAsking(input)
            window.ipc?.postMessage(`choose-folder:${access}:${input.value.trim()}`)
          }}
        >
          Choose folder…
        </button>
        <span className="hint">{FOLDER_ACCESS[access].note}</span>
      </div>
      {problem && (
        <p className="error" role="alert">
          {FOLDER_PROBLEMS[problem](access)}
        </p>
      )}
    </div>
  )
}

// The values the app window understands (apps/window/src/closing.rs).
const ON_CLOSE = {
  close: 'Close only this window',
  stop: 'Stop Sanctuary completely',
  tray: 'Hide it as a small icon near the clock',
}
type OnClose = keyof typeof ON_CLOSE

declare global {
  interface WindowEventMap {
    'sanctuary-folder': CustomEvent<FolderAnswer>
  }
  interface Window {
    /** Set by the app window before the pages run; absent in a browser. */
    sanctuaryWindow?: { onClose: string }
    ipc?: { postMessage: (message: string) => void }
  }
}

// Kept by the app window for the person at this computer, not by the server.
function WhenClosing() {
  const [choice, setChoice] = useState(window.sanctuaryWindow?.onClose)
  const id = useId()
  if (choice === undefined) return null
  return (
    <div className="field">
      <label htmlFor={id}>When I close the window</label>
      <select
        id={id}
        value={choice}
        aria-describedby={`${id}-hint`}
        onChange={(event) => {
          const next = event.target.value as OnClose
          setChoice(next)
          window.ipc?.postMessage(`on-close:${next}`)
        }}
      >
        {Object.entries(ON_CLOSE).map(([value, label]) => (
          <option key={value} value={value}>
            {label}
          </option>
        ))}
      </select>
      <p className="hint" id={`${id}-hint`}>
        Unless you choose to stop it, Sanctuary keeps running and people can go on playing.
      </p>
    </div>
  )
}

// What was saved last wins over what was first loaded, until a restart reloads it.
function useSettings() {
  const state = useLoad(api.settings)
  const [saved, setSaved] = useState<SettingsState>()
  return {
    state,
    saved,
    setSaved,
    reload: () => {
      setSaved(undefined)
      state.reload()
    },
  }
}

export function SettingsPage() {
  const { state, saved, setSaved, reload } = useSettings()
  return (
    <>
      <Loaded state={state}>
        {(loaded) => {
          const current = saved ?? loaded
          return (
            <>
              <p className="hint">Saved in {current.config_file}</p>
              <Updates />
              <Power needed={current.restart_needed} restarted={reload} canStop />
              <StartWithWindows />
              <WhenClosing />
              <SettingsForm state={current} keys={Object.keys(FIELDS) as Key[]} saved={setSaved} sources />
            </>
          )
        }}
      </Loaded>
    </>
  )
}

export function GuidePage() {
  const overview = useLoad(api.overview, 'overview', true)
  const { state, saved, setSaved, reload } = useSettings()
  return (
    <>
      <Loaded state={overview}>
        {(o) =>
          o.problems.length === 0 ? (
            <p className="notice good">Nothing is stopping your realm from working.</p>
          ) : (
            <ul className="notice warn">
              {o.problems.map((problem) => {
                const { title, fix } = problemText(problem, o)
                return (
                  <li key={problem}>
                    {title} {fix}
                  </li>
                )
              })}
            </ul>
          )
        }
      </Loaded>
      <Loaded state={state}>
        {(loaded) => {
          const current = saved ?? loaded
          return (
            <>
              <h2>
                {current.included.length === 2
                  ? '1. Set your public address if friends play over the internet, then save'
                  : '1. Tell Sanctuary where things are, then save'}
              </h2>
              <SettingsForm state={current} keys={['game_dir', 'version_check_dir', 'advertised_address']} saved={setSaved} />
              <h2>2. Restart</h2>
              {current.restart_needed ? (
                <Power needed restarted={() => { reload(); overview.reload() }} />
              ) : (
                <p>No restart is waiting.</p>
              )}
              <StartWithWindows />
              <h2>3. Connect a player</h2>
              <ConnectPlayers settings={current.settings} />
              <p>
                <a href="#/">Go to the overview</a>
              </p>
            </>
          )
        }}
      </Loaded>
    </>
  )
}
