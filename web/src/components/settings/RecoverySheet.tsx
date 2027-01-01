import { KeyRound, Printer, X } from 'lucide-react'
import { useState } from 'react'
import { describeError } from '../../api/client'
import { getRecoverySheet } from '../../api/endpoints'
import { t } from '../../lib/i18n'
import type { BackupRecovery } from '../../types/api'
import { Button } from '../ui/Button'

const inputCls = 'mt-1 h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none focus:border-accent disabled:opacity-60'

function escapeHtml(text: string): string {
  return text.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c] ?? c)
}

/** Prints the sheet alone, in a window of its own (black on white). */
function printSheet(sheet: BackupRecovery) {
  const w = window.open('', '_blank')
  if (!w) return
  const targets = sheet.targets.map((x) => `<li>${escapeHtml(x)}</li>`).join('')
  w.document.write(`<!doctype html><html><head><meta charset="utf-8"><title>${escapeHtml(t('recoverySheet.title'))}</title>
<style>body{font:14px/1.5 system-ui,sans-serif;color:#000;background:#fff;margin:2cm}code{font:18px/1.8 ui-monospace,monospace;letter-spacing:.05em;word-break:break-all}h1{font-size:20px}.warn{border:2px solid #000;padding:8px}</style></head><body>
<h1>${escapeHtml(t('recoverySheet.title'))}</h1>
<p>${escapeHtml(t('recoverySheet.installation', { origin: sheet.origin }))}</p>
<p>${escapeHtml(t('recoverySheet.code'))}</p><p><code>${escapeHtml(sheet.recovery_code)}</code></p>
<p>${escapeHtml(t('recoverySheet.where'))}</p><ul>${targets}</ul>
<p class="warn">${escapeHtml(t('recoverySheet.warning'))}</p>
<p>${escapeHtml(t('recoverySheet.printedOn', { date: new Date().toLocaleString() }))}</p>
</body></html>`)
  w.document.close()
  w.focus()
  w.print()
}

/** The recovery sheet: the code of the key of the backups, asked with the passphrase. */
export function RecoverySheet({ onClose }: { onClose: () => void }) {
  const [pass, setPass] = useState('')
  const [sheet, setSheet] = useState<BackupRecovery | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const open = async () => {
    setBusy(true)
    setError(null)
    try {
      setSheet(await getRecoverySheet(pass))
      setPass('')
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-3 rounded-lg border border-accent/40 bg-accent/5 p-4">
      <div className="flex items-center justify-between gap-2">
        <h4 className="flex items-center gap-2 text-sm font-medium">
          <KeyRound className="size-4" aria-hidden />
          {t('recoverySheet.title')}
        </h4>
        <Button variant="ghost" size="sm" icon={<X className="size-4" />} onClick={onClose}>
          {t('common.close')}
        </Button>
      </div>
      <p className="text-xs text-warn">{t('recoverySheet.warning')}</p>
      {sheet ? (
        <div className="space-y-2 text-sm">
          <p>{t('recoverySheet.installation', { origin: sheet.origin })}</p>
          <p className="text-xs text-muted">{t('recoverySheet.code')}</p>
          <p className="select-all break-all rounded border border-line bg-bg-2 p-2 font-mono text-base tracking-wider">{sheet.recovery_code}</p>
          <p className="text-xs text-muted">{t('recoverySheet.where')}</p>
          <ul className="list-inside list-disc text-xs">
            {sheet.targets.map((x) => (
              <li key={x}>{x}</li>
            ))}
          </ul>
          <Button variant="primary" icon={<Printer className="size-4" />} onClick={() => printSheet(sheet)}>
            {t('recoverySheet.print')}
          </Button>
        </div>
      ) : (
        <div className="flex flex-wrap items-end gap-2">
          <label className="min-w-[min(14rem,100%)] flex-1 text-sm">
            {t('recoverySheet.passphrase')}
            <input type="password" autoComplete="current-password" className={inputCls} value={pass} onChange={(e) => setPass(e.target.value)} />
          </label>
          <Button variant="primary" disabledReason={pass === '' ? t('recoverySheet.typePassphrase') : busy ? t('backupSettings.pleaseWait') : null} onClick={() => void open()}>
            {t('recoverySheet.show')}
          </Button>
        </div>
      )}
      {error && <p className="text-sm text-err">{error}</p>}
    </div>
  )
}
