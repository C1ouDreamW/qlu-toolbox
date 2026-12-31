import { computed, reactive, watch } from 'vue'
import { analyzeAcademicProgress, createStartupRequests, parseRemoteConfigEnvelope } from '@lumatile/academic-core'
import type { AcademicProgressCapture, ResolvedRemoteConfig } from '@lumatile/contracts'
import { logDiagnostic } from './diagnostics'
import type {
  ActiveFetchChannel, BootstrapData, CreditEvent, CreditReport, GradeEvent, PageName,
  ScheduleImportEvent, ScheduleImportSource, SchoolFetchChannel, Settings, StoredSchedule, TaskRecord,
} from './types'

export const startupRequests = createStartupRequests({
  getItem: key => localStorage.getItem(key),
  setItem(key, value) {
    localStorage.setItem(key, value)
    return window.lumatile.saveUiState?.()
  },
})

const state = reactive({
  boot: null as BootstrapData | null,
  remoteConfig: null as ResolvedRemoteConfig | null,
  page: 'home' as PageName,
  loading: true,
  error: '',
  toast: null as null | { message: string; tone: 'success' | 'error' | 'info' },
  grade: {
    running: false,
    taskId: '',
    channel: 'api' as ActiveFetchChannel | '',
    step: 0,
    totalSteps: 0,
    stage: 'environment',
    status: '准备就绪',
    logs: [] as string[],
    resultPath: '',
    failed: false,
  },
  scheduleImport: {
    running: false,
    taskId: '',
    channel: '' as ActiveFetchChannel | '',
    step: 0,
    totalSteps: 0,
    stage: '',
    status: '',
    failed: false,
    result: null as ScheduleImportSource | null,
  },
  credit: {
    running: false,
    taskId: '',
    channel: 'api' as ActiveFetchChannel | '',
    step: 0,
    totalSteps: 0,
    stage: 'index',
    status: '准备就绪',
    logs: [] as string[],
    warnings: [] as string[],
    report: null as CreditReport | null,
    failed: false,
    loadingSnapshot: false,
  },
})

let toastTimer: number | undefined
function notify(message: string, tone: 'success' | 'error' | 'info' = 'info') {
  state.toast = { message, tone }
  window.clearTimeout(toastTimer)
  toastTimer = window.setTimeout(() => { state.toast = null }, 3500)
}

function applyTheme(theme: Settings['theme']) {
  const dark = theme === 'dark' || (theme === 'system' && matchMedia('(prefers-color-scheme: dark)').matches)
  document.documentElement.dataset.theme = dark ? 'dark' : 'light'
  try {
    localStorage.setItem('lumatile:theme', dark ? 'dark' : 'light')
    window.lumatile.saveUiState?.()
  } catch (error) {}
  window.lumatile.syncTheme?.(theme)
}

async function refreshTasks() {
  if (!state.boot) return
  state.boot.tasks = await window.lumatile.invoke<TaskRecord[]>('listTasks', { limit: 200 })
}

async function refreshSchedules() {
  if (!state.boot) return
  state.boot.schedules = await window.lumatile.invoke<StoredSchedule[]>('listSchedules')
}

async function saveSettings(patch: Partial<Settings>) {
  if (!state.boot) return
  state.boot.settings = await window.lumatile.invoke<Settings>('saveSettings', patch as Record<string, unknown>)
  applyTheme(state.boot.settings.theme)
  notify('设置已保存', 'success')
}

async function loadRemoteConfig() {
  const { channel, version } = state.boot ?? {}
  if (!channel || channel === 'debug' || !version) return
  try {
    const raw = await startupRequests.config(channel, cacheOnly => window.lumatile.fetchRemoteConfig(false, cacheOnly))
    state.remoteConfig = parseRemoteConfigEnvelope(raw, { expectedChannel: channel, clientVersion: version })
  } catch { /* 淡化为本地默认配置，不打断启动。 */ }
}

async function initialize() {
  try {
    state.boot = await window.lumatile.invoke<BootstrapData>('bootstrap')
    applyTheme(state.boot.settings.theme)
    matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => {
      if (state.boot?.settings.theme === 'system') applyTheme('system')
    })
    await window.lumatile.onEvent((name, payload) => {
      if (name === 'scheduleImport') {
        const { taskId, event } = payload as { taskId: string; event: ScheduleImportEvent }
        if (event.channel) {
          state.scheduleImport.channel = event.channel
          if (event.channel === 'webview' && typeof event.step !== 'number') {
            state.scheduleImport.step = 0
            state.scheduleImport.totalSteps = 0
          }
        }
        if (typeof event.step === 'number') state.scheduleImport.step = event.step
        if (typeof event.totalSteps === 'number') state.scheduleImport.totalSteps = event.totalSteps
        if (event.type === 'status' || event.type === 'log') {
          state.scheduleImport.stage = event.stage || state.scheduleImport.stage
          state.scheduleImport.status = event.message || state.scheduleImport.status
        } else if (event.type === 'success') {
          state.scheduleImport.running = false
          state.scheduleImport.result = {
            kind: event.kind || 'workbook',
            diagnosticTraceId: taskId,
            fileName: event.fileName || '教务课表.xls',
            rows: event.rows || [],
            dom: event.dom,
            api: event.api,
          }
          notify('已获取教务课表，请确认导入预览', 'success')
          void refreshTasks()
        } else if (event.type === 'cancelled' || event.type === 'interrupted') {
          state.scheduleImport.running = false
          state.scheduleImport.stage = event.type
          notify(event.message || '课表导入已取消', 'info')
          void refreshTasks()
        } else if (event.type === 'error') {
          state.scheduleImport.running = false
          state.scheduleImport.failed = true
          notify(event.message || '课表导入失败', 'error')
          void refreshTasks()
        }
        return
      }
      if (name === 'creditReport') {
        const message = payload as { taskId: string; event: CreditEvent }
        const event = message.event
        if (event.channel) {
          state.credit.channel = event.channel
          if (event.channel === 'webview' && typeof event.step !== 'number') {
            state.credit.step = 0
            state.credit.totalSteps = 0
          }
        }
        if (typeof event.step === 'number') state.credit.step = event.step
        if (typeof event.totalSteps === 'number') state.credit.totalSteps = event.totalSteps
        if (event.type === 'status') {
          state.credit.stage = event.stage || state.credit.stage
          state.credit.status = event.message || '正在处理…'
        } else if (event.type === 'log') {
          state.credit.logs.push(event.message || '')
        } else if (event.type === 'captured') {
          void finishCreditReport(message.taskId, event)
        } else if (event.type === 'success') {
          state.credit.running = false
          state.credit.status = '统计完成'
          state.credit.stage = 'success'
          notify('学分修读情况统计完成', 'success')
          void refreshTasks()
        } else if (event.type === 'cancelled' || event.type === 'interrupted') {
          state.credit.running = false
          state.credit.status = event.message || '操作已取消'
          state.credit.stage = event.type
          void refreshTasks()
        } else if (event.type === 'error') {
          state.credit.running = false
          state.credit.failed = true
          state.credit.status = event.message || '统计失败'
          state.credit.stage = 'error'
          notify(state.credit.status, 'error')
          void refreshTasks()
        }
        return
      }
      if (name !== 'gradeExport') return
      const message = payload as { taskId: string; event: GradeEvent }
      const event = message.event
      if (event.channel) {
        state.grade.channel = event.channel
        if (event.channel === 'webview' && typeof event.step !== 'number') {
          state.grade.step = 0
          state.grade.totalSteps = 0
        }
      }
      if (typeof event.step === 'number') state.grade.step = event.step
      if (typeof event.totalSteps === 'number') state.grade.totalSteps = event.totalSteps
      if (event.type === 'status') {
        state.grade.stage = event.stage || state.grade.stage
        state.grade.status = event.message || '正在处理…'
      } else if (event.type === 'log') {
        state.grade.logs.push(event.message || '')
      } else if (event.type === 'success') {
        state.grade.running = false
        state.grade.resultPath = event.path || ''
        state.grade.status = '导出完成'
        state.grade.stage = 'success'
        notify('成绩文件已成功导出', 'success')
        void refreshTasks()
      } else if (event.type === 'cancelled' || event.type === 'interrupted') {
        state.grade.running = false
        state.grade.status = event.message || '操作已取消'
        state.grade.stage = event.type
        void refreshTasks()
      } else if (event.type === 'error') {
        state.grade.running = false
        state.grade.failed = true
        state.grade.status = event.message || '导出失败'
        state.grade.stage = 'error'
        notify(state.grade.status, 'error')
        void refreshTasks()
      }
    })
  } catch (error) {
    state.error = error instanceof Error ? error.message : String(error)
  } finally {
    state.loading = false
  }
}

async function loadCreditSnapshot() {
  if (state.credit.running || state.credit.loadingSnapshot) return
  state.credit.loadingSnapshot = true
  try {
    const snapshot = await window.lumatile.invoke<AcademicProgressCapture | null>('getCreditSnapshot')
    if (!snapshot) return
    const report = analyzeAcademicProgress(snapshot)
    state.credit.warnings = report.warnings
    state.credit.report = report
    state.credit.failed = false
    state.credit.stage = 'success'
    state.credit.status = report.generatedAt
      ? `已加载离线记录（教务统计于 ${report.generatedAt}）`
      : '已加载上次离线记录'
  } catch {
    state.credit.report = null
  } finally {
    state.credit.loadingSnapshot = false
  }
}

async function clearCreditSnapshot() {
  await window.lumatile.invoke('clearCreditSnapshot')
  state.credit.report = null
  state.credit.warnings = []
  state.credit.logs = []
  state.credit.failed = false
  state.credit.stage = 'index'
  state.credit.status = '准备就绪'
}

async function finishCreditReport(taskId: string, event: CreditEvent) {
  state.credit.stage = 'save'
  try {
    const capture = event.capture
    if (!capture) throw Error('没有读取到完整的学业进度数据')
    const report = analyzeAcademicProgress(capture)
    logDiagnostic('credits', 'calculate', 'succeeded', { traceId: taskId })
    if (await window.lumatile.invoke<boolean>('finishCreditAnalysis', { taskId, success: true })) {
      state.credit.warnings = report.warnings
      state.credit.report = { ...report, snapshotDir: event.path }
    }
  } catch (error) {
    logDiagnostic('credits', 'calculate', 'failed', { traceId: taskId, errorCode: 'parse_failed' })
    try { await window.lumatile.invoke('finishCreditAnalysis', { taskId, success: false }) } catch { /* 已关闭任务时直接显示本地错误。 */ }
    state.credit.failed = true
    state.credit.stage = 'error'
    state.credit.status = error instanceof Error ? error.message : String(error)
    notify(state.credit.status, 'error')
    state.credit.running = false
  }
}

async function startScheduleImport(options: {
  academicYear?: string
  semester?: string
  channel?: SchoolFetchChannel
} = {}) {
  state.scheduleImport.running = true
  state.scheduleImport.channel = options.channel === 'webview' ? 'webview' : 'api'
  state.scheduleImport.step = 0
  state.scheduleImport.totalSteps = 0
  state.scheduleImport.stage = 'environment'
  state.scheduleImport.status = options.channel === 'webview' ? '正在打开教务窗口…' : '正在准备快速接口导入…'
  state.scheduleImport.failed = false
  state.scheduleImport.result = null
  try {
    const response = await window.lumatile.invoke<{ taskId: string }>('startScheduleImport', options)
    state.scheduleImport.taskId = response.taskId
  } catch (error) {
    state.scheduleImport.running = false
    throw error
  }
}

function cancelScheduleImport() {
  return window.lumatile.invoke('scheduleCommand', { command: 'cancel' })
}

watch(() => state.page, (page) => {
  if (page === 'tasks' || page === 'home') void refreshTasks()
  if (page === 'schedule') void refreshSchedules()
})

export const appStore = {
  state,
  boot: computed(() => state.boot),
  initialize,
  notify,
  refreshTasks,
  refreshSchedules,
  saveSettings,
  loadRemoteConfig,
  loadCreditSnapshot,
  clearCreditSnapshot,
  startScheduleImport,
  cancelScheduleImport,
  navigate(page: PageName) { state.page = page },
}
