// Graphics cards reported by the server (GET /api/v1/system → gpus).

import type { Gpu } from '../types/api'
import { t } from './i18n'

/** Cards that can compute (not the display-only adapters of a VM or a server). */
export const computeGpus = (gpus: Gpu[] | undefined): Gpu[] => (gpus ?? []).filter((g) => g.status !== 'display_only')

/** Short state of a card. */
export function gpuStatusLabel(g: Gpu): string {
  switch (g.status) {
    case 'usable':
      return t('gpu.usableByRustNVR')
    case 'not_passed':
      return t('gpu.notGivenToTheContainer')
    case 'no_permission':
      return t('gpu.accessDenied')
    default:
      return t('gpu.displayOnly')
  }
}

/** What to do about a card that cannot be used. */
export function gpuStatusHelp(g: Gpu): string | null {
  switch (g.status) {
    case 'not_passed':
      return g.vendor === 'nvidia'
        ? t('gpu.underDockerInstallNvidiaContainer')
        : t('gpu.underDockerAddDevicesDevice', { device: g.device ?? '/dev/dri' })
    case 'no_permission':
      return t('gpu.rustNVRsAccountCannotOpenDevice', { device: g.device ?? t('gpu.theCard'), path: g.device ?? '/dev/dri' })
    case 'display_only':
      return t('gpu.virtualCardOfTheVM')
    default:
      return null
  }
}

/** Busiest card that can compute, when its driver tells. */
export function busiestGpu(gpus: Gpu[] | undefined): Gpu | null {
  const known = computeGpus(gpus).filter((g) => g.busy_percent !== null)
  return known.reduce<Gpu | null>((best, g) => (best === null || (g.busy_percent ?? 0) > (best.busy_percent ?? 0) ? g : best), null)
}
