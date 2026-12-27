import { useState } from 'react'
import { api, type Ban, type BanTarget, type Character, type AccountDetails, type ApiError } from '../api'
import { Action, asApiError, Field, Loaded, Paged, Search, Table, text, useLoad } from '../ui'
import { className, errorText, modeText, time, words } from '../words'
import { RecentActivity } from './history'

const DAY_MS = 86_400_000
const BAN_DAYS = [1, 7, 30]
const DEFAULT_BAN_DAYS = 7

function BanAction({ label, title, target, done, children }: {
  label: string
  title: string
  target: (data: FormData) => BanTarget
  done: () => void
  children?: React.ReactNode
}) {
  return (
    <Action
      label={label}
      title={title}
      confirm="Ban"
      reason
      danger
      done={done}
      run={(data, reason) => {
        const days = Number(data.get('days'))
        const expires = days ? new Date(Date.now() + days * DAY_MS).toISOString() : null
        return api.ban(target(data), reason, expires, data.has('cd_keys'))
      }}
    >
      {children}
      <label className="field">
        How long
        <select name="days" defaultValue={String(DEFAULT_BAN_DAYS)}>
          {BAN_DAYS.map((days) => (
            <option key={days} value={days}>
              {days === 1 ? '1 day' : `${days} days`}
            </option>
          ))}
          <option value="">Until lifted</option>
        </select>
      </label>
    </Action>
  )
}

function BanTable({ bans, done }: { bans: Ban[]; done: () => void }) {
  return (
    <Table
      head={['Banned', 'Reason', 'Since', 'Until', 'State']}
      empty="No bans."
      rows={bans.map((ban) => {
        const { target } = ban
        const name = target.kind === 'ip' ? target.network : target.name
        const expired = ban.expires_at !== null && Date.parse(ban.expires_at) <= Date.now()
        return {
          key: ban.id,
          cells: [
            target.kind === 'ip' ? (
              `Address ${name}`
            ) : (
              <>
                <a href={`#/${target.kind}s/${target.id}`}>
                  {words(target.kind)} {name}
                </a>
                {ban.cd_keys > 0 && ' and its CD keys'}
              </>
            ),
            ban.reason,
            time(ban.created_at),
            time(ban.expires_at, 'Until lifted'),
            ban.lifted_at !== null ? (
              `Lifted ${time(ban.lifted_at)}`
            ) : expired ? (
              'Ended'
            ) : (
              <>
                <span className="tag bad">Active</span>{' '}
                <Action
                  label="Lift"
                  title={`Lift the ban on ${name}?`}
                  confirm="Lift ban"
                  reason
                  run={(_, reason) => api.liftBan(ban.id, reason)}
                  done={done}
                />
              </>
            ),
          ],
        }
      })}
    />
  )
}

export function BansPage() {
  const [active, setActive] = useState(true)
  const [made, setMade] = useState(0)
  return (
    <>
      <h1>Bans</h1>
      <div className="row">
        <label>
          <input type="checkbox" checked={active} onChange={(e) => setActive(e.target.checked)} /> Only active bans
        </label>
        <BanAction
          label="Ban an address"
          title="Ban an IP address"
          target={(data) => ({ kind: 'ip', network: text(data, 'network').trim() })}
          done={() => setMade((n) => n + 1)}
        >
          <Field
            label="IP address or range"
            name="network"
            required
            autoComplete="off"
            hint="For example 203.0.113.7. Others sharing this address are locked out too; prefer banning an account."
          />
        </BanAction>
      </div>
      <p className="hint">To ban an account or character, open its page.</p>
      <Paged filter={`${active} ${made}`} load={(after) => api.bans(active, after)}>
        {(bans, reload) => <BanTable bans={bans} done={reload} />}
      </Paged>
    </>
  )
}

const Tags = ({ banned, online }: { banned: boolean; online?: boolean }) => (
  <>
    {online && <span className="tag good">Online</span>} {banned && <span className="tag bad">Banned</span>}
  </>
)

export function AccountsPage() {
  const [search, setSearch] = useState('')
  return (
    <>
      <h1>Accounts</h1>
      <Search label="Search accounts by name" search={setSearch} />
      <Paged filter={search} load={(after) => api.accounts(search, after)}>
        {(accounts) => (
          <Table
            head={['Name', 'Characters', 'Created', 'Status']}
            empty={search ? 'No account matches.' : 'No accounts yet. Players create one from the game.'}
            rows={accounts.map((a) => ({
              key: a.id,
              cells: [
                <a href={`#/accounts/${a.id}`}>{a.name}</a>,
                a.characters,
                time(a.created_at),
                <Tags banned={a.banned} online={a.online} />,
              ],
            }))}
          />
        )}
      </Paged>
    </>
  )
}

function CharacterTable({ characters, empty }: { characters: Character[]; empty: string }) {
  return (
    <Table
      head={['Name', 'Account', 'Level and class', 'Mode', 'Status']}
      empty={empty}
      rows={characters.map((c) => ({
        key: c.id,
        cells: [
          <a href={`#/characters/${c.id}`}>{c.name}</a>,
          <a href={`#/accounts/${c.account_id}`}>{c.account_name}</a>,
          `${c.level} ${className(c.class)}`,
          modeText(c.modes),
          <>
            <Tags banned={c.banned} online={c.in_game !== null} /> {c.dead && <span className="tag">Dead</span>}
          </>,
        ],
      }))}
    />
  )
}

export function CharactersPage() {
  const [search, setSearch] = useState('')
  return (
    <>
      <h1>Characters</h1>
      <Search label="Search characters by name" search={setSearch} />
      <Paged filter={search} load={(after) => api.characters(search, after)}>
        {(characters) => (
          <CharacterTable characters={characters} empty={search ? 'No character matches.' : 'No characters yet.'} />
        )}
      </Paged>
    </>
  )
}

// Applies at once and needs no reason: it is nothing done against the player.
function ChatModerator({ account, done }: { account: AccountDetails; done: () => void }) {
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState<ApiError>()
  return (
    <Field
      label="Chat moderator"
      type="checkbox"
      checked={account.chat_moderator}
      disabled={busy}
      hint="Can remove and ban players in every chat channel, and cannot be removed by others. In the game this account shows a moderator figure instead of its character."
      error={failure && errorText(failure)}
      onChange={(event) => {
        setBusy(true)
        setFailure(undefined)
        api
          .setChatModerator(account.id, event.target.checked)
          .then(done, (error: unknown) => setFailure(asApiError(error)))
          .finally(() => setBusy(false))
      }}
    />
  )
}

// Deleted by the player or expired; their saves are kept.
function RemovedCharacters({ accountId, done }: { accountId: string; done: () => void }) {
  const state = useLoad(() => api.removedCharacters(accountId), accountId, true)
  return (
    <Loaded state={state}>
      {(removed) => (
        <Table
          head={['Name', 'Level and class', 'Mode', 'Removed', 'Actions']}
          empty="No removed characters."
          rows={removed.map((c) => ({
            key: c.id,
            cells: [
              c.name,
              `${c.level} ${className(c.class)}`,
              modeText(c.modes),
              `${c.expired ? 'Expired' : 'Deleted'} ${time(c.removed_at)}`,
              c.name_taken ? (
                'Name taken by another character'
              ) : (
                <Action
                  label="Bring back"
                  title={`Bring back ${c.name}?`}
                  message={`${c.name} returns to this account as last saved.`}
                  reason
                  run={(_, reason) => api.bringBack(c.id, reason)}
                  done={() => {
                    state.reload()
                    done()
                  }}
                />
              ),
            ],
          }))}
        />
      )}
    </Loaded>
  )
}

export function AccountPage({ id }: { id: string }) {
  const state = useLoad(() => api.account(id), id, true)
  return (
    <Loaded state={state}>
      {(a) => (
        <>
          <h1>Account {a.name}</h1>
          <p>
            Created {time(a.created_at)}. <Tags banned={a.banned} online={a.online} />
          </p>
          <div className="row">
            {a.online && (
              <Action
                label="Kick"
                title={`Kick account ${a.name}?`}
                message={`This ends every session of ${a.name}.`}
                reason
                danger
                run={(_, reason) => api.kick({ account_id: a.id }, reason)}
                done={state.reload}
              />
            )}
            <BanAction
              label="Ban account"
              title={`Ban account ${a.name}?`}
              target={() => ({ kind: 'account', id: a.id })}
              done={state.reload}
            >
              <Field
                label="Also ban this account’s CD keys"
                name="cd_keys"
                type="checkbox"
                disabled={a.cd_keys === 0}
                hint={
                  a.cd_keys === 0
                    ? 'No CD key of this account is known yet: keys are noted when a player logs in.'
                    : `Nobody can then log in with ${a.cd_keys === 1 ? 'its key' : `its ${a.cd_keys} keys`}, under any account, for as long as this ban. People who copied one Diablo II folder share a key.`
                }
              />
            </BanAction>
            <Action
              label="Set new password"
              title={`New game password for ${a.name}`}
              message="Tell the player the new password; the old one stops working."
              confirm="Set password"
              reason
              run={(data, reason) => api.setGamePassword(a.id, text(data, 'password'), reason)}
              done={state.reload}
            >
              <Field label="New password" name="password" type="password" required autoComplete="new-password" />
            </Action>
          </div>
          <ChatModerator account={a} done={state.reload} />
          <h2>Characters</h2>
          <CharacterTable characters={a.character_list} empty="This account has no characters." />
          <h2>Removed characters</h2>
          <RemovedCharacters accountId={a.id} done={state.reload} />
          <h2>Recent activity</h2>
          <RecentActivity accountId={a.id} />
          <h2>Bans</h2>
          <BanTable bans={a.bans} done={state.reload} />
        </>
      )}
    </Loaded>
  )
}

export function CharacterPage({ id }: { id: string }) {
  const state = useLoad(() => api.character(id), id, true)
  return (
    <Loaded state={state}>
      {(c) => (
        <>
          <h1>Character {c.name}</h1>
          <p>
            Level {c.level} {className(c.class)} of <a href={`#/accounts/${c.account_id}`}>{c.account_name}</a>.{' '}
            {modeText(c.modes)}. Reached {words(c.highest_difficulty)}. Created {time(c.created_at)}, last changed{' '}
            {time(c.updated_at)}. <Tags banned={c.banned} online={c.in_game !== null} />{' '}
            {c.dead && <span className="tag">Dead</span>}
          </p>
          <div className="row">
            {c.in_game !== null && (
              <Action
                label="Kick"
                title={`Kick ${c.name}?`}
                message={`This disconnects ${c.name} from the game.`}
                reason
                danger
                run={(_, reason) => api.kick({ character_id: c.id }, reason)}
                done={state.reload}
              />
            )}
            <BanAction
              label="Ban character"
              title={`Ban character ${c.name}?`}
              target={() => ({ kind: 'character', id: c.id })}
              done={state.reload}
            />
          </div>
          <h2>Save history</h2>
          {c.in_game !== null && <p className="hint">Saves can be restored once the character has left its game.</p>}
          <Table
            head={['Version', 'Saved', 'Why', 'Size', 'Actions']}
            empty="This character has not been saved yet."
            rows={c.saves.map((save) => ({
              key: save.version,
              cells: [
                save.version,
                time(save.created_at),
                words(save.reason),
                `${(save.size / 1024).toFixed(1)} KB`,
                c.in_game === null && (
                  <Action
                    label="Restore"
                    title={`Restore ${c.name} to version ${save.version}?`}
                    message={`${c.name} goes back to how it was on ${time(save.created_at)}. Later saves stay in this list.`}
                    reason
                    danger
                    run={(_, reason) => api.restore(c.id, save.version, reason)}
                    done={state.reload}
                  />
                ),
              ],
            }))}
          />
          <h2>Bans</h2>
          <BanTable bans={c.bans} done={state.reload} />
        </>
      )}
    </Loaded>
  )
}
