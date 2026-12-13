import { RefreshCw } from 'lucide-react'
import { useState } from 'react'
import { describeError } from '../../api/client'
import { getCameraDevice, type CameraDevice } from '../../api/endpoints'
import { useIsDemo } from '../../data/DataContext'
import { useAsync } from '../../hooks/useAsync'
import { t } from '../../lib/i18n'
import type { Camera } from '../../types/api'
import { IconButton } from '../ui/Button'
import { Card, CardHeader, InfoList } from '../ui/Card'
import { EmptyState, LoadingState } from '../ui/States'

/** Maker, model, firmware and serial number of the camera, read through ONVIF. */
export function CameraRecord({ camera }: { camera: Camera }) {
  const demo = useIsDemo()
  const [fresh, setFresh] = useState<CameraDevice | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const kept = useAsync(() => (demo || !camera.ptz ? Promise.resolve(null) : getCameraDevice(camera.id)), [demo, camera.id, camera.ptz])
  const reload = async () => {
    setBusy(true)
    setError(null)
    try {
      setFresh(await getCameraDevice(camera.id, true))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const device = fresh ?? kept.data
  const failure = error ?? (kept.error ? describeError(kept.error) : null)
  const value = (v: string | null | undefined) => v ?? t('cameraRecord.notGivenByTheCamera')
  return (
    <Card>
      <CardHeader
        title={t('cameraRecord.cameraRecord')}
        subtitle={t('cameraRecord.whatTheCameraSaysAbout')}
        actions={
          camera.ptz && !demo ? (
            <IconButton label={t('cameraRecord.readTheRecordAgain')} icon={<RefreshCw className="size-4" />} disabledReason={busy ? t('cameraRecord.reading') : null} onClick={() => void reload()} />
          ) : undefined
        }
      />
      <div className="px-4 py-2">
        {demo ? (
          <EmptyState title={t('common.notAvailableInDemoMode')} />
        ) : !camera.ptz ? (
          <EmptyState title={t('cameraRecord.oNVIFPortNotSet')}>
            {t('cameraRecord.setTheCamerasONVIFPort')}
          </EmptyState>
        ) : device ? (
          <InfoList
            items={[
              [t('cameraRecord.maker'), value(device.manufacturer)],
              [t('cameraRecord.model'), value(device.model)],
              [t('cameraRecord.firmware'), value(device.firmware)],
              [t('cameraRecord.serialNumber'), value(device.serial)],
              [t('cameraRecord.hardware'), value(device.hardware)],
            ]}
          />
        ) : failure ? (
          <p className="py-2 text-sm text-err">{failure}</p>
        ) : (
          <LoadingState compact />
        )}
        {device && error && <p className="pb-2 text-xs text-err">{error}</p>}
      </div>
    </Card>
  )
}
