import { Capacitor, registerPlugin, type PluginListenerHandle } from '@capacitor/core'
import type { AndroidDistributionMode, AvailableUpdate, CurrentAppVersion, UpdateDownloadProgress, UpdateManifest } from './types'

interface NativeAppUpdatePlugin {
  getCurrentVersion(): Promise<CurrentAppVersion>
  canInstallPackages(): Promise<{ allowed: boolean }>
  openInstallPermissionSettings(): Promise<void>
  downloadAndInstall(options: Pick<UpdateManifest, 'apkUrl' | 'sha256' | 'size' | 'versionCode'>): Promise<{ ready: boolean }>
  addListener(eventName: 'updateDownloadProgress', listener: (event: UpdateDownloadProgress) => void): Promise<PluginListenerHandle>
}

const nativePlugin = registerPlugin<NativeAppUpdatePlugin>('AppUpdate')

export function isUpdateDownloadNetworkError(error: unknown): boolean {
  const code = (error as { code?: string } | null)?.code
  return code === 'UPDATE_HTTP_ERROR' || code === 'UPDATE_DOWNLOAD_FAILED'
}

export const appUpdate = {
  isNativeAndroid: () => Capacitor.isNativePlatform() && Capacitor.getPlatform() === 'android',
  getCurrentVersion: () => nativePlugin.getCurrentVersion(),
  canInstallPackages: async () => (await nativePlugin.canInstallPackages()).allowed,
  openInstallPermissionSettings: () => nativePlugin.openInstallPermissionSettings(),
  downloadAndInstall: async (update: AvailableUpdate, mode: AndroidDistributionMode) => {
    const download = (apkUrl: string) => nativePlugin.downloadAndInstall({
      apkUrl, sha256: update.sha256, size: update.size, versionCode: update.versionCode,
    })
    if (mode === 'server' && update.directApkUrl) {
      try {
        return await download(update.directApkUrl)
      } catch (error) {
        if (!isUpdateDownloadNetworkError(error)) throw error
      }
    }
    return download(update.githubApkUrl)
  },
  onProgress: (listener: (event: UpdateDownloadProgress) => void) => nativePlugin.addListener('updateDownloadProgress', listener),
}
