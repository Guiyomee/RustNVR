// Mirror of crates/rustnvr-api/src/dto.rs (API v1). Change both together and
// update API_CONTRACT.md. Times are Unix milliseconds (UTC).
import type { ActivityEntry, ActivityItem, RcloneLine } from '../lib/activity'

export interface Capabilities {
  api_version: number
  live_video: boolean
  live_transcode: boolean
  /** Finding cameras on the network (`POST /discovery/scan`, `/discovery/streams`). */
  discovery?: boolean
  live_webrtc: boolean
  snapshots: boolean
  events: boolean
  motion_detection: boolean
  camera_management: boolean
  camera_probe: boolean
  recordings: boolean
  export: boolean
  protect: boolean
  /** Bookmarks on the timeline (`/bookmarks`). */
  bookmarks: boolean
  /** Journeys between cameras (`/journeys`). */
  journeys: boolean
  retention: boolean
  settings_write: boolean
  mqtt: boolean
  ai: boolean
  users: boolean
  /** Backup and restore of the configuration (`/backup`). */
  backup: boolean
  /** Backup jobs (`/backups`): recordings, pictures, database and configuration copied to a folder or an S3 bucket. */
  backup_jobs?: boolean
  /** Restoring from a backup (`/restore`): configuration, database, recordings, pictures. */
  restore?: boolean
  /** rclone works on the server: backups to online services (Google Drive, OneDrive…) configured from the interface (`/rclone`). */
  rclone?: boolean
  /** Backups of other RustNVR are received (`/vault`); their videos are read-only cameras. */
  vault?: boolean
  /** Pan, tilt, zoom and presets of motorised cameras (`/cameras/{id}/ptz`), for cameras with `ptz`. */
  ptz?: boolean
  /** Talking through the cameras' loudspeakers (ONVIF backchannel); `/cameras/{id}/talk` tells whether a camera has one. */
  talk?: boolean
  /** The activity log of the accounts is kept (`/audit`, administrators). */
  audit?: boolean
  /** Resource use over time is kept (`/usage`, 7 days). */
  usage?: boolean
  /** USB webcams (V4L2) can be added as cameras (`usb` in the camera input, `/devices/video` lists them). */
  usb_cameras?: boolean
  /** Stop and restart from Paramètres → Système (`/system/power`, `/system/restart`, `/system/stop`). */
  power?: boolean
  /** Port of the RTSP republication (`rtsp://host:port/<camera>`, `/<camera>/sub`), while it is served. */
  restream_port?: number | null
  /** The republication only listens on the server itself (127.0.0.1). */
  restream_local_only?: boolean
  /** The MCP server for AI assistants answers on `POST /mcp`. */
  mcp?: boolean
  /** The MCP server can be turned on here (accounts, hence a database): `/mcp/settings`. */
  mcp_available?: boolean
}

/** Highest level of the MCP tools: read, act, administer. */
export type McpLevel = 'read' | 'act' | 'admin'

/** An MCP tool, as `GET /mcp/settings` lists it. */
export interface McpTool {
  name: string
  title: string
  level: McpLevel
  /** Removes or restarts something. */
  destructive: boolean
}

/** Settings of the MCP server (`GET` / `PUT /mcp/settings`, administrators). */
export interface McpSettings {
  enabled: boolean
  level: McpLevel
  disabled_tools: string[]
  /** Largest side of the pictures returned, 256 to 1920 pixels. */
  max_image_px: number
  /** The server can run here (database and accounts). */
  available: boolean
  /** Protocol versions served, newest first. */
  protocol_versions: string[]
  tools: McpTool[]
}

/** Body of `PUT /mcp/settings`. */
export type McpSettingsInput = Pick<McpSettings, 'enabled' | 'level' | 'disabled_tools' | 'max_image_px'>

export type CapabilityKey = Exclude<keyof Capabilities, 'api_version' | 'restream_port' | 'restream_local_only'>

/** `GET /system/power`: what runs RustNVR, and why a button cannot be used (null: it can). */
export interface PowerInfo {
  manager: 'systemd' | 'home_assistant' | 'docker' | 'none'
  restart_unavailable: string | null
  stop_unavailable: string | null
}

export interface SystemInfo {
  version: string
  started_at_ms: number
  uptime_seconds: number
  auth_enabled: boolean
  user: string | null
  cpu_percent: number | null
  cpu_history: number[]
  /** Processor cores RustNVR may use (absent from an older server). */
  cores?: number
  memory_total_bytes: number | null
  memory_used_bytes: number | null
  process_cpu_percent: number | null
  process_rss_bytes: number | null
  /** RustNVR with the FFmpeg processes it starts, in % of one core (basis of `docker stats`). */
  service_cpu_percent?: number | null
  /** RustNVR with FFmpeg: memory in use (in a container, the `docker stats` figure). */
  service_memory_bytes?: number | null
  service_memory_limit_bytes?: number | null
  /** What `service_*` measured. */
  service_scope?: 'container' | 'service' | 'processes' | null
  cameras_total: number
  cameras_enabled: number
  cameras_online: number
  /** Storage destinations short of space (names). */
  low_space: string[]
  /** Storage destinations that cannot be used (share not mounted, not writable, not answering). */
  storage_problems?: StorageProblem[]
  /** The executable was replaced on disk (update installed): restart the server. */
  restart_needed: boolean
  /** A configuration backup was restored: restart the server to use it. */
  config_restored?: boolean
  /** Backup jobs in alert (Settings → Backup): name, why. */
  backup_problems?: StorageProblem[]
  /** A newer version was published on the watched repository. */
  update_available: string | null
  /** Graphics cards of the machine (Linux). */
  gpus?: Gpu[]
  /** H.264 conversions on the graphics card. */
  hwaccel?: HwAccel
  /** Traffic of the network interface of the default route; null without one (absent from an older server). */
  network?: NetworkInfo | null
}

/** Bit rates of the network interface of the default route (the machine, or the container under Docker), over the last 2 s. */
export interface NetworkInfo {
  interface: string
  /** Received, kbit/s. */
  rx_kbps: number
  /** Sent, kbit/s. */
  tx_kbps: number
}

/** State of the H.264 conversions on the graphics card (`live.hwaccel`). */
export interface HwAccel {
  mode: 'auto' | 'off'
  /** `testing`: test conversion running; `no_card`: no NVIDIA/Intel/AMD card usable; `failed`: see `detail`. */
  state: 'off' | 'testing' | 'active' | 'no_card' | 'failed'
  /** `nvenc` (NVIDIA) or `vaapi` (Intel, AMD), when active. */
  api?: 'nvenc' | 'vaapi' | null
  card: string | null
  /** VAAPI render node (null for NVENC). */
  device: string | null
  /** VAAPI driver chosen by name (`iHD`, `i965`), null for the default one. */
  driver: string | null
  /** The VAAPI driver offers constant QP only: live at a constant quality, no bit rate cap. */
  constant_qp?: boolean
  /** Why the test failed, or the last conversion redone on the processor. */
  detail: string | null
}

/** A graphics card of the machine (`GET /api/v1/system`). */
export interface Gpu {
  id: string
  name: string
  vendor: 'intel' | 'nvidia' | 'amd' | 'other'
  driver: string | null
  /** Device used to compute on it (`/dev/dri/renderD128`, `/dev/nvidia0`). */
  device: string | null
  /** `not_passed`: its device is not given to the container; `display_only`: cannot compute (VM adapter…). */
  status: 'usable' | 'not_passed' | 'no_permission' | 'display_only'
  /** Busy share over the last 2 s, all its users (Intel, AMD). */
  busy_percent: number | null
}

/** `paused`: stopped from the interface or MQTT until resumed or RustNVR restarts. */
export type CameraStatus = 'online' | 'connecting' | 'retrying' | 'idle' | 'stopped' | 'disabled' | 'paused'

export interface StreamStats {
  frames: number
  key_frames: number
  bytes: number
  lost_packets: number
  sessions: number
  failures: number
  dropped_frames: number
}

export interface RecorderStats {
  segments: number
  frames_written: number
  bytes_written: number
  frames_skipped: number
  write_errors: number
  discontinuities: number
}

export interface Camera {
  id: string
  name: string
  enabled: boolean
  /** Paused (not connected, not recorded) until resumed or RustNVR restarts. */
  paused: boolean
  /** Films in night vision (black and white picture), measured every minute; null while not known. */
  night: boolean | null
  recording_enabled: boolean
  has_sub_stream: boolean
  endpoint: string
  status: CameraStatus
  attempt: number | null
  retry_in_ms: number | null
  last_error: string | null
  online_since_ms: number | null
  codec: string | null
  width: number | null
  height: number | null
  fps: number | null
  bitrate_kbps: number | null
  /** Sub stream status (live view source), when configured. */
  sub_status: CameraStatus | null
  /** Added from the interface (editable); false for cameras of config.toml. */
  managed: boolean
  /** Current settings of a managed camera (never the password); null for a viewer or a read-only token. */
  edit: CameraEdit | null
  stream: StreamStats
  /** Destinations this camera records to (empty when not recording). */
  record_destinations: string[]
  record_mode: RecordMode
  /** Per-camera retention (in addition to the destination's). */
  retention_days: number | null
  max_size_gb: number | null
  recorder: RecorderStats | null
  motion: MotionState
  /** The sound is recorded with the video (when the camera sends AAC). */
  record_audio: boolean
  /** Sound received from the camera (`mp4a.40.2 16000 Hz`; `opus 48000 Hz`: G.711 converted), while online. */
  audio: string | null
  /** Privacy masks `[x1, y1, x2, y2]` (picture fractions), blacked out on the live view and playback. */
  privacy_masks?: number[][]
  /** An ONVIF service is configured: pan, tilt, zoom and presets offered (GET /cameras/{id}/ptz tells whether the camera has them). */
  ptz?: boolean
  /** A copy received from another RustNVR (name of its origin): read-only, no live view, no detection. */
  received_from?: string | null
}

/** Motion detection state of a camera. */
export interface MotionState {
  enabled: boolean
  /** Enabled, with only the camera's own detections opening events: RustNVR does not analyse the picture (`running` stays false). */
  camera_only?: boolean
  /** Enabled, but outside the ranges of its schedule now: nothing analysed until the next range. */
  off_schedule?: boolean
  /** Detection paused on every camera (Home Assistant switch, `PUT /detection/pause`): nothing is analysed, the settings stay. */
  paused: boolean
  /** Pictures are being analysed. */
  running: boolean
  /** An event is ongoing. */
  active: boolean
  /** Last decoder failure. */
  error: string | null
  /** What is wrong with the picture while the stream flows: `frozen` (the same picture for 5 min), `covered` (uniform at once for 1 min) or `moved` (the whole view changed in structure and stayed that way). */
  picture?: 'frozen' | 'covered' | 'moved' | null
}

/** Polygon in picture fractions (0..1). */
export interface MotionZone {
  name: string
  points: [number, number][]
  /** 1 (only large changes) to 100 (the slightest change). */
  sensitivity: number
  /** Objects (optional AI) that count only in this zone or the other zones listing them. */
  objects?: string[]
}

/** GET/PUT /api/v1/cameras/{id}/motion. */
export interface MotionSettings {
  enabled: boolean
  sensitivity: number
  /** Empty: the whole picture. */
  zones: MotionZone[]
  /** Objects recognized for this camera (optional AI); empty: all those of the settings. */
  objects?: string[]
  /** Privacy masks: hidden from view, ignored by detection. */
  masks?: PrivacyMask[]
  /** Lines whose crossings are counted. */
  lines?: CrossingLine[]
  /** When motion and crossings count (and « on motion » recording records); empty or absent: all the time. */
  schedule?: TimeRange[]
  /** No notification of its detections (webhooks); events, recording and MQTT go on. Absent: false. */
  mute_notifications?: boolean
  /** A time-lapse of every day, made the next night. Absent: false. */
  timelapse?: boolean
  /** Time-lapses of its own (4 at most), made at night from the recordings. Absent: none. */
  timelapses?: TimelapseRule[]
  /** Event pictures are the photo the camera gives through ONVIF (`GET /cameras/{id}/photo` tries it), the usual picture when it fails. Absent: false. */
  camera_photo?: boolean
  /** Widest camera photo kept: 1280, 1920 or 0 for the camera's own size. Absent: 1920. */
  camera_photo_width?: number
  /** No report of a frozen or covered picture for this camera. Absent: false. */
  no_picture_check?: boolean
  /** Motion counts only in patches large enough: scattered specks (rain, snow, insects, leaves) are left out. Absent: false. */
  ignore_specks?: boolean
  /** With the AI running, motion in which it recognizes nothing makes no event (no notification, nothing in Events). Absent: false. */
  objects_required?: boolean
  /** With `objects_required`, on a camera recording only on motion: the recordings of motion without any recognized object are deleted too (those shared with another event or protected stay). Absent: false. */
  drop_video_without_objects?: boolean
  /** Detections of the camera itself that make events: its ONVIF topics (`GET /cameras/{id}/onvif/detections`); used only with `enabled` and `detected_by` `camera` or `both`. Absent: none. */
  onvif_detections?: string[]
  /** What opens the events while `enabled`: RustNVR's motion detection, the camera's detections, or both. Absent: `rustnvr`. */
  detected_by?: DetectedBy
  /** No object recognition on this camera's pictures: only the objects the camera reports count. Absent: false. */
  no_ai?: boolean
  /** The counts of recognized objects sent to Home Assistant (MQTT `count/<object>`, by zone too) keep their last value when the motion ends instead of going back to 0. Absent: false. */
  keep_counts?: boolean
  /** A small person recognized far away is looked at again on a closer square of the main stream, and left out if no person is found there. Absent: false. */
  confirm_people?: boolean
  /** A vehicle at the same place as in an earlier event is marked `parked`: shown, but it does not keep the motion as an event, nor turns on sensors or webhooks. Absent: false. */
  ignore_parked?: boolean
  /** The motion seen by RustNVR counts while a motorised camera turns and the 10 s after. Absent: false (ignored). */
  motion_while_turning?: boolean
  /** The best picture of an event goes to the vision model (`ai.vision`): a sentence describing it. Absent: false. */
  vision?: boolean
  /** Objects that send the picture to the vision model; absent or empty: any object recognized. */
  vision_objects?: string[]
  /** Second opinion: a person the vision model does not see is left out (the person sensor waits for its answer). Absent: false. */
  vision_check?: boolean
}

/** What opens the events of a camera (`MotionSettings.detected_by`). */
export type DetectedBy = 'rustnvr' | 'camera' | 'both'

/** What a time-lapse rule takes from the recordings. */
export type TimelapseStyle = 'interval' | 'same_time' | 'action' | 'full_day'
/** What one video of a rule covers: named `YYYY-MM-DD`, `YYYY-Www` (ISO week), `YYYY-MM`, `YYYY-Qn` (quarter), `YYYY-Hn` (half-year) or `YYYY`. */
export type TimelapsePeriod = 'day' | 'week' | 'month' | 'quarter' | 'half_year' | 'year'

/** A time-lapse rule of a camera (`MotionSettings.timelapses`). */
export interface TimelapseRule {
  /** Folder and address: `[a-z0-9_-]`, 1 to 32, unique for the camera. */
  id: string
  name: string
  style: TimelapseStyle
  /** Hours kept (`interval`, `action`; `full_day` takes midnight to midnight), minutes after midnight; equal: the whole day; `to_min` earlier: past midnight. */
  from_min: number
  to_min: number
  /** One picture every this many seconds at most (`interval`, `action`, `full_day`), 1 to 86400. */
  every_s: number
  /** Time of the picture (`same_time`), minutes after midnight. */
  at_min: number
  /** `same_time` cannot be `day`. */
  period: TimelapsePeriod
  /** Videos kept this many days after their period, 1 to 3650. */
  keep_days: number
  /** 360, 480, 720, 1080 or 0 (the camera's). */
  height: number
  /** Pictures per second of the video, 1 to 60. */
  fps: number
}

/** GET /api/v1/cameras/{id}/timelapses: one item, newest first. */
export interface Timelapse {
  /** Local day of the server, `YYYY-MM-DD`; for the videos of a rule (`GET /cameras/{id}/timelapse-rules/{rule}`), its period: `YYYY-MM-DD`, `YYYY-Www`, `YYYY-MM` or `YYYY`. */
  day: string
  /** `ready`, or on its way: `waiting`, `making`, `failed` (absent before 2026.11.11: ready). */
  state?: 'ready' | 'waiting' | 'making' | 'failed'
  /** 0 while it is not ready. */
  bytes: number
  /** Storage destination holding it (empty while it is not ready). */
  destination: string
  /** How far it is made, 0 to 100 (`making`). */
  percent?: number
  /** Why it could not be made (`failed`). */
  error?: string
  /** Videos of a rule: share of the hours that had recordings, in percent (a camera recording only on motion leaves gaps). Absent: not known. */
  coverage?: number
}

/**
 * Some days of the week, from one time to another (local time of the
 * server, `HH:MM`). `to` earlier than `from`: until `to` the next day;
 * equal: the whole day.
 */
export interface TimeRange {
  /** Days the range starts on, 1 (Monday) to 7 (Sunday); empty: every day. */
  days: number[]
  from: string
  to: string
}

/** A line whose crossings are counted; `forward`: from the left of `a → b` to its right (the arrow). */
export interface CrossingLine {
  name: string
  a: [number, number]
  b: [number, number]
  direction: 'both' | 'forward' | 'backward'
  /** Objects (optional AI) one of which must be seen at the line for a crossing to count; absent or empty: any motion. */
  objects?: string[]
  /** Count who is inside: the arrow direction enters, the other leaves (needs both directions). */
  presence?: boolean
}

/** A storage destination that cannot be used. */
export interface StorageProblem {
  name: string
  /** What is wrong (French). */
  problem: string
}

/** A crossing of a line (WebSocket `crossing`). */
export interface Crossing {
  camera: string
  line: string
  direction: 'forward' | 'backward'
  at_ms: number
  /** Crossings of the line since local midnight. */
  today: number
  /** Object recognized at the line (lines limited to objects). */
  object: string | null
}

/** An area hidden from view: a rectangle `[x1, y1, x2, y2]` in picture fractions, or a polygon (`points`, 3 to 32, with `rect` its box). */
export interface PrivacyMask {
  name: string
  rect: [number, number, number, number]
  points?: [number, number][]
}

/** Object recognition provider (`[ai].provider`). */
export type AiProvider =
  | { type: 'onnx'; model: string; device?: OnnxDevice }
  /** Google Coral: `device` `usb`, `usb:0`, `pci`, `pci:0`, `cpu` (no Coral); absent: the first found. */
  | { type: 'edgetpu'; model: string; device?: string }
  | { type: 'deepstack_http'; url: string; api_key_env?: string }

/** What computes the built-in recognition: `auto` (absent: the Intel graphics chip through OpenVINO when ready, else the processor) or `cpu`. */
export type OnnxDevice = 'auto' | 'cpu'

/** `[ai]` settings (GET/PUT /api/v1/ai). */
export interface AiSettings {
  /** Absent: recognition off. */
  provider?: AiProvider
  min_score: number
  /** Labels kept; empty: all. */
  labels: string[]
  timeout_seconds: number
  max_pictures: number
  interval_seconds: number
  /** Then one picture every so many seconds while the event lasts and nothing is recognized; 0: no more. Absent (older server): 0. */
  watch_seconds?: number
  /** Keep every analysed picture in the default destination, to replay the AI on them. */
  keep_pictures?: boolean
  /** Read the plate of the vehicles recognized (built-in plate models, on a picture of the main stream). Absent (older server): off. */
  plates?: boolean
  /** When what moves is small and nothing recognized on the whole picture covers it, analyse a square of the main stream around it too. Absent (older server): off. */
  zoom?: boolean
  /** Recognize enrolled faces live on event pictures (built-in face recognition): a recognized person labels the event. Needs the face models and at least one enrolled person. Absent (older server) or false: off. */
  faces?: boolean
  /**
   * A higher confidence at night: from `from` to `to` (local time of the
   * server, `HH:MM`, across midnight when `from` is later), or with
   * `when: 'night_vision'` while the camera films in night vision (the hours
   * while that is not known yet).
   */
  night?: { min_score: number; when?: 'hours' | 'night_vision'; from: string; to: string } | null
  /** Plates known by their owner; absent: none. */
  known_plates?: KnownPlate[]
  /** The vision language model; absent or null: off. */
  vision?: VisionSettings | null
}

/** The vision language model (`ai.vision`): describes the best picture of an event and gives a second opinion on persons. */
export interface VisionSettings {
  /** `openai`: any service with OpenAI's chat completions API (OpenAI, Mistral, OpenRouter, LM Studio…). */
  provider: 'ollama' | 'openai' | 'anthropic'
  /** Base address; absent: the provider's usual one (Ollama `http://127.0.0.1:11434`, OpenAI `https://api.openai.com/v1`). */
  url?: string | null
  model: string
  /** Write-only: never sent back (`AiView.vision_key_set`); absent keeps the stored key, `""` removes it. */
  api_key?: string
  api_key_env?: string | null
  timeout_seconds?: number
  /** What the description must say (replaces the default sentence). */
  prompt?: string | null
  /** Most pictures per hour, all cameras together; 0: no limit. */
  max_per_hour?: number
  /** Ollama: minutes the model stays loaded after an answer (0: Ollama's 5 minutes). Default 30. */
  keep_alive_minutes?: number
}

/** POST /api/v1/ai/vision/models: the service asked (not stored). */
export interface VisionModelsInput {
  provider: VisionSettings['provider']
  url?: string | null
  /** Typed in; absent: the stored key, for the same service and address. */
  api_key?: string
  api_key_env?: string | null
}

/** Models the vision service offers (for Ollama, those that see pictures). */
export interface VisionModelsView {
  models: string[]
}

/** A license plate known by its owner (`ai.known_plates`). */
export interface KnownPlate {
  /** `AB-123-CD`: separators and case do not matter. */
  plate: string
  name: string
}

/** An NVIDIA card (GET /api/v1/ai). */
export interface NvidiaCard {
  /** Its devices (`/dev/nvidiactl`, `/dev/nvidia0`) are there. */
  usable: boolean
  /** The driver's `libcuda.so.1` is found. */
  driver: boolean
}

/** An Intel graphics chip and its compute driver (GET /api/v1/ai). */
export interface IntelChip {
  /** PCI id, `8086:1912` (HD Graphics 530). */
  pci_id: string
  /** Branch of Intel's driver it needs: `legacy` (generations 8 to 11), `current` (12 and later), null for a chip neither knows. */
  branch: 'legacy' | 'current' | null
  /** The server may open its render node (`/dev/dri/renderD…`). */
  usable: boolean
  /** Where its OpenCL driver comes from. */
  driver: 'system' | 'downloaded' | 'missing'
  /** The OpenCL loader `libOpenCL.so.1` is installed. */
  opencl_loader: boolean
}

/** GET /api/v1/ai. */
export interface AiView {
  settings: AiSettings
  /** Provider running (`onnx`, `deepstack_http`), if any. */
  active: string | null
  /** Where its analyses run: `CPU · ONNX Runtime`, `CPU · tract` or `GPU Intel · OpenVINO` for the built-in one, as last reported by CodeProject.AI. */
  device?: string | null
  /** The OpenVINO package (`id` `openvino`) for the Intel graphics chip; null/absent: not offered by this server (no built-in recognition, not x86-64, older server). */
  openvino?: AiModel | null
  /** The Intel graphics chip the server sees; null/absent: none (or not offered). */
  intel_chip?: IntelChip | null
  /** The Intel chip is asked and installed but takes effect at the next start. */
  device_restart_needed?: boolean
  /** OpenVINO or Intel's driver comes from an older RustNVR: it works, a download fetches the newer versions. */
  openvino_update?: boolean
  /** The CUDA package (`id` `cuda`) for an NVIDIA card; null/absent: not offered by this server. */
  cuda?: AiModel | null
  /** The NVIDIA card the server sees; null/absent: none (or not offered). */
  nvidia_card?: NvidiaCard | null
  /** The CUDA package comes from an older RustNVR: a download fetches the newer one. */
  cuda_update?: boolean
  /** Why the configured provider is not running. */
  error: string | null
  /** Analyses of events that failed in a row (0 after a success); from 3, the « ai » webhooks report it. */
  failures?: number
  /** Error of the last of these failures. */
  failure?: string | null
  onnx_available: boolean
  detection_ready: boolean
  managed: boolean
  /** Models of the built-in recognition that can be downloaded. */
  models: AiModel[]
  /** The two plate models (detector, reader), both needed for `settings.plates`. Absent: older server. */
  plate_models?: AiModel[]
  /** The two face models (YuNet detector, SFace fingerprint), both needed for the face scan. Absent: older server. */
  face_models?: AiModel[]
  /** Recognition on a Google Coral compiled in. Absent: older server. */
  edgetpu_available?: boolean
  /** Models for the Coral that can be downloaded. */
  edgetpu_models?: AiModel[]
  /** TensorFlow Lite and libedgetpu as loaded (versions, paths). */
  edgetpu_runtime?: string | null
  /** Why they cannot be loaded. */
  edgetpu_runtime_error?: string | null
  /** Corals plugged in, as the server sees them. */
  corals?: Coral[]
  /** An API key of the vision model is stored (never sent back). Absent: older server. */
  vision_key_set?: boolean
  /** The vision model is set up and ready. */
  vision_active?: boolean
  /** Why the vision model set up is not ready. */
  vision_error?: string | null
}

/** A Google Coral seen by the server. */
export interface Coral {
  bus: 'usb' | 'pci'
  /** `/dev/bus/usb/002/003` or `/dev/apex_0`. */
  path: string
  /** RustNVR may open it (read and write). */
  accessible: boolean
  /** USB: started once already (`18d1:9302`; `1a6e:089a` before its first use). */
  initialized: boolean
}

/** A downloadable model (`POST /api/v1/ai/models/{id}`). */
export interface AiModel {
  id: string
  name: string
  bytes: number
  license: string
  /** What to expect (speed, accuracy). */
  hint: string
  /** Where it is (or will be) on the server. */
  path: string
  downloaded: boolean
}

/** POST /api/v1/ai/test?camera=… */
/** Answer of `POST /api/v1/ai/probe` (server checked with a test pattern, not stored). */
export interface AiProbeResult {
  ok: boolean
  ms: number
  device: string | null
  error: string | null
}

export interface AiTestResult {
  ms: number
  /** Where it ran (`CPU`, `GPU`…), when the provider tells. */
  device?: string | null
  objects: (DetectedObject & { kept: boolean })[]
  /** The analysed picture (data URL). */
  image: string
}

/** GET /api/v1/mqtt (never contains the password). */
export interface MqttView {
  enabled: boolean
  host: string
  port: number
  tls: boolean
  /** PEM file of the broker's certificate authority, on the server. */
  ca_file: string | null
  username: string | null
  has_password: boolean
  client_id: string
  topic_prefix: string
  discovery: boolean
  discovery_prefix: string
  clips: EventClips
  /** Settings come from the interface (mqtt.ui.toml) rather than config.toml. */
  managed: boolean
  connected: boolean
  error: string | null
}

/** PUT /api/v1/mqtt. */
export interface MqttInput {
  enabled: boolean
  host: string
  port: number
  tls: boolean
  ca_file: string | null
  username: string | null
  /** Omit (or null) to keep the stored password; "" removes it. */
  password?: string | null
  client_id: string
  topic_prefix: string
  discovery: boolean
  discovery_prefix: string
  /** Omit to keep the current ones. */
  clips?: EventClips
}

/** Video clips of the ended events, for Home Assistant (MQTT `clip`) and the JSON webhooks (`clip` call). */
export interface EventClips {
  enabled: boolean
  /** Seconds before the start of the event, 0 to 30. */
  before_s: number
  /** Seconds after its end, 0 to 60. */
  after_s: number
  /** Longest clip, 5 to 300 s. */
  max_s: number
  /** 0 (the camera's), 360, 480, 720 or 1080 lines. */
  height: number
  /** Largest clip, 1 to 500 MB. */
  max_mb: number
  /** Days kept, 1 to 90. */
  retention_days: number
  /** Address of RustNVR as Home Assistant reaches it; absent: the clip address is a path. */
  base_url?: string | null
}

export type Transport = 'tcp' | 'udp'

/** `continuous`: all the time; `motion`: around motion events only (needs detection). */
export type RecordMode = 'continuous' | 'motion'

export interface CameraEdit {
  main_url: string
  sub_url: string | null
  username: string | null
  has_password: boolean
  transport: Transport
  /** Port of the ONVIF service (PTZ), null when not set. */
  onvif_port?: number | null
  /** USB webcam settings (`main_url` empty), null for an RTSP camera. */
  usb?: UsbSettings | null
  /** User name of the RTSP republication for this camera, when it has its own. */
  restream_username?: string | null
  /** Whether its republication password is stored (never returned). Absent on an older server. */
  restream_has_password?: boolean
}

export interface StreamInput {
  url: string
  username?: string | null
  /** Omit (or null) to keep the stored password when editing. */
  password?: string | null
  transport?: Transport
}

/** Body of POST /cameras and PUT /cameras/{id}. */
export interface CameraInput {
  id?: string
  name: string
  enabled: boolean
  record: boolean
  /** RTSP main stream; null for a USB webcam. */
  main: StreamInput | null
  sub: StreamInput | null
  /** A USB webcam instead of RTSP streams. */
  usb?: UsbSettings | null
  /** `local` and/or destination ids. */
  record_destinations: string[]
  record_mode: RecordMode
  retention_days: number | null
  max_size_gb: number | null
  /** Absent keeps the current choice (on for a new camera). */
  record_audio?: boolean
  /** Port of the ONVIF service, for PTZ (null: none). */
  onvif_port?: number | null
  /** User name RTSP clients give for this camera instead of the general one (null: the general one). */
  restream_username?: string | null
  /** Its password; omit to keep the stored one. */
  restream_password?: string
  /** Creation only: the camera this one copies (detection settings, viewer accounts; never its passwords). */
  copy_from?: string
  /** With `copy_from`: also its zones, privacy masks and crossing lines. */
  copy_zones?: boolean
}

/** A USB webcam (V4L2) read by FFmpeg (`usb` of a camera). */
export interface UsbSettings {
  /** `/dev/video0` or `/dev/v4l/by-id/…`. */
  device: string
  /** `mjpeg`, `yuyv422`… or `h264` (copied, nothing encoded); null: the webcam's default. */
  input_format?: string | null
  width?: number | null
  height?: number | null
  framerate?: number | null
  /** Bit rate of the H.264 encoded by RustNVR (kbit/s, 2000 by default). */
  bitrate_kbps?: number
}

/** `GET /api/v1/devices/video`: a video device of the machine. */
export interface VideoDevice {
  path: string
  /** Same device under `/dev/v4l/by-id` (does not change when plugged elsewhere). */
  by_id: string | null
  name: string | null
  /** Empty for the extra nodes of a webcam (no pictures). */
  formats: { format: string; compressed: boolean; description: string; sizes: string[] }[]
  error: string | null
}

/** A position stored on a motorised camera. */
export interface PtzPreset {
  token: string
  name: string
}

/** Speeds of a continuous move, each from -1 to 1. */
export interface PtzMove {
  pan?: number
  tilt?: number
  zoom?: number
}

export interface Destination {
  id: string
  name: string
  kind: 'local' | 'nas' | 's3' | 'sftp'
  path: string
  /** Editable from the interface (`local`: retention only). */
  managed: boolean
  require_mount: boolean
  available: boolean
  unavailable_reason: string | null
  disk: Disk | null
  retention_days: number | null
  max_size_gb: number | null
  /** Free space kept (GB), deleting the oldest recordings if needed. */
  min_free_gb: number | null
  /** Usage above the threshold, or free space below `min_free_gb`. */
  low_space: boolean
  /** S3 or SFTP settings (never secrets); the path is then the local outbox. */
  remote: RemoteView | null
  /** Upload state of a remote destination. */
  upload: UploadView | null
  used_by: string[]
  /** Only filled by GET /storage. */
  recordings_bytes: number | null
  /** Days until its disk is full at its own write rate (GET /storage, ≥ 1 h of recordings, a camera recording to it, not S3/SFTP; null when steady). */
  estimated_days_until_full?: number | null
  /** Its retention frees the space as fast as it is written (GET /storage). */
  steady?: boolean
}

export interface DestinationInput {
  id?: string
  name?: string | null
  path?: string | null
  require_mount?: boolean
  retention_days: number | null
  max_size_gb: number | null
  min_free_gb?: number | null
  /** Secrets left out keep the stored ones. */
  remote?: RemoteInput | null
}

export type RemoteView =
  | { type: 's3'; endpoint: string | null; region: string; bucket: string; prefix: string; access_key_id: string; has_secret: boolean }
  | { type: 'sftp'; host: string; port: number; username: string; remote_dir: string; host_key: string | null; private_key: string | null; has_password: boolean }

export type RemoteInput =
  | { type: 's3'; endpoint: string | null; region: string; bucket: string; prefix: string; access_key_id: string; secret_access_key?: string | null }
  | { type: 'sftp'; host: string; port: number; username: string; password?: string | null; private_key?: string | null; remote_dir: string; host_key: string | null }

export interface UploadView {
  /** Finished segments waiting in the outbox. */
  pending: number
  uploaded: number
  uploaded_bytes: number
  last_upload_ms: number | null
  error: string | null
  /** SFTP: fingerprint of the server key. */
  host_key: string | null
}

export interface ProbeInput {
  url: string
  username?: string | null
  password?: string | null
  transport?: Transport
}

export interface ProbeResult {
  streams: { media: string; encoding: string; clock_rate: number }[]
  selected: number | null
  video: { codec: string; rfc6381_codec: string; width: number; height: number; time_to_key_frame_ms: number } | null
  /** Live preview of the camera (motion JPEG for an <img>, single use, 2 minutes), when video came. */
  preview?: string | null
}

export interface Disk {
  total_bytes: number
  used_bytes: number
  free_bytes: number
}

export interface CameraStorage {
  camera: string
  bytes: number
  segments: number
  oldest_ms: number | null
  newest_ms: number | null
}

export interface DayStorage {
  day: string
  bytes: number
}

export interface Storage {
  recordings_dir: string
  destinations: Destination[]
  /** Destination used by default (the local disk if it no longer exists). */
  default_destination: string
  disk: Disk | null
  recordings_bytes: number
  cameras: CameraStorage[]
  days: DayStorage[]
  fill_rate_bytes_per_day: number | null
  estimated_days_until_full: number | null
  /** The retention of the local disk frees the space as fast as it is written. */
  steady: boolean
  retention_configured: boolean
  computed_at_ms: number
}

/** `GET /cameras/{id}/talk`: can one talk through this camera? */
/** A sound played through the cameras' loudspeakers (`GET /sounds`). */
export interface Sound {
  /** Identifier (`[a-z0-9-]`); those of RustNVR start with `builtin-`. */
  id: string
  /** Name given to it (for those of RustNVR, an English name: the interface translates them by identifier). */
  name: string
  duration_ms: number
  /** Comes with RustNVR: cannot be renamed or removed. */
  builtin: boolean
}

/** Answer of `GET /sounds`. */
export interface SoundLibrary {
  sounds: Sound[]
  /** Longest sound kept, in seconds. */
  max_seconds: number
  /** Largest file sent, in bytes. */
  max_bytes: number
  /** Files of any format are converted (FFmpeg); `false`: WAV only. */
  any_format: boolean
  /** The library can be changed (a configuration folder to keep it in). */
  writable: boolean
}

/** Answer of `POST /cameras/{id}/sounds/{sound}/play`. */
export interface SoundPlayed {
  duration_ms: number
}

/** The text to speech (`GET /speech`): Piper and one voice, downloaded on demand. */
export interface SpeechStatus {
  /** It can run on this machine (Linux x86-64 or ARM 64 bits). */
  supported: boolean
  /** The engine and the voice of the language of RustNVR are there. */
  installed: boolean
  /** Being downloaded. */
  installing: boolean
  /** Name of the voice for the language of RustNVR. */
  voice: string
  /** Language of that voice (`fr`, `en`, `da`; English for the others). */
  voice_language: string
  /** Licences of the engine and of the voice. */
  license: string
  /** What installing downloads now, in bytes (0 when installed). */
  download_bytes: number
  /** Why the last installation failed. */
  error: string | null
}

export interface TalkState {
  /** The camera announces a loudspeaker RustNVR can use (ONVIF backchannel, or the protocol of Reolink). */
  available: boolean
  /** What the camera takes (`G.711 µ-law`), when available. */
  codec: string | null
  /** Why not, when not available. */
  reason: string | null
  /** This account may talk (administrator, or the « parler » right). */
  allowed: boolean
  /** Someone is talking through this camera right now. */
  busy: boolean
}

export interface Recording {
  camera: string
  start_ms: number
  end_ms: number
  duration_ms: number
  bytes: number
  /** Empty in demo mode: there is no file behind a fictitious recording. */
  url: string
}

export type WsMessage =
  | { type: 'system'; system: SystemInfo }
  | { type: 'camera'; camera: Camera }
  | { type: 'cameras'; cameras: Camera[] }
  | { type: 'segment'; recording: Recording }
  | { type: 'event'; event: NvrEvent }
  | { type: 'recorder_error'; camera: string; message: string }
  | { type: 'crossing'; crossing: Crossing }
  | { type: 'journey'; journey: JourneyNotice }

export interface ApiErrorBody {
  error: { code: string; message: string }
}

// ---- Not implemented by the backend yet (contracts in API_CONTRACT.md) ----

export type EventKind = 'motion' | 'manual' | 'camera' | 'person' | 'vehicle' | 'animal'

/** `GET /api/v1/events` item: `motion`, `manual` (Home Assistant button, MQTT command) or `camera` (detected by the camera itself, ONVIF); `person`, `vehicle`, `animal` are filters on the recognized objects. */
export interface NvrEvent {
  id: string
  camera: string
  kind: EventKind
  start_ms: number
  /** null while ongoing. */
  end_ms: number | null
  /** Picture taken shortly after the start; null when none. */
  thumbnail_url: string | null
  /** Largest changed fraction of a zone (or of the picture), 0..1. */
  score: number | null
  /** Zones with motion (empty without zones). */
  zones: string[]
  /** Objects recognized in the thumbnail by the optional AI provider (empty without it). */
  objects: DetectedObject[]
  /** Journey between cameras it belongs to (`GET /journeys/{id}`); null or absent: none. */
  journey?: string | null
  /** A sentence describing the event, by the vision model; null or absent: none. */
  description?: string | null
  /** Person recognized during the event by the built-in face recognition; null or absent: nobody. */
  person?: string | null
  /** Cosine similarity of the recognized person's match (0..1), with `person`. */
  person_score?: number | null
}

/** Body of `POST /api/v1/events/delete` and `…/delete/preview`: the events that started in `[from_ms, to_ms)` and match every filter given. */
export interface EventSelection {
  /** null: every camera. */
  camera: string | null
  /** null: since the oldest. */
  from_ms: number | null
  /** null: now. */
  to_ms: number | null
  /** null: every kind. */
  kind: 'motion' | 'manual' | 'camera' | null
  /** Recognized objects (labels), one of them at least; null: any. */
  objects: string[] | null
  /** Zones, one of them at least; null: any. */
  zones: string[] | null
  /** Leave the events where something was recognized. */
  keep_recognized: boolean
  /** Only these events (their `id`), ticked one by one (1000 at most); absent or null: no such filter. */
  ids?: string[] | null
}

/** What `POST /api/v1/events/delete` (or its preview) found and did. */
export interface EventsDeleted {
  /** Finished events of the selection. */
  matched: number
  /** Events of the selection still going on: never deleted. */
  ongoing: number
  /** Deleted (0 for the preview). */
  deleted: number
}

/** An arrow between two cameras (`GET/PUT /api/v1/journeys/settings`). */
export interface JourneyLink {
  from: string
  to: string
  /** Longest time from the end of the event on `from` to the start of the one on `to`, 1 to 600 s. */
  max_delay_s: number
  /** Also from `to` to `from`. */
  both_ways: boolean
}

export interface JourneySettings {
  links: JourneyLink[]
}

export type JourneyDirection = 'arrival' | 'departure'

/** GET /api/v1/journeys/{id}. */
export interface Journey {
  id: string
  label: string | null
  direction: JourneyDirection | null
  start_ms: number
  end_ms: number | null
  /** One per camera, in order. */
  events: NvrEvent[]
}

/** WebSocket `journey`: a journey grew or ended. */
export interface JourneyNotice {
  id: string
  label: string
  direction: JourneyDirection | null
  cameras: string[]
  events: string[]
  ended: boolean
}

export interface DetectedObject {
  /** Provider label (`person`, `car`…). */
  label: string
  /** Confidence, 0..1. */
  score: number
  /** Box as fractions of the picture: [x_min, y_min, x_max, y_max]. */
  bbox?: [number, number, number, number]
  /** Detection zone the object is in. */
  zone?: string
  /** License plate read on this vehicle (`AB123CD`), with `ai.plates`. */
  plate?: string
  /** Owner of that plate, when it is one of `ai.known_plates`. */
  plate_owner?: string
  /** Detected by the camera itself (ONVIF), not by the AI: no box, and its score is no confidence. */
  by_camera?: boolean
  /** A vehicle at the same place as in an earlier event (`ignore_parked`): shown, but not something arriving. */
  parked?: boolean
}

/** `[recording]` of the configuration. */
export interface RecordingSettings {
  segment_seconds: number
  fragment_millis: number
  queue_frames: number
  max_timestamp_jump_seconds: number
  retry_after_error_seconds: number
  pre_roll_seconds: number
  post_roll_seconds: number
}

/** `[motion]` of the configuration. */
export interface MotionGlobalSettings {
  fps: number
  width: number
  post_seconds: number
  max_event_seconds: number
  events_retention_days: number
}

/** `[restream]`: RTSP republication of the cameras. */
export interface RestreamSettings {
  enabled: boolean
  /** Listening address, `127.0.0.1:8554` or `0.0.0.0:8554`. */
  listen: string
  max_clients: number
  /** Most clients from one address. */
  max_clients_per_address: number
  /** Agreement to listen on the network without a password. */
  allow_unauthenticated_remote: boolean
  /** User name asked to RTSP clients (null: none). */
  username: string | null
  /** Whether a password is stored (never returned). */
  has_password: boolean
}

/** `restream` of PUT /settings: `password` absent keeps the stored one, `""` removes it. */
export type RestreamInput = Omit<RestreamSettings, 'has_password'> & { password?: string }

/** GET /api/v1/settings. */
export interface GeneralSettings {
  recording: RecordingSettings
  motion: MotionGlobalSettings
  live_transcode: boolean
  live_max_bitrate_kbps: number
  /** H.264 conversions on the graphics card (`live.hwaccel`); state in `System.hwaccel`. */
  live_hwaccel?: 'auto' | 'off'
  low_space_percent: number
  /** Destination of cameras whose recording is enabled without choosing one. */
  default_destination: string
  /** RTSP republication (absent on an older server). */
  restream?: RestreamSettings
  /** Why the republication is enabled but not served (address in use…). */
  restream_error?: string | null
  /** Read-only here. */
  ffmpeg: string
  /** Changed from the interface (settings.ui.toml). */
  managed: boolean
}

/** PUT /api/v1/settings; `default_destination` and `restream` absent keep the current ones. */
export type GeneralSettingsInput = Omit<GeneralSettings, 'ffmpeg' | 'managed' | 'default_destination' | 'restream_error' | 'restream'> & { default_destination?: string; restream?: RestreamInput }

/** Severity of a log message. */
export type LogLevel = 'error' | 'warn' | 'info' | 'debug' | 'trace'

/** One message of GET /api/v1/logs. */
export interface LogEntry {
  seq: number
  time_ms: number
  level: LogLevel
  /** Module that wrote it. */
  target: string
  camera: string | null
  message: string
}

/** `POST /cameras/{id}/export`: a prepared extract, downloaded from `url`. */
export interface ExportResult {
  url: string
  name: string
  bytes: number
  duration_ms: number
  start_ms: number
  h264: boolean
}

/** GET /api/v1/updates: check for new versions. */
export interface UpdateStatus {
  current: string
  /** Watched repository (web address; the official GitHub one unless config.toml sets another); null: no check. */
  repository: string | null
  latest: string | null
  available: boolean
  name: string | null
  /** Release notes (Markdown, shown as plain text). */
  notes: string | null
  url: string | null
  published_at: string | null
  checked_at_ms: number | null
  error: string | null
  /** How this RustNVR runs: installation instructions to show. */
  install: 'docker' | 'systemd' | 'other'
  /** An update can be asked from the interface (installation made by install.sh). */
  can_install: boolean
  /** The last update asked from the interface, if any. */
  install_state: InstallState | null
}

/** An update asked from the interface. */
export interface InstallState {
  /** `requested` (waiting for root), `running`, `done` or `failed`. */
  state: 'requested' | 'running' | 'done' | 'failed'
  version: string | null
  at_ms: number | null
  /** End of the output of a failed update. */
  message: string | null
}

/** A bookmark on the timeline (`GET /api/v1/bookmarks`): a moment of a camera with a note. */
export interface Bookmark {
  id: number
  camera: string
  at_ms: number
  note: string
  /** Account that added it (null without accounts). */
  author: string | null
  created_ms: number
}

/** A protected period (`GET /api/v1/protected`): never deleted by retention. */
export interface ProtectedRange {
  id: number
  camera: string
  start_ms: number
  end_ms: number
  note: string
  created_ms: number
}

/** Where the calls of a webhook go: RustNVR's JSON, or a message of a service. */
export type WebhookKind = 'json' | 'discord' | 'ntfy' | 'telegram'

/** What a webhook is called for. */
export type WebhookEvent = 'motion' | 'objects' | 'end' | 'crossing' | 'storage' | 'backup' | 'camera' | 'recording' | 'ai' | 'clip' | 'timelapse' | 'description' | 'face'

/** The message chosen for one kind of call (Discord, ntfy, Telegram); absent fields keep the default. */
export interface WebhookMessage {
  /** Title, with variables such as `{camera}`. */
  title?: string | null
  /** Text under the title, with variables. */
  text?: string | null
  /** ntfy priority, 1 (min) to 5 (max). */
  priority?: number | null
  /** Telegram: delivered without a sound. */
  silent?: boolean
}

/** A webhook (`GET /api/v1/webhooks`): HTTP POST of each event. */
export interface Webhook {
  name: string
  /** Address called; the topic for ntfy; unused for Telegram. */
  url: string
  /** Always given by the server; absent in a webhook being created means `json`. */
  kind?: WebhookKind
  /** ntfy: access token (optional); Telegram: token of the bot. */
  token?: string | null
  /** Telegram: the chat the bot writes to (a number, or @channel). */
  chat_id?: string | null
  enabled: boolean
  /** Camera identifiers; empty: all. */
  cameras: string[]
  /** Object labels; empty: every event. */
  objects: string[]
  events: WebhookEvent[]
  /** The picture is sent (base64 in the JSON). */
  image: boolean
  /** Messages chosen per kind of call (the others keep the default one). */
  messages?: Partial<Record<WebhookEvent, WebhookMessage>>
  /** At most one event, and one line crossing, called per camera every this many minutes; 0 or absent: no limit. */
  cooldown_minutes?: number
  /** When detections are called (motion, objects, crossings); empty or absent: all the time. Failures always go through. */
  schedule?: TimeRange[]
  /** Discord, ntfy, Telegram: a short video of each event called, about a minute after it. */
  clip?: boolean
  /** With `clip`: the video alone, without the motion, objects and end messages (the alert goes when the video cannot). */
  clip_only?: boolean
  /** Journeys between cameras: the next cameras of a journey are silent, one message sums it up at its end. */
  journeys?: boolean
}

/** POST /api/v1/webhooks/test */
export interface WebhookTestResult {
  status: number | null
  ms: number
  error: string | null
}

/** GET /api/v1/events/stats?days=7|30 */
export interface EventStats {
  from_ms: number
  to_ms: number
  days: number
  total: number
  /** Every day of the period (`YYYY-MM-DD`, server time), oldest first. */
  by_day: { key: string; count: number }[]
  /** Hours 0 to 23. */
  by_hour: number[]
  by_camera: { key: string; count: number }[]
  by_object: { key: string; count: number }[]
  without_object: number
}

/** GET /api/v1/crossings?days=7|30: crossings of the lines drawn on the cameras. */
export interface CrossingStats {
  from_ms: number
  to_ms: number
  days: number
  lines: {
    camera: string
    line: string
    total: number
    forward: number
    backward: number
    today: number
    by_day: { key: string; count: number }[]
    /** Who is inside, for a line counting the presence (`presence`). */
    present?: number | null
  }[]
}

/** A device found by `POST /api/v1/discovery/scan`. */
export interface FoundDevice {
  address: string
  /** Answered ONVIF WS-Discovery. */
  onvif: boolean
  xaddr: string | null
  name: string | null
  hardware: string | null
  /** RTSP port that answered the scan. */
  rtsp_port: number | null
  /** RTSP `Server` header. */
  server: string | null
  /** Camera already configured at this address. */
  camera: string | null
}

/** `POST /api/v1/discovery/scan`. */
export interface DiscoveryScan {
  /** Network scanned for RTSP; null: only ONVIF WS-Discovery. */
  network: string | null
  devices: FoundDevice[]
  took_ms: number
}

/** A stream offered by `POST /api/v1/discovery/streams`. */
export interface FoundStream {
  url: string
  label: string
  codec: string | null
  width: number | null
  height: number | null
  /** H.264 or H.265: RustNVR can record it. */
  recordable: boolean
}

/** `POST /api/v1/discovery/streams`. */
export interface DiscoveryStreams {
  onvif: boolean
  manufacturer: string | null
  model: string | null
  streams: FoundStream[]
  error: string | null
  /** Port of the ONVIF device service that answered (PTZ). */
  onvif_port?: number | null
}

export interface DiscoveryStreamsInput {
  address: string
  xaddr?: string | null
  rtsp_port?: number | null
  server?: string | null
  username?: string | null
  password?: string | null
}

/** What restoring a backup would do (`POST /backup/inspect`). */
export interface BackupPreview {
  created_ms: number
  /** Version of RustNVR that made it. */
  rustnvr: string
  files: { name: string; state: 'same' | 'changed' | 'new' | 'not_in_backup'; problem?: string | null }[]
  /** Cameras once every file of the backup is restored. */
  cameras: { id: string; name: string }[]
  /** Cameras whose detection settings (zones, lines, masks) are in it. */
  motion: string[]
  /** Whether the settings of the video wall are in it (absent before 2026.11.10). */
  wall?: boolean
  /** Arrows between cameras (journeys) in it. */
  journeys?: number
  /** Why the restored configuration would not load (empty when it would). */
  problems: string[]
}

/** What a restore did (`POST /backup/restore`). */
export interface BackupRestored {
  files: string[]
  motion: number
  wall?: boolean
  journeys?: number
  restart_needed: boolean
}

/** One automatic backup. */
export interface AutoBackupFile {
  name: string
  bytes: number
  created_ms: number
}

/** One attempt at an automatic backup. */
export interface AutoBackupRun {
  at_ms: number
  file: string | null
  error: string | null
}

/** GET /api/v1/backup/auto. */
export interface AutoBackupView {
  enabled: boolean
  /** Storage destination written to, empty if none. */
  destination: string
  every_days: number
  keep: number
  /** A passphrase is stored (never shown). */
  has_passphrase: boolean
  /** Folder they are written to. */
  folder: string | null
  /** Why that folder cannot be used now. */
  folder_problem: string | null
  /** Newest first. */
  backups: AutoBackupFile[]
  /** Last attempt since the server started. */
  last: AutoBackupRun | null
  /** When the next one is due, while enabled. */
  next_ms: number | null
}

/** PUT /api/v1/backup/auto body; `passphrase` absent or empty: the stored one is kept. */
export interface AutoBackupInput {
  enabled: boolean
  destination: string
  every_days: number
  keep: number
  passphrase?: string
}

/** Where a backup job writes. */
export type BackupTarget =
  | { type: 'folder'; destination: string }
  | {
      type: 's3'
      endpoint?: string | null
      region?: string
      bucket: string
      prefix?: string
      access_key_id: string
      /** Sent only to change it; never given back. */
      secret_access_key?: string | null
    }
  | {
      type: 'rustnvr'
      /** Address of the receiver (`https://…`, or `http://` to a private address). */
      url: string
      /** Code of the origin given by the receiver; sent only to change it, never given back. */
      token?: string | null
    }
  | {
      type: 'rclone'
      /** Name of the online service (`GET /rclone`), without `:`. */
      remote: string
      /** Folder in it (empty: its root). */
      path?: string
    }

/** What a backup job saves. */
export interface BackupContents {
  config: boolean
  database: boolean
  videos: boolean
  images: boolean
}

/** Days (1 = Monday … 7 = Sunday) and hours (local time) of a scheduled job; `end_hour` not after `start_hour`: across midnight. */
export interface BackupSchedule {
  days: number[]
  start_hour: number
  end_hour: number
}

/** How long the backup keeps what the server deleted. */
export type BackupRetention = { kind: 'follow' } | { kind: 'days'; days: number } | { kind: 'forever' }

export type BackupCompression = 'off' | 'auto' | 'strong'

/** A backup job (`POST /backups/jobs`, `PUT /backups/jobs/{id}`). */
export interface BackupJob {
  id: string
  name: string
  enabled: boolean
  target: BackupTarget
  contents: BackupContents
  /** Cameras saved; absent or null: all. */
  cameras?: string[] | null
  only_events?: boolean
  mode: 'instant' | 'scheduled'
  schedule?: BackupSchedule | null
  retention: BackupRetention
  max_size_gb?: number | null
  compression?: BackupCompression
  encrypt?: boolean
  /** Kilobytes per second. */
  max_kbps?: number | null
  keep_configs?: number
  /** Null: a configuration backup at each change. */
  config_every_days?: number | null
  keep_databases?: number
  database_every_hours?: number
  alert_after_hours?: number
  /** A few files read back every this many days (1–30). */
  verify_every_days?: number
  /** Took the automatic backup over (writes under its old names). */
  legacy?: boolean
}

/** State of a running backup job. */
export interface BackupJobStatus {
  running: boolean
  passes: number
  last_pass_ms: number | null
  last_success_ms: number | null
  last_error: string | null
  /** Still to send: the catch-up, the finished segments waiting, those left to the next full pass. */
  pending_files: number
  pending_bytes: number
  oldest_pending_ms: number | null
  /** Instant mode: end of the oldest finished recording not sent yet (null: up to date). */
  videos_late_since_ms?: number | null
  sent_files: number
  sent_bytes: number
  rate_bps: number
  free_bytes: number | null
  deletes_blocked: string | null
  unbackable: string[]
  next_pass_ms: number | null
  /** End of the last check that the backup reads back. */
  last_verify_ms?: number | null
  /** What that check found wrong. */
  verify_problem?: string | null
}

/** A backup job as shown (`GET /backups`): its settings without the S3 secret, its state. */
export interface BackupJobView extends BackupJob {
  has_secret: boolean
  target_label: string
  offsite: boolean
  status: BackupJobStatus | null
  alert: string | null
}

/** The 3-2-1 rule: 3 copies, 2 kinds of media, 1 away. */
export interface Rule321 {
  copies: number
  media: number
  offsite: boolean
  ok: boolean
}

/** GET /api/v1/backups. */
/** `GET /api/v1/backups/activity`: what the backup jobs and rclone are doing. */
export interface BackupJobActivity {
  id: string
  name: string
  running: boolean
  pending_files: number
  pending_bytes: number
  /** End of the oldest finished recording not sent yet (null: up to date). */
  videos_late_since_ms?: number | null
  current: { item: ActivityItem; done_bytes: number; total_bytes: number; rate_bps: number; started_ms: number } | null
  entries: ActivityEntry[]
  last_seq: number
}

export interface BackupActivityView {
  jobs: BackupJobActivity[]
  rclone: RcloneLine[]
  rclone_last: number
}

export interface BackupsView {
  origin: string
  has_passphrase: boolean
  has_key: boolean
  jobs: BackupJobView[]
  rule_321: Rule321
  /** Storage destinations a folder job may write to. */
  destinations: string[]
}

/** One origin of the receiver (`GET /vault`); its code is never shown again. */
export interface VaultOrigin {
  id: string
  name: string
  quota_gb: number | null
  min_keep_days: number | null
  max_keep_days: number | null
  show: boolean
  bytes: number
  last_received_ms: number | null
  /** Cameras received (`<origin>__<camera>`). */
  cameras: string[]
}

/** GET /api/v1/rclone: rclone and its online services (never a secret). */
export interface RcloneView {
  /** rclone works on the server. */
  available: boolean
  /** Why the services cannot be used now. */
  problem: string | null
  remotes: { name: string; type: string }[]
  /** Installing rclone from the interface (`POST /rclone/install`). */
  install: {
    /** Possible here: an installation made by install.sh (not Docker, whose image has rclone). */
    can_install: boolean
    /** The last installation asked, if any (`version` always null). */
    state: InstallState | null
  }
}

/** A type of service rclone knows (`GET /rclone/providers`). */
export interface RcloneProvider {
  name: string
  /** English, rclone's words. */
  description: string
}

/** A question of rclone's configuration conversation. */
export interface RcloneQuestion {
  name: string
  /** English, rclone's words (empty for `oauth`). */
  help: string
  /** `oauth`: an authorization in the browser (`/rclone/remotes/{name}/authorize`). */
  kind: 'text' | 'password' | 'bool' | 'choice' | 'oauth'
  /** Value proposed (never a password). */
  default: string
  examples: { value: string; help: string }[]
  required: boolean
  /** Only the examples are accepted. */
  exclusive: boolean
  advanced: boolean
  /** A secret is set already (a service modified): not shown, an empty answer keeps it. */
  kept: boolean
}

/** Where a configuration conversation is. */
export interface RcloneStep {
  /** Given back with the answer. */
  state: string
  question: RcloneQuestion | null
  /** Why the last answer was refused: the same question is asked again. */
  error: string | null
  done: boolean
}

/** GET /api/v1/vault: receiving the backups of other RustNVR. */
export interface VaultView {
  enabled: boolean
  dir: string
  default_dir: string
  origins: VaultOrigin[]
}

/** Body of `POST /vault/origins` (with `id`) and `PUT /vault/origins/{id}`. */
export interface VaultOriginInput {
  id?: string
  name: string
  quota_gb: number | null
  min_keep_days: number | null
  max_keep_days: number | null
  show: boolean
}

/** The code of an origin, given once (`POST /vault/origins`, `POST /vault/origins/{id}/code`). */
export interface VaultCode {
  origin: string
  code: string
}

/** `POST /restore/open`: a job of this installation, or a target with the passphrase or the recovery code. */
export interface RestoreOpenInput {
  job?: string
  target?: BackupTarget
  /** Name of the installation on the target; absent: the only one. */
  origin?: string
  passphrase?: string
  recovery_code?: string
}

/** A configuration or a database copy of a backup. */
export interface RestoreFile {
  path: string
  at_ms: number | null
  bytes: number
}

export interface RestoreDay {
  day: string
  files: number
  bytes: number
}

export interface RestoreCamera {
  id: string
  name: string
  /** The camera exists here. */
  here: boolean
  days: RestoreDay[]
}

/** What an open backup holds. */
export interface RestoreCatalog {
  origin: string
  rustnvr: string | null
  created_ms: number | null
  configs: RestoreFile[]
  databases: RestoreFile[]
  cameras: RestoreCamera[]
  images: { thumbnails: number; timelapses: number }
  /** The configurations can be opened. */
  has_passphrase: boolean
}

/** `POST /restore/run`. */
export interface RestoreRunInput {
  database?: string | null
  videos: { camera: string; to?: string; from_day: string; to_day: string }[]
  images: boolean
  protect: boolean
}

export interface RestoreProgress {
  running: boolean
  cancelled: boolean
  files_done: number
  files_total: number
  bytes_done: number
  bytes_total: number
  skipped: number
  current: string | null
  errors: string[]
  more_errors: number
  started_ms: number
  finished_ms: number | null
  database_ready: boolean
}

/** `GET /restore/status`. */
export interface RestoreState {
  open: boolean
  origin: string | null
  progress: RestoreProgress | null
}

/** POST /api/v1/backups/recovery. */
export interface BackupRecovery {
  origin: string
  recovery_code: string
  targets: string[]
}

/** Kept pictures of one camera on one day (`GET /ai/captures`). */
export interface CaptureDay {
  camera: string
  /** `YYYY-MM-DD` (UTC). */
  day: string
  count: number
  bytes: number
}

/** A kept picture and what the recognition found in it then. */
export interface CapturePicture {
  file: string
  at_ms: number
  event: number | null
  picture: number | null
  line: string | null
  provider: string
  ms: number
  found: DetectedObject[]
  /** Labels that counted for the camera (objects, zones, line). */
  kept: string[]
}

/** Body of `POST /api/v1/ai/captures/delete` and `…/delete/preview`: kept pictures analysed in `[from_ms, to_ms)` matching every filter given. */
export interface CaptureSelection {
  /** null: every camera. */
  camera: string | null
  /** null: since the oldest. */
  from_ms: number | null
  /** null: now. */
  to_ms: number | null
  /** `none`: nothing counted for the camera (the noise); `some`: something did; null: both. */
  kept: 'none' | 'some' | null
  /** Only the pictures where one of these labels counted; null: any. */
  objects: string[] | null
}

/** What a bulk deletion of kept pictures found or did. */
export interface CapturesSelected {
  count: number
  /** Their size, `.json` included. */
  bytes: number
  /** false for the preview. */
  deleted: boolean
}

/** The recognition replayed on the kept pictures of a day (`POST /ai/replay`). */
export interface ReplayResult {
  provider: string
  pictures: { before: CapturePicture; found: DetectedObject[]; kept: string[]; ms: number; changed: boolean }[]
  changed: number
  /** Pictures of the day left out (beyond 200). */
  skipped: number
}

/** Scan the kept pictures of a period for faces (`POST /ai/faces/scan`). */
export interface FaceScanRequest {
  /** One camera; null: all of them. */
  camera: string | null
  /** Pictures taken at or after (ms); null: the oldest. */
  from_ms: number | null
  /** Pictures taken before (ms); null: now. */
  to_ms: number | null
  /** Cosine similarity to group two faces; null: the default (~0.363). */
  similarity?: number | null
  /** Minimum detection confidence to keep a face; null: the default (~0.7). */
  min_score?: number | null
  /** Minimum face side as a fraction of the picture; null: the default (~0.04). */
  min_face?: number | null
}

/** One face found by a scan, pointing at the kept picture it is in. */
export interface ScannedFace {
  camera: string
  /** `YYYY-MM-DD` (UTC) folder of the picture. */
  day: string
  file: string
  /** When the picture was taken (ms since the Unix epoch). */
  at_ms: number
  /** Face box as fractions of the picture, `[x0, y0, x1, y1]`. */
  bbox: [number, number, number, number]
  /** Detection confidence, 0..1. */
  score: number
}

/** A group of faces that look like the same person. */
export interface FaceGroup {
  /** The face to show for the group (biggest, most confident). */
  representative: ScannedFace
  /** Every face in the group, the most confident first. */
  faces: ScannedFace[]
}

/** What a face scan found (`POST /ai/faces/scan`). */
export interface FaceScanResult {
  /** Pictures looked at. */
  pictures: number
  /** Faces found in all. */
  faces: number
  /** The groups, the largest first. */
  groups: FaceGroup[]
  /** Whether the scan stopped at its limit. */
  truncated: boolean
}

/** An enrolled person (`GET /ai/faces/people`). */
export interface Person {
  id: number
  name: string
  /** When created (ms since the Unix epoch). */
  created_ms: number
  /** How many reference faces they have. */
  faces: number
  /** Present if they have at least one face (fetch the picture by face id). */
  thumbnail?: string
}

/** One reference face of a person (`GET /ai/faces/people/{id}`). */
export interface PersonFace {
  id: number
  /** Face id, for `GET /ai/faces/thumb/{id}`. */
  thumbnail: string
  camera: string
  day: string
  file: string
  at_ms: number
}

/** Enrol faces picked in a scan (`POST /ai/faces/people`). */
export interface EnrollRequest {
  /** New person's name; omit (or null) with `person`. */
  name?: string | null
  /** Add to this existing person instead of creating one. */
  person?: number | null
  /** The faces to learn, as the scan returned them (`score` ignored). */
  faces: ScannedFace[]
}

/** What an enrolment added (`POST /ai/faces/people`). */
export interface Enrolled {
  person: Person
  /** Faces actually learned (one not found again at its box is skipped). */
  added: number
  /** Ids of the reference faces just created, to undo a wrong assignment. */
  face_ids: number[]
}

/** What removing a person or a face did (`DELETE /ai/faces/…`). */
export interface FaceRemoval {
  /** Past events the name was erased from. */
  events_cleared: number
  /** Thumbnail files not deleted yet (storage unreachable…), tried again later. */
  thumbnails_left: number
}

/** Settings of the video wall, the same on every device (`GET` / `PUT /wall`). */
export interface WallSettings {
  /** Cameras shown, in this order; empty: every camera. */
  cameras: string[]
  /** Cameras per row, 1 to 4; null: chosen from the number of cameras. */
  columns: number | null
  /** The camera with motion is enlarged. */
  focus: boolean
}

/** Mean and peak of a measure over one point: `[mean, peak]`. */
export type MeanPeak = [number, number]

/** One point of `GET /usage`. */
export interface UsagePoint {
  /** Start of the point (ms since the Unix epoch). */
  t: number
  /** Processor, % of one core (server: RustNVR and its FFmpeg; camera: its FFmpeg and recording thread). */
  cpu?: MeanPeak
  /** Memory, bytes (same scopes; a camera: its FFmpeg). */
  mem?: MeanPeak
  /** Bit rate received, kbit/s. */
  kbps?: MeanPeak
  /** Graphics chip busy share, % (server only). */
  gpu?: MeanPeak
  /** Processor of the machine, % of all cores (server only). */
  host_cpu?: MeanPeak
  /** Memory in use on the machine, bytes (server only). */
  host_mem?: MeanPeak
  /** Network interface of the default route: received, kbit/s (server only). */
  net_rx?: MeanPeak
  /** Same interface: sent, kbit/s (server only). */
  net_tx?: MeanPeak
  /** Object recognition analyses, and their total time in ms. */
  ai_count: number
  ai_ms: number
}

/** The points of the server (`camera: null`) or of a camera. */
export interface UsageSeries {
  camera: string | null
  points: UsagePoint[]
}

/** GET /api/v1/usage?period=1h|24h|7d. */
export interface UsageView {
  period: '1h' | '24h' | '7d'
  /** Length of one point. */
  step_ms: number
  from_ms: number
  to_ms: number
  /** Processor cores of the machine. */
  cores: number
  memory_total_bytes: number | null
  /** The server first, then the cameras. */
  series: UsageSeries[]
}

/** `GET /languages`: translation files added next to the configuration. */
export interface Languages {
  /** Sorted by code. */
  languages: LanguageFile[]
  /** `GET /languages` only: the language of RustNVR itself (`web.language`), `null` when not chosen. */
  server?: string | null
}

/** One translation file added by the user (`<config folder>/lang/<code>.json`). */
export interface LanguageFile {
  /** Language code: the file name without `.json` (`da`, `pt-br`…). */
  code: string
  /** Name of the language in itself (`language.name` of the file, « Dansk »), if it has one. */
  name?: string
  /** Texts with a translation (the others show in English). */
  translated: number
}

/** What an entry of « Quoi de neuf » is about (`GET /whats-new`). */
export type WhatsNewKind = 'new' | 'improved' | 'fixed' | 'changed' | 'action'

export interface WhatsNewEntry {
  kind: WhatsNewKind
  text: string
  /** A page of the interface (`/settings`). */
  link: string | null
}

export interface WhatsNewRelease {
  version: string
  /** Publication day, `2026-12-20`. */
  date: string
  /** Page with the full notes. */
  url: string
  entries: WhatsNewEntry[]
}

/** `GET /whats-new`: the releases up to the running one, newest first. */
export interface WhatsNew {
  current: string
  /** The server keeps what this account has seen; otherwise the browser does. */
  tracked: boolean
  /** Releases not seen yet, newest first. */
  unread: string[]
  releases: WhatsNewRelease[]
}
