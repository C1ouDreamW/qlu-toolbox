export const DIAGNOSTIC_RANGES = [1, 24, 72, 168] as const
export const DIAGNOSTIC_LEVELS = ['debug', 'info', 'warn', 'error'] as const
export const DIAGNOSTIC_MODULES = ['app', 'session', 'schedule', 'grades', 'credits', 'gpa', 'update', 'config', 'widget', 'runtime'] as const
export const DIAGNOSTIC_EVENTS = ['started', 'succeeded', 'failed', 'cancelled', 'interrupted', 'retry', 'fallback', 'partial', 'exception'] as const
export const DIAGNOSTIC_STAGES = [
  'startup', 'authentication', 'renewal', 'query', 'navigate', 'collect', 'parse', 'preview',
  'save', 'export', 'share', 'calculate', 'check', 'download', 'apply', 'refresh', 'render',
] as const
export const DIAGNOSTIC_ERRORS = [
  'network_unavailable', 'timeout', 'http_error', 'session_expired', 'rate_limited',
  'permission_denied', 'invalid_response', 'empty_result', 'parse_failed', 'storage_full',
  'read_failed', 'write_failed', 'invalid_data', 'unsupported_version', 'integrity_failed', 'unexpected',
] as const
const CHANNELS = ['api', 'webview'] as const
const PLATFORMS = ['windows', 'macos', 'android'] as const
const RELEASE_CHANNELS = ['debug', 'alpha', 'stable'] as const
const RUNTIMES = ['vue', 'promise', 'worker', 'native'] as const

type Member<T extends readonly unknown[]> = T[number]
export type DiagnosticRange = Member<typeof DIAGNOSTIC_RANGES>
export type DiagnosticError = Member<typeof DIAGNOSTIC_ERRORS>
export interface DiagnosticEvent {
  timestamp: string
  traceId: string
  level: Member<typeof DIAGNOSTIC_LEVELS>
  module: Member<typeof DIAGNOSTIC_MODULES>
  event: Member<typeof DIAGNOSTIC_EVENTS>
  stage?: Member<typeof DIAGNOSTIC_STAGES> | null
  errorCode?: DiagnosticError | null
  channel?: Member<typeof CHANNELS> | null
  httpStatus?: number | null
  durationMs?: number | null
  retryCount?: number | null
  environment?: {
    platform?: Member<typeof PLATFORMS> | null
    channel?: Member<typeof RELEASE_CHANNELS> | null
    runtime?: Member<typeof RUNTIMES> | null
  } | null
}

export type DiagnosticRecord = Omit<DiagnosticEvent, 'timestamp'>

export interface DiagnosticSnapshot {
  schemaVersion: 1
  rangeHours: DiagnosticRange
  truncated: boolean
  events: DiagnosticEvent[]
}

/** 持有快照的原生端只为当前反馈弹窗保留这一份序列化结果。 */
export interface FrozenDiagnostics {
  id: string
  contents: string
}

export interface DiagnosticSettings {
  enabled: boolean
  bytes: number | null
}

export interface DiagnosticFeedbackInput {
  type: 'bug' | 'suggestion'
  content: string
  contact: string
}

export interface DiagnosticFeedbackFields extends DiagnosticFeedbackInput {
  platform: 'desktop' | Member<typeof PLATFORMS>
  appVersion: string
  systemVersion: string
  channel: Member<typeof RELEASE_CHANNELS>
}

export interface DiagnosticsPrepareRequest {
  quotaKey: string
  requestId: string
  bodyBytes: number
  bodySha256: string
}

export type DiagnosticSendResult =
  | { ok: true; id: string }
  | { ok: false; code: 'tooLarge' | 'rateLimited' | 'conflict' | 'unavailable' | 'unknownReceipt' | 'expiredSnapshot' | 'network' | 'invalid' | 'localStorage'; retryAfter?: number }

export const DIAGNOSTICS_MAX_EVENTS = 4096
export const DIAGNOSTICS_SNAPSHOT_BYTES = 496 * 1024
export const DIAGNOSTICS_BODY_BYTES = 512 * 1024
export const DIAGNOSTICS_PREPARE_BYTES = 1024
export const DIAGNOSTICS_PREPARE_PATH = '/api/v1/feedback/diagnostics/prepare'
export const DIAGNOSTICS_UPLOAD_PATH = '/api/v1/feedback/with-diagnostics'
export const DIAGNOSTICS_TICKET_HEADER = 'X-Diagnostics-Ticket'
export const DIAGNOSTICS_TICKET_SECONDS = 120
export const DIAGNOSTICS_QUOTA_MS = 24 * 60 * 60 * 1000
const UUID_V4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/
const TICKET = /^[0-9a-f]{64}$/
const UTC_TIMESTAMP = /^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]{1,9})?Z$/
const EVENT_KEYS = [
  'timestamp', 'traceId', 'level', 'module', 'event', 'stage', 'errorCode', 'channel',
  'httpStatus', 'durationMs', 'retryCount', 'environment',
]

function enclosed(value: unknown, fields: readonly string[]): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value) &&
    Object.keys(value).every(key => fields.includes(key))
}

function member<T extends readonly unknown[]>(list: T, value: unknown): value is Member<T> {
  return list.includes(value)
}

function integer(value: unknown, min: number, max: number): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= min && value <= max
}

export function isDiagnosticUuid(value: unknown): value is string {
  return typeof value === 'string' && value.length === 36 && UUID_V4.test(value)
}

export function newDiagnosticTrace(): string {
  const bytes = globalThis.crypto.getRandomValues(new Uint8Array(16))
  bytes[6] = (bytes[6] & 0x0f) | 0x40
  bytes[8] = (bytes[8] & 0x3f) | 0x80
  const hex = Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('')
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`
}

/** 业务埋点的随机源不可用时，仅略过诊断。 */
export function tryDiagnosticTrace(): string | undefined {
  try { return newDiagnosticTrace() } catch { return undefined }
}

/** start 和结束时间都来自当前页面的单调时钟。 */
export function diagnosticDuration(start: number): number {
  const elapsed = performance.now() - start
  return Number.isFinite(elapsed) ? Math.min(86_400_000, Math.max(0, Math.round(elapsed))) : 0
}

export function diagnosticRecord(
  module: DiagnosticRecord['module'],
  stage: NonNullable<DiagnosticRecord['stage']>,
  event: DiagnosticRecord['event'],
  options: Partial<Pick<DiagnosticRecord, 'traceId' | 'channel' | 'errorCode' | 'environment' | 'durationMs'>> = {},
): DiagnosticRecord {
  const level = event === 'failed' || event === 'exception' ? 'error'
    : event === 'interrupted' || event === 'fallback' || event === 'partial' || event === 'retry' ? 'warn' : 'info'
  return {
    module, stage, event, level, traceId: options.traceId ?? newDiagnosticTrace(),
    channel: options.channel, errorCode: options.errorCode, environment: options.environment,
    durationMs: options.durationMs,
  }
}

function isTimestamp(value: unknown): value is string {
  if (typeof value !== 'string' || !UTC_TIMESTAMP.test(value)) return false
  const ms = Date.parse(value)
  return Number.isFinite(ms) && new Date(ms).toISOString().slice(0, 19) === value.slice(0, 19) &&
    value.slice(0, 4) !== '0000'
}

export function isDiagnosticEvent(value: unknown): value is DiagnosticEvent {
  if (!enclosed(value, EVENT_KEYS) || !isTimestamp(value.timestamp) || !isDiagnosticUuid(value.traceId) ||
      !member(DIAGNOSTIC_LEVELS, value.level) || !member(DIAGNOSTIC_MODULES, value.module) ||
      !member(DIAGNOSTIC_EVENTS, value.event)) return false
  if (value.stage != null && !member(DIAGNOSTIC_STAGES, value.stage)) return false
  if (value.channel != null && !member(CHANNELS, value.channel)) return false
  if (value.errorCode != null && !member(DIAGNOSTIC_ERRORS, value.errorCode)) return false
  if (value.httpStatus != null && !integer(value.httpStatus, 100, 599) && value.httpStatus !== 901 && value.httpStatus !== 904) return false
  if (value.durationMs != null && !integer(value.durationMs, 0, 86_400_000)) return false
  if (value.retryCount != null && !integer(value.retryCount, 0, 20)) return false
  const env = value.environment
  return env == null || (
    enclosed(env, ['platform', 'channel', 'runtime']) &&
    (env.platform == null || member(PLATFORMS, env.platform)) &&
    (env.channel == null || member(RELEASE_CHANNELS, env.channel)) &&
    (env.runtime == null || member(RUNTIMES, env.runtime))
  )
}

export function utf8Bytes(value: string): number {
  return new TextEncoder().encode(value).byteLength
}

export function readFrozenDiagnostics(contents: string): DiagnosticSnapshot | null {
  if (utf8Bytes(contents) > DIAGNOSTICS_SNAPSHOT_BYTES) return null
  try {
    const value: unknown = JSON.parse(contents)
    if (enclosed(value, ['schemaVersion', 'rangeHours', 'truncated', 'events']) &&
        value.schemaVersion === 1 && member(DIAGNOSTIC_RANGES, value.rangeHours) &&
        typeof value.truncated === 'boolean' && Array.isArray(value.events) &&
        value.events.length <= DIAGNOSTICS_MAX_EVENTS && value.events.every(isDiagnosticEvent)) {
      // 本机空快照可预览。传输层单独拒绝空快照。
      return value as unknown as DiagnosticSnapshot
    }
  } catch { /* 由调用方显示本地读取失败。 */ }
  return null
}

export function freezeDiagnosticFeedback(fields: DiagnosticFeedbackFields, contents: string): string | null {
  const snapshot = readFrozenDiagnostics(contents)
  if (!snapshot?.events.length) return null
  const body = `{"feedback":${JSON.stringify(fields)},"diagnostics":${contents}}`
  return utf8Bytes(body) <= DIAGNOSTICS_BODY_BYTES ? body : null
}

export function diagnosticReceipt(value: unknown): string | null {
  if (!enclosed(value, ['id', 'diagnosticsAccepted']) || value.diagnosticsAccepted !== true) return null
  return typeof value.id === 'string' && value.id.length <= 128 && value.id.trim() ? value.id : null
}

export function diagnosticTicket(value: unknown): string | null {
  if (!enclosed(value, ['ticket', 'expiresIn']) || value.expiresIn !== DIAGNOSTICS_TICKET_SECONDS) return null
  return typeof value.ticket === 'string' && value.ticket.length === 64 && TICKET.test(value.ticket) ? value.ticket : null
}

export function diagnosticRetrySeconds(value: string | null, fallback = 60): number {
  const seconds = value && /^[0-9]{1,10}$/.test(value) ? Number(value) : 0
  return seconds > 0 && seconds <= 0xffff_ffff ? seconds : fallback
}

export function diagnosticSendMessage(result: Extract<DiagnosticSendResult, { ok: false }>): string {
  switch (result.code) {
    case 'tooLarge': return '诊断太大，请缩短范围，或取消勾选后仅发文字。'
    case 'rateLimited': return '诊断发送次数已达上限，请等待倒计时结束。你仍可保存日志或发送文字。'
    case 'conflict': return '上次诊断可能仍在处理。请保留当前表单，稍后重试以查询回执。'
    case 'unavailable': return '诊断服务暂不可用。你可以保存日志，或取消勾选后仅发文字。'
    case 'unknownReceipt': return '可能已收到反馈，但未能确认回执。请在此重试以查询原回执。'
    case 'expiredSnapshot': return '这份日志已失效，请重新预览并确认。'
    case 'invalid': return '诊断内容无效，请重新预览，或仅发文字。'
    case 'network': return '未能申请诊断上传，请检查网络后手动重试。'
    case 'localStorage': return '无法保存本机限流状态，未发送诊断。你仍可保存日志或仅发文字。'
  }
}
