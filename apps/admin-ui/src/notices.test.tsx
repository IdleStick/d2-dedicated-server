import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { overview, readyOverview, update } from '../dev/data'
import { Bell, noticesOf, problemNotices, TOAST_MS } from './notices'

beforeEach(() => localStorage.clear())
afterEach(() => {
  cleanup()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

test('problems become one short line with the page that fixes them', () => {
  const notices = problemNotices({ ...overview, problems: ['no_public_address', 'backup_failing'] })
  expect(notices.map(({ text, link }) => [text, link.label])).toEqual([
    ['No public address is set.', 'Setup guide'],
    ['Backups cannot be made.', 'Backups'],
  ])
  expect(notices.map((n) => [n.severity, n.dismissible])).toEqual([
    ['warn', true],
    ['bad', false],
  ])
})

test('an update and a planned stop are listed too, and a ready realm lists nothing', () => {
  const plan = { gsid: null, action: 'stop', when: 'now', at: '2026-12-26T18:00:00Z', underway: false, version: null, games: 0, players: 0 } as const
  const listed = noticesOf({ ...readyOverview, shutdowns: [plan] }, update).map((n) => n.text)
  expect(listed).toEqual(['Stop of Sanctuary is planned.', 'Sanctuary 0.4.0 is available.'])
  expect(noticesOf(readyOverview, { ...update, available: null })).toEqual([])
  expect(noticesOf(undefined, undefined)).toEqual([])
})

function serve(answer: unknown) {
  vi.stubGlobal(
    'fetch',
    vi.fn((url: string) => Promise.resolve(new Response(JSON.stringify(url.startsWith('/api/overview') ? answer : update)))),
  )
}

test('the bell counts what needs attention and lists it with its link', async () => {
  serve({ ...overview, problems: ['no_public_address', 'engine_down'] })
  render(<Bell />)
  const bell = await screen.findByRole('button', { name: 'Notifications, 3 need attention' })
  fireEvent.click(bell)
  expect(screen.getByText('No public address is set.')).toBeDefined()
  const guide = screen.getAllByRole('link', { name: 'Setup guide' })
  expect(guide[0]?.getAttribute('href')).toBe('#/guide')
  expect(screen.getByText(/Sanctuary 0.4.0 is available/)).toBeDefined()
})

test('a dismissed notice stays away after a reload, one that needs fixing cannot be dismissed', async () => {
  serve({ ...overview, problems: ['no_public_address', 'engine_down'] })
  const first = render(<Bell />)
  fireEvent.click(await screen.findByRole('button', { name: /^Notifications/ }))
  expect(screen.getAllByRole('button', { name: 'Dismiss' })).toHaveLength(2)
  fireEvent.click(screen.getAllByRole('button', { name: 'Dismiss' })[0] as HTMLElement)
  expect(screen.queryByText('No public address is set.')).toBeNull()
  first.unmount()
  render(<Bell />)
  expect(await screen.findByRole('button', { name: 'Notifications, 2 need attention' })).toBeDefined()
})

test('an empty bell says so', async () => {
  vi.stubGlobal('fetch', vi.fn((url: string) =>
    Promise.resolve(new Response(JSON.stringify(url.startsWith('/api/overview') ? readyOverview : { ...update, available: null }))),
  ))
  render(<Bell />)
  fireEvent.click(await screen.findByRole('button', { name: 'Notifications' }))
  expect(screen.getByText('Nothing needs your attention.')).toBeDefined()
})

test('what appears later is shown as a toast that goes away by itself, what was there at the start is not', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true })
  vi.stubGlobal('fetch', vi.fn((url: string) =>
    Promise.resolve(new Response(JSON.stringify(url.startsWith('/api/overview') ? polls() : { ...update, available: null }))),
  ))
  let count = 0
  function polls() {
    return count++ === 0 ? readyOverview : { ...overview, problems: ['engine_down'] }
  }
  render(<Bell />)
  await screen.findByRole('button', { name: 'Notifications' })
  expect(screen.queryByText(/The game engine is not running/)).toBeNull()
  await act(() => vi.advanceTimersByTimeAsync(5000))
  expect(await screen.findByText(/The game engine is not running/)).toBeDefined()
  await act(() => vi.advanceTimersByTimeAsync(TOAST_MS))
  expect(document.querySelector('.toast')).toBeNull()
})
