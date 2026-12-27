import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, beforeAll, expect, test, vi } from 'vitest'
import { account, history, ladder, metrics, overview, readyOverview, servers, settings } from '../dev/data'
import { App } from './App'
import { uptime } from './words'

beforeAll(() => {
  // jsdom has no modal dialogs.
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true
  }
})

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  location.hash = ''
})

type Answer = [body: unknown, status?: number]

/** Answers by "METHOD /path" and records what was sent. */
function serve(routes: Record<string, Answer | (() => Answer)>) {
  const sent: { route: string; body: unknown }[] = []
  vi.stubGlobal('fetch', vi.fn((url: string, init: RequestInit) => {
    const route = `${init.method} ${url.split('?')[0]}`
    sent.push({ route, body: init.body ? JSON.parse(String(init.body)) : undefined })
    const found = routes[route] ?? ([{ error: 'not_found' }, 404] as Answer)
    const [body, status = 200] = typeof found === 'function' ? found() : found
    return Promise.resolve(new Response(JSON.stringify(body), { status }))
  }))
  return sent
}

const type = (label: string | RegExp, value: string) => fireEvent.change(screen.getByLabelText(label), { target: { value } })
const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }))

test('a realm without its game folder opens at the setup guide', async () => {
  const realm = { ...settings.settings, game_dir: null }
  serve({
    'GET /api/overview': [{ ...overview, problems: ['no_game_folder'] }],
    'GET /api/settings': [{ ...settings, settings: realm }],
  })
  render(<App />)
  expect(await screen.findByRole('heading', { name: 'Setup guide' })).toBeDefined()
})

test('folders that came with Sanctuary are not asked for, and saving keeps them', async () => {
  const realm = { ...settings.settings, game_dir: null, version_check_dir: null }
  const included = ['game_dir', 'version_check_dir'].map((setting) => ({ setting, folder: 'D:\\Diablo II', found_on_pc: true }))
  const state = { ...settings, settings: realm, included }
  const sent = serve({ 'GET /api/overview': [overview], 'GET /api/settings': [state], 'PUT /api/settings': [state] })
  location.hash = '#/guide'
  render(<App />)
  fireEvent.change(await screen.findByLabelText('Public address'), { target: { value: '203.0.113.5' } })
  expect(screen.queryByLabelText('Diablo II folder')).toBeNull()
  expect(screen.queryByLabelText('Folder with CheckRevision.mpq')).toBeNull()
  click('Save')
  expect(await screen.findByText('Saved.')).toBeDefined()
  expect(sent.find(({ route }) => route === 'PUT /api/settings')?.body).toEqual({
    ...realm,
    advertised_address: '203.0.113.5',
  })
})

test('a ready realm opens at the overview', async () => {
  serve({ 'GET /api/overview': [overview], 'GET /api/servers': [[]], 'GET /api/settings': [settings] })
  render(<App />)
  expect(await screen.findByRole('heading', { name: 'Overview' })).toBeDefined()
})

test('a kick names its target, asks for a reason and sends it', async () => {
  location.hash = '#/accounts/a1'
  const sent = serve({
    'GET /api/accounts/a1': [account],
    'POST /api/kicks': [{}],
  })
  render(<App />)
  fireEvent.click(await screen.findByRole('button', { name: 'Kick' }))
  const dialog = screen.getByRole('dialog', { name: 'Kick account alice?' })
  type(/^Reason/, 'rude')
  fireEvent.click(within(dialog).getByRole('button', { name: 'Kick' }))
  await vi.waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  expect(sent.find((r) => r.route === 'POST /api/kicks')?.body).toEqual({ account_id: 'a1', reason: 'rude' })
})

test('settings: marks the refused field and keeps fixed values', async () => {
  location.hash = '#/settings'
  const sent = serve({
    'GET /api/settings': [settings],
    'PUT /api/settings': [{ error: 'invalid_request', field: 'advertised_address' }, 400],
  })
  render(<App />)
  await screen.findByLabelText('Public address')
  type('Public address', '10.0.0.1')
  click('Save')
  expect(await screen.findByText('Sanctuary did not accept this value.')).toBeDefined()
  expect(screen.getByLabelText('Public address').getAttribute('aria-invalid')).toBe('true')
  expect(sent.at(-1)?.body).toEqual({ ...settings.settings, advertised_address: '10.0.0.1' })
})

test('start with Windows applies at once, and is disabled where unsupported', async () => {
  location.hash = '#/settings'
  let supported = true
  const sent = serve({
    'GET /api/settings': [settings],
    'GET /api/startup': () => [{ supported, enabled: false }],
    'PUT /api/startup': [{ supported: true, enabled: true }],
  })
  render(<App />)
  const box = () => screen.findByRole<HTMLInputElement>('checkbox', { name: 'Start with Windows' })
  fireEvent.click(await box())
  await vi.waitFor(async () => expect((await box()).checked).toBe(true))
  expect(sent.find((r) => r.route === 'PUT /api/startup')?.body).toEqual({ enabled: true })
  cleanup()
  supported = false
  render(<App />)
  expect((await box()).disabled).toBe(true)
  expect(screen.getByText('Available when Sanctuary is installed as a Windows service.')).toBeDefined()
})

test('stopping asks first and then says it is stopped', async () => {
  location.hash = '#/settings'
  const sent = serve({ 'GET /api/settings': [settings], 'POST /api/shutdown': [{}] })
  render(<App />)
  fireEvent.click(await screen.findByRole('button', { name: 'Stop Sanctuary' }))
  expect(sent.some((r) => r.route === 'POST /api/shutdown')).toBe(false)
  click('Stop')
  expect(await screen.findByRole('heading', { name: 'Sanctuary is stopped' })).toBeDefined()
  expect(sent.find((r) => r.route === 'POST /api/shutdown')?.body).toEqual({ action: 'stop', when: 'now' })
})

test('a planned shutdown of a server is named on every page and can be cancelled', async () => {
  const plan = { gsid: 2, action: 'restart', version: null, when: 'wait', at: '2030-01-01T12:00:00Z', underway: false, games: 2, players: 3 }
  const sent = serve({
    'GET /api/overview': [{ ...overview, shutdowns: [plan] }],
    'GET /api/servers': [servers],
    'DELETE /api/shutdown': [{}],
  })
  location.hash = '#/bans'
  render(<App />)
  expect(await screen.findByText(/Restarting Second when the last game has ended.*2 games still running\./)).toBeDefined()
  click('Cancel')
  await vi.waitFor(() => expect(sent.find((r) => r.route === 'DELETE /api/shutdown')?.body).toEqual({ gsid: 2 }))
})

test('the choice for closing shows only in the app window and is sent to it', async () => {
  location.hash = '#/settings'
  serve({ 'GET /api/settings': [settings] })
  const label = 'When I close the window'
  render(<App />)
  await screen.findByLabelText('Public address')
  expect(screen.queryByLabelText(label)).toBeNull()
  cleanup()
  const postMessage = vi.fn()
  vi.stubGlobal('sanctuaryWindow', { onClose: 'tray' })
  vi.stubGlobal('ipc', { postMessage })
  render(<App />)
  expect((await screen.findByLabelText<HTMLSelectElement>(label)).value).toBe('tray')
  type(label, 'stop')
  expect(postMessage.mock.calls).toEqual([['on-close:stop']])
})

test('a folder is chosen through the app window, which says when it cannot be used', async () => {
  location.hash = '#/settings'
  serve({ 'GET /api/settings': [settings] })
  const postMessage = vi.fn()
  vi.stubGlobal('sanctuaryWindow', { onClose: 'close' })
  vi.stubGlobal('ipc', { postMessage })
  render(<App />)
  const field = await screen.findByLabelText<HTMLInputElement>('Diablo II folder')
  type('Diablo II folder', 'D:\\Old')
  fireEvent.click(screen.getAllByRole('button', { name: 'Choose folder…' })[0]!)
  expect(postMessage.mock.calls).toEqual([['choose-folder:read:D:\\Old']])
  fireEvent(window, new CustomEvent('sanctuary-folder', { detail: { path: 'D:\\Diablo II', problem: 'not_granted' } }))
  expect(field.value).toBe('D:\\Diablo II')
  expect(screen.getByText(/could not be given access.*Read & execute/)).toBeDefined()
  fireEvent.click(screen.getAllByRole('button', { name: 'Choose folder…' })[2]!)
  expect(postMessage.mock.calls[1]).toEqual(['choose-folder:change:'])
  fireEvent(window, new CustomEvent('sanctuary-folder', { detail: { path: 'E:\\Backups', problem: 'not_granted' } }))
  expect(screen.getByLabelText<HTMLInputElement>('Backup folder').value).toBe('E:\\Backups')
  expect(screen.getByText(/could not be given access.*Modify/)).toBeDefined()
})

test('Ladder 0 is called unofficial, and starting Ladder 1 is asked about first and, without backups, confirmed as such', async () => {
  location.hash = '#/ladder'
  const sent = serve({
    'GET /api/ladder': [{ ...ladder, season: { number: 0, started_at: ladder.season.started_at }, past: [], backups: false }],
    'GET /api/ladder/board': [[]],
    'POST /api/ladder/reset': [{}],
  })
  render(<App />)
  fireEvent.click(await screen.findByRole('button', { name: 'Start Ladder 1' }))
  const dialog = screen.getByRole('dialog', { name: 'Start Ladder 1?' })
  expect(sent.some((r) => r.route === 'POST /api/ladder/reset')).toBe(false)
  fireEvent.click(within(dialog).getByRole('checkbox'))
  fireEvent.click(within(dialog).getByRole('button', { name: 'Start Ladder 1' }))
  await vi.waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  expect(sent.find((r) => r.route === 'POST /api/ladder/reset')?.body).toEqual({ without_backup: true })
})

test('after a reset the button starts the next numbered ladder and the old one is in the list', async () => {
  location.hash = '#/ladder'
  serve({ 'GET /api/ladder': [ladder], 'GET /api/ladder/board': [[]] })
  render(<App />)
  expect(await screen.findByRole('button', { name: 'Start Ladder 2' })).toBeDefined()
  expect(screen.queryByText(/unofficial/)).toBeNull()
  expect(screen.getByRole('option', { name: /^Ladder 0, ended/ })).toBeDefined()
})

test('the player history says in words who did what, and hides no refusal', async () => {
  location.hash = '#/history'
  serve({ 'GET /api/player-history': [{ items: history, next: null }] })
  render(<App />)
  expect(await screen.findByText('Login refused')).toBeDefined()
  expect(screen.getByText('Unknown account')).toBeDefined()
  expect(screen.getByText('Joined a game')).toBeDefined()
})

test('a waiting update says that nothing is installed yet, and can be hurried', async () => {
  const plan = { gsid: null, action: 'update', version: '0.4.0', when: 'wait', at: '2030-01-01T12:00:00Z', underway: false, games: 2, players: 3 }
  const sent = serve({
    'GET /api/overview': [{ ...overview, shutdowns: [plan] }],
    'POST /api/shutdown': [{}],
  })
  location.hash = '#/bans'
  render(<App />)
  expect(await screen.findByText('Nothing is installed until all game servers have stopped.')).toBeDefined()
  expect(screen.getByText(/Update to 0\.4\.0 waiting: 2 games still running\./)).toBeDefined()
  click('Update now')
  expect(sent.find((r) => r.route === 'POST /api/shutdown')?.body).toEqual({ action: 'update', when: 'now' })
})

test('the overview shows four cards and a short card for what needs attention', async () => {
  serve({
    'GET /api/overview': [{ ...overview, problems: ['no_public_address'], players_online: 5, players_in_game: 3, servers_working: 2, servers_total: 3, games: 4 }],
    'GET /api/servers': [servers],
    'GET /api/settings': [settings],
  })
  render(<App />)
  const attention = (await screen.findByRole('heading', { name: 'Needs attention' })).parentElement as HTMLElement
  expect(attention.textContent).toContain('No public address is set. Setup guide')
  expect(within(attention).getByRole('link', { name: 'Setup guide' }).getAttribute('href')).toBe('#/guide')
  const cards = Array.from(document.querySelectorAll('.stats > div'), (card) => card.textContent)
  expect(cards).toEqual([
    'Players online / in game5 / 3',
    'ServersOnline2Offline1',
    'Games4',
    expect.stringMatching(/^Running since/),
  ])
})

test('the overview has no version line and shows CPU and memory graphs for the chosen range', async () => {
  const asked: string[] = []
  vi.stubGlobal('fetch', vi.fn((url: string) => {
    asked.push(url)
    const path = url.split('?')[0]
    const range = new URL(url, 'http://x').searchParams.get('range') as '1h' | '6h' | '24h'
    const body = path === '/api/metrics' ? metrics(range) : path === '/api/overview' ? overview : path === '/api/servers' ? servers : settings
    return Promise.resolve(new Response(JSON.stringify(body)))
  }))
  render(<App />)
  expect(await screen.findByRole('region', { name: 'CPU' })).toBeDefined()
  expect(screen.getByRole('region', { name: 'Memory' })).toBeDefined()
  expect(document.body.textContent).not.toMatch(/Games use|Version 0/)
  expect(screen.getByRole('button', { name: '1 h' }).getAttribute('aria-pressed')).toBe('true')
  fireEvent.click(screen.getByRole('button', { name: '6 h' }))
  await waitFor(() => expect(asked).toContain('/api/metrics?range=6h'))
  expect(screen.getByRole('button', { name: '6 h' }).getAttribute('aria-pressed')).toBe('true')
  expect(await screen.findByRole('region', { name: 'CPU' })).toBeDefined()
})

test('a failing metrics answer shows an error next to the graphs only', async () => {
  serve({
    'GET /api/overview': [overview],
    'GET /api/servers': [servers],
    'GET /api/settings': [settings],
    'GET /api/metrics': [{ error: 'unavailable' }, 503],
  })
  render(<App />)
  expect((await screen.findAllByRole('alert')).length).toBeGreaterThan(0)
  expect(await screen.findByText('Players online / in game')).toBeDefined()
})

test('a realm without problems has no attention card', async () => {
  serve({ 'GET /api/overview': [readyOverview], 'GET /api/servers': [[]], 'GET /api/settings': [settings] })
  render(<App />)
  expect(await screen.findByText('Your realm is ready.')).toBeDefined()
  expect(screen.queryByRole('heading', { name: 'Needs attention' })).toBeNull()
})

test('how long Sanctuary has run is told in the units that matter', () => {
  const start = '2026-12-20T00:00:00Z'
  const after = (minutes: number) => Date.parse(start) + minutes * 60_000
  expect(uptime(start, after(0))).toBe('Less than a minute')
  expect(uptime(start, after(42))).toBe('42 min')
  expect(uptime(start, after(192))).toBe('3 h 12 min')
  expect(uptime(start, after(26 * 60))).toBe('1 d 2 h')
})
