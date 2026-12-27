// The single place that tells players how to connect.
import { useEffect, useState } from 'react'
import { api, type Settings } from './api'
import { Field, Form, asApiError, text } from './ui'
import { CLIENT_GAME_PORT, CLIENT_REALM_PORT } from './words'

// What the file can hold, as the server checks it (apps/control/src/admin/join_file.rs).
const MAX_NAME_LENGTH = 31
const NOT_IN_A_NAME = /[^A-Za-z0-9 _.-]/g

const listName = (realm: string) => realm.replace(NOT_IN_A_NAME, '').trim().slice(0, MAX_NAME_LENGTH).trim()

export function ConnectPlayers({ settings }: { settings: Settings }) {
  const { realm_port, game_port, realm_name, advertised_address } = settings
  if (realm_port !== CLIENT_REALM_PORT) {
    return (
      <p className="notice warn">
        Diablo II can only connect to port {CLIENT_REALM_PORT}, so there is no join file while the Realm port is{' '}
        {realm_port}. Change it back in Settings.
      </p>
    )
  }
  const name = listName(realm_name)
  return (
    <>
      <p>
        Give players the join file. They double-click it once, and your realm is in the <strong>Gateway</strong> list of
        their Diablo II 1.14d. Then they click Gateway, choose it, click Battle.net and create an account.
      </p>
      {game_port !== CLIENT_GAME_PORT && (
        <p className="notice warn">
          Diablo II joins games on port {CLIENT_GAME_PORT} only. With Game port {game_port}, players at home cannot join
          games, and others only if your router sends its port {CLIENT_GAME_PORT} there.
        </p>
      )}
      {/* The key fills the form again when the saved settings change. */}
      <JoinFileForm key={`${advertised_address} ${name}`} address={advertised_address ?? ''} name={name} />
      <p className="hint">
        Right after creating a new account, the game may say "Server Down" once when the first character is created.
        Click OK and create the character again.
      </p>
    </>
  )
}

function JoinFileForm({ address, name }: { address: string; name: string }) {
  const [wrong, setWrong] = useState<string>()
  const saved = useSavedByWindow()
  return (
    <Form
      label="Save join file"
      submit={async (data) => {
        setWrong(undefined)
        try {
          const file = await api.joinFile(text(data, 'address'), text(data, 'name'))
          // The app window cannot download a .cmd itself, so it asks where to save it.
          if (window.sanctuaryWindow) window.ipc?.postMessage(`save-join-file:${file.content}`)
          else download(file.path)
        } catch (error) {
          setWrong(asApiError(error).field)
          throw error
        }
      }}
    >
      <Field
        label="Address"
        name="address"
        required
        defaultValue={address}
        hint="For people elsewhere: your public IP address, or a host name for it. For people at home with you: this computer's home network address. The file contains the address, so whoever has the file knows it. A home connection's address can change: then make a new file, or use a host name that follows it."
        error={wrong === 'address' ? 'Enter an IPv4 address or a host name.' : undefined}
      />
      <Field
        label="Name in the gateway list"
        name="name"
        required
        maxLength={MAX_NAME_LENGTH}
        defaultValue={name}
        hint="Choose one that no other realm uses: a player's list holds each name once, and a second realm with the same name replaces the first. Letters, digits, spaces and - _ . only."
        error={wrong === 'name' ? 'This name cannot be used.' : undefined}
      />
      <p className="hint">A browser may ask whether to keep the file, and Windows may warn a player before it runs it.</p>
      {saved !== undefined && (
        <p role="status">{saved === null ? 'The file could not be saved.' : `Saved as ${saved}`}</p>
      )}
    </Form>
  )
}

/** The server answers with an attachment, so the page stays. */
function download(path: string) {
  const link = document.createElement('a')
  link.href = path
  link.download = ''
  link.click()
}

// A browser shows its downloads itself; for the app window the page says where the file went.
function useSavedByWindow() {
  const [saved, setSaved] = useState<string | null>()
  useEffect(() => {
    const told = ({ detail }: CustomEvent<{ path: string | null }>) => setSaved(detail.path)
    window.addEventListener('sanctuary-download', told)
    return () => window.removeEventListener('sanctuary-download', told)
  }, [])
  return saved
}

declare global {
  interface WindowEventMap {
    'sanctuary-download': CustomEvent<{ path: string | null }>
  }
}
