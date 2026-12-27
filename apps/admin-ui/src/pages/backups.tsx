import { useEffect, useState } from 'react'
import { api, type Backup, type Backups } from '../api'
import { Action, asApiError, Form, Loaded, Table, useLoad } from '../ui'
import { errorText, fileSize, time } from '../words'

const POLL_MS = 1000

export function BackupsPage() {
  const state = useLoad(api.backups, 'backups')
  return (
    <>
      <h1>Backups</h1>
      <Loaded state={state}>{(data) => <Content data={data} reload={state.reload} />}</Loaded>
    </>
  )
}

function Content({ data, reload }: { data: Backups; reload: () => void }) {
  // The `at` of the restore before the one that was asked for: a different one is its outcome.
  const [restoring, setRestoring] = useState<{ name: string; before: string | null }>()
  const [problem, setProblem] = useState<string>()

  useEffect(() => {
    if (!restoring) return
    const timer = setInterval(async () => {
      try {
        const { last_restore } = await api.backups()
        if (!last_restore || last_restore.at === restoring.before) return
        setRestoring(undefined)
        reload()
      } catch (error) {
        const failure = asApiError(error)
        // Silence is expected while the realm is stopped.
        if (failure.kind !== 'offline') setProblem(errorText(failure))
      }
    }, POLL_MS)
    return () => clearInterval(timer)
  }, [restoring, reload])

  if (!data.supported) {
    return (
      <p className="notice warn">
        Sanctuary makes no backups here, because it uses your own database server. Back that up with your own tools,
        together with Sanctuary's credential key.
      </p>
    )
  }
  const last = data.last_restore
  return (
    <>
      <p>
        Sanctuary makes a backup of all accounts and characters every day and keeps the newest {data.keep}. They are in{' '}
        <code>{data.folder}</code>. A backup holds password data: keep it private.{' '}
        <a href="#/settings">Change the folder or the number</a>.
      </p>
      {restoring ? (
        <p className="notice warn" role="status">
          Restoring the backup {restoring.name}… {problem}
        </p>
      ) : (
        last &&
        (last.failed ? (
          <p className="notice bad" role="alert">
            The backup {last.name} could not be restored. Nothing was changed. The log says why.
          </p>
        ) : (
          <p className="notice good" role="status">
            The backup {last.name} was restored {time(last.at)}.
          </p>
        ))
      )}
      <Form label="Back up now" submit={async () => { await api.createBackup(); reload() }}>
        {null}
      </Form>
      <Table
        head={['Made', 'Name', 'Version', 'Size', 'Actions']}
        empty="No backups yet."
        rows={data.items.map((backup) => ({
          key: backup.name,
          cells: [
            time(backup.created_at),
            backup.name,
            backup.version,
            fileSize(backup.size),
            backup.newer ? (
              'Made by a newer Sanctuary: update first'
            ) : (
              <Restore
                backup={backup}
                disabled={restoring !== undefined}
                started={() => {
                  setProblem(undefined)
                  setRestoring({ name: backup.name, before: last?.at ?? null })
                }}
              />
            ),
          ],
        }))}
      />
    </>
  )
}

function Restore({ backup, disabled, started }: { backup: Backup; disabled: boolean; started: () => void }) {
  if (disabled) return <button type="button" disabled>Restore</button>
  return (
    <Action
      label="Restore"
      title={`Restore the backup of ${time(backup.created_at)}?`}
      message="Everything that happened since then is lost: new accounts, characters and progress. Everyone is disconnected while Sanctuary restores. A backup of the present state is made first."
      danger
      run={() => api.restoreBackup(backup.name)}
      done={started}
    />
  )
}
