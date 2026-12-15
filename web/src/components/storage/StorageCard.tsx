import { HardDrive } from 'lucide-react'
import { defaultDiskDestination, destinationsDefaultFirst, diskPercent, isRemote } from '../../hooks/useStorage'
import { formatBytes, formatNumber } from '../../lib/format'
import type { Destination, Storage } from '../../types/api'
import { Badge, Card, CardHeader } from '../ui/Card'
import { Meter } from '../ui/Meter'
import { ErrorState, LoadingState } from '../ui/States'
import { t } from '../../lib/i18n'

const KIND: Record<Destination['kind'], string> = { local: t('storageCard.localDisk'), nas: 'NAS', s3: 'S3', sftp: 'SFTP' }

/** One destination: its disk (or its uploads, for S3 / SFTP). */
function DestinationRow({ dest, isDefault }: { dest: Destination; isDefault: boolean }) {
  const pct = diskPercent(dest.disk)
  const remote = isRemote(dest)
  return (
    <li className="space-y-1.5 py-3 first:pt-0 last:pb-0">
      <div className="flex items-center gap-2">
        <span className="min-w-0 truncate text-sm font-medium" title={dest.path}>
          {dest.name}
        </span>
        {isDefault && <Badge tone="info">{t('common.default')}</Badge>}
        {!dest.available ? <Badge tone="err">{t('common.unavailable')}</Badge> : dest.low_space && <Badge tone="warn">{t('storageCard.lowSpace')}</Badge>}
        <span className="ml-auto shrink-0 text-xs text-muted">{KIND[dest.kind] !== dest.name && KIND[dest.kind]}</span>
        {!remote && <span className="tabular w-12 shrink-0 text-right text-sm font-semibold">{pct === null ? '—' : `${formatNumber(pct)} %`}</span>}
      </div>
      {!dest.available ? (
        <p className="text-xs text-err">{dest.unavailable_reason ?? t('storageCard.destinationUnavailable')}</p>
      ) : remote ? (
        <p className="text-xs text-muted tabular">
          {dest.upload
            ? t('storageCard.pendingWaitingToUploadUploaded', { pending: formatNumber(dest.upload.pending), uploaded_bytes: formatBytes(dest.upload.uploaded_bytes) })
            : t('storageCard.finishedSegmentsUploaded')}
          {dest.upload?.error && <span className="block text-err">{dest.upload.error}</span>}
        </p>
      ) : (
        <>
          <Meter value={pct} label={t('storageCard.nameUsage', { name: dest.name })} />
          <p className="flex flex-wrap justify-between gap-x-3 text-xs text-muted tabular">
            <span>{dest.disk ? t('storageCard.freeBytesFreeOfTotal', { free_bytes: formatBytes(dest.disk.free_bytes), total_bytes: formatBytes(dest.disk.total_bytes) }) : t('storageCard.unknownSize')}</span>
            <span>
              {formatBytes(dest.recordings_bytes)}
              {t('storageCard.ofVideos')}
              {dest.steady && t('storageCard.steady')}
              {dest.estimated_days_until_full != null &&
                (dest.estimated_days_until_full < 1
                  ? t('storageCard.fullInLessThanA')
                  : t('storageCard.fullInEstimatedDaysUntil', { estimated_days_until_full: formatNumber(dest.estimated_days_until_full) }))}
            </span>
          </p>
        </>
      )}
    </li>
  )
}

/** Every destination with its disk, the default one first. */
export function DestinationDisks({ storage }: { storage: Storage }) {
  return (
    <div className="space-y-3">
      <ul className="divide-y divide-line">
        {destinationsDefaultFirst(storage).map((d) => (
          <DestinationRow key={d.id} dest={d} isDefault={d.id === storage.default_destination} />
        ))}
      </ul>
      {!storage.retention_configured && (
        <p className="rounded border border-warn/30 bg-warn/10 px-2.5 py-1.5 text-xs text-warn">
          {t('storageCard.noRetentionPolicyRecordingsAre')}
        </p>
      )}
    </div>
  )
}

/**
 * The disk of the default destination (the recordings directory's disk for
 * S3 / SFTP), with the recordings it holds and its estimated time left.
 */
export function StorageSummary({ storage }: { storage: Storage }) {
  const dest = defaultDiskDestination(storage)
  const d = dest ? dest.disk : storage.disk
  const pct = diskPercent(d)
  const recordings = dest ? dest.recordings_bytes : storage.recordings_bytes
  const daysLeft = dest ? dest.estimated_days_until_full : storage.estimated_days_until_full
  const steady = dest ? dest.steady === true : storage.steady
  return (
    <div className="space-y-3">
      <div className="flex items-end justify-between">
        <div className="tabular text-2xl font-semibold">{pct === null ? '—' : `${formatNumber(pct)} %`}</div>
        <div className="text-right text-xs text-muted">{d ? `${formatBytes(d.used_bytes)} / ${formatBytes(d.total_bytes)}` : dest && !dest.available ? t('storageCard.destinationUnavailable') : t('storageCard.unknownDisk')}</div>
      </div>
      <Meter value={pct} label={t('storageCard.recordingsDiskUsage')} />
      {dest && !dest.available && dest.unavailable_reason && <p className="text-xs text-err">{dest.unavailable_reason}</p>}
      <dl className="grid grid-cols-2 gap-x-4 gap-y-2 text-sm">
        <div>
          <dt className="text-xs text-muted">{t('storageCard.free')}</dt>
          <dd className="tabular">{formatBytes(d?.free_bytes)}</dd>
        </div>
        <div>
          <dt className="text-xs text-muted">{t('storageCard.recordings')}</dt>
          <dd className="tabular">{formatBytes(recordings)}</dd>
        </div>
        <div className="col-span-2">
          <dt className="text-xs text-muted">{t('storageCard.estimatedTimeLeft')}</dt>
          <dd className="text-sm">
            {steady ? (
              <span className="text-muted">{t('storageCard.steadyTheRetentionFreesSpace')}</span>
            ) : dest && dest.used_by.length === 0 ? (
              <span className="text-muted">{t('storageCard.noCameraRecordsToIt')}</span>
            ) : daysLeft == null ? (
              <span className="text-muted">{t('storageCard.notEnoughHistory1H')}</span>
            ) : (
              <>
                <span className="tabular">≈ {formatNumber(daysLeft)}{t('storageCard.days')}</span>
                <span className="text-xs text-muted">{t('storageCard.beforeTheDiskIsFull')}</span>
              </>
            )}
          </dd>
        </div>
      </dl>
      {!storage.retention_configured && (
        <p className="rounded border border-warn/30 bg-warn/10 px-2.5 py-1.5 text-xs text-warn">
          {t('storageCard.noRetentionPolicyRecordingsAre')}
        </p>
      )}
    </div>
  )
}

export function StorageCard({ storage, error, onRetry }: { storage: Storage | null; error: unknown; onRetry: () => void }) {
  return (
    <Card>
      <CardHeader title={t('common.storage')} icon={<HardDrive className="size-4" />} />
      <div className="p-4">
        {storage ? <DestinationDisks storage={storage} /> : error ? <ErrorState error={error} onRetry={onRetry} compact /> : <LoadingState compact />}
      </div>
    </Card>
  )
}
