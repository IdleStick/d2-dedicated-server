// Updating Sanctuary: looking for a newer version, downloading it and how the last update went.
import { useEffect, useState } from 'react'
import { api, type ApiError, type Update } from './api'
import { CloseAction } from './power'
import { asApiError, useLoad } from './ui'
import { errorText, fileSize, outcomeText, UPDATE_PROBLEMS, updateFailure } from './words'

const RETURN_CHECK_MS = 3000

/** Shown while the new version is installed; loads the pages anew once a server answers again. */
export function Updating() {
  useEffect(() => {
    const timer = setInterval(() => {
      api.update().then(
        // Also when nothing came of it: the pages then say why.
        ({ installing }) => installing || location.reload(),
        // Silence is expected while it installs.
        (error: unknown) => console.info('Sanctuary is not back yet', error),
      )
    }, RETURN_CHECK_MS)
    return () => clearInterval(timer)
  }, [])
  return (
    <p role="status">
      Sanctuary saves the games, makes a backup and installs the new version. This page comes back by itself.
    </p>
  )
}

/** How the last update went, until dismissed, and that a newer version is waiting. */
export function UpdateNews() {
  const state = useLoad(api.update, 'update', true)
  const update = state.data
  // A build without updates, or a server that cannot say: nothing to tell.
  if (!update) return null
  const { outcome, failure, available } = update
  const news = failure ? updateFailure(failure) : outcome && outcomeText(outcome)
  return (
    <>
      {news && (
        <div className={`notice row ${!failure && outcome?.result === 'installed' ? 'good' : 'bad'}`} role="status">
          <span>{news}</span>
          <button type="button" onClick={() => void api.dismissUpdate().then(state.reload, state.reload)}>
            Dismiss
          </button>
        </div>
      )}
      {available && (
        <p className="notice">
          Sanctuary {available.version} is available. <a href="#/settings">Update in Settings.</a>
        </p>
      )}
    </>
  )
}

/** The version that runs, the check the owner asks for, and what it found. */
export function Updates() {
  const state = useLoad(api.update, 'update', true)
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState<ApiError>()
  const update = state.data
  if (!update?.supported) return null

  const ask = (request: () => Promise<Update>) => {
    setBusy(true)
    setFailure(undefined)
    request()
      .then(state.reload, (error: unknown) => setFailure(asApiError(error)))
      .finally(() => setBusy(false))
  }
  const { phase, available, installable, problem, current, received } = update
  const working = busy || phase === 'checking' || phase === 'downloading'
  return (
    <section>
      <h2>Updates</h2>
      <p>
        This is Sanctuary {current}. Sanctuary asks GitHub about newer versions only when you click the button.
      </p>
      <button type="button" disabled={working} onClick={() => ask(api.checkForUpdates)}>
        {phase === 'checking' ? 'Checking…' : 'Check for updates'}
      </button>
      {phase === 'up_to_date' && <p role="status">Sanctuary is up to date.</p>}
      {update.failure && (
        <p className="error" role="alert">
          {updateFailure(update.failure)}
        </p>
      )}
      {problem && (
        <p className="error" role="alert">
          {UPDATE_PROBLEMS[problem]}
        </p>
      )}
      {failure && (
        <p className="error" role="alert">
          {errorText(failure)}
        </p>
      )}
      {available && (
        <div className="notice">
          <p>
            <strong>Version {available.version} is available</strong>
            {available.size !== null && ` (${fileSize(available.size)})`}.
          </p>
          <p className="notes">{available.notes}</p>
          {!installable && (
            <p>
              These pages cannot install it on this system. Download {available.files.join(' or ') || 'the new package'} from the
              project’s releases and install it as described under Update in docs/INSTALL.md.
            </p>
          )}
          {installable && phase === 'available' && (
            <button type="button" className="primary" disabled={working} onClick={() => ask(api.downloadUpdate)}>
              Download update
            </button>
          )}
          {phase === 'downloading' && (
            <p role="status">
              Downloading… {fileSize(received)}
              {available.size !== null && (
                <>
                  {' of '}
                  {fileSize(available.size)} <progress aria-label="Download" value={received} max={available.size} />
                </>
              )}
            </p>
          )}
          {phase === 'ready' && (
            <>
              <p>Downloaded and checked.</p>
              <CloseAction action="update" version={available.version} done={state.reload} />
            </>
          )}
        </div>
      )}
    </section>
  )
}
