import { diagnosticDuration, tryDiagnosticTrace, type GPAWorkbook, type GradeWorkbookRows } from '@lumatile/contracts'
import { logDiagnostic } from './diagnostics'

interface ParseResponse {
  id: number
  workbook?: GPAWorkbook
  error?: string
}

interface PendingRequest {
  resolve: (workbook: GPAWorkbook) => void
  reject: (error: Error) => void
  timeout: ReturnType<typeof setTimeout>
  traceId: string | undefined
  started: number
}

let worker: Worker | null = null
let requestId = 0
const pending = new Map<number, PendingRequest>()

function rejectPending(message: string) {
  for (const request of pending.values()) {
    logDiagnostic('gpa', 'parse', 'exception', {
      traceId: request.traceId, durationMs: diagnosticDuration(request.started), errorCode: 'unexpected', environment: { runtime: 'worker' },
    })
    clearTimeout(request.timeout)
    request.reject(new Error(message))
  }
  pending.clear()
  worker?.terminate()
  worker = null
}

function getWorker(): Worker {
  if (worker) return worker
  worker = new Worker(new URL('./gpa.worker.ts', import.meta.url), { type: 'module' })
  worker.addEventListener('message', (event: MessageEvent<ParseResponse>) => {
    const request = pending.get(event.data.id)
    if (!request) return
    pending.delete(event.data.id)
    clearTimeout(request.timeout)
    const details = { traceId: request.traceId, durationMs: diagnosticDuration(request.started), environment: { runtime: 'worker' } } as const
    if (event.data.workbook) {
      logDiagnostic('gpa', 'parse', 'succeeded', details)
      request.resolve(event.data.workbook)
    } else {
      logDiagnostic('gpa', 'parse', 'failed', { ...details, errorCode: 'parse_failed' })
      request.reject(new Error(event.data.error || '无法解析成绩工作簿'))
    }
  })
  worker.addEventListener('error', () => rejectPending('成绩解析进程异常终止，请重新选择文件'))
  return worker
}

export function parseGradeWorkbook(source: GradeWorkbookRows): Promise<GPAWorkbook> {
  return new Promise((resolve, reject) => {
    const id = ++requestId
    const traceId = tryDiagnosticTrace()
    logDiagnostic('gpa', 'parse', 'started', { traceId })
    const started = performance.now()
    const timeout = setTimeout(() => {
      pending.delete(id)
      logDiagnostic('gpa', 'parse', 'failed', { traceId, durationMs: diagnosticDuration(started), errorCode: 'timeout', environment: { runtime: 'worker' } })
      reject(new Error('成绩解析超时，请确认文件来自分项成绩导出工具'))
    }, 30_000)
    pending.set(id, { resolve, reject, timeout, traceId, started })
    try {
      getWorker().postMessage({ id, source })
    } catch (error) {
      pending.delete(id)
      clearTimeout(timeout)
      logDiagnostic('gpa', 'parse', 'exception', {
        traceId, durationMs: diagnosticDuration(started), errorCode: 'unexpected', environment: { runtime: 'worker' },
      })
      reject(error)
    }
  })
}
