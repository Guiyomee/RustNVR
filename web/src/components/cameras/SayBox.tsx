import { MessageSquareText } from 'lucide-react'
import { useState } from 'react'
import { describeError } from '../../api/client'
import { getSpeech, sayText } from '../../api/endpoints'
import { useAsync } from '../../hooks/useAsync'
import { soundLength } from '../../lib/sounds'
import { Button } from '../ui/Button'
import { t } from '../../lib/i18n'

/** Longest text said, in characters (as the server). */
const MAX_TEXT = 200

/**
 * « Dire » in the « Haut-parleur » card: a text said through the camera's
 * loudspeaker by the text to speech of the server. Shown only once it is
 * installed (Paramètres → Sons).
 */
export function SayBox({ camera, disabledReason }: { camera: string; disabledReason: string | null }) {
  const speech = useAsync(() => getSpeech(), [])
  const [text, setText] = useState('')
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null)

  if (!speech.data?.installed) return null

  const say = async () => {
    setBusy(true)
    setMessage(null)
    try {
      const played = await sayText(camera, text.trim())
      setMessage({ ok: true, text: t('speech.said', { length: soundLength(played.duration_ms) }) })
    } catch (e) {
      setMessage({ ok: false, text: describeError(e) })
    } finally {
      setBusy(false)
    }
  }

  const reason = disabledReason ?? (busy ? t('speech.preparing') : !text.trim() ? t('speech.textRequired') : null)
  return (
    <form
      className="space-y-1"
      onSubmit={(e) => {
        e.preventDefault()
        if (!reason) void say()
      }}
    >
      <div className="flex items-center gap-2">
        <input
          className="h-8 min-w-0 flex-1 rounded-md border border-line bg-bg-2 px-2 text-sm text-fg outline-none focus:border-accent"
          value={text}
          maxLength={MAX_TEXT}
          placeholder={t('speech.placeholder')}
          aria-label={t('speech.textToSay')}
          onChange={(e) => setText(e.target.value)}
        />
        <Button size="sm" type="submit" icon={<MessageSquareText className="size-3.5" />} disabledReason={reason}>
          {busy ? t('speech.preparing') : t('speech.say')}
        </Button>
      </div>
      {message && <p className={`text-xs ${message.ok ? 'text-muted' : 'text-err'}`}>{message.text}</p>}
    </form>
  )
}
