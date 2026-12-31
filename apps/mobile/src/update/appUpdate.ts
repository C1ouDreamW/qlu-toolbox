import { Capacitor, registerPlugin, type PluginListenerHandle } from '@capacitor/core'
import type { DiagnosticError } from '@lumatile/contracts'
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

export function updateDownloadDiagnostic(error: unknown): DiagnosticError {
  switch ((error as { code?: string } | null)?.code) {
    case 'UPDATE_HTTP_ERROR': return 'http_error'
    case 'UPDATE_DOWNLOAD_FAILED': return 'network_unavailable'
    case 'INSTALL_PERMISSION_REQUIRED':
    case 'UNTRUSTED_UPDATE_URL':
    case 'UNTRUSTED_UPDATE_REDIRECT': return 'permission_denied'
    case 'INVALID_UPDATE_HASH':
    case 'INVALID_UPDATE_VERSION': return 'invalid_data'
    case 'INVALID_REDIRECT':
    case 'TOO_MANY_REDIRECTS':
    case 'UPDATE_TOO_LARGE': return 'invalid_response'
    case 'INVALID_APK':
    case 'UPDATE_HASH_MISMATCH':
    case 'UPDATE_SIZE_MISMATCH':
    case 'UPDATE_PACKAGE_MISMATCH':
    case 'UPDATE_CHANNEL_MISMATCH':
    case 'UPDATE_VERSION_MISMATCH':
    case 'UPDATE_SIGNATURE_MISMATCH': return 'integrity_failed'
    default: return 'unexpected'
  }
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
