import { Copy, Inbox, KeyRound, Pencil, Plus, Save, Trash2, X } from 'lucide-react'
import { useEffect, useState } from 'react'
import { describeError } from '../../api/client'
import { createVaultOrigin, deleteVaultOrigin, getVault, newVaultCode, setVault, updateVaultOrigin } from '../../api/endpoints'
import { useCapability } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { formatBytes, formatDateTime } from '../../lib/format'
import { t } from '../../lib/i18n'
import type { VaultCode, VaultOrigin, VaultOriginInput, VaultView } from '../../types/api'
import { Button } from '../ui/Button'

const inputCls = 'mt-1 h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none focus:border-accent disabled:opacity-60'
const checkCls = 'size-4 accent-accent'
/** Same rules as the server (`valid_origin_id`, `ORIGIN_NAME_MAX`). */
const ORIGIN_ID = /^[a-z0-9][a-z0-9-]{0,59}$/
const NAME_MAX = 60

/** An identifier made from the name, as the server wants it (`[a-z0-9-]`, no `_`). */
function idFrom(name: string, taken: string[]): string {
  const base =
    name
      .normalize('NFD')
      .replace(/[\u0300-\u036f]/g, '')
      .toLowerCase()
      .replace(/[^a-z0-9-]+/g, '-')
      .replace(/^-+|-+$/g, '')
      .slice(0, 40) || 'origine'
  let id = base
  for (let n = 2; taken.includes(id) || id === 'origins'; n++) id = `${base}-${n}`
  return id
}

const optional = (s: string) => (s.trim() === '' ? null : Number(s))

interface Draft {
  id: string
  name: string
  quota: string
  minKeep: string
  maxKeep: string
  show: boolean
}

function toDraft(o: VaultOrigin | null): Draft {
  return {
    id: o?.id ?? '',
    name: o?.name ?? '',
    quota: o?.quota_gb ? String(o.quota_gb) : '',
    minKeep: o?.min_keep_days ? String(o.min_keep_days) : '',
    maxKeep: o?.max_keep_days ? String(o.max_keep_days) : '',
    show: o?.show ?? true,
  }
}

function problem(d: Draft, isNew: boolean): string | null {
  const name = d.name.trim().length
  if (name === 0 || name > NAME_MAX) return t('vault.nameLength', { max: NAME_MAX })
  if (isNew && d.id && !ORIGIN_ID.test(d.id)) return t('vault.idRule')
  for (const v of [d.quota, d.minKeep, d.maxKeep]) if (v.trim() && !(Number(v) >= 1)) return t('vault.positive')
  if (d.minKeep && d.maxKeep && Number(d.minKeep) > Number(d.maxKeep)) return t('vault.minAboveMax')
  return null
}

/** The code of an origin, shown once, with a button to copy it. */
function CodeBox({ code, onClose }: { code: VaultCode; onClose: () => void }) {
  const [copied, setCopied] = useState(false)
  return (
    <div className="space-y-2 rounded-md border border-warn/50 bg-warn/10 p-3 text-sm">
      <p className="font-medium">{t('vault.codeTitle', { origin: code.origin })}</p>
      <p className="text-xs text-muted">{t('vault.codeHelp')}</p>
      <code className="block break-all rounded bg-bg-2 p-2 text-xs">{code.code}</code>
      <div className="flex flex-wrap gap-2">
        <Button
          size="sm"
          icon={<Copy className="size-3.5" />}
          disabledReason={navigator.clipboard ? null : t('cameraForm.clipboardUnavailableInsecureContextSelect')}
          onClick={() => void navigator.clipboard?.writeText(code.code).then(() => setCopied(true))}
        >
          {copied ? t('vault.copied') : t('vault.copy')}
        </Button>
        <Button size="sm" icon={<X className="size-3.5" />} onClick={onClose}>
          {t('vault.codeDone')}
        </Button>
      </div>
    </div>
  )
}

function OriginEditor({
  initial,
  view,
  onCancel,
  onSaved,
}: {
  initial: VaultOrigin | null
  view: VaultView
  onCancel: () => void
  onSaved: (v: VaultView, code: VaultCode | null) => void
}) {
  const [d, setD] = useState<Draft>(() => toDraft(initial))
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const set = <K extends keyof Draft>(k: K, v: Draft[K]) => setD((p) => ({ ...p, [k]: v }))
  const save = async () => {
    setBusy(true)
    setError(null)
    const input: VaultOriginInput = {
      name: d.name.trim(),
      quota_gb: optional(d.quota),
      min_keep_days: optional(d.minKeep),
      max_keep_days: optional(d.maxKeep),
      show: d.show,
    }
    try {
      if (initial) onSaved(await updateVaultOrigin(initial.id, input), null)
      else {
        const id = d.id || idFrom(d.name, view.origins.map((o) => o.id))
        const r = await createVaultOrigin({ ...input, id })
        onSaved(r, { origin: r.origin, code: r.code })
      }
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const reason = problem(d, !initial) ?? (busy ? t('backupSettings.pleaseWait') : null)
  return (
    <div className="space-y-3 rounded-lg border border-line bg-card p-4">
      <h4 className="text-sm font-medium">{initial ? t('vault.editTitle', { name: initial.name }) : t('vault.newTitle')}</h4>
      <div className="grid gap-3 sm:grid-cols-2">
        <label className="text-sm">
          {t('vault.name')}
          <input className={inputCls} value={d.name} maxLength={NAME_MAX} placeholder={t('vault.namePlaceholder')} onChange={(e) => set('name', e.target.value)} />
        </label>
        <label className="text-sm">
          {t('vault.id')}
          <input
            className={inputCls}
            value={initial ? initial.id : d.id}
            disabled={!!initial}
            placeholder={idFrom(d.name, view.origins.map((o) => o.id))}
            onChange={(e) => set('id', e.target.value.toLowerCase())}
          />
          <span className="mt-1 block text-xs text-muted">{t('vault.idHelp')}</span>
        </label>
        <label className="text-sm">
          {t('vault.quota')}
          <input type="number" min={1} className={inputCls} value={d.quota} placeholder={t('backupJobs.noLimit')} onChange={(e) => set('quota', e.target.value)} />
        </label>
        <label className="text-sm">
          {t('vault.minKeep')}
          <input type="number" min={1} className={inputCls} value={d.minKeep} placeholder={t('vault.followSender')} onChange={(e) => set('minKeep', e.target.value)} />
          <span className="mt-1 block text-xs text-muted">{t('vault.minKeepHelp')}</span>
        </label>
        <label className="text-sm">
          {t('vault.maxKeep')}
          <input type="number" min={1} className={inputCls} value={d.maxKeep} placeholder={t('backupJobs.noLimit')} onChange={(e) => set('maxKeep', e.target.value)} />
          <span className="mt-1 block text-xs text-muted">{t('vault.maxKeepHelp')}</span>
        </label>
        <label className="flex items-center gap-2 self-start pt-6 text-sm">
          <input type="checkbox" className={checkCls} checked={d.show} onChange={(e) => set('show', e.target.checked)} />
          {t('vault.show')}
        </label>
      </div>
      <p className="text-xs text-muted">{t('vault.showHelp')}</p>
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="primary" icon={<Save className="size-4" />} disabledReason={reason} onClick={() => void save()}>
          {t('common.save')}
        </Button>
        <Button icon={<X className="size-4" />} onClick={onCancel}>
          {t('common.cancel')}
        </Button>
        {error && <span className="text-sm text-err">{error}</span>}
      </div>
    </div>
  )
}

function OriginCard({ origin, onView, onCode, onEdit }: { origin: VaultOrigin; onView: (v: VaultView) => void; onCode: (c: VaultCode) => void; onEdit: () => void }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const act = async (f: () => Promise<void>) => {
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
  const remove = () => {
    if (!window.confirm(t('vault.deleteConfirm', { name: origin.name }))) return
    const files = window.confirm(t('vault.deleteFilesConfirm', { name: origin.name }))
    void act(async () => onView(await deleteVaultOrigin(origin.id, files)))
  }
  const code = () => {
    if (window.confirm(t('vault.newCodeConfirm', { name: origin.name }))) void act(async () => onCode(await newVaultCode(origin.id)))
  }
  const wait = busy ? t('backupSettings.pleaseWait') : null
  return (
    <li className="space-y-1 rounded-lg border border-line p-3">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div>
          <p className="text-sm font-medium">
            {origin.name} <span className="text-xs text-muted">({origin.id})</span>
          </p>
          <p className="text-xs text-muted">
            {t('vault.used', { size: formatBytes(origin.bytes) })}
            {origin.quota_gb ? ` · ${t('vault.quotaOf', { n: origin.quota_gb })}` : ''}
            {' · '}
            {origin.last_received_ms ? t('vault.lastReceived', { at: formatDateTime(origin.last_received_ms) }) : t('vault.nothingYet')}
            {' · '}
            {origin.show ? t('vault.shownCameras', { n: origin.cameras.length }) : t('vault.notShown')}
          </p>
        </div>
        <div className="flex flex-wrap gap-1.5">
          <Button size="sm" icon={<KeyRound className="size-3.5" />} disabledReason={wait} onClick={code}>
            {t('vault.newCode')}
          </Button>
          <Button size="sm" icon={<Pencil className="size-3.5" />} disabledReason={wait} onClick={onEdit}>
            {t('common.edit')}
          </Button>
          <Button size="sm" variant="danger" icon={<Trash2 className="size-3.5" />} disabledReason={wait} onClick={remove}>
            {t('common.delete')}
          </Button>
        </div>
      </div>
      {error && <p className="text-xs text-err">{error}</p>}
    </li>
  )
}

/** Paramètres → Sauvegarde: « Recevoir des sauvegardes » of other RustNVR. */
export function VaultSettings() {
  const available = useCapability('vault') === true
  const loaded = useAsync(async () => (available ? await getVault() : null), [available])
  const [view, setView] = useState<VaultView | null>(null)
  const [dir, setDir] = useState('')
  const [editing, setEditing] = useState<VaultOrigin | 'new' | null>(null)
  const [code, setCode] = useState<VaultCode | null>(null)
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null)
  useEffect(() => {
    if (loaded.data) setView(loaded.data)
  }, [loaded.data])
  useEffect(() => {
    if (view) setDir(view.dir === view.default_dir ? '' : view.dir)
  }, [view])

  if (!available) return null
  if (loaded.error) return <p className="text-sm text-err">{describeError(loaded.error)}</p>
  if (!view) return <p className="text-sm text-muted">{t('common.loading')}</p>

  const save = async (enabled: boolean) => {
    setBusy(true)
    setMessage(null)
    try {
      setView(await setVault(enabled, dir.trim() || null))
      setMessage({ ok: true, text: t('backupSettings.saved') })
    } catch (e) {
      setMessage({ ok: false, text: describeError(e) })
    } finally {
      setBusy(false)
    }
  }
  const dirReason = dir.trim() && !dir.trim().startsWith('/') ? t('vault.dirAbsolute') : busy ? t('backupSettings.pleaseWait') : null

  return (
    <div className="space-y-4">
      <div className="space-y-1">
        <h3 className="flex items-center gap-2 text-sm font-medium">
          <Inbox className="size-4" aria-hidden />
          {t('vault.title')}
        </h3>
        <p className="text-xs text-muted">{t('vault.intro')}</p>
      </div>
      <label className="flex items-center gap-2 text-sm">
        <input type="checkbox" className={checkCls} checked={view.enabled} disabled={busy} onChange={(e) => void save(e.target.checked)} />
        {t('vault.enabled')}
      </label>
      <div className="flex flex-wrap items-end gap-2">
        <label className="min-w-[min(16rem,100%)] flex-1 text-sm">
          {t('vault.dir')}
          <input className={inputCls} value={dir} placeholder={view.default_dir} onChange={(e) => setDir(e.target.value)} />
        </label>
        <Button icon={<Save className="size-4" />} disabledReason={dirReason} onClick={() => void save(view.enabled)}>
          {t('common.save')}
        </Button>
      </div>
      {message && <p className={`text-xs ${message.ok ? 'text-ok' : 'text-err'}`}>{message.text}</p>}
      {code && <CodeBox code={code} onClose={() => setCode(null)} />}
      <div className="flex flex-wrap gap-2">
        <Button variant="primary" icon={<Plus className="size-4" />} disabledReason={editing ? t('backupJobs.editing') : null} onClick={() => setEditing('new')}>
          {t('vault.add')}
        </Button>
      </div>
      {editing && (
        <OriginEditor
          initial={editing === 'new' ? null : editing}
          view={view}
          onCancel={() => setEditing(null)}
          onSaved={(v, c) => {
            setView(v)
            setEditing(null)
            if (c) setCode(c)
          }}
        />
      )}
      {view.origins.length === 0 ? (
        <p className="text-sm text-muted">{t('vault.none')}</p>
      ) : (
        <ul className="space-y-2">
          {view.origins.map((o) => (
            <OriginCard key={o.id} origin={o} onView={setView} onCode={setCode} onEdit={() => setEditing(o)} />
          ))}
        </ul>
      )}
    </div>
  )
}
