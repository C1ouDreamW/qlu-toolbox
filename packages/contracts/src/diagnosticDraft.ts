import {
  diagnosticSendMessage, isDiagnosticUuid, newDiagnosticTrace, readFrozenDiagnostics, utf8Bytes,
  type DiagnosticFeedbackInput, type DiagnosticRange, type DiagnosticSendResult,
  type DiagnosticSnapshot, type FrozenDiagnostics,
} from './diagnostics'

export const DIAGNOSTIC_RANGE_LABELS = { 1: '最近 1 小时', 24: '最近 24 小时', 72: '最近 3 天', 168: '最近 7 天' } as const
export const DIAGNOSTIC_CONSENT = '包含脱敏的操作阶段、耗时、结果和错误码，用于定位本次反馈问题。发送时使用与统计无关的随机限流编号（24 小时），诊断日志在服务端在线保留 30 天。'

export function formatDiagnosticBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  return bytes < 1024 * 1024 ? `${(bytes / 1024).toFixed(1)} KiB`
    : `${(bytes / (1024 * 1024)).toFixed(1)} MiB`
}

export interface DiagnosticDraftApi {
  freeze(rangeHours: DiagnosticRange): Promise<FrozenDiagnostics>
  release(id: string): Promise<void>
  save(id: string): Promise<'saved' | 'cancelled' | 'expired'>
  cooldown(): Promise<number>
  send(input: DiagnosticFeedbackInput, snapshot: FrozenDiagnostics, requestId: string, signal: AbortSignal): Promise<DiagnosticSendResult>
}

/** 反馈弹窗内的临时状态，不缓存表单、票据或待上传正文到磁盘。 */
export class DiagnosticDraft {
  range: DiagnosticRange = 24
  attached = false
  snapshot: FrozenDiagnostics | null = null
  parsed: DiagnosticSnapshot | null = null
  message = ''
  error = ''
  loading = false
  saving = false
  sending = false
  now = Date.now()
  retryUntil = 0
  private requestRetryUntil = 0
  private generation = 0
  private requestId = ''
  private controller: AbortController | null = null
  private closed = false

  constructor(private readonly api: DiagnosticDraftApi) {}

  get remaining(): number {
    const until = Math.max(this.retryUntil, this.requestRetryUntil)
    return until ? Math.max(0, Math.ceil((until - this.now) / 1000)) : 0
  }

  get info() {
    const { parsed, snapshot } = this
    if (!parsed || !snapshot) return null
    return {
      count: parsed.events.length,
      start: parsed.events[0]?.timestamp,
      end: parsed.events[parsed.events.length - 1]?.timestamp,
      bytes: utf8Bytes(snapshot.contents),
      truncated: parsed.truncated,
    }
  }

  get previewText(): string { return this.parsed?.events.map(event => JSON.stringify(event)).join('\n') ?? '' }

  async loadCooldown() {
    try {
      const stored = await this.api.cooldown()
      this.retryUntil = Math.max(this.retryUntil, stored)
    } catch { /* 发送前仍由传输层拦截。 */ }
    this.now = Date.now()
  }

  edited() {
    this.requestId = ''
    if (this.requestRetryUntil) {
      this.requestRetryUntil = 0
      this.error = ''
    }
  }

  invalidate() {
    this.generation++
    const old = this.snapshot
    this.attached = false
    this.snapshot = null
    this.parsed = null
    this.edited()
    this.loading = false
    this.message = ''
    this.error = ''
    if (old) void this.api.release(old.id).catch(() => {})
  }

  close() {
    this.closed = true
    this.controller?.abort()
    this.invalidate()
  }

  changeRange(range: DiagnosticRange) {
    if (range === this.range) return
    this.range = range
    this.invalidate()
  }

  async preview() {
    if (this.loading || this.saving || this.sending || this.closed) return
    this.invalidate()
    const generation = this.generation
    this.loading = true
    try {
      const snapshot = await this.api.freeze(this.range)
      const parsed = readFrozenDiagnostics(snapshot.contents)
      if (!parsed || !isDiagnosticUuid(snapshot.id) || this.generation !== generation) {
        void this.api.release(snapshot.id).catch(() => {})
        if (this.generation === generation) this.error = '无法读取这份诊断日志，请重试。'
        return
      }
      this.snapshot = snapshot
      this.parsed = parsed
      if (!parsed.events.length) this.message = '所选范围内没有诊断记录，仍可发送文字反馈。'
    } catch {
      if (this.generation === generation) this.error = '无法读取本机诊断日志，仍可发送文字反馈。'
    } finally {
      if (this.generation === generation) this.loading = false
    }
  }

  async save() {
    if (!this.info?.count || !this.snapshot || this.saving || this.sending) return
    this.saving = true
    this.error = ''
    this.message = ''
    try {
      const outcome = await this.api.save(this.snapshot.id)
      if (outcome === 'expired') {
        this.invalidate()
        this.error = '这份日志已失效，请重新预览。'
      } else {
        this.message = outcome === 'saved' ? '诊断日志已保存。' : '已取消保存，仍可重新保存。'
      }
    } catch {
      this.error = '保存诊断日志失败，请检查保存位置、权限或剩余空间。'
    } finally { this.saving = false }
  }

  async send(input: DiagnosticFeedbackInput): Promise<string | null> {
    if (this.sending || !this.attached || !this.snapshot || !this.info?.count || this.closed) return null
    this.now = Date.now()
    if (this.remaining) return null
    this.requestRetryUntil = 0
    this.sending = true
    this.error = ''
    try {
      const controller = new AbortController()
      this.controller = controller
      this.requestId ||= newDiagnosticTrace()
      const result = await this.api.send(input, this.snapshot, this.requestId, controller.signal)
      if (this.closed) return null
      if (result.ok) {
        this.invalidate()
        return result.id
      }
      if (result.code === 'expiredSnapshot') this.invalidate()
      if (result.retryAfter) {
        this.now = Date.now()
        const until = this.now + result.retryAfter * 1000
        // 409 的等待只属于这次冻结提交；429 继续使用安装级冷却。
        if (result.code === 'conflict') this.requestRetryUntil = until
        else this.retryUntil = Math.max(this.retryUntil, until)
      }
      this.error = diagnosticSendMessage(result)
    } catch {
      if (!this.closed) this.error = diagnosticSendMessage({ ok: false, code: 'unknownReceipt' })
    } finally {
      this.sending = false
      this.controller = null
    }
    return null
  }
}
