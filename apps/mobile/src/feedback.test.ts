import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { submitFeedback } from './feedback'

vi.mock('./build-info', () => ({ buildInformation: { channel: 'alpha' } }))
const input = { type: 'bug' as const, content: '一条合成反馈', contact: '' }

beforeEach(() => {
  vi.stubGlobal('window', globalThis)
  vi.stubGlobal('navigator', { userAgent: 'Synthetic Android' })
})
afterEach(() => vi.unstubAllGlobals())

it('posts platform and channel to the public endpoint and accepts a 201 receipt', async () => {
  const fetcher = vi.fn(async (_url: string, _options: RequestInit) => new Response('{"id":"test-id"}', { status: 201 }))
  vi.stubGlobal('fetch', fetcher)
  await expect(submitFeedback(input, '2.1.0-alpha.1')).resolves.toEqual({ id: 'test-id' })
  const [url, options] = fetcher.mock.calls[0]
  expect(url).toBe('https://api.lumatile.cn/api/v1/feedback')
  expect(options).toMatchObject({ method: 'POST', redirect: 'error' })
  expect(JSON.parse(String(options.body))).toEqual({
    ...input, platform: 'android', channel: 'alpha', appVersion: '2.1.0-alpha.1', systemVersion: 'Synthetic Android',
  })
})

it('uses RFC 7807 detail and rejects invalid success receipts', async () => {
  const fetcher = vi.fn()
    .mockResolvedValueOnce(new Response('{"detail":"请稍后再试"}', { status: 429, headers: { 'Content-Type': 'application/problem+json' } }))
    .mockResolvedValueOnce(new Response('{"id":" "}', { status: 201 }))
    .mockResolvedValueOnce(new Response('null', { status: 201 }))
  vi.stubGlobal('fetch', fetcher)
  await expect(submitFeedback(input, '2.1.0')).rejects.toThrow('请稍后再试')
  await expect(submitFeedback(input, '2.1.0')).rejects.toThrow('响应无效')
  await expect(submitFeedback(input, '2.1.0')).rejects.toThrow('响应无效')
})
