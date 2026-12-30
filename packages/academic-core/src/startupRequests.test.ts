import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { createStartupRequests } from './startupRequests'

const start = new Date(2026, 11, 30, 23, 59, 59).getTime()
const cache = new Map<string, string>()
const storage = {
  getItem: (key: string) => cache.get(key) ?? null,
  setItem: (key: string, value: string) => { cache.set(key, value) },
}
const launch = () => createStartupRequests(storage)
const item = { id: 'news', title: '公告', body: '示例', level: 'info', url: 'https://lumatile.cn' }

beforeEach(() => {
  cache.clear()
  vi.useFakeTimers()
  vi.setSystemTime(start)
})
afterEach(() => { vi.useRealTimers() })

it('keeps the manual limit independent and lets a manual success restart the six-hour automatic window', async () => {
  const check = vi.fn(async () => null)
  expect((await launch().update('stable', false, check)).status).toBe('checked')
  vi.setSystemTime(start + 1_000)
  expect((await launch().update('stable', true, check)).status).toBe('checked')
  vi.setSystemTime(start + 30_999)
  expect((await launch().update('stable', true, check)).status).toBe('cooldown')
  expect((await launch().update('alpha', false, check)).status).toBe('checked')
  vi.setSystemTime(start + 31_000)
  check.mockRejectedValueOnce(new Error('offline'))
  expect((await launch().update('stable', true, check)).status).toBe('failed')
  expect((await launch().update('stable', true, check)).status).toBe('cooldown')
  vi.setSystemTime(start + 6 * 3_600_000)
  expect((await launch().update('stable', false, check)).status).toBe('cooldown')
  vi.setSystemTime(start + 6 * 3_600_000 + 1_000)
  expect((await launch().update('stable', false, check)).status).toBe('checked')
  expect(check).toHaveBeenCalledTimes(5)
})

it('backs off failed automatic requests, permits a manual retry and never suppresses a mandatory update on restart', async () => {
  const check = vi.fn(async () => ({ mandatory: true, directApkUrl: 'https://example.invalid/app.apk' }))
    .mockRejectedValueOnce(new Error('offline'))
  const run = (manual = false) => launch().update('stable', manual, check, value => value.mandatory)
  expect((await run()).status).toBe('failed')
  vi.setSystemTime(start + 299_999)
  expect((await run()).status).toBe('cooldown')
  expect((await run(true)).status).toBe('checked')
  expect((await run()).status).toBe('checked')
  expect([...cache.values()].join('')).not.toContain('app.apk')
})

it('does not overlap automatic and manual requests and survives readonly storage', async () => {
  const requests = createStartupRequests({ ...storage, setItem() { throw new Error('quota') } })
  const check = vi.fn(async () => null)
  const first = requests.update('stable', false, check)
  expect((await requests.update('stable', true, check)).status).toBe('cooldown')
  await first
  expect((await requests.update('stable', false, check)).status).toBe('cooldown')
  expect(check).toHaveBeenCalledTimes(1)
})

it('sends once per local calendar day, retrying only after five minutes on failure', async () => {
  const send = vi.fn(async () => true)
  const requests = launch()
  await Promise.all([requests.beacon(send), requests.beacon(send)])
  await launch().beacon(send)
  expect(send).toHaveBeenCalledTimes(1)
  vi.setSystemTime(start + 1_000)
  send.mockResolvedValueOnce(false)
  await launch().beacon(send)
  vi.setSystemTime(start + 300_999)
  await launch().beacon(send)
  expect(send).toHaveBeenCalledTimes(2)
  vi.setSystemTime(start + 301_000)
  await launch().beacon(send)
  await launch().beacon(send)
  expect(send).toHaveBeenCalledTimes(3)
})

it('recovers from corrupt, invalid and future timestamps', async () => {
  const check = vi.fn(async () => null)
  for (const raw of ['{', 'null', `{"successAt":"${start}"}`, `{"failedAt":${start + 1}}`]) {
    cache.set('lumatile:request:stable:update', raw)
    expect((await launch().update('stable', false, check)).status).toBe('checked')
  }
  vi.setSystemTime(start - 1)
  expect((await launch().update('stable', false, check)).status).toBe('checked')
})

it('reuses only safe, unexpired announcements and recognizes an explicit empty response for one hour', async () => {
  const fetchItem = vi.fn<() => Promise<unknown>>(async () => null)
  const read = () => launch().announcement('stable', fetchItem)
  expect(await read()).toBeNull()
  vi.setSystemTime(start + 3_599_999)
  expect(await read()).toBeNull()
  expect(fetchItem).toHaveBeenCalledTimes(1)
  vi.setSystemTime(start + 3_600_000)
  fetchItem.mockResolvedValueOnce({ ...item, expiresAt: new Date(start + 3_601_000).toISOString() })
  expect(await read()).toMatchObject(item)
  const key = 'lumatile:request:stable:announcement'
  cache.set(key, cache.get(key)!.replace(item.url, 'https://user@example.org'))
  expect((await read())?.url).toBeUndefined()
  expect(fetchItem).toHaveBeenCalledTimes(2)
  vi.setSystemTime(start + 3_601_000)
  expect(await read()).toBeNull()
  expect(fetchItem).toHaveBeenCalledTimes(2)
  vi.setSystemTime(start + 7_200_000)
  expect(await read()).toBeNull()
  expect(fetchItem).toHaveBeenCalledTimes(3)
})

it('backs off malformed responses separately from an offline config and still reads the config cache', async () => {
  const fetchItem = vi.fn(async () => ({}))
  const load = vi.fn(async (cacheOnly: boolean) => ({ value: 'cached', failed: !cacheOnly }))
  for (const elapsed of [0, 299_999, 300_000]) {
    vi.setSystemTime(start + elapsed)
    expect(await launch().announcement('stable', fetchItem)).toBeNull()
    expect(await launch().config('stable', load)).toBe('cached')
  }
  expect(fetchItem).toHaveBeenCalledTimes(2)
  expect(load.mock.calls).toEqual([[false], [true], [false]])
})
