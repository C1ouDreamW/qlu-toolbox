import { API_ORIGIN } from '../../../packages/release-contract/update-contract.mjs'
import { buildInformation } from './build-info'
import {
  diagnosticReceipt, diagnosticRetrySeconds, diagnosticTicket, DIAGNOSTICS_PREPARE_BYTES,
  DIAGNOSTICS_PREPARE_PATH, DIAGNOSTICS_QUOTA_MS, DIAGNOSTICS_TICKET_HEADER, DIAGNOSTICS_TICKET_SECONDS, DIAGNOSTICS_UPLOAD_PATH,
  freezeDiagnosticFeedback, isDiagnosticUuid, newDiagnosticTrace,
  type DiagnosticFeedbackFields, type DiagnosticFeedbackInput, type DiagnosticSendResult, type FrozenDiagnostics,
} from '@lumatile/contracts'

const FEEDBACK_URL = `${API_ORIGIN}/api/v1/feedback`
const REQUEST_TIMEOUT_MS = 10_000

export interface FeedbackInput {
  type: 'bug' | 'suggestion'
  content: string
  contact: string
}

function feedbackFields(input: DiagnosticFeedbackInput, appVersion: string): DiagnosticFeedbackFields {
  return {
    type: input.type, content: input.content, contact: input.contact, platform: 'android', appVersion,
    channel: buildInformation.channel, systemVersion: navigator.userAgent.slice(0, 120),
  }
}

function diagnosticFields(input: DiagnosticFeedbackInput, appVersion: string): DiagnosticFeedbackFields | null {
  const content = input.content.trim()
  const contact = input.contact.trim()
  if (!['bug', 'suggestion'].includes(input.type) || Array.from(content).length < 2 ||
      Array.from(content).length > 2000 || Array.from(contact).length > 120 ||
      Array.from(appVersion).length < 1 || Array.from(appVersion).length > 40 ||
      /[\uD800-\uDFFF]/u.test(content + contact + appVersion)) return null
  return feedbackFields({ ...input, content, contact }, appVersion)
}

export async function submitFeedback(input: FeedbackInput, appVersion: string): Promise<{ id: string }> {
  const controller = new AbortController()
  const timeout = window.setTimeout(() => controller.abort(), REQUEST_TIMEOUT_MS)
  try {
    const response = await fetch(FEEDBACK_URL, {
      method: 'POST',
      redirect: 'error',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(feedbackFields(input, appVersion)),
      signal: controller.signal,
    })
    const result = await response.json().catch(() => null) as { id?: unknown; detail?: unknown } | null
    if (response.status !== 201) throw new Error(typeof result?.detail === 'string' ? result.detail : `反馈服务返回 ${response.status}`)
    if (typeof result?.id !== 'string' || !result.id.trim()) throw new Error('反馈服务响应无效')
    return { id: result.id }
  } catch (error) {
    if (error instanceof DOMException && error.name === 'AbortError') throw new Error('发送超时，请检查网络后重试')
    throw error
  } finally {
    window.clearTimeout(timeout)
  }
}

interface Admission {
  quotaKey?: string
  expiresAt?: number
  retryUntil: number
}

function admissionKey() { return `lumatile:diagnostic-admission:${buildInformation.channel}` }

function readAdmission(now: number): Admission {
  const stored = localStorage.getItem(admissionKey())
  if (!stored) return { retryUntil: 0 }
  let candidate: Partial<Admission> | null
  try { candidate = JSON.parse(stored) } catch { candidate = null }
  const current: Admission = { retryUntil: 0 }
  if (Number.isSafeInteger(candidate?.retryUntil) && candidate!.retryUntil! > now) {
    current.retryUntil = candidate!.retryUntil!
  }
  const expires = candidate?.expiresAt ?? 0
  if (isDiagnosticUuid(candidate?.quotaKey) && Number.isSafeInteger(expires) && expires > now && expires <= now + DIAGNOSTICS_QUOTA_MS) {
    current.quotaKey = candidate!.quotaKey
    current.expiresAt = expires
  }
  if (candidate?.quotaKey !== current.quotaKey || candidate?.retryUntil !== current.retryUntil) {
    storeAdmission(current)
  }
  return current
}

function storeAdmission(state: Admission) {
  if (state.quotaKey || state.retryUntil) localStorage.setItem(admissionKey(), JSON.stringify(state))
  else localStorage.removeItem(admissionKey())
}

export async function diagnosticCooldown(): Promise<number> {
  return readAdmission(Date.now()).retryUntil
}

type DiagnosticFailure = Extract<DiagnosticSendResult, { ok: false }>
const failure = (code: DiagnosticFailure['code']): DiagnosticFailure => ({ ok: false, code })

async function boundedJson(response: Response): Promise<unknown> {
  if ((Number(response.headers.get('Content-Length')) || 0) > 1024 || !response.body) return null
  const reader = response.body.getReader()
  const output = new Uint8Array(1024)
  let length = 0
  try {
    for (;;) {
      const part = await reader.read()
      if (part.done) break
      if (part.value.byteLength > output.length - length) { void reader.cancel().catch(() => {}); return null }
      output.set(part.value, length)
      length += part.value.byteLength
    }
    return JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(output.subarray(0, length)))
  } finally { reader.releaseLock() }
}

async function diagnosticPost(
  path: string, body: Uint8Array<ArrayBuffer>, signal: AbortSignal, ticket?: string,
): Promise<{ status: number; retryAfter: string | null; value: unknown }> {
  const controller = new AbortController()
  const cancel = () => controller.abort()
  signal.addEventListener('abort', cancel, { once: true })
  if (signal.aborted) cancel()
  const timer = setTimeout(cancel, ticket ? 30_000 : REQUEST_TIMEOUT_MS)
  try {
    const headers: Record<string, string> = { 'Content-Type': 'application/json' }
    if (ticket) headers[DIAGNOSTICS_TICKET_HEADER] = ticket
    const response = await fetch(`${API_ORIGIN}${path}`, {
      method: 'POST', redirect: 'error', credentials: 'omit', cache: 'no-store', headers, body, signal: controller.signal,
    })
    const { status } = response
    const value = status === (ticket ? 201 : 200) ? await boundedJson(response).catch(() => null) : null
    return { status, retryAfter: response.headers.get('Retry-After'), value }
  } finally {
    clearTimeout(timer)
    signal.removeEventListener('abort', cancel)
  }
}

function responseFailure(status: number, after: string | null, upload: boolean): DiagnosticFailure {
  if (status === 413) return failure('tooLarge')
  if (status === 429) {
    // 旧入口可能在服务端认领票据前就返回 429，等待需覆盖未消费票据。
    const seconds = Math.max(diagnosticRetrySeconds(after), upload ? DIAGNOSTICS_TICKET_SECONDS : 0)
    try {
      const now = Date.now()
      const admission = readAdmission(now)
      admission.retryUntil = Math.max(admission.retryUntil, now + seconds * 1000)
      storeAdmission(admission)
    } catch { /* 本次弹窗仍应用服务端等待时间。 */ }
    return { ok: false, code: 'rateLimited', retryAfter: seconds }
  }
  if (status === 409) {
    const retryAfter = upload ? 0 : diagnosticRetrySeconds(after, 0)
    return retryAfter ? { ...failure('conflict'), retryAfter } : failure('conflict')
  }
  if (status === 404 || status === 405 || status === 501) return failure('unavailable')
  if (upload && (status === 408 || status >= 500)) return failure('unknownReceipt')
  if (status === 503 || (status >= 300 && status < 400)) return failure('unavailable')
  return failure('invalid')
}

let sendingDiagnostic = false

export function createDiagnosticSender(appVersion: string, valid: (id: string) => Promise<boolean>) {
  let frozen: { requestId: string; body: Uint8Array<ArrayBuffer>; digest: string } | null = null
  return async (
    input: DiagnosticFeedbackInput, snapshot: FrozenDiagnostics, requestId: string, signal: AbortSignal,
  ): Promise<DiagnosticSendResult> => {
    if (sendingDiagnostic) return failure('conflict')
    if (!isDiagnosticUuid(requestId) || !isDiagnosticUuid(snapshot.id)) return failure('invalid')
    sendingDiagnostic = true
    let uploaded = false
    try {
      if (signal.aborted || !await valid(snapshot.id)) return failure('expiredSnapshot')
      if (frozen?.requestId !== requestId) {
        const fields = diagnosticFields(input, appVersion)
        if (!fields) return failure('invalid')
        const raw = freezeDiagnosticFeedback(fields, snapshot.contents)
        if (!raw) return failure('invalid')
        const body = new TextEncoder().encode(raw)
        const hash = new Uint8Array(await globalThis.crypto.subtle.digest('SHA-256', body))
        const digest = Array.from(hash, byte => byte.toString(16).padStart(2, '0')).join('')
        frozen = { requestId, body, digest }
      }
      if (signal.aborted) return failure('expiredSnapshot')
      let admission: Admission
      try {
        const now = Date.now()
        admission = readAdmission(now)
        if (admission.retryUntil > now) {
          return { ok: false, code: 'rateLimited', retryAfter: Math.ceil((admission.retryUntil - now) / 1000) }
        }
        if (!admission.quotaKey) {
          const quotaKey = newDiagnosticTrace()
          if (quotaKey === requestId) return failure('invalid')
          admission = { quotaKey, expiresAt: now + DIAGNOSTICS_QUOTA_MS, retryUntil: 0 }
          storeAdmission(admission)
        } else if (admission.quotaKey === requestId) {
          return failure('invalid')
        }
      } catch { return failure('localStorage') }
      const prepare = new TextEncoder().encode(JSON.stringify({
        quotaKey: admission.quotaKey, requestId, bodyBytes: frozen.body.byteLength, bodySha256: frozen.digest,
      }))
      if (prepare.byteLength > DIAGNOSTICS_PREPARE_BYTES) return failure('invalid')
      const first = await diagnosticPost(DIAGNOSTICS_PREPARE_PATH, prepare, signal)
      if (first.status !== 200) return responseFailure(first.status, first.retryAfter, false)
      const existing = diagnosticReceipt(first.value)
      if (existing) return { ok: true, id: existing }
      const ticket = diagnosticTicket(first.value)
      if (!ticket) return failure('unavailable')
      if (signal.aborted || !await valid(snapshot.id) || signal.aborted) return failure('expiredSnapshot')
      uploaded = true
      const second = await diagnosticPost(DIAGNOSTICS_UPLOAD_PATH, frozen.body, signal, ticket)
      if (second.status !== 201) return responseFailure(second.status, second.retryAfter, true)
      const id = diagnosticReceipt(second.value)
      return id ? { ok: true, id } : failure('unknownReceipt')
    } catch {
      return failure(uploaded ? 'unknownReceipt' : 'network')
    } finally { sendingDiagnostic = false }
  }
}
