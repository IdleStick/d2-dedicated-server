import { afterEach, expect, test, vi } from 'vitest'
import { api, ApiError } from './api'

afterEach(() => {
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

function answer(body: string, status = 200) {
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  const fetch = vi.fn().mockImplementation(() => Promise.resolve(new Response(body, { status })))
  vi.stubGlobal('fetch', fetch)
  return fetch
}

test.each([
  ['{"error":"invalid_request","field":"motd"}', 400, 'invalid_request'],
  ['{"error":"character_in_use"}', 409, 'character_in_use'],
  ['{"error":"something_new"}', 409, 'unexpected'],
  ['', 502, 'offline'],
  ['<html></html>', 200, 'unexpected'],
  ['{"supported":true}', 200, 'unexpected'],
])('turns %s with status %i into %s', async (body, status, kind) => {
  answer(body, status)
  await expect(api.startup()).rejects.toMatchObject({ kind })
})

test('reports no answer as offline', async () => {
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new TypeError('down')))
  await expect(api.overview()).rejects.toEqual(new ApiError('offline'))
})

test('marks changes, and only changes, with the protection header', async () => {
  const fetch = answer('[]')
  await api.games()
  expect(fetch.mock.lastCall?.[1].headers).toEqual({})
  await api.cancelShutdown()
  expect(fetch.mock.lastCall?.[1].headers).toMatchObject({ 'X-Sanctuary': '1' })
})
