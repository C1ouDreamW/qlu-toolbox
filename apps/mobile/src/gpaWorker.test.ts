import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { logDiagnostic } from './diagnostics'

vi.mock('./diagnostics', () => ({ logDiagnostic: vi.fn() }))

const source = { fileName: 'SyntheticPrivateWorkbook.xlsx', rows: [] }
const postMessage = vi.fn()
let worker: EventTarget

beforeEach(() => {
  vi.resetModules()
  vi.clearAllMocks()
  vi.useFakeTimers({ toFake: ['performance', 'setTimeout', 'clearTimeout'] })
  vi.stubGlobal('Worker', class extends EventTarget {
    constructor() { super(); worker = this }
    postMessage = postMessage
  })
})

afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals() })

it('records only the completed parse with its elapsed time before any GPA calculation', async () => {
  const { parseGradeWorkbook } = await import('./gpaWorker')
  const pending = parseGradeWorkbook(source)
  vi.advanceTimersByTime(35)
  const workbook = { fileName: source.fileName, courses: [], warnings: [], rowCount: 0 }
  worker.dispatchEvent(new MessageEvent('message', { data: { id: postMessage.mock.calls[0][0].id, workbook } }))
  await expect(pending).resolves.toEqual(workbook)
  expect(logDiagnostic).toHaveBeenCalledTimes(2)
  expect(logDiagnostic).toHaveBeenLastCalledWith('gpa', 'parse', 'succeeded', expect.objectContaining({ durationMs: 35 }))
  expect(JSON.stringify(vi.mocked(logDiagnostic).mock.calls)).not.toContain(source.fileName)
})

it('does not report late results after a timeout or another timeout after a failed dispatch', async () => {
  const { parseGradeWorkbook } = await import('./gpaWorker')
  const pending = parseGradeWorkbook(source)
  vi.advanceTimersByTime(30_000)
  await expect(pending).rejects.toThrow('超时')
  worker.dispatchEvent(new MessageEvent('message', { data: { id: postMessage.mock.calls[0][0].id, workbook: {} } }))
  expect(logDiagnostic).toHaveBeenLastCalledWith('gpa', 'parse', 'failed', expect.objectContaining({ errorCode: 'timeout', durationMs: 30_000 }))
  postMessage.mockImplementationOnce(() => { throw new Error('dispatch failed') })
  await expect(parseGradeWorkbook(source)).rejects.toThrow('dispatch failed')
  vi.advanceTimersByTime(30_000)
  expect(logDiagnostic).toHaveBeenCalledTimes(4)
  expect(logDiagnostic).toHaveBeenLastCalledWith('gpa', 'parse', 'exception', expect.objectContaining({ errorCode: 'unexpected' }))
})
