// Development only: stands in for the control role so the pages can be looked at. `npm run fake-api`, then `npm run dev`.
import { createServer } from 'node:http'
import * as data from './data.ts'

const PORT = 8110
const settings = structuredClone(data.settings)
const startup = { supported: true, enabled: false }

const page = (items: unknown[]) => ({ items, next: null })
const reads: Record<string, () => unknown> = {
  '/api/overview': () => data.overview,
  '/api/servers': () => data.servers,
  '/api/games': () => data.games,
  '/api/accounts': () => page([data.account]),
  '/api/accounts/a1': () => data.account,
  '/api/accounts/a1/removed': () => data.removed,
  '/api/ladder': () => data.ladder,
  '/api/ladder/board': () => data.board,
  '/api/characters': () => page([data.character]),
  '/api/characters/c1': () => data.character,
  '/api/bans': () => page(data.account.bans),
  '/api/audit': () => page(data.audit),
  '/api/player-history': () => page(data.history),
  '/api/settings': () => settings,
  '/api/startup': () => startup,
  '/api/backups': () => data.backups,
}

createServer((request, response) => {
  const path = new URL(request.url ?? '/', 'http://localhost').pathname
  const answer = (body: unknown, status = 200) => {
    response.writeHead(status, { 'Content-Type': 'application/json' }).end(JSON.stringify(body))
  }
  let text = ''
  request.on('data', (chunk) => (text += chunk))
  request.on('end', () => {
    const route = `${request.method} ${path}`
    if (route === 'POST /api/shutdown') settings.restart_needed = false
    if (route === 'PUT /api/settings') {
      settings.settings = JSON.parse(text)
      settings.restart_needed = true
      return answer(settings)
    }
    if (route === 'PUT /api/startup') {
      startup.enabled = JSON.parse(text).enabled
      return answer(startup)
    }
    if (route === 'POST /api/backups') return answer(data.backups)
    if (request.method !== 'GET') return answer({})
    const read = reads[path]
    return read ? answer(read()) : answer({ error: 'not_found' }, 404)
  })
}).listen(PORT, '127.0.0.1')
