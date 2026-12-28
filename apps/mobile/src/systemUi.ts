import { Capacitor, registerPlugin } from '@capacitor/core'

export interface SystemBarInsets {
  top: number
  bottom: number
}

interface NativeSystemUiPlugin {
  getSystemBarInsets(): Promise<SystemBarInsets>
  setSystemBarAppearance(options: { dark: boolean; followSystem?: boolean }): Promise<void>
}

const nativePlugin = registerPlugin<NativeSystemUiPlugin>('SystemUi')

function isNativeAndroid(): boolean {
  return Capacitor.isNativePlatform() && Capacitor.getPlatform() === 'android'
}

export const systemUi = {
  async getSystemBarInsets(): Promise<SystemBarInsets | null> {
    if (!isNativeAndroid()) return null
    try {
      const result = await nativePlugin.getSystemBarInsets()
      if (
        typeof result?.top === 'number' && Number.isFinite(result.top)
        && typeof result?.bottom === 'number' && Number.isFinite(result.bottom)
      ) {
        return { top: Math.max(0, result.top), bottom: Math.max(0, result.bottom) }
      }
      return null
    } catch {
      return null
    }
  },

  async setSystemBarAppearance(dark: boolean, followSystem = false): Promise<void> {
    if (!isNativeAndroid()) return
    try {
      await nativePlugin.setSystemBarAppearance({ dark, followSystem })
    } catch {
      // 浏览器预览或旧版原生壳下静默降级，不阻断主题切换。
    }
  },
}

export async function syncSafeAreaInsets(): Promise<void> {
  const insets = await systemUi.getSystemBarInsets()
  if (!insets || typeof document === 'undefined' || !document.documentElement) return
  document.documentElement.style.setProperty('--safe-area-inset-top', `${Math.round(insets.top)}px`)
  document.documentElement.style.setProperty('--safe-area-inset-bottom', `${Math.round(insets.bottom)}px`)
}
