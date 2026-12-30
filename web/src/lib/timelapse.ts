import type { TimelapsePeriod, TimelapseRule } from '../types/api'
import { formatDate, fromDateInput } from './format'
import { t } from './i18n'

const p2 = (n: number) => String(n).padStart(2, '0')

/** ISO week of a local date: its year and number (Monday first, week 1 holds the first Thursday). */
function isoWeek(d: Date): [number, number] {
  const day = new Date(d.getFullYear(), d.getMonth(), d.getDate())
  const weekday = (day.getDay() + 6) % 7
  day.setDate(day.getDate() - weekday + 3)
  const year = day.getFullYear()
  const firstThursday = new Date(year, 0, 4)
  const week = 1 + Math.round(((day.getTime() - firstThursday.getTime()) / 86_400_000 - 3 + ((firstThursday.getDay() + 6) % 7)) / 7)
  return [year, week]
}

/** Name of the video of `period` holding the day `YYYY-MM-DD` (as the server names it). */
export function periodName(period: TimelapsePeriod, day: string): string {
  const ms = fromDateInput(day)
  if (ms === null) return day
  const d = new Date(ms)
  switch (period) {
    case 'day':
      return day
    case 'week': {
      const [y, w] = isoWeek(d)
      return `${y}-W${p2(w)}`
    }
    case 'month':
      return `${d.getFullYear()}-${p2(d.getMonth() + 1)}`
    case 'quarter':
      return `${d.getFullYear()}-Q${Math.floor(d.getMonth() / 3) + 1}`
    case 'half_year':
      return `${d.getFullYear()}-H${Math.floor(d.getMonth() / 6) + 1}`
    case 'year':
      return String(d.getFullYear())
  }
}

/** A video name shown to people: a date, « Semaine 50 · 2026 », « décembre 2026 », « 4e trimestre 2026 », « 2e semestre 2026 », « 2026 ». */
export function periodLabel(name: string): string {
  const day = fromDateInput(name)
  if (day !== null) return formatDate(day)
  const week = /^(\d{4})-W(\d{2})$/.exec(name)
  if (week) return t('timelapse.weekWeekWeek2', { week: Number(week[2]), week2: week[1] })
  const month = /^(\d{4})-(\d{2})$/.exec(name)
  if (month) return new Date(Number(month[1]), Number(month[2]) - 1, 1).toLocaleDateString(t('timelapse.enGB'), { month: 'long', year: 'numeric' })
  const quarter = /^(\d{4})-Q([1-4])$/.exec(name)
  if (quarter) return quarter[2] === '1' ? t('timelapse.q1Year', { year: quarter[1] }) : t('timelapse.qNYear', { n: quarter[2], year: quarter[1] })
  const half = /^(\d{4})-H([12])$/.exec(name)
  if (half) return half[2] === '1' ? t('timelapse.firstHalfOfYear', { year: half[1] }) : t('timelapse.secondHalfOfYear', { year: half[1] })
  return name
}

/** First day (`YYYY-MM-DD`) of the period a video is named after, to sort days, weeks, months… together. */
export function periodStart(name: string): string {
  const m = /^(\d{4})(?:-([WQH])?(\d{1,2}))?$/.exec(name)
  if (!m) return name
  const n = Number(m[3] ?? 1)
  if (m[2] === 'W') {
    // Week 1 holds January 4th; Monday first.
    const d = new Date(Number(m[1]), 0, 4)
    d.setDate(4 - ((d.getDay() + 6) % 7) + (n - 1) * 7)
    return `${d.getFullYear()}-${p2(d.getMonth() + 1)}-${p2(d.getDate())}`
  }
  const month = m[2] === 'Q' ? (n - 1) * 3 + 1 : m[2] === 'H' ? (n - 1) * 6 + 1 : n
  return `${m[1]}-${p2(month)}-01`
}

export const STYLES: { value: TimelapseRule['style']; label: string; help: string }[] = [
  { value: 'interval', label: t('timelapse.interval'), help: t('timelapse.onePictureEveryXBetween') },
  { value: 'same_time', label: t('timelapse.sameTimeEachDay'), help: t('timelapse.onePictureADaySeasons') },
  { value: 'action', label: t('timelapse.onlyTheAction'), help: t('timelapse.onlyTheMomentsWithA') },
  { value: 'full_day', label: t('timelapse.wholeDay'), help: t('timelapse.midnightToMidnightOnePicture') },
]

export const PERIODS: { value: TimelapsePeriod; label: string; days: number }[] = [
  { value: 'day', label: t('common.day'), days: 1 },
  { value: 'week', label: t('timelapse.week'), days: 7 },
  { value: 'month', label: t('timelapse.month'), days: 30 },
  { value: 'quarter', label: t('timelapse.quarter'), days: 91 },
  { value: 'half_year', label: t('timelapse.halfYear'), days: 182 },
  { value: 'year', label: t('timelapse.year'), days: 365 },
]

/** Bytes of one picture, about, at a height (JPEG kept for the night; a little less in the video). */
function pictureBytes(height: number): number {
  switch (height) {
    case 360:
      return 25_000
    case 480:
      return 40_000
    case 720:
      return 80_000
    case 1080:
      return 160_000
    default:
      return 300_000
  }
}

/** Minutes of the hours kept by a rule (`interval`, `action`): a whole day when the two are equal. */
export function windowMinutes(r: TimelapseRule): number {
  if (r.style === 'same_time') return 0
  if (r.style === 'full_day') return 1440
  return r.to_min > r.from_min ? r.to_min - r.from_min : r.to_min + 1440 - r.from_min
}

/** What a rule costs, about: pictures a day, a video's pictures, length and size, and the room the pictures take before their video is made. */
export function estimate(r: TimelapseRule): { perDay: number; perVideo: number; seconds: number; videoBytes: number; picturesBytes: number } {
  const perDay = r.style === 'same_time' ? 1 : Math.max(1, Math.floor((windowMinutes(r) * 60) / Math.max(1, r.every_s)))
  const days = PERIODS.find((p) => p.value === r.period)?.days ?? 1
  const perVideo = perDay * days
  const one = pictureBytes(r.height)
  return { perDay, perVideo, seconds: perVideo / Math.max(1, r.fps), videoBytes: perVideo * one * 0.6, picturesBytes: perVideo * one }
}

/** `HH:MM` of minutes after midnight, and back. */
export const toClock = (m: number) => `${p2(Math.floor(m / 60) % 24)}:${p2(m % 60)}`
export function fromClock(v: string): number | null {
  const m = /^(\d{2}):(\d{2})$/.exec(v)
  return m ? Number(m[1]) * 60 + Number(m[2]) : null
}

/** A free id for a new rule. */
export function newRuleId(rules: TimelapseRule[]): string {
  for (let i = 1; ; i++) {
    const id = `tl${i}`
    if (!rules.some((r) => r.id === id)) return id
  }
}
