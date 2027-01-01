import { Download, FileSearch, RotateCcw } from 'lucide-react'
import { useState } from 'react'
import { describeError } from '../../api/client'
import { createBackup, inspectBackup, restoreBackup } from '../../api/endpoints'
import { formatDateTime } from '../../lib/format'
import { t } from '../../lib/i18n'
import type { BackupPreview, BackupRestored } from '../../types/api'
import { Button } from '../ui/Button'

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
  'backups.ui.toml': t('backupSettings.backupJobsWithTheirKey'),
}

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

/** The files of a configuration backup ticked by default: not those that would not load here, nor config.toml (its paths and port belong to the installation). */
function defaultChosen(p: BackupPreview): string[] {
  return p.files.filter((f) => (f.state === 'changed' || f.state === 'new') && !f.problem && f.name !== 'config.toml').map((f) => f.name)
}

/** What a configuration backup holds, the files to tick, and its restore (a file sent here, or a configuration of a backup job). */
export function ConfigPreview({ preview, blocked, restore }: { preview: BackupPreview; blocked: string | null; restore: (files: string[], motion: boolean) => Promise<BackupRestored> }) {
  const [chosen, setChosen] = useState<string[]>(() => defaultChosen(preview))
  const [motion, setMotion] = useState(() => preview.motion.length > 0 || Boolean(preview.wall) || (preview.journeys ?? 0) > 0)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [done, setDone] = useState<BackupRestored | null>(null)
  const run = async () => {
    setBusy(true)
    setError(null)
    try {
      setDone(await restore(chosen, motion))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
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
    <>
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
        <Button variant="primary" icon={<RotateCcw className="size-4" />} disabledReason={restoreReason} onClick={() => void run()}>
          {t('backupSettings.restoreTheSelection')}
        </Button>
      </div>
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
    </>
  )
}

function RestoreBackup({ blocked }: { blocked: string | null }) {
  const [file, setFile] = useState<File | null>(null)
  const [pass, setPass] = useState('')
  const [data, setData] = useState<string | null>(null)
  const [preview, setPreview] = useState<BackupPreview | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const reset = () => {
    setPreview(null)
    setData(null)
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
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const analyseReason = blocked ?? (!file ? t('backupSettings.chooseARnvrbakFile') : !pass ? t('backupSettings.passphraseOfTheBackupMissing') : busy ? t('backupSettings.reading') : null)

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
      {preview && data && <ConfigPreview key={data.length + preview.created_ms} preview={preview} blocked={blocked} restore={(files, motion) => restoreBackup(data, pass, files, motion)} />}
      {error && <p className="text-sm text-err">{error}</p>}
    </div>
  )
}

/** Sauvegarde → Restaurer → « Fichier de configuration »: the configuration alone, in a file downloaded here and sent back later. */
export function ConfigFile({ blocked }: { blocked: string | null }) {
  return (
    <div className="space-y-6">
      <CreateBackup blocked={blocked} />
      <RestoreBackup blocked={blocked} />
    </div>
  )
}
