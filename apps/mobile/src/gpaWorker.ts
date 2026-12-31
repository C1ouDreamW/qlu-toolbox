import { tryDiagnosticTrace, type GPAWorkbook, type GradeWorkbookRows } from '@lumatile/contracts'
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
}

let worker: Worker | null = null
let requestId = 0
const pending = new Map<number, PendingRequest>()

function rejectPending(message: string) {
  for (const request of pending.values()) {
    logDiagnostic('runtime', 'parse', 'exception', { traceId: request.traceId, errorCode: 'unexpected', environment: { runtime: 'worker' } })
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
    if (event.data.workbook) {
      logDiagnostic('gpa', 'calculate', 'succeeded', { traceId: request.traceId })
      request.resolve(event.data.workbook)
    } else {
      logDiagnostic('gpa', 'parse', 'failed', { traceId: request.traceId, errorCode: 'parse_failed', environment: { runtime: 'worker' } })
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
    const timeout = setTimeout(() => {
      pending.delete(id)
      logDiagnostic('gpa', 'parse', 'failed', { traceId, errorCode: 'timeout', environment: { runtime: 'worker' } })
      reject(new Error('成绩解析超时，请确认文件来自分项成绩导出工具'))
    }, 30_000)
    pending.set(id, { resolve, reject, timeout, traceId })
    getWorker().postMessage({ id, source })
  })
}
