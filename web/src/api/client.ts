// Centralized HTTP client for /api/v1: timeouts, typed errors, JSON decoding.
// Every API call goes through `apiGet`; components never call fetch directly.

import type { ApiErrorBody } from '../types/api'
import { BASE_PATH } from '../lib/build'
import { t } from '../lib/i18n'

export const API_BASE = `${BASE_PATH}/api/v1`
const DEFAULT_TIMEOUT_MS = 10_000

/** Dispatched on `window` when the server answers 401 (session over). */
export const UNAUTHORIZED_EVENT = 'rustnvr:unauthorized'

export type ApiErrorKind = 'http' | 'auth' | 'timeout' | 'network' | 'unavailable' | 'decode'

/** Every failure of an API call. `kind` drives how the interface reports it. */
export class ApiError extends Error {
  readonly kind: ApiErrorKind
  readonly status: number | null
  readonly code: string | null

  constructor(kind: ApiErrorKind, message: string, status: number | null = null, code: string | null = null) {
    super(message)
    this.name = 'ApiError'
    this.kind = kind
    this.status = status
    this.code = code
  }
}

/** Thrown for features the backend does not implement yet (see API_CONTRACT.md). */
export class UnavailableError extends ApiError {
  readonly route: string
  constructor(route: string, message: string) {
    super('unavailable', message)
    this.route = route
  }
}

export function apiGet<T>(path: string, timeoutMs = DEFAULT_TIMEOUT_MS, signal?: AbortSignal): Promise<T> {
  return apiRequest<T>('GET', path, undefined, timeoutMs, signal)
}

/** POST/PUT/DELETE with a JSON body. Resolves to `null` for answers without a body. */
export function apiSend<T>(method: 'POST' | 'PUT' | 'DELETE', path: string, body?: unknown, timeoutMs = DEFAULT_TIMEOUT_MS): Promise<T> {
  return apiRequest<T>(method, path, body, timeoutMs)
}

/** POST of a file as the body itself (its type as `Content-Type`); answered in JSON. */
export function apiUpload<T>(path: string, file: Blob, timeoutMs = DEFAULT_TIMEOUT_MS): Promise<T> {
  return apiRequest<T>('POST', path, file, timeoutMs)
}

/** GET answered by a file (a picture…); errors are JSON as usual. */
export function apiGetFile(path: string, timeoutMs = DEFAULT_TIMEOUT_MS): Promise<Blob> {
  return apiRequest<Blob>('GET', path, undefined, timeoutMs, undefined, true)
}

/** POST with a JSON body, answered by a file (errors are JSON as usual). */
export function apiSendForFile(path: string, body: unknown, timeoutMs = DEFAULT_TIMEOUT_MS): Promise<Blob> {
  return apiRequest<Blob>('POST', path, body, timeoutMs, undefined, true)
}

async function apiRequest<T>(method: string, path: string, body: unknown, timeoutMs: number, signal?: AbortSignal, file = false): Promise<T> {
  const controller = new AbortController()
  const timer = window.setTimeout(() => controller.abort('timeout'), timeoutMs)
  const onAbort = () => controller.abort('cancelled')
  signal?.addEventListener('abort', onAbort, { once: true })
  let response: Response
  try {
    // A file goes as it is, with its own type (`apiUpload`); anything else as JSON.
    const raw = body instanceof Blob
    response = await fetch(API_BASE + path, {
      method,
      signal: controller.signal,
      headers:
        body === undefined
          ? { Accept: 'application/json' }
          : { Accept: 'application/json', 'Content-Type': raw ? body.type || 'application/octet-stream' : 'application/json' },
      body: body === undefined ? undefined : raw ? body : JSON.stringify(body),
      credentials: 'same-origin',
    })
  } catch (e) {
    if (controller.signal.aborted && controller.signal.reason === 'timeout') {
      throw new ApiError('timeout', t('client.theServerDidNotAnswer', { timeoutMs: timeoutMs / 1000 }))
    }
    if (signal?.aborted) throw e
    throw new ApiError('network', t('client.rustNVRServerUnreachable'))
  } finally {
    window.clearTimeout(timer)
    signal?.removeEventListener('abort', onAbort)
  }

  if (!response.ok) {
    // A 401 outside the login routes means the session ended: the login
    // page takes over. Login routes report their own message below.
    if (response.status === 401 && !path.startsWith('/auth/')) {
      window.dispatchEvent(new Event(UNAUTHORIZED_EVENT))
      throw new ApiError('auth', t('common.signInRequired'), 401)
    }
    let code: string | null = null
    let message = t('client.hTTPErrorStatus', { status: response.status })
    try {
      const body = (await response.json()) as ApiErrorBody
      code = body.error.code
      message = body.error.message
    } catch {
      // Not a JSON error body: RustNVR always explains a refusal, so a bare
      // 403 / 405 comes from something in front of it (reverse proxy, web
      // application firewall blocking PUT or DELETE). Other statuses keep
      // the generic message.
      if (response.status === 403 || response.status === 405) {
        message = t('client.refusedBeforeReachingRustNVRHTTP', { status: response.status })
      }
    }
    throw new ApiError('http', message, response.status, code)
  }
  if (response.status === 204) return null as T
  if (file) return (await response.blob()) as T
  try {
    // An answer without a body (201 of `POST /users`, for instance) is `null`.
    const text = await response.text()
    return (text.trim() === '' ? null : JSON.parse(text)) as T
  } catch {
    throw new ApiError('decode', t('client.unreadableServerAnswer'), response.status)
  }
}

/** Human-readable description of any error, for ErrorState. */
export function describeError(e: unknown): string {
  if (e instanceof ApiError) return e.message
  if (e instanceof Error) return e.message
  return String(e)
}
