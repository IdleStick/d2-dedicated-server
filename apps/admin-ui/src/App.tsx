import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from 'react'
import { api } from './api'
import { AuditPage } from './pages/audit'
import { BackupsPage } from './pages/backups'
import { PlayerHistoryPage } from './pages/history'
import { LadderPage } from './pages/ladder'
import { ClonePage, GamesPage, OverviewPage } from './pages/overview'
import { AccountPage, AccountsPage, BansPage, CharacterPage, CharactersPage } from './pages/people'
import { GuidePage, SettingsPage } from './pages/settings'
import { Bell } from './notices'
import { Planned } from './power'
import { StoppedContext, UpdatingContext } from './ui'
import { Updating } from './update'

export function App() {
  const [stopped, setStopped] = useState(false)
  const [updating, setUpdating] = useState(false)
  // Opened without a place in mind, the pages may have to begin at the setup guide.
  const [opening, setOpening] = useState(() => location.hash === '')

  useEffect(() => {
    if (!opening) return
    api
      .overview()
      .then(({ problems }) => {
        if (problems.includes('no_game_folder')) location.hash = '#/guide'
      })
      // The pages then say for themselves what is wrong.
      .catch((error: unknown) => console.warn('cannot tell where to begin', error))
      .finally(() => setOpening(false))
  }, [opening])

  if (stopped) {
    return (
      <Door title="Sanctuary is stopped">
        <p>Start Sanctuary again to let people play.</p>
      </Door>
    )
  }
  if (updating) {
    return (
      <Door title="Updating Sanctuary…">
        <Updating />
      </Door>
    )
  }
  if (opening) return <Door title="Sanctuary">Loading…</Door>
  return (
    <StoppedContext value={() => setStopped(true)}>
      <UpdatingContext value={() => setUpdating(true)}>
        <Shell />
      </UpdatingContext>
    </StoppedContext>
  )
}

function Door({ title, children }: { title: string; children: ReactNode }) {
  return (
    <main className="door">
      <h1>{title}</h1>
      {children}
    </main>
  )
}

interface Route {
  path: string
  title: string
  page: () => ReactNode
  detail?: (id: string) => ReactNode
}

const ROUTES: Route[] = [
  { path: '', title: 'Overview', page: () => <OverviewPage /> },
  { path: 'games', title: 'Games', page: () => <GamesPage /> },
  { path: 'accounts', title: 'Accounts', page: () => <AccountsPage />, detail: (id) => <AccountPage key={id} id={id} /> },
  {
    path: 'characters',
    title: 'Characters',
    page: () => <CharactersPage />,
    detail: (id) => <CharacterPage key={id} id={id} />,
  },
  { path: 'bans', title: 'Bans', page: () => <BansPage /> },
  { path: 'ladder', title: 'Ladder', page: () => <LadderPage /> },
  { path: 'clone', title: 'Diablo Clone', page: () => <ClonePage /> },
  { path: 'history', title: 'Player history', page: () => <PlayerHistoryPage /> },
  { path: 'audit', title: 'Audit log', page: () => <AuditPage /> },
  { path: 'backups', title: 'Backups', page: () => <BackupsPage /> },
  { path: 'guide', title: 'Setup guide', page: () => <GuidePage /> },
  { path: 'settings', title: 'Settings', page: () => <SettingsPage /> },
]

// Hash addresses work however the server hands out the files.
function useHash() {
  return useSyncExternalStore(
    (changed) => {
      addEventListener('hashchange', changed)
      return () => removeEventListener('hashchange', changed)
    },
    () => location.hash,
  )
}

function Shell() {
  const [path = '', id] = useHash().replace(/^#\/?/, '').split('/')
  const route = ROUTES.find((r) => r.path === path)
  const main = useRef<HTMLElement>(null)
  const address = `${path}/${id ?? ''}`
  const shown = useRef(address)

  useEffect(() => {
    document.title = `${route?.title ?? 'Not found'} · Sanctuary`
    // Tell screen readers and keyboards that the page changed, but leave the first load alone.
    if (shown.current !== address) {
      main.current?.focus()
      main.current?.scrollTo?.(0, 0)
    }
    shown.current = address
  }, [address, route])

  return (
    <div className="shell">
      <button type="button" className="skip" onClick={() => main.current?.focus()}>
        Skip to content
      </button>
      <header>
        <div className="top">
          <strong className="brand">Sanctuary</strong>
          <Bell />
        </div>
        <nav aria-label="Main">
          {ROUTES.map((r) => (
            <a key={r.path} href={`#/${r.path}`} aria-current={r.path === path ? 'page' : undefined}>
              {r.title}
            </a>
          ))}
        </nav>
      </header>
      <main ref={main} tabIndex={-1}>
        <Planned />
        {/* The tabs show the page, so the title is only for screen readers. */}
        {!id && route && <h1 className="sr-only">{route.title}</h1>}
        {/* The app window has no back button of its own. */}
        {id && route?.detail && <a href={`#/${route.path}`}>← All {route.title.toLowerCase()}</a>}
        {(id ? route?.detail?.(id) : route?.page()) ?? (
          <p>
            This page does not exist. <a href="#/">Go to the overview</a>
          </p>
        )}
      </main>
    </div>
  )
}
