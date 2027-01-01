// Typed wrappers of the routes that exist in crates/rustnvr-api/src/routes.rs.
// Routes that do not exist yet are documented in API_CONTRACT.md and are not
// called from here: the data layer reports them as unavailable instead.

import { API_BASE, apiGet, apiGetFile, apiSend, apiSendForFile, apiUpload } from './client'
import type {
  BackupActivityView,
  Languages,
  TalkState,
  Sound,
  SoundLibrary,
  SoundPlayed,
  SpeechStatus,
  WhatsNew,
  CaptureSelection,
  CapturesSelected,
  EventSelection,
  Enrolled,
  EnrollRequest,
  EventsDeleted,
  FaceRemoval,
  FaceScanRequest,
  FaceScanResult,
  Person,
  PersonFace,
  UsageView,
  WallSettings,
  AutoBackupInput,
  AutoBackupRun,
  AutoBackupView,
  BackupJob,
  BackupPreview,
  BackupRecovery,
  BackupsView,
  Bookmark,
  BackupRestored,
  RestoreCatalog,
  RestoreOpenInput,
  RestoreRunInput,
  RestoreState,
  CaptureDay,
  CapturePicture,
  ReplayResult,
  AiModel,
  AiProbeResult,
  AiSettings,
  AiTestResult,
  AiView,
  Camera,
  LogEntry,
  LogLevel,
  McpSettings,
  McpSettingsInput,
  CameraInput,
  PtzMove,
  PtzPreset,
  VideoDevice,
  Capabilities,
  CrossingStats,
  Destination,
  DestinationInput,
  DiscoveryScan,
  DiscoveryStreams,
  DiscoveryStreamsInput,
  EventStats,
  ExportResult,
  GeneralSettings,
  GeneralSettingsInput,
  JourneySettings,
  MotionSettings,
  MqttInput,
  MqttView,
  VisionModelsInput,
  VisionModelsView,
  NvrEvent,
  ProbeInput,
  ProbeResult,
  ProtectedRange,
  Recording,
  Storage,
  SystemInfo,
  PowerInfo,
  Timelapse,
  TimelapseRule,
  UpdateStatus,
  VaultCode,
  VaultOriginInput,
  VaultView,
  RcloneProvider,
  RcloneStep,
  RcloneView,
  Webhook,
  WebhookTestResult,
} from '../types/api'

export const getCapabilities = () => apiGet<Capabilities>('/capabilities')
export const getSystem = () => apiGet<SystemInfo>('/system')
export const getPower = () => apiGet<PowerInfo>('/system/power')
/** `PUT /settings/language`: the language of RustNVR itself (`null`: not chosen). */
export const setServerLanguage = (language: string | null) => apiSend<Languages>('PUT', '/settings/language', { language })
export const restartServer = () => apiSend<null>('POST', '/system/restart', {})
export const stopServer = () => apiSend<null>('POST', '/system/stop', {})
export const getCameras = () => apiGet<Camera[]>('/cameras')
// Camera management (only when capabilities.camera_management is true).
export const createCamera = (input: CameraInput) => apiSend<Camera>('POST', '/cameras', input, 20_000)
export const updateCamera = (id: string, input: CameraInput) =>
  apiSend<Camera>('PUT', `/cameras/${encodeURIComponent(id)}`, input, 30_000)
export const deleteCamera = (id: string) => apiSend<null>('DELETE', `/cameras/${encodeURIComponent(id)}`, undefined, 30_000)
// Connection tests wait up to 10 s per RTSP step on the server.
export const probeStream = (input: ProbeInput) => apiSend<ProbeResult>('POST', '/cameras/probe', input, 45_000)
// Cameras on the network: scan (≈ 3 s), then the streams of one camera (ONVIF, else usual paths: up to ≈ 1 min).
export const scanNetwork = (network: string | null) => apiSend<DiscoveryScan>('POST', '/discovery/scan', network ? { network } : {}, 60_000)
export const discoverStreams = (input: DiscoveryStreamsInput) => apiSend<DiscoveryStreams>('POST', '/discovery/streams', input, 120_000)
export const probeCamera = (id: string) =>
  apiSend<ProbeResult>('POST', `/cameras/${encodeURIComponent(id)}/probe`, undefined, 45_000)

// Storage destinations and retention.
export const getDestinations = () => apiGet<Destination[]>('/storage/destinations', 20_000)
export const createDestination = (input: DestinationInput) => apiSend<Destination[]>('POST', '/storage/destinations', input, 20_000)
export const updateDestination = (id: string, input: DestinationInput) =>
  apiSend<Destination[]>('PUT', `/storage/destinations/${encodeURIComponent(id)}`, input, 60_000)
export const deleteDestination = (id: string) =>
  apiSend<Destination[]>('DELETE', `/storage/destinations/${encodeURIComponent(id)}`, undefined, 20_000)

export const getStorage = () => apiGet<Storage>('/storage', 20_000)
export const getRecordings = (id: string, fromMs: number, toMs: number, signal?: AbortSignal) =>
  apiGet<Recording[]>(
    `/cameras/${encodeURIComponent(id)}/recordings?from=${Math.floor(fromMs)}&to=${Math.ceil(toMs)}`,
    20_000,
    signal,
  )

function wsBase(): string {
  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:'
  return `${proto}//${window.location.host}${API_BASE}`
}

/** Event WebSocket on the same origin (ws:// or wss://). */
export const wsUrl = () => `${wsBase()}/ws`

/** Can one talk through this camera (loudspeaker announced, account allowed, nobody talking)? Asks the camera once, then the server remembers it 10 min. */
export const getTalk = (id: string) => apiGet<TalkState>(`/cameras/${encodeURIComponent(id)}/talk`, 20_000)

/** WebSocket that carries the microphone to a camera's loudspeaker (16-bit mono samples at 8 kHz). */
export const talkUrl = (id: string) => `${wsBase()}/cameras/${encodeURIComponent(id)}/talk/ws`

/** Sounds played through the cameras' loudspeakers, and the limits of a new one. */
export const getSounds = () => apiGet<SoundLibrary>('/sounds')

/** Adds a sound from a file (MP3, WAV, OGG… converted by the server) or a recording of the microphone. */
export const uploadSound = (name: string, file: Blob) =>
  apiUpload<Sound>(`/sounds?name=${encodeURIComponent(name)}`, file, 90_000)

export const renameSound = (id: string, name: string) => apiSend<Sound>('PUT', `/sounds/${encodeURIComponent(id)}`, { name })

export const deleteSound = (id: string) => apiSend<null>('DELETE', `/sounds/${encodeURIComponent(id)}`)

/** Address of a sound as a WAV file, to listen to it in the browser. */
export const soundAudioUrl = (id: string) => `${API_BASE}/sounds/${encodeURIComponent(id)}/audio`

/** Plays a sound through a camera's loudspeaker; answers once the camera accepted. */
export const playSound = (camera: string, sound: string) =>
  apiSend<SoundPlayed>('POST', `/cameras/${encodeURIComponent(camera)}/sounds/${encodeURIComponent(sound)}/play`, undefined, 20_000)

/** Stops the sound playing on a camera. */
export const stopSound = (camera: string) => apiSend<null>('POST', `/cameras/${encodeURIComponent(camera)}/sounds/stop`)

/** State of the text to speech (installed, voice, what installing downloads). */
export const getSpeech = () => apiGet<SpeechStatus>('/speech')

/** Starts downloading the text to speech in the background (administrators). */
export const installSpeech = () => apiSend<null>('POST', '/speech/install')

/** Says a text through a camera's loudspeaker; answers once the camera accepted. */
export const sayText = (camera: string, text: string) =>
  apiSend<SoundPlayed>('POST', `/cameras/${encodeURIComponent(camera)}/say`, { text }, 70_000)

export type LiveStream = 'main' | 'sub'

/** Live video WebSocket of a camera (fMP4 fragments for MSE). */
export function liveUrl(id: string, opts: { stream?: LiveStream; transcode?: boolean; audio?: boolean } = {}): string {
  const q = new URLSearchParams()
  if (opts.stream) q.set('stream', opts.stream)
  if (opts.transcode) q.set('transcode', 'h264')
  // The sound, when the camera sends it and records it (not with a conversion).
  if (opts.audio) q.set('audio', '1')
  const qs = q.toString()
  return `${wsBase()}/cameras/${encodeURIComponent(id)}/live${qs ? `?${qs}` : ''}`
}

// Detection events (capabilities.events).
export const getEvents = (q: { camera: string | null; fromMs: number; toMs: number; limit?: number; objects?: string[] | null; zones?: string[] | null; plate?: string | null; person?: string | null }, signal?: AbortSignal) => {
  const p = new URLSearchParams({ from: String(Math.floor(q.fromMs)), to: String(Math.ceil(q.toMs)), limit: String(q.limit ?? 500) })
  if (q.camera) p.set('camera', q.camera)
  // Searched by the server (a month of events), not here.
  if (q.objects?.length) p.set('objects', q.objects.join(','))
  if (q.zones?.length) p.set('zones', q.zones.join(','))
  if (q.plate) p.set('plate', q.plate)
  if (q.person) p.set('person', q.person)
  return apiGet<NvrEvent[]>(`/events?${p.toString()}`, 20_000, signal)
}

/** Corrects or clears the recognized person of an event (administrators). `person` null clears the label. */
export const correctEventPerson = (id: string, person: string | null, enroll = false) =>
  apiSend<NvrEvent>('POST', `/events/${encodeURIComponent(id)}/person`, { person, enroll })

/** How many kept pictures a bulk deletion takes (deletes nothing; administrators). */
export const previewCapturesDeletion = (s: CaptureSelection) => apiSend<CapturesSelected>('POST', '/ai/captures/delete/preview', s, 30_000)
/** Deletes the kept pictures of the selection (administrators). */
export const deleteCaptures = (s: CaptureSelection) => apiSend<CapturesSelected>('POST', '/ai/captures/delete', s, 120_000)

/** How many events a bulk deletion takes (deletes nothing; administrators). */
export const previewEventsDeletion = (s: EventSelection) => apiSend<EventsDeleted>('POST', '/events/delete/preview', s)
/** Deletes the finished events of the selection with their pictures, in one go (administrators). */
export const deleteEvents = (s: EventSelection) => apiSend<EventsDeleted>('POST', '/events/delete', s, 60_000)

// Motion detection settings (capabilities.motion_detection).
export const getMotion = (id: string) => apiGet<MotionSettings>(`/cameras/${encodeURIComponent(id)}/motion`)
export const setMotion = (id: string, settings: MotionSettings) =>
  apiSend<MotionSettings>('PUT', `/cameras/${encodeURIComponent(id)}/motion`, settings, 30_000)

// Journeys between cameras (capabilities.journeys).
export const getJourneySettings = () => apiGet<JourneySettings>('/journeys/settings')
export const setJourneySettings = (settings: JourneySettings) => apiSend<JourneySettings>('PUT', '/journeys/settings', settings, 20_000)
/** One MP4 of a journey, its cameras one after the other (capabilities.export). */
export const exportJourney = (id: string) => apiSend<ExportResult>('POST', `/journeys/${encodeURIComponent(id)}/export`, undefined, 30 * 60_000)

// Daily time-lapses (motion settings `timelapse`).
export const getTimelapses = (id: string) => apiGet<Timelapse[]>(`/cameras/${encodeURIComponent(id)}/timelapses`, 20_000)
export const timelapseUrl = (id: string, day: string) => `${API_BASE}/cameras/${encodeURIComponent(id)}/timelapses/${encodeURIComponent(day)}`
/** Stops the time-lapse of that day if it is on its way, else removes its video. */
export const deleteTimelapse = (id: string, day: string) =>
  apiSend<null>('DELETE', `/cameras/${encodeURIComponent(id)}/timelapses/${encodeURIComponent(day)}`, undefined, 20_000)
export const makeTimelapse = (id: string, day: string) =>
  apiSend<null>('POST', `/cameras/${encodeURIComponent(id)}/timelapses/${encodeURIComponent(day)}`, undefined, 20_000)

// Videos of the time-lapse rules (motion settings `timelapses`), named by period.
const rulePath = (id: string, rule: string) => `/cameras/${encodeURIComponent(id)}/timelapse-rules/${encodeURIComponent(rule)}`
export const getTimelapseRuleVideos = (id: string, rule: string) => apiGet<Timelapse[]>(rulePath(id, rule), 20_000)
export const timelapseRuleUrl = (id: string, rule: string, name: string) => `${API_BASE}${rulePath(id, rule)}/${encodeURIComponent(name)}`
/** Stops that video if it is on its way, else removes it. */
export const deleteTimelapseRuleVideo = (id: string, rule: string, name: string) =>
  apiSend<null>('DELETE', `${rulePath(id, rule)}/${encodeURIComponent(name)}`, undefined, 20_000)
/** Makes a video once with settings of its own (listed as the rule `demande`). */
export const makeTimelapseOnce = (id: string, name: string, rule: TimelapseRule) =>
  apiSend<null>('POST', `/cameras/${encodeURIComponent(id)}/timelapse-once/${encodeURIComponent(name)}`, rule, 20_000)
/** Makes that video now from the days of its period up to yesterday. */
export const makeTimelapseRuleVideo = (id: string, rule: string, name: string) =>
  apiSend<null>('POST', `${rulePath(id, rule)}/${encodeURIComponent(name)}`, undefined, 20_000)

/** Current picture of a camera as a JPEG (capabilities.snapshots); `t` defeats caching. */
export const snapshotUrl = (id: string, t = Date.now()) => `${API_BASE}/cameras/${encodeURIComponent(id)}/snapshot?t=${t}`

// MQTT and Home Assistant (capabilities.mqtt).
export const getMqtt = () => apiGet<MqttView>('/mqtt')
export const setMqtt = (input: MqttInput) => apiSend<MqttView>('PUT', '/mqtt', input, 20_000)

// General settings (capabilities.settings_write).
export const getSettings = () => apiGet<GeneralSettings>('/settings')
export const setSettings = (input: GeneralSettingsInput) => apiSend<GeneralSettings>('PUT', '/settings', input, 120_000)

// Accounts and sessions.
export interface AuthUser {
  username: string | null
  role: 'admin' | 'viewer'
  /** Cameras this account sees (null: all of them; always null for an administrator). */
  cameras?: string[] | null
  /** Signed in with a read-only API token. */
  read_only?: boolean
}
export interface AuthStatus {
  /** Authentication is required. */
  required: boolean
  /** Accounts can be managed (database available). */
  accounts: boolean
  /** No account yet: the first administrator can be created. */
  setup: boolean
  user: AuthUser | null
}
export interface UserAccount {
  username: string
  role: 'admin' | 'viewer'
  created_ms: number
  /** Cameras a viewer sees (null: all of them). */
  cameras: string[] | null
  /** The two-step login is on. */
  totp: boolean
  /** May talk through the cameras (viewers; administrators always may). */
  talk: boolean
}
/** Two-step login of the signed-in account. */
export interface TotpStatus {
  enabled: boolean
  /** Recovery codes not used yet. */
  recovery_codes_left: number
}
/** A secret to scan, active once a first code confirms it. */
export interface TotpSetup {
  secret: string
  uri: string
  /** QR code of `uri`, as SVG. */
  qr_svg: string
}
/** An API token of the signed-in account; `token` only in the answer that creates it. */
export interface ApiToken {
  id: number
  name: string
  read_only: boolean
  created_ms: number
  last_used_ms: number | null
  token?: string
}
/** A line of the activity log of the accounts (`GET /audit`, administrators). */
export interface AuditEntry {
  id: number
  at_ms: number
  /** Account (null: none known). */
  username: string | null
  /** Address of the client. */
  client: string
  /** `login`, `login_failed`, `METHOD /path` of a request, or `mcp:<tool>` for an MCP tool that acted. */
  action: string
  /** HTTP status of the answer. */
  status: number
}
export const getAuthStatus = () => apiGet<AuthStatus>('/auth/status')
/** `code`: of the authenticator app, or a recovery code, for an account with a two-step login (error `totp_required` without it). */
export const login = (username: string, password: string, code?: string) => apiSend<AuthUser>('POST', '/auth/login', code ? { username, password, code } : { username, password }, 30_000)
export const logout = () => apiSend<null>('POST', '/auth/logout')
export const setupAdmin = (username: string, password: string) => apiSend<AuthUser>('POST', '/auth/setup', { username, password }, 30_000)
/** Ends the sessions of the account; `revokeTokens`: revokes its API tokens too. */
export const changePassword = (current: string, next: string, revokeTokens: boolean) =>
  apiSend<null>('PUT', '/auth/password', { current, new: next, revoke_tokens: revokeTokens }, 30_000)
export const getUsers = () => apiGet<UserAccount[]>('/users')
export const createUser = (username: string, password: string, role: 'admin' | 'viewer') => apiSend<null>('POST', '/users', { username, password, role }, 30_000)
/** `cameras`: the cameras a viewer sees (null: all of them); `talk`: a viewer may talk through the cameras; `revoke_tokens`: with a new password, revokes the API tokens of the account too (absent: yes). */
export const updateUser = (name: string, change: { password?: string; revoke_tokens?: boolean; role?: 'admin' | 'viewer'; cameras?: string[] | null; talk?: boolean }) =>
  apiSend<null>('PUT', `/users/${encodeURIComponent(name)}`, change, 30_000)
/** Activity log, newest first; `before`: the id of the last line received, for the next page. */
export const getAudit = (q: { before?: number; limit?: number; action?: string } = {}) => {
  const p = new URLSearchParams()
  if (q.before != null) p.set('before', String(q.before))
  if (q.limit != null) p.set('limit', String(q.limit))
  if (q.action) p.set('action', q.action)
  const query = p.toString()
  return apiGet<AuditEntry[]>(`/audit${query ? `?${query}` : ''}`)
}
/** Resource use over a period (minutes kept 7 days). */
export const getUsage = (period: '1h' | '24h' | '7d') => apiGet<UsageView>(`/usage?period=${period}`)
export const deleteUser = (name: string) => apiSend<null>('DELETE', `/users/${encodeURIComponent(name)}`)
/** Turns the two-step login of an account off (administrators: lost phone). */
export const removeUserTotp = (name: string) => apiSend<null>('DELETE', `/users/${encodeURIComponent(name)}/totp`)
export const getTotp = () => apiGet<TotpStatus>('/auth/totp')
export const setupTotp = () => apiSend<TotpSetup>('POST', '/auth/totp/setup', {})
/** The first code of the app turns it on; the recovery codes are given once, here. */
export const enableTotp = (code: string) => apiSend<{ recovery_codes: string[] }>('POST', '/auth/totp/enable', { code })
export const disableTotp = (password: string) => apiSend<null>('POST', '/auth/totp/disable', { password }, 30_000)
export const getTokens = () => apiGet<ApiToken[]>('/auth/tokens')
export const createToken = (name: string, readOnly: boolean) => apiSend<ApiToken>('POST', '/auth/tokens', { name, read_only: readOnly })
export const deleteToken = (id: number) => apiSend<null>('DELETE', `/auth/tokens/${id}`)

// Sound recording of a camera (camera_management).
export const setDetectionPaused = (paused: boolean) => apiSend<{ paused: boolean }>('PUT', '/detection/pause', { paused }, 30_000)
/** Maker, model, firmware and serial number of a camera (ONVIF); null fields: not given. */
export interface CameraDevice {
  manufacturer: string | null
  model: string | null
  firmware: string | null
  serial: string | null
  hardware: string | null
}
/** The record of a camera, as last read (`refresh`: read again from the camera). */
export const getCameraDevice = (id: string, refresh = false) => apiGet<CameraDevice>(`/cameras/${encodeURIComponent(id)}/device${refresh ? '?refresh=1' : ''}`, 20_000)
/** A detection topic of a camera (ONVIF events). */
export interface OnvifDetection {
  /** Without prefixes (`RuleEngine/MyRuleDetector/PeopleDetect`). */
  topic: string
  /** `motion`, `motion_alarm`, `person`, `vehicle`, `animal`, `face`, `visitor`, `package` or `other`. */
  kind: string
  /** Listed by the camera; false: sent without being listed. */
  announced: boolean
  /** State sent when read; null: none sent. */
  state: boolean | null
}
/** What a camera detects itself (ONVIF events), as last read. */
export interface OnvifDetections {
  read_ms: number
  detections: OnvifDetection[]
  /** Other topics (settings changed, storage…), not shown. */
  other_topics: number
  /** The subscription that turns the chosen detections into events; null while none is chosen (or the camera is paused). Absent: an older server. */
  listening?: OnvifListening | null
}
/** RustNVR's subscription to the events of a camera. */
export interface OnvifListening {
  /** Subscribed, receiving the events. */
  connected: boolean
  /** Since when it is in this state. */
  since_ms: number
  /** Why it is not connected (it tries again). */
  error: string | null
  /** The chosen detections active now (topics). */
  active: string[]
}
/** What the camera detects itself, as last read (`refresh`: read again from the camera, a few seconds). */
export const getOnvifDetections = (id: string, refresh = false) =>
  apiGet<OnvifDetections>(`/cameras/${encodeURIComponent(id)}/onvif/detections${refresh ? '?refresh=1' : ''}`, 30_000)
/** Restarts the camera itself through ONVIF; what the camera answered. */
/** The photo the camera gives through ONVIF, masks applied (`camera_photo`). */
export const getCameraPhoto = (id: string, width?: number) => apiGetFile(`/cameras/${encodeURIComponent(id)}/photo${width === undefined ? '' : `?width=${width}`}`, 30_000)
export const rebootCamera = (id: string) => apiSend<{ message: string }>('POST', `/cameras/${encodeURIComponent(id)}/reboot`, {}, 30_000)
/** Pauses a camera until it is resumed or RustNVR restarts (never stored). */
/** Order of the cameras kept on the server (empty: the configuration's order). */
/** Order of the cameras and those left out of the overview (`hidden` absent: an older server). */
export const getCameraOrder = (signal?: AbortSignal) => apiGet<{ cameras: string[]; hidden?: string[] }>('/camera-order', undefined, signal)
/** `hidden` absent: unchanged. */
export const setCameraOrder = (cameras: string[], hidden?: string[]) => apiSend<void>('PUT', '/camera-order', hidden ? { cameras, hidden } : { cameras })
/** Settings of the video wall, the same on every device. */
export const getWall = (signal?: AbortSignal) => apiGet<WallSettings>('/wall', undefined, signal)
export const setWall = (wall: WallSettings) => apiSend<WallSettings>('PUT', '/wall', wall)
export const setCameraPaused = (id: string, paused: boolean) => apiSend<Camera>('PUT', `/cameras/${encodeURIComponent(id)}/pause`, { paused }, 30_000)
export const setAudio = (id: string, enabled: boolean) => apiSend<Camera>('PUT', `/cameras/${encodeURIComponent(id)}/audio`, { enabled }, 30_000)

// Object recognition settings (capabilities.settings_write).
export const getAi = () => apiGet<AiView>('/ai')
export const setAi = (settings: AiSettings) => apiSend<AiView>('PUT', '/ai', settings, 60_000)
export const testAi = (camera: string) => apiSend<AiTestResult>('POST', `/ai/test?camera=${encodeURIComponent(camera)}`, {}, 60_000)
// Models of a vision service (Ollama, OpenAI-compatible, Claude), not stored.
export const visionModels = (input: VisionModelsInput) => apiSend<VisionModelsView>('POST', '/ai/vision/models', input, 30_000)
export const probeAi = (url: string, apiKeyEnv: string | null) => apiSend<AiProbeResult>('POST', '/ai/probe', { url, api_key_env: apiKeyEnv }, 45_000)
// Downloads a model of the built-in recognition (checked by its SHA-256) on the server.
export const downloadAiModel = (id: string) => apiSend<AiModel>('POST', `/ai/models/${encodeURIComponent(id)}`, {}, 31 * 60_000)

// Recent log messages (administrators).
export const getLogs = (q: { since: number; level: LogLevel; camera?: string; limit?: number }) => {
  const p = new URLSearchParams({ since: String(q.since), level: q.level, limit: String(q.limit ?? 500) })
  if (q.camera) p.set('camera', q.camera)
  return apiGet<{ entries: LogEntry[]; last_seq: number }>(`/logs?${p}`)
}

// Extract of the recordings as one MP4 file (capabilities.export). Preparing
// it can take a while (a conversion to H.264 above all).
export const exportClip = (id: string, q: { fromMs: number; toMs: number; h264: boolean }) =>
  apiSend<ExportResult>('POST', `/cameras/${encodeURIComponent(id)}/export`, { from_ms: Math.floor(q.fromMs), to_ms: Math.ceil(q.toMs), h264: q.h264 }, 30 * 60_000)

// New versions published on the watched repository (Gitea, Forgejo, GitHub).
export const getUpdates = () => apiGet<UpdateStatus>('/updates')
export const getWhatsNew = (lang: string, seen: string | null) =>
  apiGet<WhatsNew>(`/whats-new?${new URLSearchParams({ lang, ...(seen ? { seen } : {}) })}`)
export const markWhatsNewSeen = () => apiSend<void>('POST', '/whats-new/seen')
export const checkUpdates = () => apiSend<UpdateStatus>('POST', '/updates/check', {}, 30_000)
export const setUpdates = (check: boolean) => apiSend<UpdateStatus>('PUT', '/updates', { check }, 30_000)
/** Asks root to install `version` (a tag, as `latest`); only when `can_install`. */
export const installUpdate = (version: string) => apiSend<UpdateStatus>('POST', '/updates/install', { version }, 30_000)

// Bookmarks on the timeline (capabilities.bookmarks).
export const getBookmarks = (fromMs: number, toMs: number, signal?: AbortSignal) =>
  apiGet<Bookmark[]>(`/bookmarks?from=${Math.floor(fromMs)}&to=${Math.ceil(toMs)}`, undefined, signal)
export const addBookmark = (q: { camera: string; atMs: number; note: string }) =>
  apiSend<Bookmark>('POST', '/bookmarks', { camera: q.camera, at_ms: Math.round(q.atMs), note: q.note })
export const deleteBookmark = (id: number) => apiSend<null>('DELETE', `/bookmarks/${id}`)

// Protected recordings (capabilities.protect): kept whatever the retention.
export const getProtected = () => apiGet<ProtectedRange[]>('/protected')
export const protectRange = (q: { camera: string; startMs: number; endMs: number; note: string }) =>
  apiSend<ProtectedRange>('POST', '/protected', { camera: q.camera, start_ms: Math.floor(q.startMs), end_ms: Math.ceil(q.endMs), note: q.note })
export const unprotectRange = (id: number) => apiSend<null>('DELETE', `/protected/${id}`)

// Webhooks (administrators only: addresses may carry tokens).
export const getMcpSettings = () => apiGet<McpSettings>('/mcp/settings')
export const setMcpSettings = (settings: McpSettingsInput) => apiSend<McpSettings>('PUT', '/mcp/settings', settings)
export const getWebhooks = () => apiGet<Webhook[]>('/webhooks')
export const setWebhooks = (hooks: Webhook[]) => apiSend<Webhook[]>('PUT', '/webhooks', hooks)
export const testWebhook = (hook: Webhook) => apiSend<WebhookTestResult>('POST', '/webhooks/test', hook, 30_000)

// Activity statistics (capabilities.events).
export const getEventStats = (days: 7 | 30) => apiGet<EventStats>(`/events/stats?days=${days}`)
export const getCrossings = (days: 7 | 30) => apiGet<CrossingStats>(`/crossings?days=${days}`)

// Backup of the configuration (administrators). Argon2 makes them take a moment.
export const createBackup = (passphrase: string) => apiSendForFile('/backup', { passphrase }, 60_000)
export const inspectBackup = (data: string, passphrase: string) => apiSend<BackupPreview>('POST', '/backup/inspect', { data, passphrase }, 60_000)
export const restoreBackup = (data: string, passphrase: string, files: string[], motion: boolean) =>
  apiSend<BackupRestored>('POST', '/backup/restore', { data, passphrase, files, motion }, 60_000)
// Automatic backups: a share may take a moment to answer.
export const getAutoBackup = () => apiGet<AutoBackupView>('/backup/auto', 70_000)
export const setAutoBackup = (input: AutoBackupInput) => apiSend<AutoBackupView>('PUT', '/backup/auto', input, 70_000)
export const runAutoBackup = () => apiSend<AutoBackupRun>('POST', '/backup/auto/run', undefined, 120_000)
// Backup jobs: a share may take a moment to answer.
const job = (id: string) => `/backups/jobs/${encodeURIComponent(id)}`
export const getBackups = () => apiGet<BackupsView>('/backups', 70_000)
export const getBackupActivity = (since: string, rclone: number) =>
  apiGet<BackupActivityView>(`/backups/activity?since=${encodeURIComponent(since)}&rclone=${rclone}`, 10_000)
export const setBackupSettings = (origin: string, passphrase?: string) =>
  apiSend<BackupsView>('PUT', '/backups/settings', { origin, ...(passphrase ? { passphrase } : {}) }, 70_000)
export const createBackupJob = (input: BackupJob) => apiSend<BackupsView>('POST', '/backups/jobs', input, 70_000)
export const updateBackupJob = (id: string, input: BackupJob) => apiSend<BackupsView>('PUT', job(id), input, 70_000)
export const deleteBackupJob = (id: string) => apiSend<BackupsView>('DELETE', job(id), undefined, 70_000)
export const runBackupJob = (id: string) => apiSend<BackupsView>('POST', `${job(id)}/run`, undefined, 70_000)
export const confirmBackupDeletes = (id: string) => apiSend<BackupsView>('POST', `${job(id)}/confirm-deletes`, undefined, 70_000)
export const testBackupJob = (id: string) => apiSend<{ ok: boolean; target: string }>('POST', `${job(id)}/test`, undefined, 90_000)
export const getRecoverySheet = (passphrase: string) => apiSend<BackupRecovery>('POST', '/backups/recovery', { passphrase }, 30_000)
export const verifyBackupJob = (id: string) => apiSend<BackupsView>('POST', `${job(id)}/verify`, undefined, 70_000)
// Restoring (administrators): opening a backup reads its whole list, Argon2 opens its key.
export const openRestore = (input: RestoreOpenInput) => apiSend<RestoreCatalog>('POST', '/restore/open', input, 130_000)
export const inspectRestoreConfig = (path: string) => apiSend<BackupPreview>('POST', '/restore/config/inspect', { path }, 60_000)
export const applyRestoreConfig = (path: string, files: string[], motion: boolean) =>
  apiSend<BackupRestored>('POST', '/restore/config/apply', { path, files, motion }, 60_000)
export const runRestore = (input: RestoreRunInput) => apiSend<RestoreState>('POST', '/restore/run', input, 70_000)
export const getRestoreState = () => apiGet<RestoreState>('/restore/status')
export const cancelRestore = () => apiSend<RestoreState>('POST', '/restore/cancel')
export const closeRestore = () => apiSend<RestoreState>('POST', '/restore/close')
// Online services of rclone (administrators): rclone answers within its 30 s.
const rcloneRemote = (name: string) => `/rclone/remotes/${encodeURIComponent(name)}`
export const getRclone = () => apiGet<RcloneView>('/rclone', 45_000)
/** Asks root to install rclone (installation made by install.sh): `GET /rclone` follows it. */
export const installRclone = () => apiSend<RcloneView>('POST', '/rclone/install', undefined, 45_000)
export const getRcloneProviders = () => apiGet<RcloneProvider[]>('/rclone/providers', 45_000)
export const createRcloneRemote = (name: string, type: string) => apiSend<RcloneStep>('POST', '/rclone/remotes', { name, type }, 70_000)
/** `keep`: an empty `result` keeps the secret set already (refused when RustNVR no longer knows it). */
export const answerRclone = (name: string, state: string, result: string, keep = false) =>
  apiSend<RcloneStep>('POST', `${rcloneRemote(name)}/answer`, { state, result, keep }, 70_000)
/** Modifies a service: its current values proposed, secrets kept, the connection offered again. */
export const editRcloneRemote = (name: string) => apiSend<RcloneStep>('POST', `${rcloneRemote(name)}/edit`, undefined, 70_000)
export const deleteRcloneRemote = (name: string) => apiSend<RcloneView>('DELETE', rcloneRemote(name), undefined, 45_000)
export const testRcloneRemote = (name: string) => apiSend<{ type: string; free_bytes: number | null }>('POST', `${rcloneRemote(name)}/test`, undefined, 70_000)
export const startRcloneAuthorize = (name: string) => apiSend<{ url: string }>('POST', `${rcloneRemote(name)}/authorize`, undefined, 45_000)
export const finishRcloneAuthorize = (name: string, state: string, address: string) =>
  apiSend<RcloneStep>('POST', `${rcloneRemote(name)}/authorize/finish`, { state, address }, 130_000)
export const cancelRcloneAuthorize = (name: string) => apiSend<void>('DELETE', `${rcloneRemote(name)}/authorize`, undefined, 15_000)
// Receiving the backups of other RustNVR (administrators).
const vaultOrigin = (id: string) => `/vault/origins/${encodeURIComponent(id)}`
export const getVault = () => apiGet<VaultView>('/vault', 30_000)
export const setVault = (enabled: boolean, dir: string | null) => apiSend<VaultView>('PUT', '/vault', { enabled, dir }, 30_000)
export const createVaultOrigin = (input: VaultOriginInput) => apiSend<VaultView & VaultCode>('POST', '/vault/origins', input, 30_000)
export const updateVaultOrigin = (id: string, input: VaultOriginInput) => apiSend<VaultView>('PUT', vaultOrigin(id), { ...input, id: undefined }, 30_000)
export const newVaultCode = (id: string) => apiSend<VaultCode>('POST', `${vaultOrigin(id)}/code`, undefined, 30_000)
export const deleteVaultOrigin = (id: string, files: boolean) => apiSend<VaultView>('DELETE', `${vaultOrigin(id)}?files=${files}`, undefined, 60_000)
export const resetPresence = (camera: string, line: string) =>
  apiSend<null>('POST', `/cameras/${encodeURIComponent(camera)}/presence/reset`, { line })

// Kept pictures of the object recognition and its replay on them.
export const getCaptureDays = () => apiGet<CaptureDay[]>('/ai/captures')
export const captureUrl = (camera: string, day: string, file: string) =>
  `${API_BASE}/ai/captures/${encodeURIComponent(camera)}/${encodeURIComponent(day)}/${encodeURIComponent(file)}`
export const deleteCaptureDay = (camera: string, day: string) =>
  apiSend<{ deleted: number }>('DELETE', `/ai/captures/${encodeURIComponent(camera)}/${encodeURIComponent(day)}`)
export const deleteCapture = (camera: string, day: string, file: string) =>
  apiSend<{ deleted: number }>('DELETE', `/ai/captures/${encodeURIComponent(camera)}/${encodeURIComponent(day)}/${encodeURIComponent(file)}`)
// Up to 200 pictures, about 0.5 s each with CodeProject.AI on a processor;
// one picture (`file`) with YOLOX-x takes a few seconds.
export const replayCaptures = (camera: string, day: string, file?: string) =>
  apiSend<ReplayResult>('POST', '/ai/replay', file ? { camera, day, file } : { camera, day }, file ? 60_000 : 300_000)
export const getCapturePictures = (camera: string, day: string) =>
  apiGet<CapturePicture[]>(`/ai/captures/${encodeURIComponent(camera)}/${encodeURIComponent(day)}`)

// Built-in face recognition (YuNet + SFace): scan the kept pictures of a
// period for faces and group the ones that look alike. Can be long on a wide
// period (one core, ~30 ms a face), so a generous timeout.
export const scanFaces = (req: FaceScanRequest) =>
  apiSend<FaceScanResult>('POST', '/ai/faces/scan', req, 10 * 60_000)
// Enrolled people (administrators; biometric data).
export const getPeople = () => apiGet<Person[]>('/ai/faces/people')
export const getPersonFaces = (id: number) => apiGet<PersonFace[]>(`/ai/faces/people/${id}`)
export const enrollFaces = (req: EnrollRequest) => apiSend<Enrolled>('POST', '/ai/faces/people', req, 5 * 60_000)
export const renamePerson = (id: number, name: string) => apiSend<null>('PUT', `/ai/faces/people/${id}`, { name })
export const deletePerson = (id: number, forgetEvents: boolean) =>
  apiSend<FaceRemoval>('DELETE', `/ai/faces/people/${id}?forget_events=${forgetEvents}`)
export const deleteFace = (id: number) => apiSend<FaceRemoval>('DELETE', `/ai/faces/faces/${id}`)
export const faceThumbUrl = (faceId: string | number) => `${API_BASE}/ai/faces/thumb/${encodeURIComponent(String(faceId))}`

// Motorised cameras (ONVIF PTZ, capabilities.ptz and camera.ptz). Moves and
// presets are administrator writes; a move lasts until stop (10 s at most).
const ptzPath = (camera: string) => `/cameras/${encodeURIComponent(camera)}/ptz`
export const getPtz = (camera: string) => apiGet<{ presets: PtzPreset[] }>(ptzPath(camera))
export const ptzMove = (camera: string, move: PtzMove) => apiSend<null>('POST', `${ptzPath(camera)}/move`, move)
export const ptzStop = (camera: string) => apiSend<null>('POST', `${ptzPath(camera)}/stop`, {})
export const ptzGoto = (camera: string, token: string) =>
  apiSend<null>('POST', `${ptzPath(camera)}/presets/${encodeURIComponent(token)}/goto`, {})
export const ptzSavePreset = (camera: string, name: string) => apiSend<null>('POST', `${ptzPath(camera)}/presets`, { name })
export const ptzDeletePreset = (camera: string, token: string) =>
  apiSend<null>('DELETE', `${ptzPath(camera)}/presets/${encodeURIComponent(token)}`)

// Video devices of the machine (USB webcams), for the camera form
// (capabilities.usb_cameras). FFmpeg reads their formats: a few seconds.
export const getVideoDevices = () => apiGet<{ devices: VideoDevice[] }>('/devices/video', 30_000)
// Live preview of a webcam in the camera form (a minute, motion JPEG).
export const usbPreview = (usb: NonNullable<CameraInput['usb']>) =>
  apiSend<{ preview: string }>('POST', '/cameras/usb/preview', usb, 30_000)

// Deleting by hand (administrators): a recording (its `url` from
// `GET /cameras/{id}/recordings`), an event with or without the recordings
// it is in. 409 for a protected recording or an event still going on.
export const deleteRecording = (url: string) => apiSend<void>('DELETE', url.slice(url.indexOf('/api/v1') + '/api/v1'.length))
// The vision model describes an event now, from its thumbnail (administrators).
export const describeEvent = (id: string) => apiSend<NvrEvent>('POST', `/events/${encodeURIComponent(id)}/describe`, undefined, 330_000)
export const deleteEvent = (id: string, video: boolean) =>
  apiSend<{ recordings_deleted: number; recordings_protected: number }>('DELETE', `/events/${encodeURIComponent(id)}${video ? '?video=true' : ''}`)
