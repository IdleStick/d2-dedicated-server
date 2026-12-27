// The bell: what needs the owner's attention, from what the API already says. Modelled on Horadric's bell
// (unread count, a dropdown, silent toasts that go away by themselves, no sound); it keeps no list on the server.
import { useEffect, useRef, useState } from 'react'
import { api, type Overview, type Problem, type Update } from './api'
import { useLoad } from './ui'
import { problemText } from './words'

export type Severity = 'bad' | 'warn' | 'info'

export interface Notice {
  id: string
  severity: Severity
  text: string
  link: { href: string; label: string }
  /** Whether the owner may hide it, because it asks for nothing that has to be done. */
  dismissible: boolean
}

const GUIDE = { href: '#/guide', label: 'Setup guide' }
const SETTINGS = { href: '#/settings', label: 'Settings' }

// Where each problem is fixed.
const PROBLEM_LINKS: Record<Problem, Notice['link']> = {
  no_game_folder: GUIDE,
  game_folder_unusable: GUIDE,
  no_version_check_file: GUIDE,
  engine_missing: GUIDE,
  engine_down: GUIDE,
  no_public_address: GUIDE,
  realm_port_taken: SETTINGS,
  game_port_taken: SETTINGS,
  memory_limit_reached: SETTINGS,
  all_servers_stopped: { href: '#/', label: 'Game servers' },
  backup_failing: { href: '#/backups', label: 'Backups' },
}

/** An address nobody outside the home network needs when everybody plays at home. */
const IGNORABLE: Problem[] = ['no_public_address']

export function problemNotices(overview: Overview): Notice[] {
  return overview.problems.map((problem) => ({
    id: `problem:${problem}`,
    severity: IGNORABLE.includes(problem) ? 'warn' : 'bad',
    text: problemText(problem, overview).title,
    link: PROBLEM_LINKS[problem],
    dismissible: IGNORABLE.includes(problem),
  }))
}

function plannedNotices({ shutdowns }: Overview): Notice[] {
  return shutdowns.map((plan) => {
    const what =
      plan.action === 'update'
        ? `Update${plan.version === null ? '' : ` to ${plan.version}`}`
        : `${plan.action === 'restart' ? 'Restart' : 'Stop'} of ${plan.gsid === null ? 'Sanctuary' : `game server ${plan.gsid}`}`
    return {
      id: `planned:${plan.gsid ?? 'all'}:${plan.action}`,
      severity: 'warn',
      text: `${what} is planned.`,
      link: plan.action === 'update' ? SETTINGS : { href: '#/', label: 'Overview' },
      dismissible: false,
    }
  })
}

function updateNotices(update: Update | undefined): Notice[] {
  if (!update?.available) return []
  return [
    {
      id: `update:${update.available.version}`,
      severity: 'info',
      text: `Sanctuary ${update.available.version} is available.`,
      link: SETTINGS,
      dismissible: true,
    },
  ]
}

export const noticesOf = (overview: Overview | undefined, update: Update | undefined): Notice[] => [
  ...(overview ? [...problemNotices(overview), ...plannedNotices(overview)] : []),
  ...updateNotices(update),
]

const DISMISSED_KEY = 'sanctuary.dismissed-notices'
export const TOAST_MS = 8000

function readDismissed(): string[] {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(DISMISSED_KEY) ?? '[]')
    return Array.isArray(stored) ? stored.filter((id): id is string => typeof id === 'string') : []
  } catch (error) {
    console.warn('cannot read the dismissed notices', error)
    return []
  }
}

function saveDismissed(ids: string[]) {
  try {
    localStorage.setItem(DISMISSED_KEY, JSON.stringify(ids))
  } catch (error) {
    // The notice then comes back after a reload; nothing else is lost.
    console.warn('cannot save the dismissed notices', error)
  }
}

const SEVERITY_WORD: Record<Severity, string> = { bad: 'Problem', warn: 'Warning', info: 'News' }

/** The bell in the menu, its list, and the toasts for what is new. */
export function Bell() {
  const overview = useLoad(api.overview, 'overview', true)
  const update = useLoad(api.update, 'update', true)
  const [dismissed, setDismissed] = useState(readDismissed)
  const [open, setOpen] = useState(false)
  const [toasts, setToasts] = useState<Notice[]>([])
  const known = useRef<Set<string> | null>(null)
  const root = useRef<HTMLDivElement>(null)

  const notices = noticesOf(overview.data, update.data).filter((n) => !dismissed.includes(n.id))
  const ready = overview.data !== undefined
  const key = notices.map((n) => n.id).join('|')

  // What is there at the first look is not new; what comes later is shown once, and goes by itself.
  useEffect(() => {
    if (!ready) return
    const now = key === '' ? [] : key.split('|')
    const before = known.current
    known.current = new Set(now)
    if (!before) return
    const fresh = noticesOf(overview.data, update.data).filter((n) => now.includes(n.id) && !before.has(n.id))
    if (fresh.length === 0) return
    setToasts((shown) => [...shown, ...fresh])
    // Not cleared with the effect: a later change must not leave a toast standing.
    setTimeout(() => setToasts((shown) => shown.filter((t) => !fresh.includes(t))), TOAST_MS)
  }, [ready, key])

  useEffect(() => {
    if (!open) return
    const outside = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false)
    }
    const escape = (event: KeyboardEvent) => event.key === 'Escape' && setOpen(false)
    addEventListener('pointerdown', outside)
    addEventListener('keydown', escape)
    return () => {
      removeEventListener('pointerdown', outside)
      removeEventListener('keydown', escape)
    }
  }, [open])

  const dismiss = (id: string) => {
    const next = [...dismissed, id]
    setDismissed(next)
    saveDismissed(next)
  }

  return (
    <div className="bell" ref={root}>
      <button
        type="button"
        className="bell-button"
        aria-expanded={open}
        aria-controls="bell-panel"
        aria-label={notices.length === 0 ? 'Notifications' : `Notifications, ${notices.length} need attention`}
        onClick={() => setOpen(!open)}
      >
        <span aria-hidden="true">🔔</span>
        {notices.length > 0 && (
          <span className="bell-count" aria-hidden="true">
            {notices.length}
          </span>
        )}
      </button>
      {open && (
        <div id="bell-panel" className="bell-panel" role="region" aria-label="Needs attention">
          {notices.length === 0 ? (
            <p className="hint">Nothing needs your attention.</p>
          ) : (
            <ul className="plain">
              {notices.map((n) => (
                <li key={n.id} className={`bell-item ${n.severity}`}>
                  <span className="bell-text">
                    <strong>{SEVERITY_WORD[n.severity]}:</strong> {n.text}
                  </span>
                  <span className="row">
                    <a href={n.link.href} onClick={() => setOpen(false)}>
                      {n.link.label}
                    </a>
                    {n.dismissible && (
                      <button type="button" onClick={() => dismiss(n.id)}>
                        Dismiss
                      </button>
                    )}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
      <div className="toasts" role="status">
        {toasts.map((n) => (
          <div key={n.id} className={`toast ${n.severity}`}>
            {n.text} <a href={n.link.href}>{n.link.label}</a>
            <button type="button" aria-label="Close" onClick={() => setToasts(toasts.filter((t) => t !== n))}>
              ×
            </button>
          </div>
        ))}
      </div>
    </div>
  )
}
