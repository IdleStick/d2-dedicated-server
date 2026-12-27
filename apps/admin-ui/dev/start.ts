// Development only: the pages with hot reload, in one command.
//   npm run dev:sample  the pages on made-up data (dev/data.ts), nothing else needed
//   npm run dev:live    the pages on a real Sanctuary's admin address (ADMIN_TARGET, by default the
//                       SSH tunnel to the server PC, http://127.0.0.1:18110)
import { spawn, type ChildProcess } from 'node:child_process'

const PAGES_PORT = '5199'
const FAKE_PORT = '8199'
const TUNNEL = 'http://127.0.0.1:18110'
const live = process.argv[2] === 'live'
const target = process.env.ADMIN_TARGET ?? TUNNEL
const env = live ? { ...process.env, ADMIN_TARGET: target } : { ...process.env, FAKE_PORT }

const children: ChildProcess[] = []
const run = (command: string, args: string[]) => {
  const child = spawn(command, args, { env, stdio: 'inherit', shell: process.platform === 'win32' })
  children.push(child)
  // One ending ends all, so that no half of the pair is left running.
  child.on('exit', () => stop())
}
const stop = () => {
  for (const child of children) child.kill()
  process.exit()
}
process.on('SIGINT', stop)
process.on('SIGTERM', stop)

if (!live) run('node', ['dev/fake-api.ts'])
run('npx', ['vite', '--port', PAGES_PORT, '--strictPort'])
console.log(`Pages: http://localhost:${PAGES_PORT}/ on ${live ? target : 'sample data'}`)
