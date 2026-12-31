import { Capacitor, registerPlugin, type PluginListenerHandle } from '@capacitor/core'
import type { AcademicProgressCapture, CreditReportEvent, CreditReportOptions } from '@lumatile/contracts'

interface NativeCreditReportPlugin {
  getSnapshot(): Promise<{ capture: AcademicProgressCapture | null }>
  clearSnapshot(): Promise<void>
  start(options?: CreditReportOptions): Promise<{ capture: AcademicProgressCapture | null; diagnosticTraceId?: string }>
  cancel(): Promise<void>
  addListener(eventName: 'creditReportEvent', listener: (event: CreditReportEvent) => void): Promise<PluginListenerHandle>
}

const nativePlugin = registerPlugin<NativeCreditReportPlugin>('CreditReport')

export const creditReport = {
  getSnapshot: (): Promise<{ capture: AcademicProgressCapture | null }> =>
    Capacitor.isNativePlatform()
      ? nativePlugin.getSnapshot()
      : Promise.resolve({ capture: null }),
  clearSnapshot: (): Promise<void> =>
    Capacitor.isNativePlatform()
      ? nativePlugin.clearSnapshot()
      : Promise.resolve(),
  start: (options?: CreditReportOptions) => nativePlugin.start(options),
  cancel: () => nativePlugin.cancel(),
  onEvent: (listener: (event: CreditReportEvent) => void): Promise<PluginListenerHandle> =>
    Capacitor.isNativePlatform()
      ? nativePlugin.addListener('creditReportEvent', listener)
      : Promise.resolve({ remove: async () => {} }),
}
