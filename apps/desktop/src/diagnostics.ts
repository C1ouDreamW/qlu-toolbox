import {
  diagnosticDuration, diagnosticRecord, type DiagnosticDraftApi, type DiagnosticError, type DiagnosticRecord, type DiagnosticRange,
  type DiagnosticSendResult, type DiagnosticSettings, type FrozenDiagnostics,
} from '@lumatile/contracts'

export function logDiagnostic(...args: Parameters<typeof diagnosticRecord>) {
  try {
    const record = diagnosticRecord(...args)
    void window.lumatile.invoke('recordDiagnostic', { ...record }).catch(() => {})
  } catch { /* 诊断不可影响主流程。 */ }
}

export function timeDiagnostic(module: 'schedule' | 'gpa', stage: 'parse' | 'save', traceId?: string, start = performance.now()) {
  return (errorCode?: DiagnosticError) => {
    logDiagnostic(module, stage, errorCode ? 'failed' : 'succeeded', {
      traceId, errorCode, durationMs: diagnosticDuration(start),
      environment: errorCode === 'parse_failed' ? { runtime: 'vue' } : undefined,
    })
  }
}

export const desktopDiagnostics = {
  settings: () => window.lumatile.invoke<DiagnosticSettings>('diagnosticSettings'),
  setEnabled: (enabled: boolean) => window.lumatile.invoke<DiagnosticSettings>('setDiagnosticEnabled', { enabled }),
  clear: () => window.lumatile.invoke<DiagnosticSettings>('clearDiagnostics'),
  freeze: (rangeHours: DiagnosticRange) => window.lumatile.invoke<FrozenDiagnostics>('freezeDiagnostics', { rangeHours }),
  release: (id: string) => window.lumatile.invoke<void>('releaseDiagnostics', { id }),
  save: (id: string) => window.lumatile.saveDiagnosticSnapshot(id),
  cooldown: () => window.lumatile.invoke<number>('diagnosticCooldown'),
  send(input, snapshot, requestId) {
    return window.lumatile.invoke<DiagnosticSendResult>('submitFeedbackWithDiagnostics', {
      ...input, snapshotId: snapshot.id, requestId,
    })
  },
} satisfies DiagnosticDraftApi & {
  settings(): Promise<DiagnosticSettings>
  setEnabled(enabled: boolean): Promise<DiagnosticSettings>
  clear(): Promise<DiagnosticSettings>
}

export function noteRuntimeException(runtime: NonNullable<DiagnosticRecord['environment']>['runtime']) {
  logDiagnostic('runtime', 'render', 'exception', { errorCode: 'unexpected', environment: { runtime } })
}
