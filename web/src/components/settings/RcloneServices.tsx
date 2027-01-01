import { Cloud, ExternalLink, Pencil, Plus, Trash2, Wifi, X } from 'lucide-react'
import { useEffect, useState } from 'react'
import { describeError } from '../../api/client'
import {
  answerRclone,
  cancelRcloneAuthorize,
  createRcloneRemote,
  deleteRcloneRemote,
  editRcloneRemote,
  finishRcloneAuthorize,
  getRcloneProviders,
  startRcloneAuthorize,
  testRcloneRemote,
} from '../../api/endpoints'
import { useAsync } from '../../hooks/useAsync'
import { formatBytes } from '../../lib/format'
import { t } from '../../lib/i18n'
import type { RcloneQuestion, RcloneStep, RcloneView } from '../../types/api'
import { Button } from '../ui/Button'
import { RcloneInstall } from './RcloneInstall'
import { ConfirmDialog } from '../ui/Modal'

const inputCls = 'mt-1 h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none focus:border-accent disabled:opacity-60'
/** Same rule as the server (`valid_rclone_remote`). */
const NAME_RE = /^[A-Za-z0-9_-]{1,40}$/
/** The services most people look for, shown first. */
const COMMON = ['drive', 'onedrive', 'dropbox', 'pcloud', 'box', 'mega', 'webdav', 'sftp', 's3', 'b2']

/** The OAuth authorization: open the provider's page, paste the address it sends back to. */
function OAuthStep({ name, type, step, onStep }: { name: string; type: string; step: RcloneStep; onStep: (s: RcloneStep) => void }) {
  const [url, setUrl] = useState<string | null>(null)
  const [address, setAddress] = useState('')
  const [token, setToken] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const run = async (f: () => Promise<void>) => {
    setBusy(true)
    setError(null)
    try {
      await f()
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const open = () =>
    run(async () => {
      const r = await startRcloneAuthorize(name)
      setUrl(r.url)
      window.open(r.url, '_blank', 'noopener,noreferrer')
    })
  const finish = () => run(async () => onStep(await finishRcloneAuthorize(name, step.state, address.trim())))
  const paste = () => run(async () => onStep(await answerRclone(name, step.state, token.trim())))
  const wait = busy ? t('backupSettings.pleaseWait') : null
  return (
    <div className="space-y-3 text-sm">
      <p className="text-muted">{t('rclone.oauthIntro')}</p>
      <ol className="list-decimal space-y-2 pl-5">
        <li>
          <div>{t('rclone.oauthStep1')}</div>
          <div className="mt-1 flex flex-wrap items-center gap-2">
            <Button size="sm" variant="primary" icon={<ExternalLink className="size-3.5" />} disabledReason={wait} onClick={() => void open()}>
              {url ? t('rclone.oauthOpenAgain') : t('rclone.oauthOpen')}
            </Button>
            {url && (
              <a className="break-all text-xs text-accent underline" href={url} target="_blank" rel="noopener noreferrer">
                {t('rclone.oauthLink')}
              </a>
            )}
          </div>
        </li>
        <li>{t('rclone.oauthStep2')}</li>
        <li>
          <label className="block">
            {t('rclone.oauthStep3')}
            <input className={inputCls} value={address} placeholder="http://127.0.0.1:53682/?state=…&code=…" autoComplete="off" onChange={(e) => setAddress(e.target.value)} />
          </label>
          <div className="mt-2">
            <Button size="sm" variant="primary" disabledReason={!url ? t('rclone.oauthOpenFirst') : !address.trim().startsWith('http') ? t('rclone.oauthPasteFirst') : wait} onClick={() => void finish()}>
              {t('rclone.oauthFinish')}
            </Button>
          </div>
        </li>
      </ol>
      <details className="rounded-md border border-line px-3 py-2">
        <summary className="cursor-pointer text-xs text-muted">{t('rclone.oauthOther')}</summary>
        <p className="mt-2 text-xs text-muted">{t('rclone.oauthOtherHelp', { command: `rclone authorize "${type}"` })}</p>
        <textarea className={`${inputCls} h-20 py-2 font-mono text-xs`} value={token} placeholder='{"access_token":…} / eyJ…' onChange={(e) => setToken(e.target.value)} />
        <div className="mt-2">
          <Button size="sm" disabledReason={!token.trim() ? t('rclone.oauthTokenFirst') : wait} onClick={() => void paste()}>
            {t('rclone.oauthUseToken')}
          </Button>
        </div>
      </details>
      {error && <p className="text-xs text-err">{error}</p>}
    </div>
  )
}

/** The field answering question `q`. */
function Answer({ q, value, onChange }: { q: RcloneQuestion; value: string; onChange: (v: string) => void }) {
  if (q.kind === 'bool')
    return (
      <select className={inputCls} value={value} onChange={(e) => onChange(e.target.value)}>
        <option value="true">{t('rclone.yes')}</option>
        <option value="false">{t('rclone.no')}</option>
      </select>
    )
  if (q.kind === 'choice' && q.exclusive)
    return (
      <select className={inputCls} value={value} onChange={(e) => onChange(e.target.value)}>
        {q.kept ? <option value="">{t('rclone.keptPlaceholder')}</option> : !q.required && <option value="">{t('rclone.empty')}</option>}
        {q.examples.map((e) => (
          <option key={e.value} value={e.value}>
            {e.help ? `${e.value} — ${e.help.split('\n')[0]}` : e.value}
          </option>
        ))}
      </select>
    )
  return (
    <>
      <input
        className={inputCls}
        type={q.kind === 'password' || q.kept ? 'password' : 'text'}
        autoComplete={q.kind === 'password' || q.kept ? 'new-password' : 'off'}
        placeholder={q.kept ? t('rclone.keptPlaceholder') : undefined}
        list={q.kind === 'choice' ? `rclone-${q.name}` : undefined}
        value={value}
        onChange={(e) => onChange(e.target.value)}
      />
      {q.kind === 'choice' && (
        <datalist id={`rclone-${q.name}`}>
          {q.examples.map((e) => (
            <option key={e.value} value={e.value}>
              {e.help.split('\n')[0]}
            </option>
          ))}
        </datalist>
      )}
    </>
  )
}

/**
 * Adds a service: its name and type, then rclone's questions one by one; `onDone` gets its name.
 * With `edit`, modifies that service: the same questions, its current values proposed, secrets kept.
 */
export function AddService({ taken, edit, onDone, onCancel }: { taken: string[]; edit?: { name: string; type: string }; onDone: (name: string) => void; onCancel: () => void }) {
  const providers = useAsync(() => getRcloneProviders(), [])
  const [name, setName] = useState(edit?.name ?? '')
  const [type, setType] = useState(edit?.type ?? '')
  const [step, setStep] = useState<RcloneStep | null>(null)
  const [value, setValue] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const q = step?.question ?? null
  useEffect(() => setValue(q ? (q.kind === 'bool' && q.default === '' ? 'false' : q.default) : ''), [q])
  const show = (s: RcloneStep) => {
    if (s.question || !s.error) setStep(s)
    else setStep((prev) => (prev ? { ...prev, state: s.state } : s))
    setError(s.error)
    if (s.done) onDone(name)
  }
  const run = async (f: () => Promise<void>) => {
    setBusy(true)
    setError(null)
    try {
      await f()
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const start = () => run(async () => show(await createRcloneRemote(name, type)))
  // Modified: its first question at once.
  const reopen = () => {
    if (edit) void run(async () => show(await editRcloneRemote(edit.name)))
  }
  useEffect(() => {
    reopen()
    // Once, when opened.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])
  const answer = (result: string) => run(async () => {
    if (step) show(await answerRclone(name, step.state, result, Boolean(step.question?.kept) && result === ''))
  })
  // The values rclone proposes, until a question needs an answer.
  const defaults = () =>
    run(async () => {
      let s = step
      // Stops before reconnecting an account too: its answer is the person's.
      while (s && s.question && s.question.kind !== 'oauth' && s.question.name !== 'config_refresh_token' && !(s.question.required && s.question.default === '' && !s.question.kept)) {
        s = await answerRclone(name, s.state, s.question.default, s.question.kept && s.question.default === '')
        if (s.error) break
      }
      if (s) show(s)
    })
  const cancel = () => {
    if (step) {
      void cancelRcloneAuthorize(name).catch(() => undefined)
      // A new one half made goes; one modified stays.
      if (!edit) void deleteRcloneRemote(name).catch(() => undefined)
    }
    onCancel()
  }
  const list = providers.data ?? []
  const sorted = [...list.filter((p) => COMMON.includes(p.name)).sort((a, b) => COMMON.indexOf(a.name) - COMMON.indexOf(b.name)), ...list.filter((p) => !COMMON.includes(p.name))]
  const wait = busy ? t('backupSettings.pleaseWait') : null
  const nameReason = !NAME_RE.test(name) ? t('rclone.nameRule') : taken.includes(name) ? t('rclone.nameTaken') : !type ? t('rclone.chooseType') : wait

  return (
    <div className="space-y-3 rounded-md border border-accent/40 bg-bg-2 p-3">
      <div className="flex items-center justify-between gap-2">
        <h5 className="text-sm font-medium">{edit ? t('rclone.editing', { name }) : step ? t('rclone.configuring', { name }) : t('rclone.addTitle')}</h5>
        <Button size="sm" variant="ghost" icon={<X className="size-3.5" />} onClick={cancel}>
          {t('rclone.cancel')}
        </Button>
      </div>
      {edit && <p className="text-xs text-muted">{t('rclone.editIntro')}</p>}
      {!step ? (
        edit ? (
          error && !busy ? (
            <Button size="sm" disabledReason={wait} onClick={reopen}>
              {t('rclone.checkAgain')}
            </Button>
          ) : (
            <p className="text-sm text-muted">{t('common.loading')}</p>
          )
        ) : (
        <div className="grid gap-3 sm:grid-cols-2">
          <label className="text-sm">
            {t('rclone.name')}
            <input className={inputCls} value={name} placeholder="gdrive" autoComplete="off" onChange={(e) => setName(e.target.value.trim())} />
            <span className="mt-1 block text-xs text-muted">{t('rclone.nameHelp')}</span>
          </label>
          <label className="text-sm">
            {t('rclone.type')}
            <select className={inputCls} value={type} disabled={!providers.data} onChange={(e) => setType(e.target.value)}>
              <option value="">{providers.data ? t('backupSettings.choose') : t('common.loading')}</option>
              {sorted.map((p) => (
                <option key={p.name} value={p.name}>
                  {p.name} — {p.description}
                </option>
              ))}
            </select>
          </label>
          {providers.error ? <p className="text-xs text-err sm:col-span-2">{describeError(providers.error)}</p> : null}
          <div className="sm:col-span-2">
            <Button variant="primary" disabledReason={nameReason} onClick={() => void start()}>
              {t('rclone.continue')}
            </Button>
          </div>
        </div>
        )
      ) : q && q.kind === 'oauth' ? (
        <OAuthStep name={name} type={type} step={step} onStep={show} />
      ) : q ? (
        <div className="space-y-2">
          <label className="block text-sm">
            <span className="font-mono">{q.name}</span>
            {q.required && <span className="ml-1 text-err">*</span>}
            {q.advanced && <span className="ml-2 rounded bg-line px-1.5 text-xs text-muted">{t('rclone.advanced')}</span>}
            <Answer q={q} value={value} onChange={setValue} />
            {q.kept && <span className="mt-1 block text-xs text-muted">{t('rclone.keptHelp')}</span>}
          </label>
          {q.help && (
            <details open={!q.advanced} className="text-xs text-muted">
              <summary className="cursor-pointer">{t('rclone.help')}</summary>
              <p className="mt-1 whitespace-pre-wrap">{q.help}</p>
            </details>
          )}
          <p className="text-xs text-muted">{t('rclone.helpEnglish')}</p>
          <div className="flex flex-wrap gap-2">
            <Button size="sm" variant="primary" disabledReason={q.required && value === '' && !q.kept ? t('rclone.required') : wait} onClick={() => void answer(value)}>
              {t('rclone.next')}
            </Button>
            <Button size="sm" disabledReason={wait} onClick={() => void defaults()}>
              {t('rclone.acceptDefaults')}
            </Button>
          </div>
        </div>
      ) : null}
      {error && <p className="text-xs text-err">{error}</p>}
    </div>
  )
}

/** Paramètres → Sauvegarde: the online services of rclone (Google Drive, OneDrive…). */
export function RcloneServices({ view, onChanged }: { view: RcloneView; onChanged: () => void }) {
  const [adding, setAdding] = useState(false)
  // The service being modified.
  const [editing, setEditing] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [message, setMessage] = useState<{ name: string; ok: boolean; text: string } | null>(null)
  const act = async (name: string, f: () => Promise<string>) => {
    setBusy(name)
    setMessage(null)
    try {
      setMessage({ name, ok: true, text: await f() })
    } catch (e) {
      setMessage({ name, ok: false, text: describeError(e) })
    } finally {
      setBusy(null)
    }
  }
  const test = (name: string) =>
    act(name, async () => {
      const r = await testRcloneRemote(name)
      return r.free_bytes !== null ? t('rclone.testFree', { size: formatBytes(r.free_bytes) }) : t('rclone.testOk')
    })
  // The service whose deletion waits for a yes.
  const [forget, setForget] = useState<string | null>(null)
  const remove = (name: string) => {
    void act(name, async () => {
      await deleteRcloneRemote(name)
      onChanged()
      return t('rclone.deleted')
    })
  }
  const wait = busy ? t('backupSettings.pleaseWait') : null

  return (
    <div className="space-y-3">
      <div className="space-y-1">
        <h4 className="flex items-center gap-2 text-sm font-medium">
          <Cloud className="size-4" aria-hidden />
          {t('rclone.title')}
        </h4>
        <p className="text-xs text-muted">{t('rclone.intro')}</p>
      </div>
      {!view.available ? (
        <RcloneInstall view={view} onChanged={onChanged} />
      ) : (
        <>
          {view.problem && <p className="text-sm text-err">{view.problem}</p>}
          {view.remotes.length === 0 ? (
            <p className="text-sm text-muted">{t('rclone.none')}</p>
          ) : (
            <ul className="space-y-2">
              {view.remotes.map((r) => (
                <li key={r.name} className="rounded-md border border-line px-3 py-2">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="text-sm">
                      <span className="font-medium">{r.name}</span> <span className="text-muted">({r.type})</span>
                    </div>
                    <div className="flex gap-2">
                      <Button size="sm" icon={<Pencil className="size-3.5" />} disabledReason={wait ?? (editing ? t('backupSettings.pleaseWait') : null)} onClick={() => setEditing(r.name)}>
                        {t('rclone.edit')}
                      </Button>
                      <Button size="sm" icon={<Wifi className="size-3.5" />} disabledReason={wait} onClick={() => void test(r.name)}>
                        {t('rclone.test')}
                      </Button>
                      <Button size="sm" variant="danger" icon={<Trash2 className="size-3.5" />} disabledReason={wait ?? (editing === r.name ? t('rclone.editingNow') : null)} onClick={() => setForget(r.name)}>
                        {t('rclone.delete')}
                      </Button>
                    </div>
                  </div>
                  {message?.name === r.name && <p className={`mt-1 text-xs ${message.ok ? 'text-ok' : 'text-err'}`}>{message.text}</p>}
                  {editing === r.name && (
                    <div className="mt-2">
                      <AddService
                        taken={[]}
                        edit={{ name: r.name, type: r.type }}
                        onCancel={() => {
                          setEditing(null)
                          onChanged()
                        }}
                        onDone={() => {
                          setEditing(null)
                          onChanged()
                          void test(r.name)
                        }}
                      />
                    </div>
                  )}
                </li>
              ))}
            </ul>
          )}
          {adding ? (
            <AddService
              taken={view.remotes.map((r) => r.name)}
              onCancel={() => {
                setAdding(false)
                onChanged()
              }}
              onDone={() => {
                setAdding(false)
                onChanged()
              }}
            />
          ) : (
            <Button icon={<Plus className="size-4" />} onClick={() => setAdding(true)}>
              {t('rclone.add')}
            </Button>
          )}
        </>
      )}
      <ConfirmDialog
        open={forget !== null}
        danger
        title={t('rclone.deleteTitle')}
        message={forget ? t('rclone.deleteConfirm', { name: forget }) : ''}
        confirmLabel={t('common.delete')}
        onConfirm={() => {
          if (forget) remove(forget)
          setForget(null)
        }}
        onCancel={() => setForget(null)}
      />
    </div>
  )
}
