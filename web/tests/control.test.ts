// Pure logic of the control center (node --test, TypeScript stripped by Node).
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { MAX_ZOOM, neighbour, panBy, refit, toggleId, zoomAt, type ZoomView } from '../src/lib/control.ts'

const BOX = { width: 400, height: 200 }
const NONE: ZoomView = { scale: 1, x: 0, y: 0 }

test('zooming in keeps the point under the cursor in place', () => {
  const v = zoomAt(NONE, 2, { x: 100, y: 50 }, BOX)
  assert.equal(v.scale, 2)
  // Content point (100, 50) must still be on screen at (100, 50).
  assert.equal(100 * v.scale + v.x, 100)
  assert.equal(50 * v.scale + v.y, 50)
})

test('zoom never goes below 1 nor above the maximum', () => {
  assert.deepEqual(zoomAt(NONE, 0.5, { x: 10, y: 10 }, BOX), NONE)
  assert.equal(zoomAt(NONE, 100, { x: 0, y: 0 }, BOX).scale, MAX_ZOOM)
})

test('zooming back out to 1 recentres the picture', () => {
  const zoomed = zoomAt(NONE, 4, { x: 390, y: 190 }, BOX)
  assert.deepEqual(zoomAt(zoomed, 0.1, { x: 0, y: 0 }, BOX), NONE)
})

test('panning stops at the edges of the picture', () => {
  const v = zoomAt(NONE, 2, { x: 0, y: 0 }, BOX)
  assert.deepEqual(panBy(v, 50, 50, BOX), { scale: 2, x: 0, y: 0 })
  assert.deepEqual(panBy(v, -1000, -1000, BOX), { scale: 2, x: -400, y: -200 })
})

test('panning at scale 1 moves nothing', () => {
  assert.deepEqual(panBy(NONE, 30, -30, BOX), NONE)
})

test('neighbour goes round the list', () => {
  const ids = ['a', 'b', 'c']
  assert.equal(neighbour(ids, 'b', 1), 'c')
  assert.equal(neighbour(ids, 'c', 1), 'a')
  assert.equal(neighbour(ids, 'a', -1), 'c')
  assert.equal(neighbour(ids, 'x', 1), 'a')
  assert.equal(neighbour([], 'x', 1), null)
})

test('toggleId adds then removes', () => {
  assert.deepEqual(toggleId(['a'], 'b'), ['a', 'b'])
  assert.deepEqual(toggleId(['a', 'b'], 'a'), ['b'])
})

test('a resized frame keeps the same part of the picture, without black edges', () => {
  const v = zoomAt(NONE, 2, { x: 400, y: 200 }, BOX)
  assert.deepEqual(v, { scale: 2, x: -400, y: -200 })
  // Twice as large (full screen): the shift doubles, still at the edge.
  assert.deepEqual(refit(v, BOX, { width: 800, height: 400 }), { scale: 2, x: -800, y: -400 })
  // Smaller: never beyond the picture.
  const r = refit({ scale: 2, x: -400, y: -200 }, { width: 800, height: 400 }, BOX)
  assert.ok(r.x >= -400 && r.y >= -200)
  assert.deepEqual(refit(NONE, BOX, { width: 800, height: 400 }), NONE)
})
