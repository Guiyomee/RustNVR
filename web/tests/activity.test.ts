// Pure logic of the « Activité » tab (node --test).
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { emptyLog, latest, merge, percent, query, type ActivityEntry } from '../src/lib/activity.ts'

const entry = (seq: number, kind = 'sent', message: string | null = null): ActivityEntry => ({
  seq,
  at_ms: 1000 + seq,
  kind,
  item: { what: 'video', camera: 'jardin', name: `2027-01-01/${seq}.mp4` },
  bytes: 10,
  ms: 5,
  rate_bps: 2000,
  message,
})

test('answers add up, a restart starts again', () => {
  let log = merge(emptyLog(), [{ id: 'v', name: 'Vidéos', last_seq: 2, entries: [entry(1), entry(2)] }], [], 0)
  assert.deepEqual(query(log), { since: 'v:2', rclone: 0 })
  log = merge(log, [{ id: 'v', name: 'Vidéos', last_seq: 3, entries: [entry(2), entry(3)] }], [{ seq: 1, at_ms: 5000, level: 'NOTICE', text: 'x' }], 1)
  assert.deepEqual(log.jobs.v.entries.map((e) => e.seq), [1, 2, 3])
  assert.equal(log.rclone.length, 1)
  // RustNVR restarted: numbers go back.
  log = merge(log, [{ id: 'v', name: 'Vidéos', last_seq: 1, entries: [entry(1)] }], [], 0)
  assert.deepEqual(log.jobs.v.entries.map((e) => e.seq), [1])
  assert.equal(log.rclone.length, 0)
  // A job gone is dropped.
  assert.deepEqual(merge(log, [], [], 0).jobs, {})
})

test('the bell shows the last files and failed passes, newest first', () => {
  const log = merge(emptyLog(), [{ id: 'v', name: 'V', last_seq: 5, entries: [entry(1), entry(2, 'failed', 'réseau'), entry(3, 'pass_start'), entry(4, 'pass_end'), entry(5)] }], [], 0)
  assert.deepEqual(latest(log).map((l) => l.entry?.seq), [5, 2, 1])
  // Two jobs of the same name: distinct lines.
  const two = merge(emptyLog(), [{ id: 'a', name: 'X', last_seq: 1, entries: [entry(1)] }, { id: 'b', name: 'X', last_seq: 1, entries: [entry(1)] }], [], 0)
  assert.equal(new Set(latest(two).map((l) => l.id)).size, 2)
})

test('percent of the current file', () => {
  assert.equal(percent(5, 0), 0)
  assert.equal(percent(28, 40), 70)
  assert.equal(percent(50, 40), 100)
})
