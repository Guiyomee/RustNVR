import { Radar, Search } from 'lucide-react'
import { useEffect, useState } from 'react'
import { describeError } from '../../api/client'
import { discoverStreams, scanNetwork } from '../../api/endpoints'
import { formatResolution } from '../../lib/format'
import type { DiscoveryScan, DiscoveryStreams, FoundDevice, FoundStream } from '../../types/api'
import { Button } from '../ui/Button'
import { Badge } from '../ui/Card'
import { Modal } from '../ui/Modal'
import type { CameraPreset } from './CameraForm'
import { t } from '../../lib/i18n'

const inputCls = 'h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm outline-none focus:border-accent disabled:opacity-60'

function streamLabel(s: FoundStream): string {
  const size = s.width && s.height ? ` · ${formatResolution(s.width, s.height)}` : ''
  return `${s.label} · ${s.codec ?? t('discoveryDialog.unknownCodec')}${size}${s.recordable ? '' : t('discoveryDialog.cannotBeRecorded')}`
}

function deviceTitle(d: FoundDevice): string {
  return d.name ?? d.hardware ?? d.server ?? (d.onvif ? t('discoveryDialog.oNVIFCamera') : t('discoveryDialog.rTSPServer'))
}

/** One device: its credentials, then its streams to choose from. */
function DevicePanel({ device, onChoose }: { device: FoundDevice; onChoose: (p: CameraPreset) => void }) {
  const [username, setUsername] = useState('admin')
  const [password, setPassword] = useState('')
  const [busy, setBusy] = useState(false)
  const [result, setResult] = useState<DiscoveryStreams | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [main, setMain] = useState('')
  const [sub, setSub] = useState('')
  const [name, setName] = useState('')
  const [onvifPort, setOnvifPort] = useState('')

  const find = async () => {
    setBusy(true)
    setError(null)
    setResult(null)
    try {
      const r = await discoverStreams({ address: device.address, xaddr: device.xaddr, rtsp_port: device.rtsp_port, server: device.server, username: username.trim() || null, password: password || null })
      setResult(r)
      setOnvifPort(r.onvif_port ? String(r.onvif_port) : '')
      const recordable = r.streams.filter((s) => s.recordable)
      const first = recordable[0]
      const last = recordable[recordable.length - 1]
      setMain(first?.url ?? '')
      setSub(last && last !== first ? last.url : '')
      setName([r.manufacturer, r.model].filter(Boolean).join(' ') || device.name || t('discoveryDialog.cameraAddress', { address: device.address }))
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-3 rounded-md border border-line p-3">
      <p className="text-sm font-medium">
        {deviceTitle(device)} <span className="font-mono text-xs text-muted">{device.address}</span>
      </p>
      <div className="grid gap-2 sm:grid-cols-[1fr_1fr_auto] sm:items-end">
        <label className="text-xs text-muted">
          {t('common.username')}
          <input className={`${inputCls} mt-1`} value={username} autoComplete="off" onChange={(e) => setUsername(e.target.value)} />
        </label>
        <label className="text-xs text-muted">
          {t('common.password')}
          <input className={`${inputCls} mt-1`} type="password" value={password} autoComplete="new-password" onChange={(e) => setPassword(e.target.value)} />
        </label>
        <Button icon={<Search className="size-4" />} disabledReason={busy ? t('discoveryDialog.lookingForTheStreamsUp') : null} onClick={() => void find()}>
          {busy ? t('discoveryDialog.looking') : t('discoveryDialog.findTheStreams')}
        </Button>
      </div>
      <p className="text-xs text-muted">{t('discoveryDialog.thoseOfTheCameraSome')}</p>
      {error && <p className="text-sm text-err">{error}</p>}
      {result && (
        <div className="space-y-3">
          {result.error ? (
            <p className="rounded-md border border-err/40 bg-err/10 px-3 py-2 text-sm text-err">{result.error}</p>
          ) : (
            <p className="text-xs text-ok">
              {result.onvif ? t('discoveryDialog.streamsReadThroughONVIF') : t('discoveryDialog.streamsFoundAtTheUsual')}
              {result.onvif ? [result.manufacturer, result.model].filter(Boolean).map((v) => ` · ${v}`).join('') : result.manufacturer}
            </p>
          )}
          {result.streams.length > 0 && (
            <>
              <label className="block text-xs text-muted">
                {t('discoveryDialog.cameraName')}
                <input className={`${inputCls} mt-1`} value={name} onChange={(e) => setName(e.target.value)} />
              </label>
              <fieldset className="space-y-1">
                <legend className="text-xs font-medium text-muted">{t('discoveryDialog.mainStreamRecorded')}</legend>
                {result.streams.map((s) => (
                  <label key={s.url} className={`flex items-start gap-2 text-sm ${s.recordable ? '' : 'opacity-50'}`}>
                    <input type="radio" name="main" className="mt-1 accent-accent" disabled={!s.recordable} checked={main === s.url} onChange={() => setMain(s.url)} />
                    <span>
                      {streamLabel(s)}
                      <span className="block break-all font-mono text-xs text-muted">{s.url}</span>
                    </span>
                  </label>
                ))}
              </fieldset>
              <fieldset className="space-y-1">
                <legend className="text-xs font-medium text-muted">{t('discoveryDialog.subStreamLiveViewAnd')}</legend>
                <label className="flex items-center gap-2 text-sm">
                  <input type="radio" name="sub" className="accent-accent" checked={sub === ''} onChange={() => setSub('')} />
                  {t('common.none')}
                </label>
                {result.streams
                  .filter((s) => s.url !== main && s.recordable)
                  .map((s) => (
                    <label key={s.url} className="flex items-center gap-2 text-sm">
                      <input type="radio" name="sub" className="accent-accent" checked={sub === s.url} onChange={() => setSub(s.url)} />
                      {streamLabel(s)}
                    </label>
                  ))}
              </fieldset>
              <div className="flex justify-end">
                <Button variant="primary" disabledReason={!main ? t('discoveryDialog.chooseAnH264Or') : !name.trim() ? t('discoveryDialog.giveTheCameraAName') : null} onClick={() => onChoose({ name: name.trim(), url: main, subUrl: sub, username: username.trim(), password, onvif: onvifPort })}>
                  {t('discoveryDialog.continueToAddingIt')}
                </Button>
              </div>
            </>
          )}
        </div>
      )}
    </div>
  )
}

/** Cameras → « Rechercher sur le réseau ». */
export function DiscoveryDialog({ open, onClose, onChoose }: { open: boolean; onClose: () => void; onChoose: (p: CameraPreset) => void }) {
  const [network, setNetwork] = useState('')
  const [busy, setBusy] = useState(false)
  const [scan, setScan] = useState<DiscoveryScan | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [selected, setSelected] = useState<FoundDevice | null>(null)

  // A new search each time: nothing kept (passwords included) once closed.
  useEffect(() => {
    if (!open) {
      setScan(null)
      setSelected(null)
      setError(null)
    }
  }, [open])

  const run = async () => {
    setBusy(true)
    setError(null)
    setSelected(null)
    try {
      const r = await scanNetwork(network.trim() || null)
      setScan(r)
      if (!network.trim() && r.network) setNetwork(r.network)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <Modal open={open} wide title={t('discoveryDialog.findCamerasOnTheNetwork')} onClose={onClose} footer={<Button onClick={onClose}>{t('common.close')}</Button>}>
      <div className="space-y-4">
        <p className="text-sm text-muted">{t('discoveryDialog.rustNVRLooksForONVIFCameras')}</p>
        <div className="flex flex-wrap items-end gap-2">
          <label className="min-w-56 flex-1 text-xs text-muted">
            {t('discoveryDialog.network')}
            <input className={`${inputCls} mt-1`} value={network} placeholder={t('discoveryDialog.automaticRustNVRs24EG')} onChange={(e) => setNetwork(e.target.value)} />
          </label>
          <Button variant="primary" icon={<Radar className="size-4" />} disabledReason={busy ? t('discoveryDialog.searching5S') : null} onClick={() => void run()}>
            {busy ? t('discoveryDialog.searching') : t('discoveryDialog.search')}
          </Button>
        </div>
        {error && <p className="text-sm text-err">{error}</p>}
        {scan && (
          <div className="space-y-2">
            <p className="text-xs text-muted">
              {t('discoveryDialog.devicesDeviceS', { devices: scan.devices.length })}
              {scan.network ? t('discoveryDialog.onNetwork', { network: scan.network }) : t('discoveryDialog.oNVIFOnlyLocalNetworkUnknown')}
              {t('discoveryDialog.inTookMsS', { took_ms: (scan.took_ms / 1000).toFixed(1) })}
            </p>
            {scan.devices.length === 0 ? (
              <p className="text-sm text-muted">{t('discoveryDialog.noDeviceFoundCheckThe')}</p>
            ) : (
              <ul className="divide-y divide-line rounded-md border border-line">
                {scan.devices.map((d) => (
                  <li key={d.address}>
                    <button type="button" className={`flex w-full flex-wrap items-center gap-2 px-3 py-2 text-left text-sm hover:bg-line/30 ${selected?.address === d.address ? 'bg-accent/10' : ''}`} onClick={() => setSelected(d)}>
                      <span className="w-28 font-mono text-xs">{d.address}</span>
                      <span className="min-w-0 flex-1 truncate">{deviceTitle(d)}</span>
                      {d.onvif && <Badge tone="info">ONVIF</Badge>}
                      {d.rtsp_port && <Badge>{`RTSP :${d.rtsp_port}`}</Badge>}
                      {d.camera && <Badge tone="ok">{t('discoveryDialog.alreadyAddedCamera', { camera: d.camera })}</Badge>}
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>
        )}
        {selected && <DevicePanel key={selected.address} device={selected} onChoose={onChoose} />}
      </div>
    </Modal>
  )
}
