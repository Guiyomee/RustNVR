// Pure logic of the backup page (state of the jobs, summary of a job), kept
// free of imports so that `npm test` runs it with Node alone. The words are
// put on by the components (keys `backupPage.*`).

/** What a job card and the global state need of a job (`BackupJobView`). */
export interface JobLike {
  enabled: boolean
  alert: string | null
  contents: { config: boolean; database: boolean; videos: boolean; images: boolean }
  cameras?: string[] | null
  only_events?: boolean
  status: {
    running: boolean
    last_success_ms: number | null
    last_error: string | null
    deletes_blocked: string | null
    verify_problem?: string | null
    /** End of the oldest finished recording not sent yet (absent: older server). */
    videos_late_since_ms?: number | null
  } | null
}

/**
 * State of one job: `off` (stopped by hand), `alert` (the server warns: no
 * success for too long), `warn` (something waits for you: deletes to confirm,
 * a check or a pass that failed), `running`, `waiting` (never succeeded yet),
 * `ok`.
 */
export type JobState = 'off' | 'alert' | 'warn' | 'running' | 'waiting' | 'ok'

export function jobState(job: JobLike): JobState {
  if (!job.enabled) return 'off'
  if (job.alert) return 'alert'
  const s = job.status
  if (s?.deletes_blocked || s?.verify_problem || s?.last_error) return 'warn'
  if (s?.running) return 'running'
  if (!s?.last_success_ms) return 'waiting'
  return 'ok'
}

/** Below this, a recording waiting is just being sent. */
export const LATE_SHOWN_MS = 3 * 60_000

/**
 * How far behind the recordings are (instant mode): `null` when it does not
 * apply (scheduled, no videos, job stopped), `0` when up to date, or how
 * long the oldest finished recording not sent yet has waited (shown from
 * {@link LATE_SHOWN_MS}).
 */
export function videoDelay(job: JobLike & { mode?: string }, now: number): number | null {
  if (!job.enabled || !job.contents.videos || job.mode === 'scheduled' || !job.status) return null
  const since = job.status.videos_late_since_ms
  if (since === undefined) return null
  if (since === null) return 0
  const late = Math.max(0, now - since)
  return late < LATE_SHOWN_MS ? 0 : late
}

/** State of all the jobs together, for the top of the page. */
export interface GlobalState {
  /** `empty`: no job; `off`: every job is stopped. */
  tone: 'empty' | 'off' | 'err' | 'warn' | 'running' | 'ok'
  /** Jobs in `alert` or `warn`. */
  problems: number
  running: number
  /** Most recent success of any job. */
  lastSuccessMs: number | null
}

export function globalState(jobs: JobLike[]): GlobalState {
  const states = jobs.map(jobState)
  const count = (s: JobState) => states.filter((x) => x === s).length
  const problems = count('alert') + count('warn')
  const running = count('running')
  const times = jobs.map((j) => j.status?.last_success_ms ?? 0).filter((ms) => ms > 0)
  const lastSuccessMs = times.length > 0 ? Math.max(...times) : null
  const tone: GlobalState['tone'] =
    jobs.length === 0 ? 'empty' : count('alert') > 0 ? 'err' : problems > 0 ? 'warn' : count('off') === jobs.length ? 'off' : running > 0 ? 'running' : 'ok'
  return { tone, problems, running, lastSuccessMs }
}

/** How long ago `ms` was, in the largest unit that fits (`now`: under a minute). */
export function agoParts(ms: number, now: number): { unit: 'now' | 'minutes' | 'hours' | 'days'; n: number } {
  const minutes = Math.floor(Math.max(0, now - ms) / 60_000)
  if (minutes < 1) return { unit: 'now', n: 0 }
  if (minutes < 60) return { unit: 'minutes', n: minutes }
  const hours = Math.floor(minutes / 60)
  if (hours < 24) return { unit: 'hours', n: hours }
  return { unit: 'days', n: Math.floor(hours / 24) }
}

/** What a job saves, in the order said to people: videos first, the configuration last. */
export type ContentPart = 'videos' | 'images' | 'events' | 'config'

export function contentParts(job: Pick<JobLike, 'contents'>): ContentPart[] {
  const c = job.contents
  const parts: ContentPart[] = []
  if (c.videos) parts.push('videos')
  if (c.images) parts.push('images')
  if (c.database) parts.push('events')
  if (c.config) parts.push('config')
  return parts
}

/** The words of a list joined (« a, b et c »), the first letter in capital. */
export function sentence(words: string[], and: string): string {
  const text = words.length <= 1 ? (words[0] ?? '') : `${words.slice(0, -1).join(', ')} ${and} ${words[words.length - 1]}`
  return text.charAt(0).toUpperCase() + text.slice(1)
}

/** Steps of the job assistant, in order. */
export const WIZARD_STEPS = ['what', 'where', 'when', 'keep', 'summary'] as const
export type WizardStep = (typeof WIZARD_STEPS)[number]

/** The first step of `steps` with a problem (`problems[step]` not null), else null. */
export function firstBlockedStep(problems: Record<WizardStep, string | null>): WizardStep | null {
  return WIZARD_STEPS.find((s) => problems[s] !== null) ?? null
}
