import { useId, useState, type KeyboardEvent, type PointerEvent } from 'react'

export interface Line {
  label: string
  /** CSS variable of the line's colour, e.g. `--series-1`. */
  color: string
  /** One value per time; null breaks the line. */
  values: (number | null)[]
  dashed?: boolean
}

export interface Limit {
  label: string
  value: number
}

interface Props {
  title: string
  /** Milliseconds since the epoch, ascending. */
  times: number[]
  lines: Line[]
  /** The top of the y axis; raised when a value or the limit is higher. */
  max: number
  format: (value: number) => string
  limit?: Limit
}

// Drawing space; the SVG scales to the width of its card.
const WIDTH = 640
const HEIGHT = 240
const LEFT = 56
const RIGHT = 16
const TOP = 12
const BOTTOM = 28
const Y_STEPS = 4
const X_TICKS = 5
const GROUP_SPACING = 2

const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
const clockSeconds = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' })

/** Runs of consecutive non-null points, so that a null leaves a gap. */
export function segments(values: (number | null)[]): number[][] {
  const runs: number[][] = []
  let run: number[] = []
  values.forEach((value, i) => {
    if (value === null) {
      if (run.length) runs.push(run)
      run = []
    } else run.push(i)
  })
  if (run.length) runs.push(run)
  return runs
}

/** The highest the axis must reach to show every value and the limit. */
export function axisMax(max: number, lines: Line[], limit?: Limit) {
  const seen = lines.flatMap((l) => l.values).filter((v): v is number => v !== null)
  return Math.max(max, limit?.value ?? 0, ...seen, 1)
}

export function Chart({ title, times, lines, max, format, limit }: Props) {
  const [picked, setPicked] = useState<number | null>(null)
  const id = useId()
  const top = axisMax(max, lines, limit)
  const first = times[0] ?? 0
  const span = Math.max(1, (times[times.length - 1] ?? 0) - first)
  const x = (time: number) => LEFT + ((time - first) / span) * (WIDTH - LEFT - RIGHT)
  const y = (value: number) => TOP + (1 - value / top) * (HEIGHT - TOP - BOTTOM)
  const last = times.length - 1
  const shown = picked === null ? last : Math.min(picked, last)

  const move = (event: PointerEvent<SVGSVGElement>) => {
    const box = event.currentTarget.getBoundingClientRect()
    if (box.width === 0) return
    const at = ((event.clientX - box.left) / box.width) * WIDTH
    let best = 0
    times.forEach((time, i) => {
      if (Math.abs(x(time) - at) < Math.abs(x(times[best] ?? 0) - at)) best = i
    })
    setPicked(best)
  }
  const key = (event: KeyboardEvent) => {
    const step = { ArrowLeft: -1, ArrowRight: 1 }[event.key]
    const target = step !== undefined ? shown + step : { Home: 0, End: last }[event.key]
    if (target === undefined) return
    event.preventDefault()
    setPicked(Math.max(0, Math.min(last, target)))
  }

  const readout = (i: number) =>
    `${picked === null ? 'Latest' : 'At'} ${clockSeconds(times[i] ?? 0)}: ` +
    lines.map((l) => `${l.label} ${l.values[i] === null || l.values[i] === undefined ? 'unknown' : format(l.values[i])}`).join(', ') +
    '.'

  return (
    <section className="chart" aria-labelledby={`${id}-t`}>
      <h3 id={`${id}-t`}>{title}</h3>
      <ul className="legend">
        {lines.map((l) => (
          <li key={l.label}>
            <svg width="24" height="8" aria-hidden="true">
              <line x1="0" x2="24" y1="4" y2="4" stroke={`var(${l.color})`} strokeWidth="2.5" strokeDasharray={l.dashed ? '6 3' : undefined} />
            </svg>{' '}
            {l.label}
          </li>
        ))}
        {limit && (
          <li>
            <svg width="24" height="8" aria-hidden="true">
              <line x1="0" x2="24" y1="4" y2="4" stroke="var(--bad)" strokeWidth="1.5" strokeDasharray="2 3" />
            </svg>{' '}
            {limit.label}
          </li>
        )}
      </ul>
      {times.length === 0 ? (
        <p className="empty">Collecting data… the first point comes 10 seconds after Sanctuary starts</p>
      ) : (
        <>
          <svg
            viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
            role="group"
            aria-label={`${title} over time. Use the arrow keys to read single points.`}
            tabIndex={0}
            onPointerMove={move}
            onPointerLeave={() => setPicked(null)}
            onKeyDown={key}
            onBlur={() => setPicked(null)}
          >
            {Array.from({ length: Y_STEPS + 1 }, (_, i) => {
              const value = (top / Y_STEPS) * i
              return (
                <g key={i}>
                  <line className="grid" x1={LEFT} x2={WIDTH - RIGHT} y1={y(value)} y2={y(value)} />
                  <text className="tick" x={LEFT - 6} y={y(value)} textAnchor="end" dominantBaseline="middle">
                    {format(value)}
                  </text>
                </g>
              )
            })}
            {Array.from({ length: X_TICKS }, (_, i) => {
              const time = first + (span / (X_TICKS - 1)) * i
              const anchor = i === 0 ? 'start' : i === X_TICKS - 1 ? 'end' : 'middle'
              return (
                <text key={i} className="tick" x={x(time)} y={HEIGHT - 8} textAnchor={anchor}>
                  {clock(time)}
                </text>
              )
            })}
            {limit && (
              <g>
                <line x1={LEFT} x2={WIDTH - RIGHT} y1={y(limit.value)} y2={y(limit.value)} stroke="var(--bad)" strokeWidth="1.5" strokeDasharray="2 3" />
                <text className="tick limit" x={WIDTH - RIGHT - 4} y={y(limit.value) - 5} textAnchor="end">
                  {limit.label}
                </text>
              </g>
            )}
            {lines.map((l) =>
              segments(l.values).map((run) => {
                const points = run.map((i) => `${x(times[i] ?? 0)},${y(l.values[i] ?? 0)}`)
                const stroke = `var(${l.color})`
                // A lone point has no line to show, so it gets a dot.
                if (run.length === 1) return <circle key={`${l.label}${run[0]}`} cx={x(times[run[0] ?? 0] ?? 0)} cy={y(l.values[run[0] ?? 0] ?? 0)} r="3" fill={stroke} />
                return (
                  <polyline
                    key={`${l.label}${run[0]}`}
                    className="series"
                    points={points.join(' ')}
                    fill="none"
                    stroke={stroke}
                    strokeWidth="2"
                    strokeLinejoin="round"
                    strokeDasharray={l.dashed ? '6 3' : undefined}
                  />
                )
              }),
            )}
            {picked !== null && (
              <g>
                <line className="cursor" x1={x(times[shown] ?? 0)} x2={x(times[shown] ?? 0)} y1={TOP} y2={HEIGHT - BOTTOM} />
                {lines.map((l) => {
                  const value = l.values[shown]
                  if (value === null || value === undefined) return null
                  return <circle key={l.label} cx={x(times[shown] ?? 0)} cy={y(value)} r="4" fill={`var(${l.color})`} stroke="var(--panel)" strokeWidth={GROUP_SPACING} />
                })}
              </g>
            )}
          </svg>
          <p className="hint readout">
            {readout(shown)}
          </p>
        </>
      )}
    </section>
  )
}
