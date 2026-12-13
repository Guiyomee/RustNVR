import { RotateCcw } from 'lucide-react'
import { useState } from 'react'
import { describeError } from '../../api/client'
import { rebootCamera } from '../../api/endpoints'
import { useReadOnly } from '../../auth/AuthGate'
import { useCapability, useData, useIsDemo } from '../../data/DataContext'
import { t } from '../../lib/i18n'
import type { Camera } from '../../types/api'
import { Button } from '../ui/Button'
import { ConfirmDialog } from '../ui/Modal'

/** Restarts the camera itself through ONVIF, for a camera whose ONVIF port is set. */
export function RebootButton({ camera }: { camera: Camera }) {
  const demo = useIsDemo()
  const canManage = useCapability('camera_management') === true
  const readOnly = useReadOnly()
  const { source } = useData()
  const [asking, setAsking] = useState(false)
  const [busy, setBusy] = useState(false)
  if (!camera.ptz) return null
  const reason = demo
    ? t('common.notAvailableInDemoMode')
    : (readOnly ?? (!canManage ? t('rebootButton.thisServerCannotDriveThe') : busy ? t('rebootButton.restartAsked') : null))
  const reboot = async () => {
    setAsking(false)
    setBusy(true)
    try {
      const { message } = await rebootCamera(camera.id)
      source.store.notify('info', t('rebootButton.nameIsRestartingMessageBack', { name: camera.name, message: message ? ` (${message})` : '' }), camera.id)
    } catch (e) {
      source.store.notify('error', `${camera.name} : ${describeError(e)}`, camera.id)
    } finally {
      setBusy(false)
    }
  }
  return (
    <>
      <Button icon={<RotateCcw className="size-4" />} disabledReason={reason} onClick={() => setAsking(true)}>
        {t('rebootButton.restartTheCamera')}
      </Button>
      <ConfirmDialog
        open={asking}
        danger
        title={t('rebootButton.restartTheCamera2')}
        confirmLabel={t('rebootButton.restart')}
        message={t('rebootButton.nameRestartsItselfThroughONVIF', { name: camera.name })}
        onCancel={() => setAsking(false)}
        onConfirm={() => void reboot()}
      />
    </>
  )
}
