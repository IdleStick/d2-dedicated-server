import { useState } from 'react'
import { api, METRIC_RANGES, type MetricRange, type Metrics, type Server } from '../api'
import { axisMax, Chart } from '../chart'
import { ConnectPlayers } from '../connect'
import { CloseAction, Start } from '../power'
import { Action, Field, Loaded, Table, text, useLoad } from '../ui'
import { UpdateNews } from '../update'
import { problemNotices } from '../notices'
import { className, modeText, time, uptime, words } from '../words'

export function OverviewPage() {
  const overview = useLoad(api.overview, 'overview', true)
  const servers = useLoad(api.servers, 'servers', true)
  const settings = useLoad(api.settings)
  return (
    <>
      <UpdateNews />
      <Loaded state={overview}>
        {(o) => (
          <>
            {o.problems.length === 0 ? (
              <p className="notice good">Your realm is ready.</p>
            ) : (
              <div className="notice attention">
                <h2>Needs attention</h2>
                <ul>
                  {problemNotices(o).map(({ id, text, link }) => (
                    <li key={id}>
                      {text} <a href={link.href}>{link.label}</a>
                    </li>
                  ))}
                </ul>
              </div>
            )}
            <dl className="stats">
              <div>
                <dt>Players online / in game</dt>
                <dd>
                  {o.players_online} / {o.players_in_game}
                </dd>
              </div>
              <div>
                <dt>Servers</dt>
                <dd className="line">
                  <span>Online</span>
                  <span>{o.servers_working}</span>
                </dd>
                <dd className="line">
                  <span>Offline</span>
                  <span>{o.servers_total - o.servers_working}</span>
                </dd>
              </div>
              <Stat label="Games" value={o.games} />
              <div>
                <dt>Running since</dt>
                <dd>{uptime(o.started_at)}</dd>
                <dd className="detail">{time(o.started_at)}</dd>
              </div>
            </dl>
          </>
        )}
      </Loaded>
      <Usage />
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

const MB_PER_GB = 1024
const PERCENT_MAX = 100

const percent = (value: number) => `${Math.round(value * 10) / 10} %`
const memoryText = (top: number) => (value: number) =>
  top >= 2 * MB_PER_GB ? `${Math.round((value / MB_PER_GB) * 10) / 10} GB` : `${Math.round(value)} MB`

/** CPU and memory use over time. */
function Usage() {
  const [range, setRange] = useState<MetricRange>('1h')
  const metrics = useLoad(() => api.metrics(range), `metrics-${range}`, true)
  return (
    <>
      <div className="row usage-head">
        <h2>Use over time</h2>
        <div role="group" aria-label="Time range" className="row">
          {METRIC_RANGES.map((r) => (
            <button key={r} type="button" aria-pressed={r === range} className={r === range ? 'primary' : ''} onClick={() => setRange(r)}>
              {r.replace('h', ' h')}
            </button>
          ))}
        </div>
      </div>
      <Loaded state={metrics}>{(m) => <UsageCharts metrics={m} />}</Loaded>
    </>
  )
}

export function UsageCharts({ metrics }: { metrics: Metrics }) {
  const { samples, memory_limit_mb: limit, pc_memory_total_mb: total } = metrics
  const times = samples.map((s) => Date.parse(s.at))
  const memory = [
    { label: 'Sanctuary', color: '--series-1', values: samples.map((s) => s.sanctuary_memory_mb) },
    { label: 'Games', color: '--series-2', values: samples.map((s) => s.games_memory_mb) },
    { label: 'Whole PC', color: '--series-3', dashed: true, values: samples.map((s) => s.pc_memory_mb) },
  ]
  const memoryLimit = { label: `Games limit ${memoryText(total)(limit)}`, value: limit }
  return (
    <div className="charts">
      <Chart
        title="CPU"
        times={times}
        max={PERCENT_MAX}
        format={percent}
        lines={[
          { label: 'Sanctuary', color: '--series-1', values: samples.map((s) => s.sanctuary_cpu_percent) },
          { label: 'Whole PC', color: '--series-3', dashed: true, values: samples.map((s) => s.cpu_percent) },
        ]}
      />
      <Chart
        title="Memory"
        times={times}
        max={total}
        format={memoryText(axisMax(total, memory, memoryLimit))}
        lines={memory}
        limit={memoryLimit}
      />
    </div>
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
