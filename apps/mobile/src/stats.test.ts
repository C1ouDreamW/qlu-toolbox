import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { getInstallId, sendStatsBeacon } from './stats'

const information = vi.hoisted(() => ({ telemetryEnabled: true, channel: 'stable' }))
vi.mock('./build-info', () => ({ buildInformation: information }))

beforeEach(() => {
  vi.stubGlobal('window', globalThis)
  Object.assign(information, { telemetryEnabled: true, channel: 'stable' })
})
afterEach(() => vi.unstubAllGlobals())

it('preserves the existing install ID and sends only the Android public beacon fields', async () => {
  const id = '11111111-1111-4111-8111-111111111111'
  const getItem = vi.fn().mockReturnValue(id)
  const setItem = vi.fn()
  vi.stubGlobal('localStorage', { getItem, setItem })
  const fetcher = vi.fn(async (_url: URL, _options: RequestInit) => new Response(null, { status: 204 }))
  vi.stubGlobal('fetch', fetcher)
  await sendStatsBeacon('2.1.0')
  const [url, options] = fetcher.mock.calls[0]
  expect(url.origin + url.pathname).toBe('https://api.lumatile.cn/api/v1/telemetry/beacon')
  expect(Object.fromEntries(url.searchParams)).toEqual({ client: 'android', channel: 'stable', v: '2.1.0', os: 'android', id })
  expect(options).toMatchObject({ cache: 'no-store', redirect: 'error' })
  expect(getItem).toHaveBeenCalledWith('installId')
  expect(setItem).not.toHaveBeenCalled()
})

it('does not access local storage or the network when telemetry is disabled', async () => {
  const fetcher = vi.fn()
  const getItem = vi.fn()
  vi.stubGlobal('fetch', fetcher)
  vi.stubGlobal('localStorage', { getItem })
  information.telemetryEnabled = false
  await sendStatsBeacon('2.1.0')
  expect(fetcher).not.toHaveBeenCalled()
  expect(getItem).not.toHaveBeenCalled()
})

it('generates a UUID on WebViews without randomUUID while keeping legacy IDs unchanged', () => {
  const getItem = vi.fn().mockReturnValueOnce('android-legacy-install-id').mockReturnValue(null)
  const setItem = vi.fn()
  vi.stubGlobal('localStorage', { getItem, setItem })
  vi.stubGlobal('crypto', { getRandomValues: (bytes: Uint8Array) => bytes.fill(0xaa) })
  expect(getInstallId()).toBe('android-legacy-install-id')
  expect(setItem).not.toHaveBeenCalled()
  expect(getInstallId()).toBe('aaaaaaaa-aaaa-4aaa-aaaa-aaaaaaaaaaaa')
  expect(setItem).toHaveBeenCalledWith('installId', 'aaaaaaaa-aaaa-4aaa-aaaa-aaaaaaaaaaaa')
})
