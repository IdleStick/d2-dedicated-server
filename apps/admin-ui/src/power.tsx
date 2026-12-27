// Restart and stop, of all of Sanctuary or of one game server, at once or later.
import { use, useEffect, useState } from 'react'
import { api, type Overview, type Server, type Shutdown, type When } from './api'
import { Action, asApiError, Field, StoppedContext, text, UpdatingContext, useLoad } from './ui'
import { errorText, NOT_BEFORE_STOPPED } from './words'

const RESTART_CHECK_MS = 3000
const MINUTE_MS = 60_000
/** What the time field offers first. */
const SUGGESTED_DELAY_MS = 30 * MINUTE_MS
/** Tells the line on every page to look again at once. */
const CHANGED = 'sanctuary:planned'

const changed = () => dispatchEvent(new Event(CHANGED))

/** The restart button and, with `canStop`, the stop button, of all of Sanctuary. */
export function Power({ needed, restarted, canStop }: { needed: boolean; restarted: () => void; canStop?: boolean }) {
  const stopped = use(StoppedContext)
  const [waiting, setWaiting] = useState(false)
  const [failure, setFailure] = useState('')
  useEffect(() => {
    if (!waiting) return
    const timer = setInterval(() => {
      api.settings().then(
        (state) => {
          if (state.restart_needed) return
          setWaiting(false)
          restarted()
        },
        (error: unknown) => {
          const failed = asApiError(error)
          // Silence is expected while it restarts.
          if (failed.kind !== 'offline' && failed.kind !== 'unavailable') setFailure(errorText(failed))
        },
      )
    }, RESTART_CHECK_MS)
    return () => clearInterval(timer)
  }, [waiting, restarted])

  if (waiting) {
    return (
      <p className="notice" role="status">
        Restarting… {failure}
      </p>
    )
  }
  return (
    <div className={needed ? 'notice warn' : undefined}>
      {needed && <p>Saved changes take effect after a restart.</p>}
      <div className="row">
        <CloseAction action="restart" done={(when) => when === 'now' && setWaiting(true)} />
        {canStop && <CloseAction action="stop" done={(when) => when === 'now' && stopped()} />}
      </div>
    </div>
  )
}

/** A date as a `datetime-local` field wants it, in this computer's time zone. */
function localInput(date: Date) {
  const offset = date.getTimezoneOffset() * MINUTE_MS
  return new Date(date.getTime() - offset).toISOString().slice(0, 16)
}

type Closing = 'restart' | 'stop' | 'update'

const CHOICES: Record<Closing, Record<When, string>> = {
  restart: { now: 'Restart now', at: 'Restart at a time', wait: 'Wait for the games to end' },
  stop: { now: 'Stop now', at: 'Stop at a time', wait: 'Wait for the games to end' },
  update: { now: 'Stop and update now', at: 'Update at a time', wait: 'Wait and update' },
}
const VERBS: Record<Closing, string> = { restart: 'Restart', stop: 'Stop', update: 'Update' }

/** A button that asks when to restart, stop or update: all of Sanctuary, or one game server. */
export function CloseAction({ action, server, version, done }: {
  action: Closing
  server?: Server
  /** What an update installs. */
  version?: string
  done: (when: When) => void
}) {
  const verb = VERBS[action]
  const labels = CHOICES[action]
  const target = server ? server.name : 'Sanctuary'
  const [chosen, setChosen] = useState<When>('now')
  return (
    <Action
      label={server ? verb : `${verb} Sanctuary`}
      title={version ? `Update to ${version}?` : `${verb} ${target}?`}
      message={<Effect action={action} server={server} />}
      confirm={verb}
      danger
      run={async (data) => {
        const at = chosen === 'at' ? new Date(text(data, 'at')).toISOString() : undefined
        await api.shutdown({ gsid: server?.gsid, action, when: chosen, at })
      }}
      done={() => {
        changed()
        done(chosen)
        setChosen('now')
      }}
    >
      <fieldset>
        <legend>When</legend>
        <Choice value="now" chosen={chosen} choose={setChosen} label={labels.now} hint="Running games end after their characters are saved." />
        <Choice
          value="at"
          chosen={chosen}
          choose={setChosen}
          label={labels.at}
          hint="Players are warned from 30 minutes before. No new games in the last minute."
        />
        {chosen === 'at' && (
          <Field
            label="Time"
            name="at"
            type="datetime-local"
            required
            defaultValue={localInput(new Date(Date.now() + SUGGESTED_DELAY_MS))}
            hint="Between 1 minute and 7 days from now, in this computer's time."
          />
        )}
        <Choice
          value="wait"
          chosen={chosen}
          choose={setChosen}
          label={labels.wait}
          hint="No new games from now on. Games still running in 1 hour are ended, with warnings."
        />
      </fieldset>
    </Action>
  )
}

function Choice({ value, chosen, choose, label, hint }: { value: When; chosen: When; choose: (when: When) => void; label: string; hint: string }) {
  return <Field type="radio" name="when" label={label} hint={hint} checked={chosen === value} onChange={() => choose(value)} />
}

const count = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`

function Effect({ action, server }: { action: Closing; server?: Server }) {
  const all = useLoad(() => (server ? Promise.resolve(undefined) : api.overview()))
  const now: { games: number; players: number } | undefined =
    server ?? (all.data && { games: all.data.games, players: all.data.players_online })
  return (
    <>
      {action === 'update' && <strong className="block">{NOT_BEFORE_STOPPED} </strong>}
      {now && `Right now: ${count(now.games, 'game')}, ${count(now.players, 'player')} ${server ? 'in them' : 'online'}. `}
      {action === 'stop' &&
        (server
          ? 'The server stays stopped until you start it, also after a restart. The rest of the realm goes on.'
          : 'Nobody can play until Sanctuary is started again.')}
      {action === 'update' && 'Sanctuary then makes a backup, installs the new version and starts again.'}
    </>
  )
}

/** Starts a stopped game server. */
export function Start({ server, done }: { server: Server; done: () => void }) {
  return (
    <Action
      label="Start"
      title={`Start ${server.name}?`}
      message="It takes new games again as soon as its engine is ready."
      run={() => api.shutdown({ gsid: server.gsid, action: 'start' })}
      done={done}
    />
  )
}

interface Plans {
  plans: Overview['shutdowns']
  names: Map<number, string>
}

async function plans(): Promise<Plans> {
  const { shutdowns } = await api.overview()
  const servers = shutdowns.some((s) => s.gsid !== null) ? await api.servers() : []
  return { plans: shutdowns, names: new Map(servers.map((s) => [s.gsid, s.name])) }
}

/** The line that stays on every page while something is planned. */
export function Planned() {
  const state = useLoad(plans, 'plans', true)
  const reload = state.reload
  const updating = use(UpdatingContext)
  // Once its time has come, the server goes away for a while.
  const installing = state.data?.plans.some((p) => p.action === 'update' && (p.underway || p.when === 'now'))
  useEffect(() => {
    if (installing) updating()
  }, [installing, updating])
  useEffect(() => {
    addEventListener(CHANGED, reload)
    return () => removeEventListener(CHANGED, reload)
  })
  // While the pages cannot ask, each page says so itself.
  if (!state.data) return null
  const { plans: list, names } = state.data
  return list.map((plan) => (
    <PlanLine key={plan.gsid ?? 'all'} plan={plan} name={plan.gsid === null ? undefined : (names.get(plan.gsid) ?? `GSID ${plan.gsid}`)} />
  ))
}

function clock(plan: Shutdown) {
  const at = new Date(plan.at)
  const today = at.toDateString() === new Date().toDateString()
  return today ? at.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' }) : at.toLocaleString()
}

const stillRunning = (games: number) => (games === 0 ? 'No game is running.' : `${count(games, 'game')} still running.`)

function waitingFor(plan: Shutdown) {
  const version = plan.version === null ? '' : ` to ${plan.version}`
  const at = plan.when === 'at' ? `installs at ${clock(plan)}. ` : ''
  return `Update${version} waiting: ${at}${stillRunning(plan.games)}`
}

function when(plan: Shutdown) {
  const time = clock(plan)
  if (plan.underway || plan.when === 'now') return 'now.'
  if (plan.when === 'at') return `at ${time}.`
  return `when the last game has ended, at ${time} at the latest. ${stillRunning(plan.games)}`
}

function PlanLine({ plan, name }: { plan: Shutdown; name: string | undefined }) {
  const stopped = use(StoppedContext)
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState('')
  const doing = plan.action === 'restart' ? 'Restarting' : 'Stopping'
  const update = plan.action === 'update'
  const gsid = plan.gsid ?? undefined
  const send = (request: Promise<void>, after?: () => void) => {
    setBusy(true)
    setFailure('')
    request
      .then(
        () => {
          after?.()
          changed()
        },
        (error: unknown) => setFailure(errorText(asApiError(error))),
      )
      .finally(() => setBusy(false))
  }
  return (
    <div className="notice warn row" role="status">
      <span>
        {update ? (
          <>
            {waitingFor(plan)} <strong>{NOT_BEFORE_STOPPED}</strong>
          </>
        ) : (
          <>
            {doing}
            {name && ` ${name}`} {when(plan)}
          </>
        )}{' '}
        {failure}
      </span>
      {!plan.underway && plan.when !== 'now' && (
        <>
          <button
            type="button"
            disabled={busy}
            onClick={() =>
              send(
                api.shutdown({ gsid, action: plan.action, when: 'now' }),
                plan.action === 'stop' && gsid === undefined ? stopped : undefined,
              )
            }
          >
            {update ? 'Update now' : CHOICES[plan.action].now}
          </button>
          <button type="button" disabled={busy} onClick={() => send(api.cancelShutdown(gsid))}>
            Cancel
          </button>
        </>
      )}
    </div>
  )
}
