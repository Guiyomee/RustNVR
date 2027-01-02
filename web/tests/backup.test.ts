// Pure logic of the backup page (node --test, TypeScript stripped by Node).
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { LATE_SHOWN_MS, agoParts, contentParts, firstBlockedStep, globalState, jobState, sentence, videoDelay, type JobLike } from '../src/lib/backup.ts'

const status = { running: false, last_success_ms: 1000, last_error: null, deletes_blocked: null, verify_problem: null }
const job = (over: Partial<JobLike> = {}, s: Partial<NonNullable<JobLike['status']>> = {}): JobLike => ({
  enabled: true,
  alert: null,
  contents: { config: true, database: true, videos: true, images: false },
  status: { ...status, ...s },
  ...over,
})

test('the state of a job, most serious first', () => {
  assert.equal(jobState(job({ enabled: false, alert: 'x' })), 'off')
  assert.equal(jobState(job({ alert: 'no success for 30 h' }, { running: true })), 'alert')
  assert.equal(jobState(job({}, { deletes_blocked: 'too many' })), 'warn')
  assert.equal(jobState(job({}, { verify_problem: 'bad file' })), 'warn')
  assert.equal(jobState(job({}, { running: true })), 'running')
  assert.equal(jobState(job({}, { last_success_ms: null })), 'waiting')
  assert.equal(jobState(job({ status: null })), 'waiting')
  assert.equal(jobState(job()), 'ok')
})

test('the global state counts the jobs with a problem', () => {
  assert.equal(globalState([]).tone, 'empty')
  assert.deepEqual(globalState([job(), job({}, { last_success_ms: 5000 })]), { tone: 'ok', problems: 0, running: 0, lastSuccessMs: 5000 })
  assert.equal(globalState([job({ enabled: false }), job({ enabled: false })]).tone, 'off')
  assert.equal(globalState([job(), job({}, { running: true })]).tone, 'running')
  const warn = globalState([job(), job({}, { last_error: 'share gone' })])
  assert.equal(warn.tone, 'warn')
  assert.equal(warn.problems, 1)
  const err = globalState([job({ alert: 'a' }), job({}, { last_error: 'b' })])
  assert.equal(err.tone, 'err')
  assert.equal(err.problems, 2)
  assert.equal(globalState([job({ status: null })]).lastSuccessMs, null)
})

test('how long ago, in the largest unit', () => {
  const now = 10 * 86_400_000
  assert.deepEqual(agoParts(now - 30_000, now), { unit: 'now', n: 0 })
  assert.deepEqual(agoParts(now + 60_000, now), { unit: 'now', n: 0 })
  assert.deepEqual(agoParts(now - 12 * 60_000, now), { unit: 'minutes', n: 12 })
  assert.deepEqual(agoParts(now - 3 * 3_600_000 - 59 * 60_000, now), { unit: 'hours', n: 3 })
  assert.deepEqual(agoParts(now - 2 * 86_400_000, now), { unit: 'days', n: 2 })
})

test('the contents of a job, videos first', () => {
  assert.deepEqual(contentParts(job()), ['videos', 'events', 'config'])
  assert.deepEqual(contentParts(job({ contents: { config: true, database: false, videos: false, images: true } })), ['images', 'config'])
})

test('a list said as a sentence', () => {
  assert.equal(sentence([], 'et'), '')
  assert.equal(sentence(['vidéos'], 'et'), 'Vidéos')
  assert.equal(sentence(['vidéos', 'images', 'configuration'], 'et'), 'Vidéos, images et configuration')
})

test('the first step of the assistant that is not complete', () => {
  assert.equal(firstBlockedStep({ what: null, where: null, when: null, keep: null, summary: null }), null)
  assert.equal(firstBlockedStep({ what: null, where: 'choose', when: null, keep: null, summary: 'name' }), 'where')
})

test('the delay of the recordings', () => {
  const now = 1_800_000_000_000
  const job = (since: number | null | undefined, extra: Partial<JobLike & { mode: string }> = {}) => ({
    enabled: true,
    alert: null,
    contents: { config: false, database: false, videos: true, images: false },
    mode: 'instant',
    status: { running: false, last_success_ms: now, last_error: null, deletes_blocked: null, videos_late_since_ms: since },
    ...extra,
  })
  assert.equal(videoDelay(job(null), now), 0)
  // Being sent: not a delay yet.
  assert.equal(videoDelay(job(now - 60_000), now), 0)
  assert.equal(videoDelay(job(now - LATE_SHOWN_MS - 1000), now), LATE_SHOWN_MS + 1000)
  // Does not apply.
  assert.equal(videoDelay(job(undefined), now), null)
  assert.equal(videoDelay(job(null, { mode: 'scheduled' }), now), null)
  assert.equal(videoDelay(job(null, { enabled: false }), now), null)
})
