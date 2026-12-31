import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { loadRemoteConfig } from './remoteConfig'
import { logDiagnostic } from './diagnostics'

const information = vi.hoisted(() => ({ channel: 'stable', version: '2.1.0' }))
vi.mock('./build-info', () => ({ buildInformation: information }))
vi.mock('./diagnostics', () => ({ logDiagnostic: vi.fn() }))

const url = 'https://api.lumatile.cn/public/channels/stable/config.json'
const key = 'lumatile:remote-config:stable'
const envelope = {
  schemaVersion: 1, channel: 'stable', revision: 1, publishedAt: '2026-12-30T00:00:00Z', ttlSeconds: 300,
  modules: { links: { schemaVersion: 1, data: { helpDoc: 'https://lumatile.cn/help' } } },
}
let cache: Map<string, string>
const now = 1_800_000_000_000

beforeEach(() => {
  vi.mocked(logDiagnostic).mockClear()
  information.channel = 'stable'
  cache = new Map()
  vi.stubGlobal('localStorage', {
    getItem: (key: string) => cache.get(key) ?? null,
    setItem: (key: string, value: string) => cache.set(key, value),
  })
  vi.spyOn(Date, 'now').mockReturnValue(now)
})
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); vi.restoreAllMocks() })

function saveCache(fetchedAt: number) {
  cache.set(key, JSON.stringify({ envelope, fetchedAt, ttlSeconds: 300 }))
}

it('never requests Debug or a fresh Stable cache', async () => {
  const fetcher = vi.fn()
  vi.stubGlobal('fetch', fetcher)
  saveCache(now - 299_000)
  expect((await loadRemoteConfig())?.links?.helpDoc).toBe('https://lumatile.cn/help')
  information.channel = 'debug'
  expect(await loadRemoteConfig()).toBeNull()
  expect(fetcher).not.toHaveBeenCalled()
})

it('revalidates without custom headers and saves normalized TTL', async () => {
  saveCache(now - 300_000)
  const fetcher = vi.fn(async (_url: string, _options: RequestInit) =>
    new Response(JSON.stringify({ ...envelope, revision: 2, ttlSeconds: 2 })))
  vi.stubGlobal('fetch', fetcher)
  expect((await loadRemoteConfig())?.envelope.revision).toBe(2)
  expect(fetcher.mock.calls[0][0]).toBe(url)
  expect(fetcher.mock.calls[0][1]).toMatchObject({ cache: 'no-cache' })
  expect(fetcher.mock.calls[0][1].headers).toBeUndefined()
  expect(JSON.parse(cache.get(key)!)).toMatchObject({ fetchedAt: now, ttlSeconds: 300, envelope: { revision: 2, ttlSeconds: 300 } })
})

it('falls back to valid stale data on network, size, status and schema failures', async () => {
  saveCache(now - 300_000)
  const original = cache.get(key)
  for (const response of [
    () => Promise.reject(new TypeError('offline')),
    () => new Response('', { status: 503 }),
    () => new Response('{}', { headers: { 'Content-Length': '262145' } }),
    () => new Response(JSON.stringify({ ...envelope, future: '字'.repeat(90_000) })),
    () => new Response(JSON.stringify({ ...envelope, channel: 'alpha' })),
  ]) {
    cache.delete('lumatile:request:stable:config')
    const fetcher = vi.fn(response)
    vi.stubGlobal('fetch', fetcher)
    expect((await loadRemoteConfig())?.envelope.revision).toBe(1)
    expect((await loadRemoteConfig())?.envelope.revision).toBe(1)
    expect(fetcher).toHaveBeenCalledTimes(1)
    expect(cache.get(key)).toBe(original)
  }
  cache.set(key, '{broken')
  vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new TypeError('offline')))
  expect(await loadRemoteConfig()).toBeNull()
})

it('resumes revalidation after five minutes without extending the stale entry TTL', async () => {
  saveCache(now - 300_000)
  const fetcher = vi.fn().mockRejectedValueOnce(new Error('offline'))
    .mockResolvedValue(new Response(JSON.stringify({ ...envelope, revision: 2 })))
  vi.stubGlobal('fetch', fetcher)
  expect((await loadRemoteConfig())?.envelope.revision).toBe(1)
  vi.mocked(Date.now).mockReturnValue(now + 299_999)
  expect((await loadRemoteConfig())?.envelope.revision).toBe(1)
  vi.mocked(Date.now).mockReturnValue(now + 300_000)
  expect((await loadRemoteConfig())?.envelope.revision).toBe(2)
  expect(fetcher).toHaveBeenCalledTimes(2)
})

it('aborts after five seconds and still returns the stale config', async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  saveCache(now - 300_000)
  vi.stubGlobal('fetch', vi.fn((_url, { signal }: RequestInit) => new Promise((_, reject) => {
    signal!.addEventListener('abort', () => reject(new DOMException('timeout', 'AbortError')))
  })))
  const result = loadRemoteConfig()
  await vi.advanceTimersByTimeAsync(5000)
  expect((await result)?.envelope.revision).toBe(1)
  expect(logDiagnostic).toHaveBeenLastCalledWith('config', 'refresh', 'failed', { errorCode: 'timeout' })
})

it('distinguishes truncated UTF-8 from a failed connection and keeps the cached config', async () => {
  saveCache(now - 300_000)
  vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response(new Uint8Array([0xe4]))))
  expect((await loadRemoteConfig())?.envelope.revision).toBe(1)
  expect(logDiagnostic).toHaveBeenCalledExactlyOnceWith('config', 'refresh', 'failed', { errorCode: 'invalid_response' })
})
