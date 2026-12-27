import { createContext, useEffect, useId, useRef, useState, type InputHTMLAttributes, type ReactNode } from 'react'
import { ApiError, type Page } from './api'
import { errorText } from './words'

const POLL_MS = 5000

/** Called after Sanctuary was told to stop. */
export const StoppedContext = createContext<() => void>(() => {})

/** Called when an update is being installed. */
export const UpdatingContext = createContext<() => void>(() => {})

export function asApiError(error: unknown): ApiError {
  if (error instanceof ApiError) return error
  console.error(error)
  return new ApiError('unexpected')
}

interface Loading<T> {
  data: T | undefined
  error: ApiError | undefined
  reload: () => void
}

/** Loads on `key` changes and, with `poll`, again while the page is visible. */
export function useLoad<T>(load: () => Promise<T>, key = '', poll = false): Loading<T> {
  const [state, setState] = useState<{ key: string; data?: T; error?: ApiError }>({ key })
  const [round, setRound] = useState(0)
  const loader = useRef(load)
  useEffect(() => {
    loader.current = load
  })

  useEffect(() => {
    let active = true
    let busy = false
    let timer: ReturnType<typeof setTimeout> | undefined
    const visible = () => document.visibilityState === 'visible'
    const run = async () => {
      if (busy) return
      busy = true
      clearTimeout(timer)
      try {
        const data = await loader.current()
        if (active) setState({ key, data })
      } catch (error) {
        const failure = asApiError(error)
        // Old data stays on screen when only a refresh failed.
        if (active) setState((last) => ({ key, data: last.key === key ? last.data : undefined, error: failure }))
      }
      busy = false
      if (active && poll && visible()) timer = setTimeout(run, POLL_MS)
    }
    const onVisibility = () => {
      if (poll && visible()) void run()
    }
    document.addEventListener('visibilitychange', onVisibility)
    void run()
    return () => {
      active = false
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', onVisibility)
    }
  }, [key, poll, round])

  const current = state.key === key
  return {
    data: current ? state.data : undefined,
    error: current ? state.error : undefined,
    reload: () => setRound((n) => n + 1),
  }
}

export function Loaded<T>({ state, children }: { state: Loading<T>; children: (data: T) => ReactNode }) {
  const { data, error, reload } = state
  if (data === undefined && !error) return <p role="status">Loading…</p>
  return (
    <>
      {error && (
        <div className="notice bad" role="alert">
          {errorText(error)}{' '}
          <button type="button" onClick={reload}>
            Try again
          </button>
        </div>
      )}
      {data !== undefined && children(data)}
    </>
  )
}

export function Table({ head, rows, empty }: { head: string[]; rows: { key: string | number; cells: ReactNode[] }[]; empty: string }) {
  if (rows.length === 0) return <p className="empty">{empty}</p>
  return (
    <table>
      <thead>
        <tr>
          {head.map((name) => (
            <th key={name} scope="col">
              {name}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {rows.map((row) => (
          <tr key={row.key}>
            {row.cells.map((cell, i) => (
              // data-label repeats the heading when the table is stacked in a narrow window.
              <td key={head[i]} data-label={head[i]}>
                {cell}
              </td>
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  )
}

/** A list the server hands out page by page. */
export function Paged<T>({ load, filter, children }: {
  load: (after: string | null) => Promise<Page<T>>
  filter: string
  children: (items: T[], reload: () => void) => ReactNode
}) {
  const [trail, setTrail] = useState<{ filter: string; cursors: string[] }>({ filter, cursors: [] })
  const cursors = trail.filter === filter ? trail.cursors : []
  const after = cursors.at(-1) ?? null
  const state = useLoad(() => load(after), JSON.stringify([filter, after]))
  return (
    <Loaded state={state}>
      {(page) => (
        <>
          {children(page.items, state.reload)}
          {(after !== null || page.next !== null) && (
            <nav className="row" aria-label="Pages of this list">
              <button type="button" disabled={after === null} onClick={() => setTrail({ filter, cursors: cursors.slice(0, -1) })}>
                Previous
              </button>
              <button
                type="button"
                disabled={page.next === null}
                onClick={() => page.next !== null && setTrail({ filter, cursors: [...cursors, page.next] })}
              >
                Next
              </button>
            </nav>
          )}
        </>
      )}
    </Loaded>
  )
}

type FieldProps = InputHTMLAttributes<HTMLInputElement> & { label: string; hint?: ReactNode; error?: string }

export function Field({ label, hint, error, ...input }: FieldProps) {
  const id = useId()
  const notes = [hint && `${id}-hint`, error && `${id}-error`].filter(Boolean).join(' ')
  return (
    <div className={input.type === 'checkbox' || input.type === 'radio' ? 'field check' : 'field'}>
      <label htmlFor={id}>{label}</label>
      <input id={id} aria-describedby={notes || undefined} aria-invalid={error ? true : undefined} {...input} />
      {hint && (
        <p className="hint" id={`${id}-hint`}>
          {hint}
        </p>
      )}
      {error && (
        <p className="error" id={`${id}-error`}>
          {error}
        </p>
      )}
    </div>
  )
}

/** A form that shows why it failed and cannot be sent twice. */
export function Form({ submit, label, children, onCancel, danger }: {
  submit: (data: FormData) => Promise<void>
  label: string
  children: ReactNode
  onCancel?: () => void
  danger?: boolean
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<ApiError>()
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault()
        const data = new FormData(event.currentTarget)
        setBusy(true)
        setError(undefined)
        submit(data)
          .catch((failure: unknown) => setError(asApiError(failure)))
          .finally(() => setBusy(false))
      }}
    >
      {children}
      {error && (
        <p className="error" role="alert">
          {errorText(error)}
        </p>
      )}
      <div className="row">
        <button type="submit" className={danger ? 'danger' : 'primary'} disabled={busy}>
          {busy ? 'Working…' : label}
        </button>
        {onCancel && (
          <button type="button" onClick={onCancel}>
            Cancel
          </button>
        )}
      </div>
    </form>
  )
}

export const text = (data: FormData, name: string) => String(data.get(name) ?? '')

/** The search box of a list. */
export function Search({ label, search }: { label: string; search: (value: string) => void }) {
  return (
    <form
      role="search"
      className="row"
      onSubmit={(event) => {
        event.preventDefault()
        search(text(new FormData(event.currentTarget), 'search').trim())
      }}
    >
      <input type="search" name="search" aria-label={label} placeholder={label} />
      <button type="submit">Search</button>
    </form>
  )
}

/** A button that asks in a dialog before doing anything. */
export function Action({ label, title, message, confirm = label, reason, danger, children, run, done }: {
  label: string
  title: string
  message?: ReactNode
  confirm?: string
  reason?: boolean
  danger?: boolean
  children?: ReactNode
  run: (data: FormData, reason: string) => Promise<void>
  done: () => void
}) {
  const [open, setOpen] = useState(false)
  const id = useId()
  const close = () => setOpen(false)
  return (
    <>
      <button type="button" className={danger ? 'danger' : undefined} onClick={() => setOpen(true)}>
        {label}
      </button>
      {open && (
        <dialog ref={(node) => { if (node && !node.open) node.showModal() }} onClose={close} aria-labelledby={id}>
          <h2 id={id}>{title}</h2>
          {message && <p>{message}</p>}
          <Form
            label={confirm}
            danger={danger}
            onCancel={close}
            submit={async (data) => {
              await run(data, text(data, 'reason'))
              close()
              done()
            }}
          >
            {children}
            {reason && <Field label="Reason (kept in the audit log)" name="reason" required autoComplete="off" />}
          </Form>
        </dialog>
      )}
    </>
  )
}
