import { afterEach, expect, it, vi } from 'vitest'
import { timeDiagnostic } from './diagnostics'

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('课表和 GPA 的耗时沿用任务标识，解析不冒充计算完成', () => {
  const invoke = vi.fn().mockResolvedValue(undefined)
  vi.stubGlobal('window', { lumatile: { invoke } })
  const traceId = '65aaa744-8436-4fc3-ba98-1a9daf4827a9'
  const clock = vi.spyOn(performance, 'now').mockReturnValue(10)
  const parse = timeDiagnostic('gpa', 'parse', traceId)
  clock.mockReturnValue(25)
  parse()
  const save = timeDiagnostic('schedule', 'save', traceId)
  clock.mockReturnValue(27)
  save('write_failed')
  const parseSchedule = timeDiagnostic('schedule', 'parse', traceId, 7)
  clock.mockReturnValue(30)
  parseSchedule()
  expect(invoke.mock.calls).toEqual([
    ['recordDiagnostic', expect.objectContaining({ traceId, module: 'gpa', stage: 'parse', event: 'succeeded', durationMs: 15 })],
    ['recordDiagnostic', expect.objectContaining({ traceId, module: 'schedule', stage: 'save', event: 'failed', errorCode: 'write_failed', durationMs: 2 })],
    ['recordDiagnostic', expect.objectContaining({ traceId, module: 'schedule', stage: 'parse', event: 'succeeded', durationMs: 23 })],
  ])
})
