// Pure logic of the « Activité » tab of the backups (node --test): the
// entries read so far, merged with each answer of `GET /backups/activity`.

export interface ActivityItem {
  what: string
  camera: string | null
  name: string
}

export interface ActivityEntry {
  seq: number
  at_ms: number
  kind: string
  item: ActivityItem | null
  bytes: number
  ms: number
  rate_bps: number
  message: string | null
}

export interface JobActivityLike {
  id: string
  name: string
  last_seq: number
  entries: ActivityEntry[]
}

export interface RcloneLine {
  seq: number
  at_ms: number
  level: string
  text: string
}

/** Entries kept in the page, per job and for rclone. */
export const KEPT = 200

/** What the page knows: entries per job, lines of rclone, and the numbers read. */
export interface ActivityLog {
  jobs: Record<string, { name: string; last: number; entries: ActivityEntry[] }>
  rclone: RcloneLine[]
  rcloneLast: number
}

export const emptyLog = (): ActivityLog => ({ jobs: {}, rclone: [], rcloneLast: 0 })

/** `since` and `rclone` of the next request. */
export function query(log: ActivityLog): { since: string; rclone: number } {
  return {
    since: Object.entries(log.jobs)
      .map(([id, j]) => `${id}:${j.last}`)
      .join(','),
    rclone: log.rcloneLast,
  }
}

/**
 * Adds an answer. A number going back (RustNVR restarted) starts that list
 * again; jobs gone from the answer are dropped.
 */
export function merge(log: ActivityLog, jobs: JobActivityLike[], rclone: RcloneLine[], rcloneLast: number): ActivityLog {
  const next: ActivityLog['jobs'] = {}
  for (const j of jobs) {
    const before = log.jobs[j.id]
    const restart = !before || j.last_seq < before.last
    const kept = restart ? [] : before.entries
    const fresh = j.entries.filter((e) => restart || e.seq > before.last)
    next[j.id] = { name: j.name, last: j.last_seq, entries: [...kept, ...fresh].slice(-KEPT) }
  }
  const rcloneRestart = rcloneLast < log.rcloneLast
  const lines = [...(rcloneRestart ? [] : log.rclone), ...rclone.filter((l) => rcloneRestart || l.seq > log.rcloneLast)].slice(-KEPT)
  return { jobs: next, rclone: lines, rcloneLast }
}

/** A line of the feed: an entry of a job, or a line of rclone. */
export type FeedLine = { at: number; id: string; job: string | null; entry: ActivityEntry | null; rclone: RcloneLine | null }

/** Every line, newest first. */
export function feed(log: ActivityLog): FeedLine[] {
  const out: FeedLine[] = []
  for (const [id, j] of Object.entries(log.jobs)) for (const e of j.entries) out.push({ at: e.at_ms, id: `job-${id}-${e.seq}`, job: j.name, entry: e, rclone: null })
  for (const l of log.rclone) out.push({ at: l.at_ms, id: `rclone-${l.seq}`, job: null, entry: null, rclone: l })
  return out.sort((a, b) => b.at - a.at)
}

/** The `n` last files sent or failed and failed passes (for the bell): what matters. */
export function latest(log: ActivityLog, n = 3): FeedLine[] {
  return feed(log)
    .filter((l) => l.entry && (l.entry.kind === 'sent' || l.entry.kind === 'failed' || (l.entry.kind === 'pass_end' && l.entry.message)))
    .slice(0, n)
}

/** Share done of the current file, 0 to 100. */
export function percent(done: number, total: number): number {
  if (total <= 0) return 0
  return Math.min(100, Math.round((done * 100) / total))
}
