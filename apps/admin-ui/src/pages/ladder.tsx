import { useState } from 'react'
import { api, type Ladder, type Modes } from '../api'
import { Action, Field, Loaded, Table, useLoad } from '../ui'
import { className, ladderName, time, words } from '../words'

const EDITIONS: Modes['edition'][] = ['expansion', 'classic']
const CHARACTER_MODES: Modes['character_mode'][] = ['softcore', 'hardcore']

// Why a reset did not happen (apps/control/src/season.rs).
const FAILURES: Record<string, string> = {
  backup_confirmation_needed:
    'Sanctuary makes no backup of your own database. Start the new ladder here, or allow it in Settings.',
  backup_failed: 'The backup could not be made.',
  games_did_not_end: 'Some ladder games did not end in time.',
}

export function LadderPage() {
  const state = useLoad(api.ladder, 'ladder', true)
  return (
    <>
      <h1>Ladder</h1>
      <Loaded state={state}>
        {(ladder) => (
          <>
            <Season ladder={ladder} reload={state.reload} />
            <Board ladder={ladder} />
          </>
        )}
      </Loaded>
    </>
  )
}

function Season({ ladder, reload }: { ladder: Ladder; reload: () => void }) {
  const { season, next_reset, running, last_reset } = ladder
  const next = ladderName(season.number + 1)
  return (
    <>
      <p>
        {ladderName(season.number)}, since {time(season.started_at)}.{' '}
        {next_reset === null ? `${next} starts only when you start it.` : `${next} starts ${time(next_reset)}.`}{' '}
        <a href="#/settings">Change this</a>.
      </p>
      {season.number === 0 && (
        <p>
          Ladder 0 is the unofficial first ladder: ladder characters work and its standings are kept. Start Ladder 1
          when you want the official ladder to begin.
        </p>
      )}
      {running && (
        <p className="notice warn" role="status">
          {next} is being started: ladder games are ending.
        </p>
      )}
      {!running && last_reset?.failed && (
        <p className="notice bad" role="alert">
          {next} was not started at {time(last_reset.at)}, and nothing was changed.{' '}
          {FAILURES[last_reset.failed] ?? 'The log says why.'}
        </p>
      )}
      {!running && (
        <Action
          label={`Start ${next}`}
          title={`Start ${next}?`}
          message="Every ladder character, dead ones too, becomes a non-ladder character and keeps everything it has. The ladder starts empty, and the standings of {ladderName(season.number)} are kept here. Running ladder games end: their players are disconnected after their characters are saved. This cannot be undone here."
          confirm={`Start ${next}`}
          danger
          run={(data) => api.resetLadder(data.get('without_backup') === 'on')}
          done={reload}
        >
          {!ladder.backups && (
            <Field
              label="Go on without a backup: Sanctuary cannot back up your database server"
              name="without_backup"
              type="checkbox"
              required
            />
          )}
        </Action>
      )}
    </>
  )
}

function Board({ ladder }: { ladder: Ladder }) {
  // Empty: the running season.
  const [season, setSeason] = useState('')
  const [edition, setEdition] = useState<Modes['edition']>('expansion')
  const [mode, setMode] = useState<Modes['character_mode']>('softcore')
  const state = useLoad(
    () => api.ladderBoard(season ? Number(season) : null, edition, mode),
    `${ladder.season.number} ${season} ${edition} ${mode}`,
    true,
  )
  return (
    <>
      <h2>Standings</h2>
      <div className="row">
        <label>
          Ladder{' '}
          <select value={season} onChange={(e) => setSeason(e.target.value)}>
            <option value="">{ladderName(ladder.season.number)} (running)</option>
            {ladder.past.map((past) => (
              <option key={past.number} value={past.number}>
                {ladderName(past.number)}, ended {time(past.ended_at)}
              </option>
            ))}
          </select>
        </label>
        <label>
          Game{' '}
          <select value={edition} onChange={(e) => setEdition(e.target.value as Modes['edition'])}>
            {EDITIONS.map((value) => (
              <option key={value} value={value}>
                {words(value)}
              </option>
            ))}
          </select>
        </label>
        <label>
          Mode{' '}
          <select value={mode} onChange={(e) => setMode(e.target.value as Modes['character_mode'])}>
            {CHARACTER_MODES.map((value) => (
              <option key={value} value={value}>
                {words(value)}
              </option>
            ))}
          </select>
        </label>
      </div>
      <Loaded state={state}>
        {(entries) => (
          <Table
            head={['Rank', 'Name', 'Level and class', 'Experience']}
            empty="Nobody is on this board."
            rows={entries.map((e) => ({
              key: e.rank,
              cells: [
                e.rank,
                e.name,
                <>
                  {e.level} {className(e.class)} {e.dead && <span className="tag">Dead</span>}
                </>,
                e.experience.toLocaleString('en-US'),
              ],
            }))}
          />
        )}
      </Loaded>
    </>
  )
}
