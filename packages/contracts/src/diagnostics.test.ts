import { describe, expect, it, vi } from 'vitest'
import fixture from '../fixtures/diagnostics-v1.json'
import {
  diagnosticDuration, diagnosticRecord, diagnosticReceipt, diagnosticTicket, DIAGNOSTICS_BODY_BYTES, DIAGNOSTICS_SNAPSHOT_BYTES,
  freezeDiagnosticFeedback, isDiagnosticEvent, readFrozenDiagnostics, utf8Bytes,
  type DiagnosticFeedbackFields,
} from './diagnostics'

const contents = JSON.stringify(fixture)
const feedback: DiagnosticFeedbackFields = {
  type: 'bug', content: '课表解析失败', contact: '', platform: 'android',
  appVersion: '2.1.0', systemVersion: '', channel: 'debug',
}

describe('diagnostics wire v1', () => {
  it('使用单调时钟记录阶段耗时，保留零值并限制在协议范围内', () => {
    const clock = vi.spyOn(performance, 'now').mockReturnValue(128.9)
    try {
      const record = diagnosticRecord('schedule', 'parse', 'succeeded', { durationMs: diagnosticDuration(100.1) })
      expect(record.durationMs).toBe(29)
      expect(isDiagnosticEvent({ ...record, timestamp: fixture.events[0].timestamp })).toBe(true)
      expect(diagnosticDuration(130)).toBe(0)
      expect(diagnosticDuration(Number.NaN)).toBe(0)
      clock.mockReturnValue(100_000_000)
      expect(diagnosticDuration(1)).toBe(86_400_000)
    } finally { clock.mockRestore() }
  })

  it('保留从查询到解析失败的同一条链路以及原始快照字节', () => {
    const snapshot = readFrozenDiagnostics(contents)
    expect(snapshot?.events.map(({ stage }) => stage)).toEqual(['query', 'query', 'collect', 'parse'])
    expect(new Set(snapshot?.events.map(event => event.traceId)).size).toBe(1)
    const body = freezeDiagnosticFeedback(feedback, contents)
    expect(body?.endsWith(`,"diagnostics":${contents}}`)).toBe(true)
    expect(utf8Bytes(body!)).toBeGreaterThan(body!.length)
    expect(contents).not.toContain(feedback.content)
  })

  it.each([
    { cookie: 'synthetic-secret' }, { message: '合成姓名和课程' },
    { environment: { url: 'https://example.invalid' } }, { httpStatus: 905 },
    { durationMs: -1 }, { retryCount: 21 }, { traceId: 'SyntheticStudentId' },
    { timestamp: '2026-02-30T08:00:00.000Z' }, { stage: '原始异常' },
  ])('拒绝白名单、格式或数值范围以外的字段 %j', patch => {
    expect(isDiagnosticEvent({ ...fixture.events[0], ...patch })).toBe(false)
  })

  it('按 UTF-8 字节拒绝超限，并使空快照不可发送', () => {
    // 使用 JSON 空白到达准确字节边界，便于独立验证两个上限。
    const largest = contents.padEnd(DIAGNOSTICS_SNAPSHOT_BYTES)
    expect(readFrozenDiagnostics(largest)).not.toBeNull()
    expect(readFrozenDiagnostics(`${largest} `)).toBeNull()
    const empty = JSON.stringify({ ...fixture, events: [] })
    expect(readFrozenDiagnostics(empty)?.events).toEqual([])
    expect(freezeDiagnosticFeedback(feedback, empty)).toBeNull()
    const base = { ...feedback, content: '' }
    const budget = DIAGNOSTICS_BODY_BYTES - utf8Bytes(freezeDiagnosticFeedback(base, largest)!)
    const limit = '课'.repeat(Math.floor(budget / 3)) + 'a'.repeat(budget % 3)
    expect(utf8Bytes(freezeDiagnosticFeedback({ ...base, content: limit }, largest)!)).toBe(DIAGNOSTICS_BODY_BYTES)
    expect(freezeDiagnosticFeedback({ ...base, content: `${limit}课` }, largest)).toBeNull()
  })

  it('严格区分票据与成功回执', () => {
    const ticket = 'a'.repeat(64)
    expect(diagnosticTicket({ ticket, expiresIn: 120 })).toBe(ticket)
    expect(diagnosticTicket({ ticket, expiresIn: 121 })).toBeNull()
    expect(diagnosticTicket({ ticket, expiresIn: 120, id: 'unknown' })).toBeNull()
    expect(diagnosticReceipt({ id: 'received', diagnosticsAccepted: true })).toBe('received')
    expect(diagnosticReceipt({ id: 'received' })).toBeNull()
  })
})
