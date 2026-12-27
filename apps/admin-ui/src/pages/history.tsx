import { useState } from 'react'
import { api, type PlayerEvent } from '../api'
import { Loaded, Paged, Search, Table, useLoad } from '../ui'
import { PLAYER_EVENTS, time } from '../words'

/** Without `ofOne`, each entry also says whose it is. */
function HistoryTable({ entries, empty, ofOne }: { entries: PlayerEvent[]; empty: string; ofOne?: boolean }) {
  const account = (e: PlayerEvent) =>
    e.account_id === null ? 'Unknown account' : <a href={`#/accounts/${e.account_id}`}>{e.account_name}</a>
  return (
    <Table
      head={['When', 'What', ...(ofOne ? [] : ['Account']), 'Character', 'Game', 'From address']}
      empty={empty}
      rows={entries.map((e) => ({
        key: e.id,
        cells: [
          time(e.occurred_at),
          PLAYER_EVENTS[e.kind],
          ...(ofOne ? [] : [account(e)]),
          e.character_name ?? '—',
          e.game_name ?? '—',
          e.address ?? '—',
        ],
      }))}
    />
  )
}

export function RecentActivity({ accountId }: { accountId: string }) {
  const state = useLoad(() => api.recentActivity(accountId), accountId, true)
  return (
    <Loaded state={state}>
      {(page) => <HistoryTable entries={page.items} empty="Nothing has been recorded for this account." ofOne />}
    </Loaded>
  )
}

export function PlayerHistoryPage() {
  const [search, setSearch] = useState('')
  return (
    <>
      <h1>Player history</h1>
      <Search label="Name, game or address" search={setSearch} />
      <Paged filter={search} load={(after) => api.playerHistory(search, after)}>
        {(entries) => <HistoryTable entries={entries} empty={search ? 'Nothing matches.' : 'Nobody has played yet.'} />}
      </Paged>
    </>
  )
}
