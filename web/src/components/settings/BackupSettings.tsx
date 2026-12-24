import { Download, FileSearch, Play, RotateCcw, Save } from 'lucide-react'
import { useEffect, useState } from 'react'
import { describeError } from '../../api/client'
import { createBackup, getAutoBackup, getDestinations, inspectBackup, restoreBackup, runAutoBackup, setAutoBackup } from '../../api/endpoints'
import { useAuth, useReadOnly } from '../../auth/AuthGate'
import { useIsDemo } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { formatBytes, formatDateTime } from '../../lib/format'
import { t } from '../../lib/i18n'
import type { AutoBackupView, BackupPreview, BackupRestored, Destination } from '../../types/api'
import { Button } from '../ui/Button'
import { SaveBar } from '../ui/Unsaved'

const inputCls = 'mt-1 h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none focus:border-accent disabled:opacity-60'
/** Same rule as the server (`backup::MIN_PASSPHRASE`). */
const MIN_PASSPHRASE = 8

const FILE_LABELS: Record<string, string> = {
  'config.toml': t('backupSettings.configurationFileConfigToml'),
  'cameras.ui.toml': t('backupSettings.camerasAddedInTheInterface'),
  'storage.ui.toml': t('backupSettings.storageDestinationsRetention'),
  'settings.ui.toml': t('backupSettings.generalAndNetworkSettings'),
  'mqtt.ui.toml': 'MQTT / Home Assistant',
  'ai.ui.toml': t('backupSettings.artificialIntelligence'),
  'webhooks.ui.toml': t('backupSettings.webhooks'),
  'updates.ui.toml': t('backupSettings.updates'),
  'mcp.ui.toml': t('backupSettings.mcp'),
  'backup.ui.toml': t('backupSettings.automaticBackupWithItsPassphrase'),
}

/** Same limits as the server (`AUTO_BACKUP_MAX_DAYS`, `AUTO_BACKUP_MAX_KEEP`). */
const EVERY: { days: number; label: string }[] = [
  { days: 1, label: t('backupSettings.everyDay') },
  { days: 3, label: t('backupSettings.every3Days') },
  { days: 7, label: t('backupSettings.everyWeekAdvised') },
  { days: 14, label: t('backupSettings.every2Weeks') },
  { days: 30, label: t('backupSettings.every30Days') },
]
const MAX_KEEP = 52

const STATE_LABELS: Record<BackupPreview['files'][number]['state'], { text: string; tone: string }> = {
  same: { text: t('backupSettings.same'), tone: 'text-muted' },
  changed: { text: t('backupSettings.different'), tone: 'text-warn' },
  new: { text: t('backupSettings.missingHere'), tone: 'text-accent' },
  not_in_backup: { text: t('backupSettings.notInTheBackupKept'), tone: 'text-muted' },
}

function stamp(): string {
  const d = new Date()
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}`
}

/** The file, base64 (without the `data:` prefix). */
function readBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result).replace(/^data:[^,]*,/, ''))
    reader.onerror = () => reject(new Error(t('backupSettings.unreadableFile')))
    reader.readAsDataURL(file)
  })
}

function CreateBackup({ blocked }: { blocked: string | null }) {
  const [pass, setPass] = useState('')
  const [again, setAgain] = useState('')
  const [busy, setBusy] = useState(false)
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null)
  const reason =
    blocked ??
    (pass.length < MIN_PASSPHRASE
      ? t('backupSettings.passphraseMINPASSPHRASECharactersAt', { MIN_PASSPHRASE })
      : pass !== again
        ? t('backupSettings.theTwoPassphrasesDiffer')
        : busy
          ? t('backupSettings.backingUp')
          : null)
  const run = async () => {
    setBusy(true)
    setResult(null)
    try {
      const blob = await createBackup(pass)
      const url = URL.createObjectURL(blob)
      const a = document.createElement('a')
      a.href = url
      a.download = `rustnvr-config-${stamp()}.rnvrbak`
      a.click()
      URL.revokeObjectURL(url)
      setResult({ ok: true, text: t('backupSettings.backupDownloadedKeepThePassphrase') })
      setPass('')
      setAgain('')
    } catch (e) {
      setResult({ ok: false, text: describeError(e) })
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="space-y-3">
      <h3 className="text-sm font-medium">{t('backupSettings.createABackup')}</h3>
      <p className="text-xs text-muted">
        {t(
          'backupSettings.anEncryptedFileWithThe',
        )}
      </p>
      <div className="grid gap-3 sm:grid-cols-2">
        <label className="text-sm">
          {t('backupSettings.passphrase')}
          <input type="password" autoComplete="new-password" className={inputCls} value={pass} disabled={blocked !== null} onChange={(e) => setPass(e.target.value)} />
        </label>
        <label className="text-sm">
          {t('backupSettings.theSameAgain')}
          <input type="password" autoComplete="new-password" className={inputCls} value={again} disabled={blocked !== null} onChange={(e) => setAgain(e.target.value)} />
        </label>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="primary" icon={<Download className="size-4" />} disabledReason={reason} onClick={() => void run()}>
          {t('backupSettings.downloadTheBackup')}
        </Button>
        {result && <span className={`text-xs ${result.ok ? 'text-ok' : 'text-err'}`}>{result.text}</span>}
      </div>
    </div>
  )
}

function RestoreBackup({ blocked }: { blocked: string | null }) {
  const [file, setFile] = useState<File | null>(null)
  const [pass, setPass] = useState('')
  const [data, setData] = useState<string | null>(null)
  const [preview, setPreview] = useState<BackupPreview | null>(null)
  const [chosen, setChosen] = useState<string[]>([])
  const [motion, setMotion] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [done, setDone] = useState<BackupRestored | null>(null)

  const reset = () => {
    setPreview(null)
    setData(null)
    setDone(null)
    setError(null)
  }
  const analyse = async () => {
    if (!file) return
    setBusy(true)
    reset()
    try {
      const encoded = await readBase64(file)
      const p = await inspectBackup(encoded, pass)
      setData(encoded)
      setPreview(p)
      // Not ticked by default: a file that would not load here, and
      // config.toml (its paths and port belong to the installation).
      setChosen(p.files.filter((f) => (f.state === 'changed' || f.state === 'new') && !f.problem && f.name !== 'config.toml').map((f) => f.name))
      setMotion(p.motion.length > 0 || Boolean(p.wall) || (p.journeys ?? 0) > 0)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const restore = async () => {
    if (!data) return
    setBusy(true)
    setError(null)
    try {
      setDone(await restoreBackup(data, pass, chosen, motion))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const analyseReason = blocked ?? (!file ? t('backupSettings.chooseARnvrbakFile') : !pass ? t('backupSettings.passphraseOfTheBackupMissing') : busy ? t('backupSettings.reading') : null)
  const restoreReason =
    blocked ??
    (chosen.length === 0 && !motion
        ? t('backupSettings.nothingTicked')
        : busy
          ? t('backupSettings.restoring')
          : done
            ? t('backupSettings.alreadyRestoredRestartRustNVR')
            : null)

  return (
    <div className="space-y-3">
      <h3 className="text-sm font-medium">{t('backupSettings.restoreABackup')}</h3>
      <div className="grid gap-3 sm:grid-cols-2">
        <label className="text-sm">
          {t('backupSettings.file')}
          <input
            type="file"
            accept=".rnvrbak"
            className="mt-1 block w-full text-sm text-muted file:mr-3 file:rounded-md file:border file:border-line file:bg-bg-2 file:px-3 file:py-1.5 file:text-fg"
            disabled={blocked !== null}
            onChange={(e) => {
              setFile(e.target.files?.[0] ?? null)
              reset()
            }}
          />
        </label>
        <label className="text-sm">
          {t('backupSettings.passphraseOfTheBackup')}
          <input
            type="password"
            autoComplete="off"
            className={inputCls}
            value={pass}
            disabled={blocked !== null}
            onChange={(e) => {
              setPass(e.target.value)
              reset()
            }}
          />
        </label>
      </div>
      <Button icon={<FileSearch className="size-4" />} disabledReason={analyseReason} onClick={() => void analyse()}>
        {t('backupSettings.analyse')}
      </Button>

      {preview && (
        <div className="space-y-3 rounded-md border border-line p-4">
          <p className="text-xs text-muted">
            {t('backupSettings.backupOfCreatedMsRustNVR', { created_ms: formatDateTime(preview.created_ms), rustnvr: preview.rustnvr })}
          </p>
          <ul className="space-y-1.5 text-sm">
            {preview.files.map((f) => {
              const restorable = f.state === 'changed' || f.state === 'new'
              const state = STATE_LABELS[f.state]
              return (
                <li key={f.name}>
                  <label className={`flex items-center gap-2 ${restorable ? '' : 'opacity-70'}`}>
                    <input
                      type="checkbox"
                      className="size-4 accent-accent"
                      checked={chosen.includes(f.name)}
                      disabled={!restorable || done !== null}
                      onChange={() => setChosen((c) => (c.includes(f.name) ? c.filter((x) => x !== f.name) : [...c, f.name]))}
                    />
                    <span>{FILE_LABELS[f.name] ?? f.name}</span>
                    <span className={`text-xs ${state.tone}`}>· {state.text}</span>
                  </label>
                  {restorable && f.name === 'config.toml' && (
                    <p className="ml-6 text-xs text-warn">
                      {t('backupSettings.specificToEachInstallationFolders')}
                    </p>
                  )}
                  {f.problem && <p className="ml-6 whitespace-pre-line text-xs text-err">{f.problem}</p>}
                </li>
              )
            })}
            {(preview.motion.length > 0 || preview.wall || (preview.journeys ?? 0) > 0) && (
              <li>
                <label className="flex items-center gap-2">
                  <input type="checkbox" className="size-4 accent-accent" checked={motion} disabled={done !== null} onChange={(e) => setMotion(e.target.checked)} />
                  <span>
                    {[
                      preview.motion.length > 0 && t('backupSettings.detectionOfMotionCameraS', { motion: preview.motion.length }),
                      (preview.journeys ?? 0) > 0 && t('backupSettings.journeysJourneyArrowS', { journeys: preview.journeys }),
                      preview.wall && t('backupSettings.wallSettings'),
                    ]
                      .filter(Boolean)
                      .join(' · ')}
                  </span>
                </label>
              </li>
            )}
          </ul>
          {preview.cameras.length > 0 && (
            <p className="text-xs text-muted">
              {t('backupSettings.camerasAfterAFullRestore')}
              {preview.cameras.map((c) => c.name).join(', ')}
            </p>
          )}
          {preview.problems.length > 0 && !preview.files.some((f) => f.problem) && (
            <ul className="space-y-1 text-xs text-err">
              <li>{t('backupSettings.restoringEveryFileTogether')}</li>
              {preview.problems.map((p) => (
                <li key={p}>{p}</li>
              ))}
            </ul>
          )}
          <Button variant="primary" icon={<RotateCcw className="size-4" />} disabledReason={restoreReason} onClick={() => void restore()}>
            {t('backupSettings.restoreTheSelection')}
          </Button>
        </div>
      )}
      {done && (
        <p className="text-sm text-ok">
          {t('backupSettings.restoredFilesFileSMotion', {
            files: done.files.length,
            motion: done.motion ? t('backupSettings.detectionOfCountCameraS', { count: done.motion }) : '',
            journeys: done.journeys ? t('backupSettings.countJourneyArrowS', { count: done.journeys }) : '',
            wall: done.wall ? t('backupSettings.wallSettings2') : '',
          })}
          <code className="font-mono">docker restart rustnvr</code>
          {t('backupSettings.or')}
          <code className="font-mono">systemctl restart rustnvr</code>).
        </p>
      )}
      {error && <p className="text-sm text-err">{error}</p>}
    </div>
  )
}

function AutoBackup({ blocked }: { blocked: string | null }) {
  // Nothing is asked of the server when blocked (demo, viewers).
  const loaded = useAsync(
    async () => (blocked ? null : { view: await getAutoBackup(), destinations: await getDestinations() }),
    [blocked],
  )
  const [view, setView] = useState<AutoBackupView | null>(null)
  const [enabled, setEnabled] = useState(false)
  const [destination, setDestination] = useState('')
  const [every, setEvery] = useState(7)
  const [keep, setKeep] = useState(4)
  const [pass, setPass] = useState('')
  const [again, setAgain] = useState('')
  const [busy, setBusy] = useState<'save' | 'run' | null>(null)
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null)

  const show = (v: AutoBackupView) => {
    setView(v)
    setEnabled(v.enabled)
    setDestination(v.destination)
    setEvery(v.every_days)
    setKeep(v.keep)
    setPass('')
    setAgain('')
  }
  useEffect(() => {
    if (loaded.data) show(loaded.data.view)
  }, [loaded.data])

  // The folder of a remote destination is only an outbox.
  const destinations: Destination[] = (loaded.data?.destinations ?? []).filter((d) => d.kind === 'local' || d.kind === 'nas')
  const everyOptions = EVERY.some((e) => e.days === every) ? EVERY : [...EVERY, { days: every, label: t('backupSettings.everyEveryDays', { every }) }]
  const dirty = view !== null && (enabled !== view.enabled || destination !== view.destination || every !== view.every_days || keep !== view.keep || pass !== '')
  const needsPass = enabled && !view?.has_passphrase
  const saveReason =
    blocked ??
    (!view
      ? t('common.loading')
      : !dirty
        ? t('backupSettings.nothingChanged')
        : enabled && !destination
          ? t('backupSettings.chooseWhereToWriteThe')
          : (needsPass || pass !== '') && pass.length < MIN_PASSPHRASE
            ? t('backupSettings.passphraseMINPASSPHRASECharactersAt', { MIN_PASSPHRASE })
            : pass !== again
              ? t('backupSettings.theTwoPassphrasesDiffer')
              : !Number.isInteger(keep) || keep < 1 || keep > MAX_KEEP
                ? t('backupSettings.backupsKept1ToMAX', { MAX_KEEP })
                : busy
                  ? t('backupSettings.pleaseWait')
                  : null)
  const runReason =
    blocked ??
    (!view
      ? t('common.loading')
      : dirty
        ? t('backupSettings.saveTheSettingsFirst')
        : !view.destination
          ? t('backupSettings.chooseAndSaveWhereTo')
          : !view.has_passphrase
            ? t('backupSettings.saveAPassphraseFirst')
            : busy
              ? t('backupSettings.pleaseWait')
              : null)

  const save = async () => {
    setBusy('save')
    setMessage(null)
    try {
      show(await setAutoBackup({ enabled, destination, every_days: every, keep, ...(pass ? { passphrase: pass } : {}) }))
      setMessage({ ok: true, text: t('backupSettings.saved') })
    } catch (e) {
      setMessage({ ok: false, text: describeError(e) })
    } finally {
      setBusy(null)
    }
  }
  const run = async () => {
    setBusy('run')
    setMessage(null)
    try {
      const r = await runAutoBackup()
      setMessage({ ok: true, text: t('backupSettings.backupWrittenFile', { file: r.file ?? '' }) })
    } catch (e) {
      setMessage({ ok: false, text: describeError(e) })
    }
    try {
      show(await getAutoBackup())
    } catch {
      // The message above says enough.
    }
    setBusy(null)
  }

  return (
    <div className="space-y-3">
      <h3 className="text-sm font-medium">{t('backupSettings.automaticBackup')}</h3>
      <p className="text-xs text-muted">
        {t(
          'backupSettings.rustNVRMakesThisEncryptedBackup',
        )}
      </p>
      {loaded.error !== null && <p className="text-sm text-err">{describeError(loaded.error)}</p>}
      <label className="flex items-center gap-2 text-sm">
        <input type="checkbox" className="size-4 accent-accent" checked={enabled} disabled={blocked !== null || !view} onChange={(e) => setEnabled(e.target.checked)} />
        {t('backupSettings.makeAnAutomaticBackup')}
      </label>
      <div className="grid gap-3 sm:grid-cols-3">
        <label className="text-sm">
          {t('backupSettings.where')}
          <select className={inputCls} value={destination} disabled={blocked !== null || !view} onChange={(e) => setDestination(e.target.value)}>
            <option value="">{t('backupSettings.choose')}</option>
            {destinations.map((d) => (
              <option key={d.id} value={d.id}>
                {d.name}
                {d.available ? '' : t('backupSettings.unavailable')}
              </option>
            ))}
          </select>
        </label>
        <label className="text-sm">
          {t('backupSettings.howOften')}
          <select className={inputCls} value={every} disabled={blocked !== null || !view} onChange={(e) => setEvery(Number(e.target.value))}>
            {everyOptions.map((o) => (
              <option key={o.days} value={o.days}>
                {o.label}
              </option>
            ))}
          </select>
        </label>
        <label className="text-sm">
          {t('backupSettings.backupsKept')}
          <input type="number" min={1} max={MAX_KEEP} className={inputCls} value={keep} disabled={blocked !== null || !view} onChange={(e) => setKeep(Number(e.target.value))} />
        </label>
      </div>
      <div className="grid gap-3 sm:grid-cols-2">
        <label className="text-sm">
          {view?.has_passphrase ? t('backupSettings.newPassphraseEmptyUnchanged') : t('backupSettings.passphrase')}
          <input type="password" autoComplete="new-password" className={inputCls} value={pass} disabled={blocked !== null || !view} onChange={(e) => setPass(e.target.value)} />
        </label>
        <label className="text-sm">
          {t('backupSettings.theSameAgain')}
          <input type="password" autoComplete="new-password" className={inputCls} value={again} disabled={blocked !== null || !view} onChange={(e) => setAgain(e.target.value)} />
        </label>
      </div>
      <SaveBar dirty={dirty}>
        <Button variant="primary" icon={<Save className="size-4" />} disabledReason={saveReason} onClick={() => void save()}>
          {t('common.save')}
        </Button>
        <Button icon={<Play className="size-4" />} disabledReason={runReason} onClick={() => void run()}>
          {busy === 'run' ? t('backupSettings.backingUp2') : t('backupSettings.backUpNow')}
        </Button>
        {message && <span className={`text-xs ${message.ok ? 'text-ok' : 'text-err'}`}>{message.text}</span>}
      </SaveBar>
      {view && view.destination && (
        <div className="space-y-1 text-xs text-muted">
          {view.folder && (
            <p>
              {t('backupSettings.folder')}
              <code className="font-mono">{view.folder}</code>
            </p>
          )}
          {view.folder_problem && <p className="text-err">{view.folder_problem}</p>}
          {view.last?.error && (
            <p className="text-err">
              {t('backupSettings.failedOnAtMs', { at_ms: formatDateTime(view.last.at_ms) })}
              {view.last.error}
            </p>
          )}
          {view.next_ms !== null && <p>{t('backupSettings.nextAroundNextMs', { next_ms: formatDateTime(view.next_ms) })}</p>}
          {view.backups.length > 0 ? (
            <ul className="space-y-0.5">
              {view.backups.map((b) => (
                <li key={b.name}>
                  <span className="font-mono">{b.name}</span> · {formatBytes(b.bytes)} · {formatDateTime(b.created_ms)}
                </li>
              ))}
            </ul>
          ) : (
            <p>{t('backupSettings.noBackupInThisFolder')}</p>
          )}
        </div>
      )}
    </div>
  )
}

/** Paramètres → Sauvegarde. */
export function BackupSettings() {
  const demo = useIsDemo()
  const { user } = useAuth()
  const readOnly = useReadOnly()
  const blocked = demo
    ? t('common.notAvailableInDemoMode2')
    : readOnly || (user && user.role !== 'admin')
      ? t('common.administratorsOnly')
      : null
  return (
    <div className="space-y-8 px-5 py-4">
      <CreateBackup blocked={blocked} />
      <AutoBackup blocked={blocked} />
      <RestoreBackup blocked={blocked} />
    </div>
  )
}
