import { Capacitor, registerPlugin, type PluginListenerHandle } from '@capacitor/core'
import type { CreditCapture } from '@lumatile/academic-core'
import type { CreditReportEvent, CreditReportOptions } from '@lumatile/contracts'

interface NativeCreditReportPlugin {
  start(options?: CreditReportOptions): Promise<{ capture: CreditCapture | null }>
  cancel(): Promise<void>
  addListener(eventName: 'creditReportEvent', listener: (event: CreditReportEvent) => void): Promise<PluginListenerHandle>
}

const nativePlugin = registerPlugin<NativeCreditReportPlugin>('CreditReport')

export const creditReport = {
  start: (options?: CreditReportOptions) => nativePlugin.start(options),
  cancel: () => nativePlugin.cancel(),
  onEvent: (listener: (event: CreditReportEvent) => void): Promise<PluginListenerHandle> =>
    Capacitor.isNativePlatform()
      ? nativePlugin.addListener('creditReportEvent', listener)
      : Promise.resolve({ remove: async () => {} }),
}
