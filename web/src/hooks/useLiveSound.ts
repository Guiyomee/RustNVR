import { useCallback, useEffect, useRef, useState, type RefObject } from 'react'
import { useStoredFlag } from './useUi'

/**
 * The sound of a live view: heard at once unless the viewer turned it off
 * (kept in this browser), cut while talking through the camera. Browsers
 * only play a sound once the page was clicked or typed in: a page opened
 * from a link or reloaded starts muted, and the sound comes with the next
 * click. The sound button carries `data-live-sound` and calls `toggle`.
 * With `forced`, the sound follows it instead (the control center's grid
 * says which cameras are heard). With `start`, the sound starts so and
 * the viewer's choice is not kept (the large view of the control center
 * starts as its tile in the grid).
 */
export function useLiveSound(videoRef: RefObject<HTMLVideoElement | null>, talking: boolean, forced?: boolean, start?: boolean) {
  const [storedOn, setStoredOn] = useStoredFlag('rustnvr.liveSound', true)
  const [localOn, setLocalOn] = useState(start ?? true)
  const own = useRef(start !== undefined).current
  const soundOn = own ? localOn : storedOn
  const setSoundOn = own ? setLocalOn : setStoredOn
  const [allowed, setAllowed] = useState(() => navigator.userActivation?.hasBeenActive ?? false)
  const heard = (forced ?? soundOn) && allowed

  useEffect(() => {
    if (allowed) return
    const allow = (e: Event) => {
      // The sound button handles its own click.
      if (e.target instanceof Element && e.target.closest('[data-live-sound]')) return
      setAllowed(true)
    }
    window.addEventListener('pointerdown', allow, true)
    window.addEventListener('keydown', allow, true)
    return () => {
      window.removeEventListener('pointerdown', allow, true)
      window.removeEventListener('keydown', allow, true)
    }
  }, [allowed])

  const refused = useCallback(() => setAllowed(false), [])

  useEffect(() => {
    const video = videoRef.current
    if (!video) return
    video.muted = !heard || talking
    if (video.paused && video.readyState > 0) playLive(video, refused)
  }, [videoRef, heard, talking, refused])

  const toggle = () => {
    if (heard) {
      setSoundOn(false)
    } else {
      setAllowed(true)
      setSoundOn(true)
    }
  }
  return { heard, toggle, refused }
}

/**
 * Plays a live video; when the browser refuses its sound, plays it muted
 * and calls `refused` (the sound comes back with the next click).
 */
export function playLive(video: HTMLVideoElement, refused: () => void) {
  video.play().catch(() => {
    if (video.muted) return
    video.muted = true
    refused()
    void video.play().catch(() => undefined)
  })
}
