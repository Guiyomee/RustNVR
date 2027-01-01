import { KeyRound, ShieldOff, Trash, UserPlus, Video } from 'lucide-react'
import { useState } from 'react'
import { describeError } from '../../api/client'
import { changePassword, createUser, deleteUser, getUsers, removeUserTotp, updateUser, type UserAccount } from '../../api/endpoints'
import { OwnTokens, OwnTwoStep } from './AccountSecurity'
import { useAuth } from '../../auth/AuthGate'
import { useCapability, useIsDemo, useLive } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { formatDate } from '../../lib/format'
import { Button, IconButton } from '../ui/Button'
import { Badge } from '../ui/Card'
import { ConfirmDialog } from '../ui/Modal'
import { ErrorState, LoadingState } from '../ui/States'
import { t } from '../../lib/i18n'

const inputCls = 'mt-1 h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none focus:border-accent'
const MIN = 8

/** With a new password: whether the API tokens of the account are revoked too. */
function RevokeTokens({ checked, onChange }: { checked: boolean; onChange: (checked: boolean) => void }) {
  return (
    <div className="max-w-lg">
      <label className="flex items-center gap-2 text-sm">
        <input type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} />
        {t('usersSettings.alsoRevokeTokens')}
      </label>
      <p className="mt-1 text-xs text-muted">{t('usersSettings.alsoRevokeTokensHelp')}</p>
    </div>
  )
}

function OwnPassword() {
  const [current, setCurrent] = useState('')
  const [next, setNext] = useState('')
  const [revokeTokens, setRevokeTokens] = useState(true)
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null)
  const { signOut } = useAuth()
  const save = async () => {
    setBusy(true)
    setMessage(null)
    try {
      await changePassword(current, next, revokeTokens)
      setMessage({ ok: true, text: t('usersSettings.passwordChangedSignInAgain') })
      window.setTimeout(() => void signOut(), 1500)
    } catch (e) {
      setMessage({ ok: false, text: describeError(e) })
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="space-y-2">
      <h3 className="text-sm font-medium">{t('usersSettings.myPassword')}</h3>
      <div className="grid max-w-lg gap-3 sm:grid-cols-2">
        <label className="text-xs font-medium text-muted">
          {t('usersSettings.current')}
          <input className={inputCls} type="password" autoComplete="current-password" value={current} onChange={(e) => setCurrent(e.target.value)} />
        </label>
        <label className="text-xs font-medium text-muted">
          {t('usersSettings.newAtLeast8Characters')}
          <input className={inputCls} type="password" autoComplete="new-password" value={next} onChange={(e) => setNext(e.target.value)} />
        </label>
      </div>
      <RevokeTokens checked={revokeTokens} onChange={setRevokeTokens} />
      <Button size="sm" icon={<KeyRound className="size-3.5" />} disabledReason={!current || next.length < MIN ? t('usersSettings.currentAndNewPasswordAt') : busy ? t('common.saving') : null} onClick={() => void save()}>
        {t('usersSettings.change')}
      </Button>
      {message && <p className={`text-xs ${message.ok ? 'text-ok' : 'text-err'}`}>{message.text}</p>}
    </div>
  )
}

/** The cameras a viewer sees: all of them, or the ticked ones. */
function CameraRights({ user, busy, onSave, onCancel }: { user: UserAccount; busy: boolean; onSave: (cameras: string[] | null) => void; onCancel: () => void }) {
  const cameras = useLive((s) => s.cameras)
  const [all, setAll] = useState(user.cameras === null)
  const [chosen, setChosen] = useState<string[]>(user.cameras ?? [])
  // A camera removed since is no longer offered, nor sent back.
  const kept = chosen.filter((id) => cameras.some((c) => c.id === id))
  const toggle = (id: string) => setChosen(kept.includes(id) ? kept.filter((c) => c !== id) : [...kept, id])
  return (
    <div className="space-y-3 rounded-md border border-line p-3">
      <p className="text-xs font-medium text-muted">{t('usersSettings.camerasSeenBy')}{user.username}</p>
      <div className="flex flex-wrap gap-4 text-sm">
        <label className="flex items-center gap-2">
          <input type="radio" name={`rights-${user.username}`} checked={all} onChange={() => setAll(true)} />
          {t('usersSettings.everyCameraThoseAddedLater')}
        </label>
        <label className="flex items-center gap-2">
          <input type="radio" name={`rights-${user.username}`} checked={!all} onChange={() => setAll(false)} />
          {t('usersSettings.onlyTheTickedOnes')}
        </label>
      </div>
      {!all && (
        <div className="flex flex-wrap gap-x-4 gap-y-1.5 text-sm">
          {cameras.length === 0 && <span className="text-muted">{t('usersSettings.noCameraConfigured')}</span>}
          {cameras.map((c) => (
            <label key={c.id} className="flex items-center gap-2">
              <input type="checkbox" checked={kept.includes(c.id)} onChange={() => toggle(c.id)} />
              {c.name}
            </label>
          ))}
        </div>
      )}
      {!all && kept.length === 0 && <p className="text-xs text-warn">{t('usersSettings.noCameraTickedThisAccount')}</p>}
      <div className="flex gap-2">
        <Button size="sm" variant="primary" disabledReason={busy ? t('common.saving') : null} onClick={() => onSave(all ? null : kept)}>
          {t('common.save')}
        </Button>
        <Button size="sm" onClick={onCancel}>
          {t('common.cancel')}
        </Button>
      </div>
      <p className="text-xs text-muted">
        {t(
          'usersSettings.theOtherCamerasDoNot',
        )}
      </p>
    </div>
  )
}

function Accounts({ me }: { me: string | null }) {
  const list = useAsync(() => getUsers(), [])
  const talk = useCapability('talk')
  const [rights, setRights] = useState<string | null>(null)
  const [name, setName] = useState('')
  const [password, setPassword] = useState('')
  const [role, setRole] = useState<'admin' | 'viewer'>('viewer')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [toDelete, setToDelete] = useState<UserAccount | null>(null)
  const [toUnsecure, setToUnsecure] = useState<UserAccount | null>(null)
  const [reset, setReset] = useState<{ user: string; password: string; revokeTokens: boolean } | null>(null)
  const run = async (action: () => Promise<unknown>) => {
    setBusy(true)
    setError(null)
    try {
      await action()
      list.reload()
      return true
    } catch (e) {
      setError(describeError(e))
      return false
    } finally {
      setBusy(false)
    }
  }
  if (list.error) return <ErrorState error={list.error} onRetry={list.reload} compact />
  if (!list.data) return <LoadingState compact />
  return (
    <div className="space-y-3">
      <h3 className="text-sm font-medium">{t('usersSettings.accounts')}</h3>
      <ul className="divide-y divide-line rounded-md border border-line">
        {list.data.map((u) => (
          <li key={u.username} className="flex flex-wrap items-center gap-3 px-3 py-2 text-sm">
            <span className="min-w-32 font-medium">{u.username}</span>
            {u.username === me && <Badge tone="info">{t('usersSettings.you')}</Badge>}
            {u.totp && <Badge tone="ok">{t('usersSettings.twoStepLogin')}</Badge>}
            <select
              className="h-8 rounded border border-line bg-bg-2 px-2 text-sm"
              value={u.role}
              disabled={busy}
              aria-label={t('usersSettings.roleOfUsername', { username: u.username })}
              onChange={(e) => void run(() => updateUser(u.username, { role: e.target.value as 'admin' | 'viewer' }))}
            >
              <option value="admin">{t('usersSettings.administrator')}</option>
              <option value="viewer">{t('usersSettings.viewerReadOnly')}</option>
            </select>
            <span className="text-xs text-muted">{t('usersSettings.createdOn')}{formatDate(u.created_ms)}</span>
            {u.role === 'viewer' && (
              <Button size="sm" icon={<Video className="size-3.5" />} onClick={() => setRights(rights === u.username ? null : u.username)}>
                {u.cameras === null ? t('usersSettings.everyCamera') : t('usersSettings.camerasCameraS', { cameras: u.cameras.length })}
              </Button>
            )}
            {u.role === 'viewer' && talk && (
              <label className="flex items-center gap-1.5 text-xs" title={t('usersSettings.mayTalkHelp')}>
                <input type="checkbox" checked={u.talk} disabled={busy} onChange={(e) => void run(() => updateUser(u.username, { talk: e.target.checked }))} />
                {t('usersSettings.mayTalk')}
              </label>
            )}
            <span className="ml-auto flex gap-1">
              {u.totp && <IconButton label={t('usersSettings.removeTheTwoStepLogin')} icon={<ShieldOff className="size-4" />} onClick={() => setToUnsecure(u)} />}
              <IconButton label={t('usersSettings.newPassword')} icon={<KeyRound className="size-4" />} onClick={() => setReset({ user: u.username, password: '', revokeTokens: true })} />
              <IconButton label={t('common.delete')} icon={<Trash className="size-4" />} disabledReason={u.username === me ? t('usersSettings.youCannotDeleteYourOwn') : null} onClick={() => setToDelete(u)} />
            </span>
          </li>
        ))}
      </ul>
      {list.data
        .filter((u) => u.username === rights && u.role === 'viewer')
        .map((u) => (
          <CameraRights
            key={u.username}
            user={u}
            busy={busy}
            onCancel={() => setRights(null)}
            onSave={(cameras) => void run(() => updateUser(u.username, { cameras })).then((ok) => ok && setRights(null))}
          />
        ))}
      {reset && (
        <div className="flex flex-wrap items-end gap-2 rounded-md border border-line p-3">
          <label className="text-xs font-medium text-muted">
            {t('usersSettings.newPasswordFor')}{reset.user}
            <input className={inputCls} type="password" autoComplete="new-password" value={reset.password} onChange={(e) => setReset({ ...reset, password: e.target.value })} />
          </label>
          <div className="w-full">
            <RevokeTokens checked={reset.revokeTokens} onChange={(revokeTokens) => setReset({ ...reset, revokeTokens })} />
          </div>
          <Button
            size="sm"
            variant="primary"
            disabledReason={reset.password.length < MIN ? t('usersSettings.atLeast8Characters') : busy ? t('common.saving') : null}
            onClick={() => void run(() => updateUser(reset.user, { password: reset.password, revoke_tokens: reset.revokeTokens })).then((ok) => ok && setReset(null))}
          >
            {t('common.save')}
          </Button>
          <Button size="sm" onClick={() => setReset(null)}>
            {t('common.cancel')}
          </Button>
        </div>
      )}
      <div className="grid gap-3 rounded-md border border-line p-3 sm:grid-cols-[1fr_1fr_auto_auto] sm:items-end">
        <label className="text-xs font-medium text-muted">
          {t('common.username')}
          <input className={inputCls} value={name} autoComplete="off" onChange={(e) => setName(e.target.value)} />
        </label>
        <label className="text-xs font-medium text-muted">
          {t('common.password')}
          <input className={inputCls} type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
        </label>
        <select className="h-9 rounded-md border border-line bg-bg-2 px-2 text-sm" value={role} onChange={(e) => setRole(e.target.value as 'admin' | 'viewer')} aria-label={t('usersSettings.role')}>
          <option value="viewer">{t('usersSettings.viewer')}</option>
          <option value="admin">{t('usersSettings.administrator')}</option>
        </select>
        <Button
          size="sm"
          variant="primary"
          icon={<UserPlus className="size-3.5" />}
          disabledReason={!name.trim() || password.length < MIN ? t('usersSettings.usernameAndPasswordAtLeast') : busy ? t('usersSettings.creating') : null}
          onClick={() =>
            void run(() => createUser(name.trim(), password, role)).then((ok) => {
              if (ok) {
                setName('')
                setPassword('')
              }
            })
          }
        >
          {t('usersSettings.add')}
        </Button>
      </div>
      {error && <p className="text-sm text-err">{error}</p>}
      <p className="text-xs text-muted">{t('usersSettings.viewerSeesTheLiveView')}</p>
      <ConfirmDialog
        open={toDelete !== null}
        title={t('usersSettings.deleteThisAccount')}
        danger
        confirmLabel={t('common.delete')}
        message={toDelete && <>{t('usersSettings.theAccount')}<strong className="text-fg">{toDelete.username}</strong>{t('usersSettings.willNoLongerBeAble')}</>}
        onCancel={() => setToDelete(null)}
        onConfirm={() => {
          if (toDelete) void run(() => deleteUser(toDelete.username)).then(() => setToDelete(null))
        }}
      />
      <ConfirmDialog
        open={toUnsecure !== null}
        title={t('usersSettings.removeTheTwoStepLogin2')}
        danger
        confirmLabel={t('usersSettings.remove')}
        message={toUnsecure && <>{t('usersSettings.theAccount')}<strong className="text-fg">{toUnsecure.username}</strong>{t('usersSettings.willSignInWithIts')}</>}
        onCancel={() => setToUnsecure(null)}
        onConfirm={() => {
          if (toUnsecure) void run(() => removeUserTotp(toUnsecure.username)).then(() => setToUnsecure(null))
        }}
      />
    </div>
  )
}

/** Paramètres → Utilisateurs. */
export function UsersSettings() {
  const demo = useIsDemo()
  const { status, user, startSetup } = useAuth()
  if (demo) return <p className="px-5 py-4 text-sm text-muted">{t('common.notAvailableInDemoMode2')}</p>
  if (!status?.accounts) {
    return <p className="px-5 py-4 text-sm text-muted">{t('usersSettings.accountsNeedTheDatabaseWhich')}</p>
  }
  if (status.setup) {
    return (
      <div className="space-y-2 px-5 py-4 text-sm">
        <p className="text-warn">{t('usersSettings.noAccountTheInterfaceIs')}</p>
        <Button variant="primary" onClick={startSetup}>
          {t('common.createTheAdministratorAccount')}
        </Button>
      </div>
    )
  }
  return (
    <div className="space-y-6 px-5 py-4">
      {user?.username && (
        <>
          <OwnPassword />
          <OwnTwoStep />
          <OwnTokens />
        </>
      )}
      {user?.role === 'admin' ? <Accounts me={user.username} /> : <p className="text-sm text-muted">{t('usersSettings.onlyAdministratorsManageAccounts')}</p>}
    </div>
  )
}
