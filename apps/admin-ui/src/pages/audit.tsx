import { api } from '../api'
import { Paged, Table } from '../ui'
import { time, words } from '../words'

export function AuditPage() {
  return (
    <>
      <h1>Audit log</h1>
      <Paged filter="" load={api.audit}>
        {(entries) => (
          <Table
            head={['When', 'What', 'Target', 'Reason']}
            empty="Nothing has been changed yet."
            rows={entries.map((e) => ({
              key: e.id,
              cells: [
                time(e.occurred_at),
                words(e.action),
                `${words(e.target_type)} ${e.target_name ?? e.target_id}`,
                e.reason ?? '—',
              ],
            }))}
          />
        )}
      </Paged>
    </>
  )
}
