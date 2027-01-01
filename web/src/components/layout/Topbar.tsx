import { Bell, CircleUser, ShieldAlert } from 'lucide-react'
import { BackupLatest } from '../backup/ActivityPanel'
import { busiestGpu, computeGpus, gpuStatusLabel } from '../../lib/gpu'
import type { ReactNode } from 'react'
import { useData, useLive } from '../../data/DataContext'
import { useGlobalStatus } from '../../hooks/useSystemStatus'
import { destinationsDefaultFirst, diskPercent, useStorage } from '../../hooks/useStorage'
import { formatBytes, formatDate, formatNumber, formatPercent, formatTime } from '../../lib/format'
import { useNow } from '../../hooks/useUi'
import { useAuth } from '../../auth/AuthGate'
import { Link, navigate } from '../../lib/router'
import { Logo } from './Logo'
import { NetworkIndicator } from './NetworkIndicator'
import { WhatsNewButton } from '../whatsnew/WhatsNew'
import { Button, IconButton } from '../ui/Button'
import { Popover } from '../ui/Popover'
import type { Tone } from '../ui/StatusIndicator'
import { t } from '../../lib/i18n'

/** One figure of the bar: a muted label and its value in monospace. */
function Metric({ label, value, title, warn = false }: { label: string; value: ReactNode; title?: string; warn?: boolean }) {
  return (
    <div className="hidden items-baseline gap-2 xl:flex" title={title}>
      <dt className="text-xs text-muted">{label}</dt>
      <dd className={`m-0 font-mono text-[13px] ${warn ? 'text-warn' : ''}`}>{value}</dd>
    </div>
  )
}

export const PILL: Record<Tone, string> = {
  ok: 'bg-ok/12 text-ok',
  warn: 'bg-warn/12 text-warn',
  err: 'bg-err/12 text-err',
  info: 'bg-info/12 text-info',
  neutral: 'bg-card text-muted',
}
export const PILL_DOT: Record<Tone, string> = { ok: 'bg-ok', warn: 'bg-warn', err: 'bg-err', info: 'bg-info', neutral: 'bg-muted' }



export function Notifications() {
  const { source, capabilities, mode } = useData()
  const { user } = useAuth()
  const backups = Boolean(capabilities?.backup_jobs) && mode !== 'demo' && user?.role === 'admin'
  const notifications = useLive((s) => s.notifications)
  const unread = useLive((s) => s.unread)
  return (
    <Popover
      onOpen={() => source.store.markAllRead()}
      trigger={(_, toggle) => (
        <div className="relative">
          <IconButton label={unread ? t('topbar.notificationsUnreadUnread', { unread }) : t('topbar.notifications')} icon={<Bell className="size-[18px]" />} onClick={toggle} />
          {unread > 0 && (
            <span className="pointer-events-none absolute -top-0.5 -right-0.5 flex min-w-4 items-center justify-center rounded-full bg-err px-1 text-[10px] font-semibold text-white">
              {unread > 9 ? '9+' : unread}
            </span>
          )}
        </div>
      )}
    >
      <div className="flex items-center justify-between border-b border-line px-4 py-2.5">
        <span className="text-sm font-semibold">{t('topbar.notifications')}</span>
        {notifications.length > 0 && (
          <button type="button" className="text-xs text-accent hover:underline" onClick={() => source.store.clearNotifications()}>
            {t('topbar.clear')}
          </button>
        )}
      </div>
      <div className="max-h-80 overflow-y-auto">
        {notifications.length === 0 ? (
          <p className="px-4 py-6 text-center text-sm text-muted">
            {t('topbar.noNotificationSinceThePage')}
            <br />
            <span className="text-xs">{t('topbar.streamsLostAndBackWrite')}</span>
          </p>
        ) : (
          <ul className="divide-y divide-line">
            {notifications.map((n) => (
              <li key={n.id} className="flex gap-3 px-4 py-2.5 text-sm">
                <span className={`mt-1.5 size-2 shrink-0 rounded-full ${n.level === 'error' ? 'bg-err' : n.level === 'warning' ? 'bg-warn' : 'bg-info'}`} aria-hidden />
                <div className="min-w-0">
                  <p className="break-words">{n.message}</p>
                  <p className="text-xs text-muted">{formatTime(n.at, true)}</p>
                </div>
              </li>
            ))}
          </ul>
        )}
      </div>
      {backups && <BackupLatest />}
    </Popover>
  )
}

export function Profile() {
  const system = useLive((s) => s.system)
  const { user, status, signOut, startSetup } = useAuth()
  const auth = system?.auth_enabled ?? null
  const name = user?.username ?? system?.user
  const role = user ? (user.role === 'admin' ? 'administrateur' : 'lecteur') : null
  return (
    <Popover
      trigger={(_, toggle) => (
        <button type="button" onClick={toggle} className="flex items-center gap-2 rounded-md px-2 py-1.5 hover:bg-card" aria-label={t('topbar.userProfile')}>
          {auth === false ? <ShieldAlert className="size-5 text-warn" aria-hidden /> : <CircleUser className="size-5 text-muted" aria-hidden />}
          <span className="hidden max-w-44 truncate text-sm sm:inline">{auth ? name : auth === false ? t('topbar.noAuthentication') : '…'}</span>
        </button>
      )}
    >
      <div className="space-y-2 px-4 py-3 text-sm">
        {auth ? (
          <>
            <p>
              {t('topbar.signedInAs')}<strong>{name}</strong>
              {role && ` (${role})`}.
            </p>
            {status?.accounts && user?.username ? (
              <div className="flex flex-wrap gap-2">
                <Button size="sm" onClick={() => navigate('/settings?section=users')}>
                  {t('topbar.myPassword')}
                </Button>
                <Button size="sm" variant="danger" onClick={() => void signOut()}>
                  {t('topbar.signOut')}
                </Button>
              </div>
            ) : (
              <p className="text-xs text-muted">{t('topbar.hTTPBasicAuthenticationCloseThe')}</p>
            )}
          </>
        ) : (
          <>
            <p className="font-medium text-warn">{t('topbar.accessWithoutAuthentication')}</p>
            <p className="text-xs text-muted">{t('topbar.anyoneWhoCanReachThis')}</p>
            {status?.setup && (
              <Button size="sm" variant="primary" onClick={startSetup}>
                {t('common.createTheAdministratorAccount')}
              </Button>
            )}
          </>
        )}
      </div>
    </Popover>
  )
}

export function Topbar() {
  const status = useGlobalStatus()
  const system = useLive((s) => s.system)
  const { data: storage } = useStorage()
  const now = useNow(1000)
  // RustNVR's own figures (the container under Docker, as `docker stats`),
  // never the whole machine.
  const scope = system?.service_scope
  const who =
    scope === 'container'
      ? t('topbar.rustNVRContainerFFmpegIncludedAs')
      : scope === 'service'
        ? t('topbar.rustNVRServiceFFmpegIncluded')
        : scope === 'processes'
          ? t('topbar.rustNVRAndItsFFmpeg')
          : t('topbar.rustNVRProcess')
  // Measured in percent of one core; shown out of all the cores (100 % = the
  // whole processor) when the server gives their number.
  const cores = system?.cores
  const cpuOfOne = system?.service_cpu_percent ?? system?.process_cpu_percent
  const cpu = cpuOfOne != null && cores ? cpuOfOne / cores : cpuOfOne
  const mem = system?.service_memory_bytes ?? system?.process_rss_bytes
  // Out of the container's limit, or of the machine's memory without one (as docker stats).
  const memOf = system?.service_memory_limit_bytes ?? system?.memory_total_bytes
  const memPct = mem != null && memOf ? (100 * mem) / memOf : null
  const gpus = computeGpus(system?.gpus)
  const busiest = busiestGpu(system?.gpus)
  const perDestination = storage
    ? destinationsDefaultFirst(storage)
        .filter((d) => d.recordings_bytes != null)
        .map((d) => {
          const pct = diskPercent(d.disk)
          return `${d.name} : ${formatBytes(d.recordings_bytes)}${pct !== null ? t('topbar.diskAtPct', { pct: formatNumber(pct) }) : ''}`
        })
        .join('\n')
    : ''

  return (
    <header className="sticky top-0 z-30 flex min-h-[60px] flex-wrap items-center gap-x-3 gap-y-2 sm:gap-x-7 lg:min-h-[72px] border-b border-line bg-bg/95 px-4 py-3 backdrop-blur lg:px-6">
      {/* Phones: the mark leads home; the menu is « Plus » in the bottom bar. */}
      <Link to="/" className="lg:hidden" aria-label={t('nav.controlCenter')}>
        <Logo compact />
      </Link>

      <span className="hidden font-mono text-xs text-muted sm:inline">
        {formatDate(now)} · {formatTime(now, true)}
      </span>

      <span title={status.detail} className={`inline-flex items-center gap-2 rounded-full px-3 py-1.5 text-[13px] font-medium ${PILL[status.tone]}`}>
        <span className={`size-2 rounded-full ${PILL_DOT[status.tone]}`} aria-hidden />
        {status.label}
        {status.counts && (
          <span className="hidden sm:inline">
            {status.counts.expected > 0 && t('topbar.onlineExpectedCameras', { online: status.counts.online, expected: status.counts.expected })}
            {status.counts.paused > 0 && t('topbar.pausedPaused', { paused: status.counts.paused })}
          </span>
        )}
      </span>

      <div className="ml-auto flex items-center gap-2 sm:gap-6">
        <dl className="m-0 flex flex-wrap items-center gap-x-6 gap-y-1">
          <Metric
            label="CPU"
            value={formatPercent(cpu)}
            title={cores ? t('topbar.whoPercentOfAllCores', { who, cores }) : t('topbar.whoPercentOfOneCore', { who })}
          />
          <Metric
            label="RAM"
            value={mem == null ? '—' : memPct === null ? formatBytes(mem) : `${formatBytes(mem)} · ${formatPercent(memPct)}`}
            title={
              system?.service_memory_limit_bytes != null
                ? t('topbar.whoMemOutOfThe', { who, mem: formatBytes(mem), service_memory_limit_bytes: formatBytes(system.service_memory_limit_bytes) })
                : t('topbar.whoMemPercentOfThe', { who, mem: formatBytes(mem), memory_total_bytes: formatBytes(system?.memory_total_bytes) })
            }
          />
          {gpus.length > 0 && (
            <Metric
              label="GPU"
              value={formatPercent(busiest?.busy_percent)}
              title={[
                t('topbar.busyShareOfTheWhole'),
                ...gpus.map((g) => `${g.name} : ${g.busy_percent === null ? t('topbar.busyShareUnknown') : formatPercent(g.busy_percent)} · ${gpuStatusLabel(g)}`),
              ].join('\n')}
            />
          )}
          <Metric
            label={t('common.videos')}
            value={storage ? `${formatBytes(storage.recordings_bytes)}${system?.storage_problems?.length ? t('topbar.degraded') : system?.low_space.length ? t('topbar.lowSpace') : ''}` : '—'}
            warn={Boolean(system?.low_space.length || system?.storage_problems?.length)}
            title={[
              t('topbar.rustNVRRecordingsEveryDestination'),
              perDestination,
              ...(system?.storage_problems ?? []).map((p) => t('topbar.degradedNameProblem', { name: p.name, problem: p.problem })),
              system?.low_space.length ? t('topbar.lowSpaceLowSpace', { low_space: system.low_space.join(', ') }) : '',
            ]
              .filter(Boolean)
              .join('\n')}
          />
        </dl>
        <NetworkIndicator />
        <div className="flex items-center gap-2">
          <WhatsNewButton />
          <Notifications />
          <Profile />
        </div>
      </div>
    </header>
  )
}
