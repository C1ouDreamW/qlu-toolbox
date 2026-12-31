import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { DIAGNOSTICS_QUOTA_MS, isDiagnosticUuid, newDiagnosticTrace } from '@lumatile/contracts'
import fixture from '../../../packages/contracts/fixtures/diagnostics-v1.json'
import { createDiagnosticSender, diagnosticCooldown, submitFeedback } from './feedback'

vi.mock('./build-info', () => ({ buildInformation: { channel: 'alpha' } }))
const input = { type: 'bug' as const, content: '一条合成反馈', contact: '' }

beforeEach(() => {
  vi.stubGlobal('window', globalThis)
  vi.stubGlobal('navigator', { userAgent: 'Synthetic Android' })
  const items = new Map<string, string>()
  vi.stubGlobal('localStorage', {
    getItem: (id: string) => items.get(id) ?? null,
    setItem: (id: string, value: string) => items.set(id, value),
    removeItem: (id: string) => items.delete(id),
  })
})
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals() })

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

const snapshot = { id: '00000000-0000-4000-8000-000000000010', contents: JSON.stringify(fixture) }
const signal = () => new AbortController().signal
const bodyText = (body: RequestInit['body']) => new TextDecoder().decode(body as Uint8Array)
const ticket = 'b'.repeat(64)
const granted = () => Response.json({ ticket, expiresIn: 120 })
const accepted = (status = 201) => Response.json({ id: 'f1', diagnosticsAccepted: true }, { status })

it('freezes and hashes the entire UTF-8 body but sends only admission metadata before receiving a ticket', async () => {
  const fetcher = vi.fn<(url: string, options: RequestInit) => Promise<Response>>()
    .mockResolvedValueOnce(granted()).mockResolvedValueOnce(accepted())
  vi.stubGlobal('fetch', fetcher)
  const requestId = newDiagnosticTrace()
  const send = createDiagnosticSender('2.1.0', async () => true)
  await expect(send(input, snapshot, requestId, signal())).resolves.toEqual({ ok: true, id: 'f1' })
  const [prepare, upload] = fetcher.mock.calls
  expect(prepare[0]).toBe('https://api.lumatile.cn/api/v1/feedback/diagnostics/prepare')
  expect(upload[0]).toBe('https://api.lumatile.cn/api/v1/feedback/with-diagnostics')
  const metadata = JSON.parse(bodyText(prepare[1].body))
  expect(Object.keys(metadata).sort()).toEqual(['bodyBytes', 'bodySha256', 'quotaKey', 'requestId'])
  expect(isDiagnosticUuid(metadata.quotaKey)).toBe(true)
  expect(metadata.requestId).toBe(requestId)
  expect(metadata.quotaKey).not.toBe(requestId)
  const raw = bodyText(upload[1].body)
  expect(raw.endsWith(`,"diagnostics":${snapshot.contents}}`)).toBe(true)
  expect(metadata.bodyBytes).toBeGreaterThan(raw.length)
  expect(metadata.bodyBytes).toBe((upload[1].body as Uint8Array).byteLength)
  const digest = await crypto.subtle.digest('SHA-256', upload[1].body as Uint8Array<ArrayBuffer>)
  expect(metadata.bodySha256).toBe(Buffer.from(digest).toString('hex'))
  expect(upload[1]).toMatchObject({ method: 'POST', redirect: 'error', credentials: 'omit', cache: 'no-store', headers: { 'X-Diagnostics-Ticket': ticket } })
  expect(localStorage.getItem('lumatile:diagnostic-admission:alpha')).not.toMatch(new RegExp(`${ticket}|${requestId}|${input.content}`))
})

it('does not reupload after a lost receipt, and does not auto-retry or submit text', async () => {
  const fetcher = vi.fn<(url: string, options: RequestInit) => Promise<Response>>()
    .mockResolvedValueOnce(granted()).mockRejectedValueOnce(new Error('synthetic disconnect'))
    .mockResolvedValueOnce(accepted(200))
  vi.stubGlobal('fetch', fetcher)
  const id = newDiagnosticTrace()
  const send = createDiagnosticSender('2.1.0', async () => true)
  await expect(send(input, snapshot, id, signal())).resolves.toEqual({ ok: false, code: 'unknownReceipt' })
  expect(fetcher).toHaveBeenCalledTimes(2)
  await expect(send(input, snapshot, id, signal())).resolves.toEqual({ ok: true, id: 'f1' })
  expect(fetcher).toHaveBeenCalledTimes(3)
  expect(bodyText(fetcher.mock.calls[0][1].body)).toBe(bodyText(fetcher.mock.calls[2][1].body))
})

it.each([[404, 'unavailable'], [413, 'tooLarge'], [409, 'conflict']])('does not upload on admission HTTP %s', async (status, code) => {
  const fetcher = vi.fn().mockResolvedValue(new Response(null, { status }))
  vi.stubGlobal('fetch', fetcher)
  const send = createDiagnosticSender('2.1.0', async () => true)
  await expect(send(input, snapshot, newDiagnosticTrace(), signal())).resolves.toEqual({ ok: false, code })
  expect(fetcher).toHaveBeenCalledTimes(1)
})

it.each(['0', 'invalid', '31'])('仅使用申请冲突中有效的等待时间 %s，不写入安装级冷却', async after => {
  const fetcher = vi.fn().mockResolvedValue(new Response(null, { status: 409, headers: { 'Retry-After': after } }))
  vi.stubGlobal('fetch', fetcher)
  const send = createDiagnosticSender('2.1.0', async () => true)
  const result = await send(input, snapshot, newDiagnosticTrace(), signal())
  expect(result).toEqual({ ok: false, code: 'conflict', ...(after === '31' ? { retryAfter: 31 } : {}) })
  await expect(diagnosticCooldown()).resolves.toBe(0)
  expect(fetcher).toHaveBeenCalledTimes(1)
})

it('不把上传阶段的票据失效当成申请阶段的等待', async () => {
  const fetcher = vi.fn().mockResolvedValueOnce(granted())
    .mockResolvedValueOnce(new Response(null, { status: 409, headers: { 'Retry-After': '37' } }))
  vi.stubGlobal('fetch', fetcher)
  const send = createDiagnosticSender('2.1.0', async () => true)
  await expect(send(input, snapshot, newDiagnosticTrace(), signal())).resolves.toEqual({ ok: false, code: 'conflict' })
  await expect(diagnosticCooldown()).resolves.toBe(0)
  expect(fetcher).toHaveBeenCalledTimes(2)
})

it.each([[60, 120], [240, 240]])('上传阶段 429 等待覆盖未消费的票据，保留更长的服务端等待 %i', async (after, expected) => {
  vi.useFakeTimers({ toFake: ['Date'] })
  const now = Date.now()
  const fetcher = vi.fn()
    .mockResolvedValueOnce(granted())
    .mockResolvedValueOnce(new Response(null, { status: 429, headers: { 'Retry-After': String(after) } }))
    .mockResolvedValueOnce(granted())
    .mockResolvedValueOnce(accepted())
  vi.stubGlobal('fetch', fetcher)
  const send = createDiagnosticSender('2.1.0', async () => true)
  const id = newDiagnosticTrace()
  await expect(send(input, snapshot, id, signal())).resolves.toEqual({ ok: false, code: 'rateLimited', retryAfter: expected })
  await expect(diagnosticCooldown()).resolves.toBe(now + expected * 1000)
  vi.setSystemTime(now + expected * 1000 - 1)
  await expect(send(input, snapshot, id, signal())).resolves.toMatchObject({ code: 'rateLimited' })
  vi.setSystemTime(now + expected * 1000)
  expect(fetcher).toHaveBeenCalledTimes(2)
  await expect(send(input, snapshot, id, signal())).resolves.toEqual({ ok: true, id: 'f1' })
  expect(bodyText(fetcher.mock.calls[0][1].body)).toBe(bodyText(fetcher.mock.calls[2][1].body))
  expect(bodyText(fetcher.mock.calls[1][1].body)).toBe(bodyText(fetcher.mock.calls[3][1].body))
})

it('rejects feedback with fewer than two Unicode characters before admission', async () => {
  const fetcher = vi.fn()
  vi.stubGlobal('fetch', fetcher)
  const send = createDiagnosticSender('2.1.0', async () => true)
  await expect(send({ ...input, content: '😀' }, snapshot, newDiagnosticTrace(), signal())).resolves.toMatchObject({ code: 'invalid' })
  expect(fetcher).not.toHaveBeenCalled()
})

it('keeps 429 cooldown across senders and rotates the quota only after 24 hours', async () => {
  const fetcher = vi.fn<(url: string, options: RequestInit) => Promise<Response>>()
    .mockResolvedValueOnce(new Response(null, { status: 429, headers: { 'Retry-After': '74' } }))
    .mockResolvedValueOnce(accepted(200)).mockResolvedValueOnce(accepted(200))
  vi.stubGlobal('fetch', fetcher)
  const now = Date.now()
  vi.useFakeTimers({ toFake: ['Date'] })
  vi.setSystemTime(now)
  const create = () => createDiagnosticSender('2.1.0', async () => true)
  await expect(create()(input, snapshot, newDiagnosticTrace(), signal())).resolves.toMatchObject({ code: 'rateLimited', retryAfter: 74 })
  await expect(diagnosticCooldown()).resolves.toBe(now + 74_000)
  await expect(create()(input, snapshot, newDiagnosticTrace(), signal())).resolves.toMatchObject({ code: 'rateLimited' })
  expect(fetcher).toHaveBeenCalledTimes(1)
  vi.setSystemTime(now + 74_000)
  await create()(input, snapshot, newDiagnosticTrace(), signal())
  vi.setSystemTime(now + DIAGNOSTICS_QUOTA_MS + 1)
  await create()(input, snapshot, newDiagnosticTrace(), signal())
  const keys = fetcher.mock.calls.map(([, options]) => JSON.parse(bodyText(options.body)).quotaKey)
  expect(keys[1]).toBe(keys[0])
  expect(keys[2]).not.toBe(keys[0])
})

it('prevents duplicate clicks, and will not upload if a pending snapshot is cleared', async () => {
  let release: (response: Response) => void = () => {}
  let started: () => void = () => {}
  const present = new Promise<void>(resolve => { started = resolve })
  const fetcher = vi.fn(() => { started(); return new Promise<Response>(resolve => { release = resolve }) })
  vi.stubGlobal('fetch', fetcher)
  let valid = true
  const send = createDiagnosticSender('2.1.0', async () => valid)
  const pending = send(input, snapshot, newDiagnosticTrace(), signal())
  await present
  await expect(send(input, snapshot, newDiagnosticTrace(), signal())).resolves.toMatchObject({ code: 'conflict' })
  valid = false
  release(granted())
  await expect(pending).resolves.toMatchObject({ code: 'expiredSnapshot' })
  expect(fetcher).toHaveBeenCalledTimes(1)
})

it('has separate prepare/upload timeouts and treats an upload timeout as a possibly accepted receipt', async () => {
  let resolveRequest: (() => void) | undefined
  const stopped = (_url: string, options: RequestInit) => new Promise<Response>((_, reject) => {
    options.signal?.addEventListener('abort', () => reject(new DOMException('aborted', 'AbortError')))
    resolveRequest?.()
  })
  const fetcher = vi.fn(stopped)
  vi.stubGlobal('fetch', fetcher)
  vi.useFakeTimers()
  const send = createDiagnosticSender('2.1.0', async () => true)
  const firstStarted = new Promise<void>(resolve => { resolveRequest = resolve })
  const first = send(input, snapshot, newDiagnosticTrace(), signal())
  await firstStarted
  await vi.advanceTimersByTimeAsync(10_000)
  await expect(first).resolves.toMatchObject({ code: 'network' })
  fetcher.mockResolvedValueOnce(granted())
  const secondStarted = new Promise<void>(resolve => { resolveRequest = resolve })
  const second = send(input, snapshot, newDiagnosticTrace(), signal())
  await secondStarted
  await vi.advanceTimersByTimeAsync(30_000)
  await expect(second).resolves.toMatchObject({ code: 'unknownReceipt' })
  expect(fetcher).toHaveBeenCalledTimes(3)
})
