import { Save } from 'lucide-react'
import { useEffect, useState } from 'react'
import { describeError } from '../../api/client'
import { setBackupSettings } from '../../api/endpoints'
import { t } from '../../lib/i18n'
import type { BackupsView } from '../../types/api'
import { Field, INPUT } from '../ui/Field'
import { Button } from '../ui/Button'

/** Same rule as the server (`backup::MIN_PASSPHRASE`). */
const MIN_PASSPHRASE = 8

/** The name of this installation and the passphrase of the backups (first step, then Sauvegarde → Secours). */
export function PassphraseForm({ view, onSaved }: { view: BackupsView; onSaved: (v: BackupsView) => void }) {
  const [origin, setOrigin] = useState(view.origin)
  const [pass, setPass] = useState('')
  const [again, setAgain] = useState('')
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null)
  useEffect(() => setOrigin(view.origin), [view.origin])
  const dirty = origin !== view.origin || pass !== ''
  const reason = !dirty
    ? t('backupSettings.nothingChanged')
    : !/^[a-z0-9_-]+$/.test(origin)
      ? t('backupJobs.originRule')
      : (!view.has_passphrase || pass !== '') && pass.length < MIN_PASSPHRASE
        ? t('backupSettings.passphraseMINPASSPHRASECharactersAt', { MIN_PASSPHRASE })
        : pass !== again
          ? t('backupSettings.theTwoPassphrasesDiffer')
          : busy
            ? t('backupSettings.pleaseWait')
            : null
  const save = async () => {
    setBusy(true)
    setMessage(null)
    try {
      onSaved(await setBackupSettings(origin, pass || undefined))
      setPass('')
      setAgain('')
      setMessage({ ok: true, text: t('backupSettings.saved') })
    } catch (e) {
      setMessage({ ok: false, text: describeError(e) })
    } finally {
      setBusy(false)
    }
  }
  return (
    <form
      className="space-y-3"
      onSubmit={(e) => {
        e.preventDefault()
        if (!reason) void save()
      }}
    >
      <div className="grid gap-3 sm:grid-cols-3">
        <Field label={t('backupJobs.origin')} help={t('backupPage.originHelp')}>
          <input className={INPUT} value={origin} onChange={(e) => setOrigin(e.target.value.toLowerCase())} />
        </Field>
        <Field label={view.has_passphrase ? t('backupSettings.newPassphraseEmptyUnchanged') : t('backupSettings.passphrase')}>
          <input type="password" autoComplete="new-password" className={INPUT} value={pass} onChange={(e) => setPass(e.target.value)} />
        </Field>
        <Field label={t('backupSettings.theSameAgain')}>
          <input type="password" autoComplete="new-password" className={INPUT} value={again} onChange={(e) => setAgain(e.target.value)} />
        </Field>
      </div>
      <p className="text-xs text-muted">{t('backupJobs.passphraseHelp')}</p>
      <div className="flex flex-wrap items-center gap-2">
        <Button type="submit" variant="primary" icon={<Save className="size-4" />} disabledReason={reason}>
          {t('common.save')}
        </Button>
        {message && <span className={`text-xs ${message.ok ? 'text-ok' : 'text-err'}`}>{message.text}</span>}
      </div>
    </form>
  )
}
