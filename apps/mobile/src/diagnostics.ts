import { Capacitor, registerPlugin } from '@capacitor/core'
import {
  diagnosticRecord, type DiagnosticRecord, type DiagnosticRange, type DiagnosticSettings, type FrozenDiagnostics,
} from '@lumatile/contracts'

const native = registerPlugin<{
  record(event: DiagnosticRecord): Promise<void>
  settings(): Promise<DiagnosticSettings>
  setEnabled(options: { enabled: boolean }): Promise<DiagnosticSettings>
  clear(): Promise<DiagnosticSettings>
  freeze(options: { rangeHours: DiagnosticRange }): Promise<FrozenDiagnostics>
  validateSnapshot(options: { id: string }): Promise<{ valid: boolean }>
  release(options: { id: string }): Promise<void>
  save(options: { id: string }): Promise<{ outcome: 'saved' | 'cancelled' | 'expired' }>
}>('Diagnostics')

export function logDiagnostic(...args: Parameters<typeof diagnosticRecord>) {
  try {
    if (Capacitor.isNativePlatform()) void native.record(diagnosticRecord(...args)).catch(() => {})
  } catch { /* 诊断不可影响主流程。 */ }
}

export const mobileDiagnostics = {
  settings: () => native.settings(),
  setEnabled: (enabled: boolean) => native.setEnabled({ enabled }),
  clear: () => native.clear(),
  freeze: (rangeHours: DiagnosticRange) => native.freeze({ rangeHours }),
  async valid(id: string) { return (await native.validateSnapshot({ id })).valid },
  release: (id: string) => native.release({ id }),
  async save(id: string) { return (await native.save({ id })).outcome },
}
