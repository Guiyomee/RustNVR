import { getPower } from '../api/endpoints'
import { useCapability, useIsDemo } from '../data/DataContext'
import { useAsync } from './useAsync'

/**
 * Whether RustNVR runs as the Home Assistant app (`GET /system/power` says
 * `home_assistant`). There, a port of the app (RTSP republication) only
 * leads to RustNVR once opened in the app's Network tab too. False while
 * unknown or on error.
 */
export function useInHomeAssistant(): boolean {
  const demo = useIsDemo()
  const offered = useCapability('power') === true
  const info = useAsync(() => (demo || !offered ? Promise.resolve(null) : getPower()), [demo, offered])
  return info.data?.manager === 'home_assistant'
}
