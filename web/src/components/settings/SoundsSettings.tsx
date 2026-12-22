import { Check, Download, Mic, Pencil, Play, Square, Trash2, Upload, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { describeError } from '../../api/client'
import { deleteSound, getSounds, getSpeech, installSpeech, renameSound, soundAudioUrl, uploadSound } from '../../api/endpoints'
import { useReadOnly } from '../../auth/AuthGate'
import { useAsync } from '../../hooks/useAsync'
import { formatBytes } from '../../lib/format'
import { recordMicrophone, soundLength, soundName, type MicRecording } from '../../lib/sounds'
import type { Sound } from '../../types/api'
import { Button, IconButton } from '../ui/Button'
import { ConfirmDialog } from '../ui/Modal'
import { ErrorState, LoadingState } from '../ui/States'
import { t } from '../../lib/i18n'

const inputCls = 'h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none focus:border-accent disabled:opacity-60'

/** A file's name without its extension, as the default name of its sound. */
function baseName(file: File): string {
  return file.name.replace(/\.[^.]+$/, '').slice(0, 64)
}

/**
 * Paramètres → Sons: the sounds played through the cameras' loudspeakers
 * (under the live view, from Home Assistant, the API or the AI assistant).
 * Add from a file or the microphone, listen, rename, remove.
 */
export function SoundsSettings() {
  const library = useAsync(() => getSounds(), [])
  const readOnly = useReadOnly()
  const [name, setName] = useState('')
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null)
  const [recording, setRecording] = useState<MicRecording | null>(null)
  const [listening, setListening] = useState<string | null>(null)
  const [editing, setEditing] = useState<{ id: string; name: string } | null>(null)
  const [removing, setRemoving] = useState<Sound | null>(null)
  const file = useRef<HTMLInputElement>(null)
  const audio = useRef<HTMLAudioElement | null>(null)

  // Leaving the page stops what plays and what records.
  useEffect(
    () => () => {
      audio.current?.pause()
      void recording?.stop()
    },
    [recording],
  )

  if (library.loading && !library.data) return <LoadingState compact />
  if (!library.data) return <ErrorState error={library.error} onRetry={library.reload} compact />
  const lib = library.data
  const own = lib.sounds.filter((s) => !s.builtin).length

  const send = async (blob: Blob, fallback: string) => {
    const chosen = name.trim() || fallback
    setBusy(true)
    setMessage(null)
    try {
      const added = await uploadSound(chosen, blob)
      setName('')
      setMessage({ ok: true, text: t('sounds.added', { name: added.name, length: soundLength(added.duration_ms) }) })
      library.reload()
    } catch (e) {
      setMessage({ ok: false, text: describeError(e) })
    } finally {
      setBusy(false)
    }
  }

  const onFile = (picked: File | undefined) => {
    if (!picked) return
    if (picked.size > lib.max_bytes) {
      setMessage({ ok: false, text: t('sounds.tooBig', { mb: Math.round(lib.max_bytes / 1024 / 1024) }) })
      return
    }
    void send(picked, baseName(picked))
  }

  const finishRecording = async (rec: MicRecording) => {
    setRecording(null)
    const blob = await rec.stop()
    if (blob) void send(blob, t('sounds.recordingName', { time: new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }) }))
  }

  const startRecording = async () => {
    setMessage(null)
    try {
      let rec: MicRecording | null = null
      rec = await recordMicrophone(lib.max_seconds, () => {
        if (rec) void finishRecording(rec)
      })
      setRecording(rec)
    } catch (e) {
      setMessage({ ok: false, text: e instanceof DOMException && e.name === 'NotAllowedError' ? t('talk.microphoneDenied') : describeError(e) })
    }
  }

  const listen = (sound: Sound) => {
    audio.current?.pause()
    if (listening === sound.id) {
      setListening(null)
      return
    }
    const player = new Audio(soundAudioUrl(sound.id))
    player.onended = () => setListening(null)
    player.onerror = () => setListening(null)
    audio.current = player
    setListening(sound.id)
    void player.play().catch(() => setListening(null))
  }

  const saveName = async () => {
    if (!editing) return
    try {
      await renameSound(editing.id, editing.name)
      setEditing(null)
      library.reload()
    } catch (e) {
      setMessage({ ok: false, text: describeError(e) })
    }
  }

  const remove = async (sound: Sound) => {
    setRemoving(null)
    try {
      await deleteSound(sound.id)
      library.reload()
    } catch (e) {
      setMessage({ ok: false, text: describeError(e) })
    }
  }

  const cannotAdd = readOnly
    ? readOnly
    : !lib.writable
      ? t('sounds.noFolder')
      : own >= 50
        ? t('sounds.full')
        : busy
          ? t('sounds.sending')
          : null
  const cannotRecord =
    cannotAdd ??
    (!window.isSecureContext
      ? t('talk.needsHttps')
      : !lib.any_format
        ? t('sounds.recordingNeedsFfmpeg')
        : typeof MediaRecorder === 'undefined'
          ? t('sounds.noRecorder')
          : null)

  return (
    <div className="space-y-4 px-5 py-4 text-sm">
      <p className="text-muted">{t('sounds.intro', { seconds: lib.max_seconds })}</p>

      <div className="space-y-2">
        <label className="block max-w-md">
          <span className="text-xs text-muted">{t('sounds.nameOfTheNewSound')}</span>
          <input className={inputCls} value={name} maxLength={64} placeholder={t('sounds.namePlaceholder')} onChange={(e) => setName(e.target.value)} />
        </label>
        <div className="flex flex-wrap items-center gap-2">
          <input
            ref={file}
            type="file"
            className="hidden"
            accept={lib.any_format ? 'audio/*,video/webm,.mp3,.wav,.ogg,.m4a,.aac,.flac,.opus,.webm' : '.wav,audio/wav'}
            onChange={(e) => {
              onFile(e.target.files?.[0])
              e.target.value = ''
            }}
          />
          <Button size="sm" icon={<Upload className="size-3.5" />} disabledReason={cannotAdd} onClick={() => file.current?.click()}>
            {t('sounds.addFile')}
          </Button>
          {recording ? (
            <Button size="sm" variant="danger" className="animate-pulse" icon={<Square className="size-3.5" />} onClick={() => void finishRecording(recording)}>
              {t('sounds.stopRecording')}
            </Button>
          ) : (
            <Button size="sm" icon={<Mic className="size-3.5" />} disabledReason={cannotRecord} onClick={() => void startRecording()}>
              {t('sounds.record')}
            </Button>
          )}
          {busy && <span className="text-xs text-muted">{t('sounds.sending')}</span>}
        </div>
        <p className="text-xs text-muted">
          {lib.any_format ? t('sounds.formats', { seconds: lib.max_seconds, mb: Math.round(lib.max_bytes / 1024 / 1024) }) : t('sounds.wavOnly', { seconds: lib.max_seconds })}
        </p>
        {message && <p className={`text-xs ${message.ok ? 'text-ok' : 'text-err'}`}>{message.text}</p>}
      </div>

      <ul className="divide-y divide-line rounded-md border border-line">
        {lib.sounds.map((sound) => (
          <li key={sound.id} className="flex flex-wrap items-center gap-2 px-3 py-2">
            <IconButton
              label={listening === sound.id ? t('sounds.stopListening') : t('sounds.listen')}
              icon={listening === sound.id ? <Square className="size-4" /> : <Play className="size-4" />}
              onClick={() => listen(sound)}
            />
            {editing?.id === sound.id ? (
              <form
                className="flex min-w-0 flex-1 items-center gap-1"
                onSubmit={(e) => {
                  e.preventDefault()
                  void saveName()
                }}
              >
                <input
                  className={inputCls}
                  autoFocus
                  maxLength={64}
                  aria-label={t('sounds.newName')}
                  value={editing.name}
                  onChange={(e) => setEditing({ id: sound.id, name: e.target.value })}
                />
                <IconButton label={t('common.save')} icon={<Check className="size-4" />} type="submit" disabledReason={editing.name.trim() ? null : t('sounds.nameRequired')} />
                <IconButton label={t('common.cancel')} icon={<X className="size-4" />} onClick={() => setEditing(null)} />
              </form>
            ) : (
              <div className="min-w-0 flex-1">
                <span className="font-medium">{soundName(sound)}</span>
                <span className="ml-2 text-xs text-muted">
                  {soundLength(sound.duration_ms)}
                  {sound.builtin && ` · ${t('sounds.providedByRustNVR')}`}
                </span>
              </div>
            )}
            {!sound.builtin && editing?.id !== sound.id && (
              <>
                <IconButton label={t('sounds.rename')} icon={<Pencil className="size-4" />} disabledReason={readOnly} onClick={() => setEditing({ id: sound.id, name: sound.name })} />
                <IconButton label={t('common.delete')} icon={<Trash2 className="size-4" />} disabledReason={readOnly} onClick={() => setRemoving(sound)} />
              </>
            )}
          </li>
        ))}
      </ul>

      <SpeechSection />

      <ConfirmDialog
        open={removing !== null}
        title={t('sounds.deleteTitle')}
        message={t('sounds.deleteMessage', { name: removing ? soundName(removing) : '' })}
        confirmLabel={t('common.delete')}
        danger
        onConfirm={() => removing && void remove(removing)}
        onCancel={() => setRemoving(null)}
      />
    </div>
  )
}

/**
 * The text to speech: Piper and the voice of the language of RustNVR,
 * downloaded once by the server (administrators), then « Dire » in the
 * « Haut-parleur » card, Home Assistant and the AI assistant.
 */
function SpeechSection() {
  const speech = useAsync(() => getSpeech(), [])
  const readOnly = useReadOnly()
  const [error, setError] = useState<string | null>(null)
  const installing = speech.data?.installing ?? false
  const reload = speech.reload

  // While it downloads, its state is read again every 2 s.
  useEffect(() => {
    if (!installing) return
    const timer = window.setInterval(reload, 2000)
    return () => window.clearInterval(timer)
  }, [installing, reload])

  const status = speech.data
  if (!status) return null

  const install = async () => {
    setError(null)
    try {
      await installSpeech()
      speech.reload()
    } catch (e) {
      setError(describeError(e))
    }
  }

  return (
    <section className="space-y-2 rounded-md border border-line px-4 py-3">
      <h3 className="font-medium">{t('speech.title')}</h3>
      <p className="text-xs text-muted">{t('speech.intro')}</p>
      {!status.supported ? (
        <p className="text-xs text-muted">{t('speech.unsupported')}</p>
      ) : status.installed ? (
        <p className="text-xs text-ok">{t('speech.installed', { voice: status.voice })}</p>
      ) : (
        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            icon={<Download className="size-3.5" />}
            disabledReason={readOnly ?? (installing ? t('speech.installing') : null)}
            onClick={() => void install()}
          >
            {installing ? t('speech.installing') : t('speech.install', { size: formatBytes(status.download_bytes) })}
          </Button>
          <span className="text-xs text-muted">{t('speech.voice', { voice: status.voice })}</span>
        </div>
      )}
      {(error ?? (!installing ? status.error : null)) && <p className="text-xs text-err">{t('speech.failed', { error: error ?? status.error ?? '' })}</p>}
      {status.supported && <p className="text-xs text-muted">{t('speech.license', { license: status.license })}</p>}
    </section>
  )
}
