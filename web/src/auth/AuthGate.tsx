// Login gate: checks the session before showing the application, shows the
// login page (or the creation of the first administrator), and comes back to
// it when the server reports that the session ended.

import { LogIn, ShieldCheck } from 'lucide-react'
import { createContext, useCallback, useContext, useEffect, useState, type FormEvent, type ReactNode } from 'react'
import { ApiError, UNAUTHORIZED_EVENT, describeError } from '../api/client'
import { getAuthStatus, login, logout, setupAdmin, type AuthStatus, type AuthUser } from '../api/endpoints'
import { Logo } from '../components/layout/Logo'
import { Button } from '../components/ui/Button'
import { LoadingState } from '../components/ui/States'
import { BASE_PATH } from '../lib/build'
import { t } from '../lib/i18n'

interface AuthContextValue {
  status: AuthStatus | null
  user: AuthUser | null
  /** Re-reads the session state (after an account change). */
  refresh: () => void
  /** Opens the creation of the first administrator (no account yet). */
  startSetup: () => void
  signOut: () => Promise<void>
}

const AuthContext = createContext<AuthContextValue>({ status: null, user: null, refresh: () => undefined, startSetup: () => undefined, signOut: async () => undefined })

export function useAuth(): AuthContextValue {
  return useContext(AuthContext)
}

/** Why the signed-in account cannot change anything (viewer role), or null. */
export function useReadOnly(): string | null {
  const { user } = useAuth()
  return user?.role === 'viewer' ? t('authGate.readOnlyAccountViewerRole') : null
}

/**
 * True for a viewer account: it has no page to manage the cameras, the
 * storage or the settings (the server refuses them too).
 */
export function useIsViewer(): boolean {
  return useAuth().user?.role === 'viewer'
}

const inputCls = 'mt-1 h-10 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none focus:border-accent'

function AuthForm({ setup, onDone }: { setup: boolean; onDone: () => void }) {
  const [username, setUsername] = useState(setup ? 'admin' : '')
  const [password, setPassword] = useState('')
  const [confirm, setConfirm] = useState('')
  // Second step of an account with a two-step login: asked once the
  // password is known to be right.
  const [needCode, setNeedCode] = useState(false)
  const [code, setCode] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (setup && password !== confirm) {
      setError(t('authGate.theTwoPasswordsDiffer'))
      return
    }
    setBusy(true)
    setError(null)
    try {
      await (setup ? setupAdmin(username.trim(), password) : login(username.trim(), password, needCode ? code.trim() : undefined))
      onDone()
    } catch (err) {
      if (err instanceof ApiError && err.code === 'totp_required') {
        setNeedCode(true)
        return
      }
      setError(describeError(err))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="flex min-h-screen items-center justify-center bg-bg p-4">
      <form onSubmit={(e) => void submit(e)} className="card w-full max-w-sm space-y-4 p-6">
        <div className="flex items-center gap-2">
          <Logo />
        </div>
        <div>
          <h1 className="text-lg font-semibold">{setup ? t('common.createTheAdministratorAccount') : t('common.signIn')}</h1>
          {setup && <p className="mt-1 text-sm text-muted">{t('authGate.firstStartThisAccountWill')}</p>}
        </div>
        <label className="block text-xs font-medium text-muted">
          {t('common.username')}
          <input className={inputCls} value={username} autoComplete="username" autoFocus={!setup} onChange={(e) => setUsername(e.target.value)} />
        </label>
        <label className="block text-xs font-medium text-muted">
          {t('common.password')}
          <input className={inputCls} type="password" value={password} autoComplete={setup ? 'new-password' : 'current-password'} autoFocus={setup} onChange={(e) => setPassword(e.target.value)} />
        </label>
        {needCode && (
          <label className="block text-xs font-medium text-muted">
            {t('authGate.verificationCode')}
            <input className={inputCls} value={code} inputMode="numeric" autoComplete="one-time-code" autoFocus onChange={(e) => setCode(e.target.value)} />
            <span className="mt-1 block font-normal">{t('authGate.the6DigitCodeOf')}</span>
          </label>
        )}
        {setup && (
          <label className="block text-xs font-medium text-muted">
            {t('authGate.confirmation')}
            <input className={inputCls} type="password" value={confirm} autoComplete="new-password" onChange={(e) => setConfirm(e.target.value)} />
            <span className="mt-1 block font-normal">{t('authGate.atLeast8Characters')}</span>
          </label>
        )}
        {error && <p className="rounded-md border border-err/40 bg-err/10 px-3 py-2 text-sm text-err">{error}</p>}
        <Button
          variant="primary"
          type="submit"
          className="w-full justify-center"
          icon={setup ? <ShieldCheck className="size-4" /> : <LogIn className="size-4" />}
          disabledReason={!username.trim() || !password ? t('authGate.usernameAndPasswordRequired') : needCode && !code.trim() ? t('authGate.verificationCodeRequired') : busy ? t('common.checking') : null}
        >
          {setup ? t('authGate.createAndSignIn') : t('authGate.signIn')}
        </Button>
      </form>
    </div>
  )
}

export function AuthGate({ children }: { children: ReactNode }) {
  const [status, setStatus] = useState<AuthStatus | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [setupOpen, setSetupOpen] = useState(false)
  const refresh = useCallback(() => {
    getAuthStatus().then(
      (s) => {
        setStatus(s)
        setError(null)
      },
      (e: unknown) => setError(describeError(e)),
    )
  }, [])
  useEffect(() => {
    refresh()
    window.addEventListener(UNAUTHORIZED_EVENT, refresh)
    return () => window.removeEventListener(UNAUTHORIZED_EVENT, refresh)
  }, [refresh])
  const signOut = useCallback(async () => {
    await logout().catch(() => undefined)
    window.location.assign(`${BASE_PATH}/`)
  }, [])

  // Servers without accounts answer the status route only with Basic
  // credentials (the browser asks for them): show the application anyway.
  if (error && !status) return <>{children}</>
  if (!status) return <LoadingState />
  if (status.required && !status.user) return <AuthForm setup={false} onDone={refresh} />
  if (setupOpen) return <AuthForm setup onDone={() => { setSetupOpen(false); refresh() }} />
  return (
    <AuthContext.Provider value={{ status, user: status.user, refresh, startSetup: () => setSetupOpen(true), signOut }}>
      {children}
    </AuthContext.Provider>
  )
}
