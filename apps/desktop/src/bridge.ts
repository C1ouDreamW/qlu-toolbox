import { invoke as call } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { defaultAcademicYear } from '@lumatile/academic-core'
import type { BootstrapData } from './types'

const taskEvents = ['gradeExport', 'scheduleImport', 'creditReport'] as const
const networkMethods = new Set(['checkUpdate', 'sendStatsBeacon', 'fetchAnnouncement', 'fetchRemoteConfig', 'submitFeedback', 'submitFeedbackWithDiagnostics'])
const diagnosticMethods = new Set([
  'recordDiagnostic', 'diagnosticSettings', 'setDiagnosticEnabled', 'clearDiagnostics',
  'freezeDiagnostics', 'releaseDiagnostics', 'diagnosticCooldown',
])
const presentationKey = (key: string) => key === 'lastPage' || key === 'lastAnnouncementId' ||
  key === 'lumatile:theme' || key.startsWith('lumatile.scheduleDisplayChoices.') ||
  /^lumatile:request:(stable|alpha):(update|beacon|announcement|config)$/.test(key)

const tools = [
  { id: 'schedule', name: '课表', description: '导入或手工维护每周课表，查看周次课程与作息安排。', category: '校园工具', icon_text: '课' },
  { id: 'grade-export', name: '分项成绩导出', description: '登录教务系统后，将指定学期的分项成绩导出为 Excel。', category: '教务工具', icon_text: '绩' },
  { id: 'gpa-calculator', name: '绩点计算器', description: '导入分项成绩 Excel，自由选择课程并计算加权平均绩点。', category: '教务工具', icon_text: 'GPA' },
  { id: 'credit-report', name: '学分修读情况', description: '实时获取完整培养方案与学业情况，离线保存并汇总已修、在修与未通过课程。', category: '教务工具', icon_text: '学' },
].map(tool => ({ ...tool, version: '1.0.0' }))

async function invoke<T>(method: string, params: Record<string, unknown> = {}): Promise<T> {
  try {
    if (method === 'clearProfiles') return await call<T>('clear_school_login')
    if (networkMethods.has(method)) return await call<T>('desktop_network', { method, params })
    if (diagnosticMethods.has(method)) return await call<T>('desktop_diagnostics', { method, params })
    if (method === 'bootstrap') {
      const data = await call<BootstrapData>('desktop_invoke', { method, params })
      return { ...data, defaultAcademicYear: defaultAcademicYear(), semesters: { '1': '3', '2': '12' }, tools, tool: tools[0] } as T
    }
    return await call<T>('desktop_invoke', { method, params })
  } catch (error) {
    throw new Error(typeof error === 'string' ? error : String(error), { cause: error })
  }
}

export async function installDesktopBridge() {
  if (window.lumatile) return
  let persistUi = false
  let pendingSave = Promise.resolve()
  try {
    const state = await invoke<Record<string, unknown> | null>('readUiState')
    persistUi = state !== null
    for (const [key, value] of Object.entries(state ?? {})) {
      if (presentationKey(key) && typeof value === 'string') localStorage.setItem(key, value)
    }
  } catch { /* 即使系统存储不可用也可继续使用桌面应用。 */ }

  window.lumatile = {
    platform: /Mac/.test(navigator.platform) ? 'darwin' : 'win32',
    invoke,
    async onEvent(callback) {
      const subscriptions = await Promise.all(taskEvents.map(name => listen(name, event => callback(name, event.payload))))
      return () => subscriptions.forEach(unlisten => unlisten())
    },
    onFileDrop: callback => getCurrentWebview().onDragDropEvent(event => callback(event.payload)),
    selectDirectory: defaultPath => invoke('selectDirectory', { defaultPath, title: '选择保存位置' }),
    selectFile: options => invoke('selectFile', typeof options === 'string' ? { defaultPath: options } : options),
    saveTextFile: options => invoke('saveTextFile', options),
    saveDiagnosticSnapshot: id => invoke('saveTextFile', {
      diagnosticSnapshotId: id, defaultName: 'lumatile-diagnostics.json', title: '保存诊断日志',
    }),
    openPath: target => invoke('openPath', { target }),
    showItem: target => invoke('showItem', { target }),
    copyText: value => invoke('copyText', { value }),
    openExternal: url => invoke('openExternal', { url }),
    checkUpdate: () => invoke('checkUpdate'),
    openDownloadPage: () => invoke('openDownloadPage'),
    sendStatsBeacon: () => invoke('sendStatsBeacon'),
    fetchAnnouncement: () => invoke('fetchAnnouncement'),
    fetchRemoteConfig: (force = false, cacheOnly = false) => invoke('fetchRemoteConfig', { force, cacheOnly }),
    submitFeedback: payload => invoke('submitFeedback', payload),
    windowAction: action => { void invoke('windowAction', { action }) },
    syncTheme: theme => {
      const dark = document.documentElement.dataset.theme === 'dark'
      void invoke('syncTheme', { theme, dark })
    },
    saveUiState: () => {
      if (!persistUi) return
      const state = Object.fromEntries(Object.keys(localStorage).filter(presentationKey).map(key => [key, localStorage.getItem(key)]))
      // 旧 macOS 使用非持久 WebView。串行保存快照，避免并发请求完成时旧记录覆盖新记录。
      pendingSave = pendingSave.then(() => invoke<void>('writeUiState', state)).catch(() => {})
      return pendingSave
    },
  }
}
