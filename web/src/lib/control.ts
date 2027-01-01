// Pure logic of the control center (digital zoom, camera navigation), kept
// free of imports so that `npm test` runs it with Node alone.

/** Digital zoom up to this factor. */
export const MAX_ZOOM = 8

/**
 * Transform of a zoomed picture: a point `p` of the picture is shown at
 * `p * scale + (x, y)`, in pixels of its frame.
 */
export interface ZoomView {
  scale: number
  x: number
  y: number
}

export interface Box {
  width: number
  height: number
}

export const NO_ZOOM: ZoomView = { scale: 1, x: 0, y: 0 }

const clamp = (v: number, min: number, max: number) => Math.min(max, Math.max(min, v))

/** `view` with its shift kept inside the frame: no black edge shows. */
function fit(view: ZoomView, box: Box): ZoomView {
  const scale = clamp(view.scale, 1, MAX_ZOOM)
  // Math.max(…, -0) and + 0 keep 0 rather than -0 (deepEqual tells them apart).
  return {
    scale,
    x: clamp(view.x, box.width * (1 - scale), 0) + 0,
    y: clamp(view.y, box.height * (1 - scale), 0) + 0,
  }
}

/** Zooms by `factor` around `at` (a point of the frame that stays in place). */
export function zoomAt(view: ZoomView, factor: number, at: { x: number; y: number }, box: Box): ZoomView {
  const scale = clamp(view.scale * factor, 1, MAX_ZOOM)
  const ratio = scale / view.scale
  return fit({ scale, x: at.x - (at.x - view.x) * ratio, y: at.y - (at.y - view.y) * ratio }, box)
}

/** Moves a zoomed picture by (`dx`, `dy`) pixels, up to its edges. */
export function panBy(view: ZoomView, dx: number, dy: number, box: Box): ZoomView {
  return fit({ scale: view.scale, x: view.x + dx, y: view.y + dy }, box)
}

/**
 * `view` for a frame resized from `from` to `to` (window resized, full
 * screen): the same part of the picture stays shown, with no black edge.
 */
export function refit(view: ZoomView, from: Box, to: Box): ZoomView {
  if (view.scale <= 1 || from.width <= 0 || from.height <= 0) return fit(view, to)
  return fit({ scale: view.scale, x: (view.x * to.width) / from.width, y: (view.y * to.height) / from.height }, to)
}

/** The identifier after (`delta` 1) or before (-1) `id` in `ids`, going round; the first when `id` is not there. */
export function neighbour(ids: readonly string[], id: string, delta: 1 | -1): string | null {
  if (ids.length === 0) return null
  const at = ids.indexOf(id)
  if (at < 0) return ids[0] ?? null
  return ids[(at + delta + ids.length) % ids.length] ?? null
}

/** `ids` with `id` added, or removed when it was there. */
export function toggleId(ids: readonly string[], id: string): string[] {
  return ids.includes(id) ? ids.filter((x) => x !== id) : [...ids, id]
}
