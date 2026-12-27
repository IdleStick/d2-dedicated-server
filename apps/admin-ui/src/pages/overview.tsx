import { api, type Server } from '../api'
import { ConnectPlayers } from '../connect'
import { CloseAction, Start } from '../power'
import { Action, Field, Loaded, Table, text, useLoad } from '../ui'
import { UpdateNews } from '../update'
import { className, megabytes, modeText, problemText, time, words } from '../words'

export function OverviewPage() {
  const overview = useLoad(api.overview, 'overview', true)
  const servers = useLoad(api.servers, 'servers', true)
  const settings = useLoad(api.settings)
  return (
    <>
      <h1>Overview</h1>
      <UpdateNews />
      <Loaded state={overview}>
        {(o) => (
          <>
            {o.problems.length === 0 ? (
              <p className="notice good">Your realm is ready.</p>
            ) : (
              <div className="notice warn">
                <h2>Needs attention</h2>
                <ul>
                  {o.problems.map((problem) => {
                    const { title, fix } = problemText(problem, o)
                    return (
                      <li key={problem}>
                        <strong>{title}</strong> {fix}
                      </li>
                    )
                  })}
                </ul>
                <p>
                  <a href="#/guide">Open the setup guide</a>
                </p>
              </div>
            )}
            <dl className="stats">
              <Stat label="Players online" value={o.players_online} />
              <Stat label="Games" value={o.games} />
              <Stat label="Game servers working" value={`${o.servers_working} of ${o.servers_total}`} />
              <Stat
                label="Memory used by games"
                value={`${o.game_memory_mb === null ? 'Not known' : megabytes(o.game_memory_mb)} of ${megabytes(o.memory_limit_mb)}`}
              />
            </dl>
            <p className="hint">
              Version {o.version}, running since {time(o.started_at)}.
            </p>
          </>
        )}
      </Loaded>
      <h2>Let people join</h2>
      <Loaded state={settings}>{(s) => <ConnectPlayers settings={s.settings} />}</Loaded>
      <h2>Game servers</h2>
      <Loaded state={servers}>
        {(list) => (
          <Table
            head={['Name', 'State', 'Games', 'Players', 'Engine', 'Last heard from', 'Actions']}
            empty="No game servers yet."
            rows={list.map((s) => ({
              key: s.gsid,
              cells: [
                `${s.name} (${s.gsid})`,
                <ServerState server={s} />,
                <span className="whole">{`${s.games} of ${s.game_slots}`}</span>,
                s.players,
                s.engine ? `${s.engine.name} ${s.engine.version}` : 'None',
                time(s.last_report_at),
                <div className="row">
                  <Rename server={s} done={servers.reload} />
                  {s.stopped ? (
                    <Start server={s} done={servers.reload} />
                  ) : (
                    <>
                      <CloseAction action="restart" server={s} done={servers.reload} />
                      <CloseAction action="stop" server={s} done={servers.reload} />
                    </>
                  )}
                </div>,
              ],
            }))}
          />
        )}
      </Loaded>
    </>
  )
}

function Stat({ label, value }: { label: string; value: number | string }) {
  return (
    <div>
      <dt>{label}</dt>
      <dd>{value}</dd>
    </div>
  )
}

function ServerState({ server }: { server: Server }) {
  if (server.stopped) return <span className="tag">Stopped</span>
  if (!server.healthy) return <span className="tag bad">Not working</span>
  if (!server.accepting_games) return <span className="tag warn">Not taking new games</span>
  return <span className="tag good">Working</span>
}

function Rename({ server, done }: { server: Server; done: () => void }) {
  return (
    <Action
      label="Rename"
      title={`Rename ${server.name}`}
      run={(data) => api.renameServer(server.gsid, text(data, 'name'))}
      done={done}
    >
      <Field label="New name" name="name" defaultValue={server.name} required />
    </Action>
  )
}

export function GamesPage() {
  const games = useLoad(api.games, 'games', true)
  return (
    <>
      <h1>Games</h1>
      <Loaded state={games}>
        {(list) => (
          <Table
            head={['Game', 'Server', 'Mode', 'Difficulty', 'Players', 'Started']}
            empty="Nobody is playing right now."
            rows={list.map((g) => ({
              key: g.id,
              cells: [
                <>
                  <strong>{g.name}</strong> {g.has_password && <span className="tag">Password</span>}
                  <div className="hint">{g.description}</div>
                </>,
                g.gsid,
                modeText(g.modes),
                words(g.difficulty),
                <>
                  {g.players.length} of {g.max_players}
                  <ul className="plain">
                    {g.players.map((p) => (
                      <li key={p.character_id}>
                        <a href={`#/characters/${p.character_id}`}>{p.character_name}</a>, level {p.level} {className(p.class)}{' '}
                        <Action
                          label="Kick"
                          title={`Kick ${p.character_name}?`}
                          message={`This disconnects ${p.character_name} from ${g.name}.`}
                          reason
                          danger
                          run={(_, reason) => api.kick({ character_id: p.character_id }, reason)}
                          done={games.reload}
                        />
                      </li>
                    ))}
                  </ul>
                </>,
                time(g.created_at),
              ],
            }))}
          />
        )}
      </Loaded>
    </>
  )
}

export function ClonePage() {
  const servers = useLoad(api.servers, 'servers', true)
  return (
    <>
      <h1>Diablo Clone</h1>
      <p>
        Each game server counts its own Stone of Jordan sales. <a href="#/settings">Change the number needed.</a>
      </p>
      <Loaded state={servers}>
        {(list) => (
          <Table
            head={['Server', 'Sales towards next visit', 'All sales', 'Visits so far', 'Last visit']}
            empty="No game servers yet."
            rows={list.map((s) => ({
              key: s.gsid,
              cells: [
                `${s.name} (${s.gsid})`,
                s.dclone.threshold === null ? (
                  'Off'
                ) : (
                  <>
                    {s.dclone.sales_since_activation} of {s.dclone.threshold}{' '}
                    <progress
                      aria-label={`Progress on ${s.name}`}
                      value={s.dclone.sales_since_activation}
                      max={s.dclone.threshold}
                    />
                  </>
                ),
                s.dclone.total_sales,
                s.dclone.activations,
                time(s.dclone.last_activation_at),
              ],
            }))}
          />
        )}
      </Loaded>
    </>
  )
}
