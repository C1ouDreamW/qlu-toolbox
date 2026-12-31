<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { App as CapacitorApp } from '@capacitor/app'
import { AlertCircle, Archive, BookOpen, Calculator, CalendarDays, Check, ChevronRight, Code2, Copy, Download, Eraser, ExternalLink, FileDown, FileSpreadsheet, FolderOpen, Grid2X2, Heart, Info, LockKeyhole, Mail, MessageSquareText, Monitor, Moon, Play, RefreshCw, RotateCcw, Search, Settings, ShieldAlert, ShieldCheck, SquareActivity, Sun, UploadCloud, UserRoundCheck, Wifi, Zap } from 'lucide-vue-next'
import { calculateGpa, MANUAL_CHECK_HINT, resolveDefaultTerm, semesterName } from '@lumatile/academic-core'
import { formatDiagnosticBytes, type ActiveSchoolChannel, type DiagnosticSettings, type GPACourse, type GPAWorkbook, type GradeEvent, type GradeTaskSnapshot, type ResolvedRemoteConfig, type SchoolFetchChannel, type SemesterCode } from '@lumatile/contracts'
import { gradeExport } from './gradeExport'
import { parseGradeWorkbook } from './gpaWorker'
import { channelLabel, keepLoginState, schoolFetchChannel, setKeepLoginState, setSchoolFetchChannel, stepProgress } from './schoolPreferences'
import { scheduleStorage } from './schedule'
import { sendStatsBeacon } from './stats'
import { appUpdate, isUpdateDownloadNetworkError } from './update/appUpdate'
import { checkAndroidUpdate, fetchAndroidDistributionMode, fetchAnnouncement, UPDATE_NETWORK_ERROR, WEBSITE_URL } from './update/updateService'
import { loadRemoteConfig } from './remoteConfig'
import type { Announcement, AvailableUpdate, UpdateDownloadProgress } from './update/types'
import brandIconUrl from '@branding/logo.svg'
import mobilePackage from '../package.json'
import { buildInformation } from './build-info'
import { logDiagnostic, mobileDiagnostics } from './diagnostics'
import SchedulePage from './SchedulePage.vue'
import CreditReportPage from './CreditReportPage.vue'
import FeedbackSheet from './FeedbackSheet.vue'
import BottomSheet from './BottomSheet.vue'
import MarkdownNotes from './MarkdownNotes.vue'
import MobileTopBar from './MobileTopBar.vue'
import { BACK_EXIT_WINDOW_MS, isSecondBackPress } from './backNavigation'
import { setThemeMode, themeMode, type ThemeMode } from './theme'

type Page = 'schedule' | 'home' | 'grade' | 'gpa' | 'tasks' | 'settings' | 'about' | 'credit'
type StartPage = 'schedule' | 'toolbox' | 'last'
const legalNoticeVersion = '2026-07-19'
const loginHintDuration = 2600
const savedStartPage = localStorage.getItem('scheduleStartPage')
const startPage = ref<StartPage>(savedStartPage === 'toolbox' || savedStartPage === 'last' ? savedStartPage : 'schedule')
const startPageDialogOpen = ref(false)
const feedbackOpen = ref(false)
const feedbackSheet = ref<InstanceType<typeof FeedbackSheet> | null>(null)
const exitHintVisible = ref(false)
const startPageOptions = [
  { value: 'schedule' as const, label: '课表', description: '打开后直接查看本周课程', icon: CalendarDays },
  { value: 'toolbox' as const, label: '工具箱', description: '优先进入校园工具集合', icon: Grid2X2 },
  { value: 'last' as const, label: '上次页面', description: '继续上次停留的主要页面', icon: RotateCcw },
]
const themeOptions: Array<{ value: ThemeMode; label: string; icon: typeof Sun }> = [
  { value: 'light', label: '浅色', icon: Sun },
  { value: 'dark', label: '深色', icon: Moon },
  { value: 'system', label: '跟随系统', icon: Monitor },
]
const channelBadge = computed(() => buildInformation.channel === 'stable' ? '' : (buildInformation.channel === 'alpha' ? 'Alpha' : 'Debug'))
const selectedStartPage = computed(() => startPageOptions.find(option => option.value === startPage.value)!)
const initialPrimary = startPage.value === 'toolbox' ? 'home' : startPage.value === 'last'
  ? (localStorage.getItem('lastPrimaryPage') as Page | null) || 'schedule' : 'schedule'
const page = ref<Page>(initialPrimary)
const schedulePage = ref<InstanceType<typeof SchedulePage> | null>(null)
const legalNoticeAccepted = ref(localStorage.getItem('legalNoticeAcceptedVersion') === legalNoticeVersion)
const legalNoticeConfirmed = ref(false)
const nativeAndroid = gradeExport.isNativeAndroid()
const diagnosticSettings = ref<DiagnosticSettings | null>(null)
const diagnosticBusy = ref(false)
const clearDiagnosticsOpen = ref(false)
const diagnosticSettingsMessage = ref('')
watch(page, async current => {
  if (current !== 'settings' || !nativeAndroid) return
  diagnosticSettingsMessage.value = ''
  try { diagnosticSettings.value = await mobileDiagnostics.settings() }
  catch { diagnosticSettingsMessage.value = '无法读取本机诊断设置。' }
}, { immediate: true })

async function changeDiagnosticSettings(clear = false) {
  if (diagnosticBusy.value || (!clear && !diagnosticSettings.value)) return
  diagnosticBusy.value = true
  diagnosticSettingsMessage.value = ''
  try {
    diagnosticSettings.value = clear ? await mobileDiagnostics.clear() : await mobileDiagnostics.setEnabled(!diagnosticSettings.value!.enabled)
    if (clear) {
      clearDiagnosticsOpen.value = false
      diagnosticSettingsMessage.value = '本机诊断日志已清除。'
    }
  } catch { diagnosticSettingsMessage.value = clear ? '清除诊断日志失败。' : '更新诊断设置失败。' }
  finally { diagnosticBusy.value = false }
}
const remoteConfig = ref<ResolvedRemoteConfig | null>(null)
const defaultTerm = computed(() => resolveDefaultTerm(remoteConfig.value?.academicCalendar))
const currentYear = resolveDefaultTerm().startYear
const recentYears = Array.from({ length: 8 }, (_, index) => currentYear - index)
const academicYear = ref(String(defaultTerm.value.startYear))
const semester = ref<SemesterCode>(defaultTerm.value.semesterCode)
const years = computed(() => [...new Set([...recentYears, defaultTerm.value.startYear, Number(academicYear.value)])].sort((a, b) => b - a))
const userTouchedTerm = ref(false)
function selectSemester(code: SemesterCode) { userTouchedTerm.value = true; semester.value = code }
const gradeChannel = ref<SchoolFetchChannel>(schoolFetchChannel.value)
const gradeActiveChannel = ref<ActiveSchoolChannel | ''>('')
const gradeStep = ref(0)
const gradeTotalSteps = ref(0)
const autoSaveTriggeredTaskIds = new Set<string>()
const gradeStarting = ref(false)
const task = ref<GradeTaskSnapshot | null>(null)
const tasks = ref<GradeTaskSnapshot[]>([])
const uiError = ref('')
const loginClearing = ref(false)
const loginHint = ref<{ message: string; error: boolean } | null>(null)
const gpaWorkbook = ref<GPAWorkbook | null>(null)
const gpaLoading = ref(false)
const gpaError = ref('')
const gpaQuery = ref('')
const availableUpdate = ref<AvailableUpdate | null>(null)
const updateChecking = ref(false)
const updateInstalling = ref(false)
const updateMessage = ref('')
const updateViaWebsite = ref(false)
const updateDownloadFailed = ref(false)
const updateProgress = ref<UpdateDownloadProgress | null>(null)
const announcement = ref<Announcement | null>(null)
const remoteLinks = computed(() => remoteConfig.value?.links)
const qqGroupNumber = '438767737'
const qqCopyMessage = ref('')
const autoUpdateCheck = ref(buildInformation.updatesEnabled && localStorage.getItem('autoUpdateCheck') !== 'false')
const anonymousStats = ref(buildInformation.telemetryEnabled && localStorage.getItem('anonymousStats') !== 'false')
const busy = computed(() => gradeStarting.value || task.value?.outcome === 'running')
watch(defaultTerm, term => {
  if (userTouchedTerm.value || busy.value) return
  academicYear.value = String(term.startYear)
  semester.value = term.semesterCode
})
const message = computed(() => task.value?.message || '选择范围后即可开始查询')
const gradeChannelBadge = computed(() => channelLabel(gradeActiveChannel.value))
const gradeStepPercent = computed(() => stepProgress(gradeStep.value, gradeTotalSteps.value))
const gradeStepLabel = computed(() => gradeTotalSteps.value > 0 && gradeStep.value > 0 ? `第 ${gradeStep.value}/${gradeTotalSteps.value} 步` : '')
const gpaSummary = computed(() => calculateGpa(gpaWorkbook.value?.courses ?? []))
const calculableCourses = computed(() => gpaWorkbook.value?.courses.filter(course => !course.issue) ?? [])
const allCoursesSelected = computed(() => calculableCourses.value.length > 0 && calculableCourses.value.every(course => course.included))
const visibleGpaCourses = computed(() => {
  const keyword = gpaQuery.value.trim().toLowerCase()
  const courses = gpaWorkbook.value?.courses ?? []
  if (!keyword) return courses
  return courses.filter(course => `${course.name}${course.code}${course.college}${course.teachingClass}`.toLowerCase().includes(keyword))
})
let listener: PluginListenerHandleLike | undefined
let updateListener: PluginListenerHandleLike | undefined
let backButtonListener: PluginListenerHandleLike | undefined
let lastBackPressedAt = 0
let exitHintTimer: ReturnType<typeof setTimeout> | undefined
let loginHintTimer: ReturnType<typeof setTimeout> | undefined

interface PluginListenerHandleLike { remove: () => Promise<void> }

function snapshotFromEvent(event: GradeEvent): GradeTaskSnapshot | null {
  if (!task.value || task.value.taskId !== event.taskId) return null
  const next = { ...task.value, stage: event.stage, message: event.message, updatedAt: new Date().toISOString() }
  if (event.type === 'error') { next.outcome = 'failed'; next.errorCode = event.code || 'UNKNOWN' }
  if (event.type === 'cancelled') next.outcome = 'cancelled'
  if (event.type === 'interrupted') { next.outcome = 'interrupted'; next.errorCode = event.code || 'TASK_INTERRUPTED' }
  if (event.type === 'artifact_ready') { next.outcome = 'success'; next.artifactState = 'temporary'; next.artifact = event.artifact || next.artifact }
  if (event.type === 'artifact_saved') { next.outcome = 'success'; next.stage = 'success'; next.artifactState = 'saved'; next.savedArtifact = event.savedArtifact || null }
  return next
}

async function refreshTasks() {
  if (!nativeAndroid) return
  tasks.value = await gradeExport.listTasks()
}

async function receive(event: GradeEvent) {
  if (event.channel) gradeActiveChannel.value = event.channel
  if (typeof event.step === 'number') gradeStep.value = event.step
  if (typeof event.totalSteps === 'number') gradeTotalSteps.value = event.totalSteps
  const next = snapshotFromEvent(event)
  if (next) task.value = next
  if (['artifact_ready', 'artifact_saved', 'error', 'cancelled', 'interrupted'].includes(event.type)) await refreshTasks()
  if (event.type === 'artifact_ready' && event.channel === 'api' && event.artifact?.id && !autoSaveTriggeredTaskIds.has(event.taskId)) {
    autoSaveTriggeredTaskIds.add(event.taskId)
    try {
      uiError.value = ''
      await gradeExport.saveArtifact(event.artifact.id)
    } catch (error) {
      uiError.value = error instanceof Error ? error.message : String(error)
    }
  }
}

async function start() {
  if (!nativeAndroid || busy.value) return
  gradeStarting.value = true
  task.value = null
  uiError.value = ''
  gradeActiveChannel.value = gradeChannel.value === 'webview' ? 'webview' : 'api'
  gradeStep.value = 0
  gradeTotalSteps.value = 0
  try {
    const { taskId } = await gradeExport.start({
      academicYear: String(academicYear.value),
      semester: semester.value,
      keepLoginState: keepLoginState.value,
      channel: gradeChannel.value,
    })
    task.value = await gradeExport.getTask(taskId)
    page.value = 'grade'
  } catch (error) {
    gradeActiveChannel.value = ''
    uiError.value = error instanceof Error ? error.message : String(error)
  } finally { gradeStarting.value = false }
}

async function cancel() { if (task.value) await gradeExport.cancel(task.value.taskId) }
async function retrySave(item = task.value) { if (item) try { uiError.value = ''; await gradeExport.retrySave(item.taskId) } catch (error) { uiError.value = error instanceof Error ? error.message : String(error) } }
async function openSaved(item: GradeTaskSnapshot) { try { uiError.value = ''; await gradeExport.openSavedArtifact(item.taskId) } catch (error) { uiError.value = error instanceof Error ? error.message : String(error) } }
async function share(item: GradeTaskSnapshot) { if (item.artifact) try { uiError.value = ''; await gradeExport.shareArtifact(item.artifact) } catch (error) { uiError.value = error instanceof Error ? error.message : String(error) } }
function showLoginHint(message: string, isError = false) {
  loginHint.value = { message, error: isError }
  if (loginHintTimer) clearTimeout(loginHintTimer)
  loginHintTimer = setTimeout(() => { loginHint.value = null; loginHintTimer = undefined }, loginHintDuration)
}

async function clearLogin() {
  if (loginClearing.value) return
  loginClearing.value = true
  uiError.value = ''
  try {
    await gradeExport.clearLoginState()
    showLoginHint('已清除本地加密会话、Cookie 与站点数据')
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error)
    showLoginHint(detail ? `清除失败：${detail}` : '清除失败，请稍后重试', true)
  } finally { loginClearing.value = false }
}
async function toggleKeepLoginState() {
  const next = !keepLoginState.value
  setKeepLoginState(next)
  if (!next && nativeAndroid) {
    try {
      await gradeExport.clearLoginState()
      showLoginHint('已关闭保留登录态并清除本地会话')
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error)
      showLoginHint(detail ? `清除失败：${detail}` : '清除失败，请稍后重试', true)
    }
  }
}
watch(schoolFetchChannel, value => {
  if (!busy.value) gradeChannel.value = value
})
function acceptLegalNotice() {
  if (!legalNoticeConfirmed.value) return
  window.localStorage.setItem('legalNoticeAcceptedVersion', legalNoticeVersion)
  legalNoticeAccepted.value = true
  void runStartupTasks()
}

let startupDone = false
function runStartupTasks() {
  if (startupDone || !nativeAndroid || !legalNoticeAccepted.value) return
  startupDone = true
  if (autoUpdateCheck.value) void checkForUpdate(false)
  if (anonymousStats.value) void sendStatsBeacon(mobilePackage.version)
  void showAnnouncement()
  void loadRemoteConfig().then(config => {
    remoteConfig.value = config
    void scheduleStorage.syncRemoteCalendar(config?.academicCalendar ?? null).catch(() => {})
  })
}

async function showAnnouncement() {
  const item = await fetchAnnouncement()
  if (!item) return
  try {
    if (localStorage.getItem('lastAnnouncementId') === item.id) return
  } catch { /* 无法读取已读状态时照常展示。 */ }
  announcement.value = item
}

function dismissAnnouncement() {
  try {
    if (announcement.value) localStorage.setItem('lastAnnouncementId', announcement.value.id)
  } catch { /* 存储已满时仍可关闭。 */ }
  announcement.value = null
}

async function copyQQGroupNumber() {
  try {
    await navigator.clipboard.writeText(qqGroupNumber)
    qqCopyMessage.value = 'QQ群号已复制'
  } catch { qqCopyMessage.value = `复制失败，请手动搜索 QQ 群 ${qqGroupNumber}` }
}

function toggleAutoUpdateCheck() {
  if (!legalNoticeAccepted.value || !buildInformation.updatesEnabled) return
  autoUpdateCheck.value = !autoUpdateCheck.value
  localStorage.setItem('autoUpdateCheck', String(autoUpdateCheck.value))
  if (autoUpdateCheck.value) void checkForUpdate(false)
}

function toggleAnonymousStats() {
  if (!legalNoticeAccepted.value || !buildInformation.telemetryEnabled) return
  anonymousStats.value = !anonymousStats.value
  localStorage.setItem('anonymousStats', String(anonymousStats.value))
  if (anonymousStats.value && nativeAndroid) void sendStatsBeacon(mobilePackage.version)
}

async function checkForUpdate(manual = true) {
  if (!buildInformation.updatesEnabled) {
    if (manual) updateMessage.value = 'Debug 版本不提供在线更新，请使用开发构建'
    return
  }
  if (!legalNoticeAccepted.value || !appUpdate.isNativeAndroid() || updateChecking.value ||
      updateInstalling.value || availableUpdate.value?.mandatory) return
  updateChecking.value = true
  if (manual) updateMessage.value = ''
  try {
    const result = await checkAndroidUpdate(manual)
    if (result.status === 'checked') logDiagnostic('update', 'check', 'succeeded')
    if (result.status === 'failed') logDiagnostic('update', 'check', 'failed', { errorCode: 'network_unavailable' })
    if (result.status !== 'checked') {
      if (manual && result.status === 'cooldown') updateMessage.value = MANUAL_CHECK_HINT
      if (manual && result.status === 'failed') {
        updateMessage.value = UPDATE_NETWORK_ERROR
        updateViaWebsite.value = true
      }
      return
    }
    updateViaWebsite.value = false
    updateDownloadFailed.value = false
    updateProgress.value = null
    availableUpdate.value = result.item
    updateMessage.value = manual && !result.item ? `当前已是最新版本（v${buildInformation.version}）` : ''
  } finally {
    updateChecking.value = false
  }
}

async function installAvailableUpdate() {
  const update = availableUpdate.value
  if (!update || updateInstalling.value) return
  updateMessage.value = ''
  updateDownloadFailed.value = false
  updateProgress.value = null
  updateInstalling.value = true
  try {
    if (!await appUpdate.canInstallPackages()) {
      updateMessage.value = '请在系统设置中允许安装未知应用，返回后再次点击“下载并安装”。'
      await appUpdate.openInstallPermissionSettings()
      return
    }
    const mode = await fetchAndroidDistributionMode()
    updateProgress.value = { state: 'downloading', received: 0, total: update.size, percent: 0 }
    await appUpdate.downloadAndInstall(update, mode)
    logDiagnostic('update', 'download', 'succeeded')
    updateMessage.value = '系统安装界面已打开，请确认覆盖更新。'
  } catch (error) {
    updateProgress.value = null
    updateDownloadFailed.value = isUpdateDownloadNetworkError(error)
    logDiagnostic('update', 'download', 'failed', {
      errorCode: updateDownloadFailed.value ? 'network_unavailable' : 'unexpected',
    })
    updateMessage.value = updateDownloadFailed.value
      ? '无法下载更新，请检查网络连接，或访问 https://lumatile.cn 下载。'
      : (error as { message?: string } | null)?.message || '暂时无法安装更新'
  } finally {
    updateInstalling.value = false
  }
}

function formatBytes(value = 0) {
  if (value < 1024 * 1024) return `${Math.max(0, value / 1024).toFixed(0)} KB`
  return `${(value / 1024 / 1024).toFixed(1)} MB`
}

async function acceptGpaRows(source: Awaited<ReturnType<typeof gradeExport.readArtifactWorkbook>>) {
  gpaWorkbook.value = await parseGradeWorkbook(source)
  gpaQuery.value = ''
}

async function calculateFromTask(item: GradeTaskSnapshot) {
  if (!item.artifact) return
  page.value = 'gpa'
  gpaLoading.value = true
  gpaError.value = ''
  try { await acceptGpaRows(await gradeExport.readArtifactWorkbook(item.artifact.id)) }
  catch (error) { gpaError.value = error instanceof Error ? error.message : String(error) }
  finally { gpaLoading.value = false }
}

async function chooseGpaWorkbook() {
  if (!nativeAndroid) return
  gpaLoading.value = true
  gpaError.value = ''
  try {
    const source = await gradeExport.pickGradeWorkbook()
    if (source) await acceptGpaRows(source)
  } catch (error) { gpaError.value = error instanceof Error ? error.message : String(error) }
  finally { gpaLoading.value = false }
}

function toggleAllCourses() {
  const included = !allCoursesSelected.value
  for (const course of calculableCourses.value) course.included = included
}

function toggleCourse(course: GPACourse) {
  if (!course.issue) course.included = !course.included
}

function displayNumber(value: number | null, digits: number) {
  return value === null ? '—' : value.toFixed(digits)
}

function courseSemester(course: GPACourse) {
  return [course.academicYear, course.semester ? `第 ${course.semester} 学期` : ''].filter(Boolean).join(' · ')
}

async function selectPage(next: Page) {
  clearExitHint()
  page.value = next
  if (next === 'tasks') await refreshTasks()
  if (['schedule', 'home', 'settings'].includes(next)) localStorage.setItem('lastPrimaryPage', next)
}

watch(page, () => {
  window.scrollTo(0, 0)
}, { flush: 'post' })

function clearExitHint() {
  lastBackPressedAt = 0
  exitHintVisible.value = false
  if (exitHintTimer) clearTimeout(exitHintTimer)
  exitHintTimer = undefined
}

function promptExit() {
  lastBackPressedAt = Date.now()
  exitHintVisible.value = true
  if (exitHintTimer) clearTimeout(exitHintTimer)
  exitHintTimer = setTimeout(clearExitHint, BACK_EXIT_WINDOW_MS)
}

async function handleAndroidBack() {
  if (clearDiagnosticsOpen.value) { if (!diagnosticBusy.value) clearDiagnosticsOpen.value = false; return }
  if (!legalNoticeAccepted.value) return
  if (feedbackOpen.value) {
    if (!feedbackSheet.value?.submitting) feedbackOpen.value = false
    clearExitHint()
    return
  }
  if (availableUpdate.value) {
    if (!availableUpdate.value.mandatory && !updateInstalling.value) availableUpdate.value = null
    clearExitHint()
    return
  }
  if (announcement.value) { dismissAnnouncement(); clearExitHint(); return }
  if (startPageDialogOpen.value) { startPageDialogOpen.value = false; clearExitHint(); return }
  if (page.value === 'schedule' && schedulePage.value?.handleBack()) { clearExitHint(); return }
  if (page.value === 'about') { await selectPage('settings'); return }
  if (page.value === 'tasks') { await selectPage('grade'); return }
  if (!['schedule', 'home', 'settings'].includes(page.value)) { await selectPage('home'); return }

  const now = Date.now()
  if (isSecondBackPress(lastBackPressedAt, now)) {
    clearExitHint()
    await CapacitorApp.exitApp()
    return
  }
  promptExit()
}

function chooseStartPage(value: StartPage) {
  startPage.value = value
  localStorage.setItem('scheduleStartPage', value)
  startPageDialogOpen.value = false
}

onMounted(async () => {
  if (!nativeAndroid) return
  backButtonListener = await CapacitorApp.addListener('backButton', () => { void handleAndroidBack() })
  listener = await gradeExport.onEvent(event => void receive(event))
  updateListener = await appUpdate.onProgress(event => { updateProgress.value = event })
  task.value = await gradeExport.getActiveTask()
  await refreshTasks()
  if (legalNoticeAccepted.value) void runStartupTasks()
})
onBeforeUnmount(() => {
  clearExitHint()
  if (loginHintTimer) clearTimeout(loginHintTimer)
  void listener?.remove()
  void updateListener?.remove()
  void backButtonListener?.remove()
})
</script>

<template>
  <main class="app-shell">
    <SchedulePage v-if="page === 'schedule'" ref="schedulePage" :native-android="nativeAndroid" :academic-calendar="remoteConfig?.academicCalendar ?? null" />
    <CreditReportPage v-else-if="page === 'credit'" :native-android="nativeAndroid" :grade-busy="busy" @back="selectPage('home')" />

    <section v-else-if="page === 'home'" class="page primary-page">
      <header class="primary-header">
        <div class="primary-header-main">
          <span class="primary-brand-mark"><img :src="brandIconUrl" alt="一格有光" /></span>
          <div class="primary-title-copy">
            <div class="primary-title-line">
              <h1>工具箱</h1>
              <span v-if="channelBadge" class="channel-badge">{{ channelBadge }}</span>
            </div>
            <p>一格有光 · 本地校园效率工具</p>
          </div>
        </div>
      </header>
      <div class="unofficial-banner"><ShieldAlert /><span><strong>非学校官方应用</strong><small>仅供个人学习与交流使用，不代表学校官方立场</small></span></div>
      <div v-if="!nativeAndroid" class="notice error">当前为网页预览，原生功能仅在 Android 安装包中可用。</div>
      <div class="tool-list">
        <button class="tool-card" @click="selectPage('grade')"><span class="tool-icon"><FileDown /></span><span class="tool-copy"><strong>分项成绩查询</strong><small>选择学年学期，登录后自动导出 XLSX</small></span><span class="tool-meta"><em>已可用</em><ChevronRight /></span></button>
        <button class="tool-card" @click="selectPage('gpa')"><span class="tool-icon gpa-icon"><Calculator /></span><span class="tool-copy"><strong>绩点计算器</strong><small>导入成绩文件，自由选择课程并计算加权 GPA</small></span><span class="tool-meta"><em>已可用</em><ChevronRight /></span></button>
        <button class="tool-card" @click="selectPage('credit')"><span class="tool-icon credit-icon"><BookOpen /></span><span class="tool-copy"><strong>学分修读情况</strong><small>对照培养方案核对各模块学分，查看修读建议</small></span><span class="tool-meta"><em class="is-new">新增</em><ChevronRight /></span></button>
      </div>
      <div class="privacy"><span><ShieldCheck />不上传成绩</span><span><LockKeyhole />不读取密码</span></div>
    </section>

    <section v-else-if="page === 'grade'" class="subpage">
      <MobileTopBar title="分项成绩查询" back-label="返回工具箱" @back="selectPage('home')" />
      <div class="page">
        <p class="page-lead">请先通过 aTrust 或校园网确保教务系统可访问；导出校验通过后将自动弹出保存位置。</p>
        <div class="card">
          <label><span>学年</span><select v-model="academicYear" :disabled="busy" @change="userTouchedTerm = true"><option v-for="year in years" :key="year" :value="String(year)">{{ year }}-{{ year + 1 }}</option></select></label>
          <div class="field-label">学期</div>
          <div class="segments"><button v-for="code in (['3','12'] as SemesterCode[])" :key="code" :class="{ active: semester === code }" :disabled="busy" @click="selectSemester(code)">{{ semesterName(code) }}</button></div>
          <div class="field-label">采集通道</div>
          <div class="segments"><button type="button" :class="{ active: gradeChannel === 'auto' }" :disabled="busy" @click="gradeChannel = 'auto'">快速接口（默认）</button><button type="button" :class="{ active: gradeChannel === 'webview' }" :disabled="busy" @click="gradeChannel = 'webview'">教务浏览器</button></div>
          <p class="field-hint">{{ gradeChannel === 'auto' ? '优先复用本地加密登录态直连后台接口，缺登录态时自动打开登录页，异常自动回退浏览器。' : '在独立受限浏览器中完成登录并导出 XLSX。' }}</p>
        </div>
        <div class="notice"><Wifi /><span><strong>网络由你控制</strong><small>工具箱不会安装、启动或配置 VPN。</small></span></div>
        <div v-if="uiError" class="notice error">{{ uiError }}</div>
        <div class="card status school-progress-card">
          <SquareActivity />
          <div class="school-progress-body">
            <div class="school-progress-head">
              <strong>{{ message }}</strong>
              <em v-if="gradeChannelBadge" class="school-channel-badge" :data-channel="gradeActiveChannel">{{ gradeChannelBadge }}</em>
            </div>
            <small v-if="task">{{ task.academicYear }}-{{ Number(task.academicYear)+1 }} · {{ semesterName(task.semester) }}<template v-if="gradeStepLabel"> · {{ gradeStepLabel }}</template><template v-if="task.errorCode"> · {{ task.errorCode }}</template></small>
            <progress v-if="busy && gradeStepPercent !== null" class="school-progress-track" :value="gradeStepPercent" max="100" />
          </div>
        </div>
        <button v-if="!busy" class="primary" :disabled="!nativeAndroid" @click="start"><Play />{{ gradeChannel === 'auto' ? '开始导出分项成绩' : '打开教务系统并开始' }}</button>
        <button v-else class="secondary danger" :disabled="gradeStarting" @click="cancel">取消本次任务</button>
        <button v-if="task?.artifactState === 'temporary'" class="secondary" @click="retrySave()"><RotateCcw />重新保存文件</button>
        <button v-if="task?.artifactState === 'saved'" class="secondary" @click="openSaved(task)"><FolderOpen />打开已保存文件</button>
        <button v-if="task?.artifact" class="secondary" @click="share(task)"><FileDown />分享成绩文件</button>
        <button v-if="task?.artifact" class="secondary gpa-action" @click="calculateFromTask(task)"><Calculator />用此文件计算 GPA</button>
      </div>
    </section>

    <section v-else-if="page === 'gpa'" class="subpage">
      <MobileTopBar title="绩点计算器" back-label="返回工具箱" @back="selectPage('home')" />
      <div class="page">
        <p class="page-lead">课程成绩只在本机读取和计算，可随时排除不参与统计的课程。</p>
        <div class="notice"><ShieldCheck /><span><strong>成绩不会上传</strong><small>原生层安全读取 XLSX，共享核心在设备本地计算。</small></span></div>
        <div v-if="gpaError" class="notice error"><AlertCircle /><span><strong>无法读取成绩</strong><small>{{ gpaError }}</small></span></div>

        <div v-if="!gpaWorkbook" class="card gpa-import">
          <span class="import-icon"><UploadCloud /></span>
          <strong>{{ gpaLoading ? '正在读取成绩…' : '导入分项成绩 XLSX' }}</strong>
          <small>可选择查分工具刚导出的文件，或从手机存储导入。</small>
          <button class="primary" :disabled="!nativeAndroid || gpaLoading" @click="chooseGpaWorkbook"><FolderOpen />选择 XLSX 文件</button>
        </div>

        <template v-else>
          <div class="card gpa-filebar"><FileSpreadsheet /><span><strong>{{ gpaWorkbook.fileName }}</strong><small>{{ gpaWorkbook.rowCount }} 条成绩数据 · {{ gpaWorkbook.courses.length }} 门课程</small></span><button :disabled="gpaLoading" @click="chooseGpaWorkbook"><RefreshCw :class="{ spin: gpaLoading }" /></button></div>
          <div class="gpa-summary">
            <article><span>课程</span><strong>{{ gpaSummary.selectedCourses }}</strong><small>已选择</small></article>
            <article><span>总学分</span><strong>{{ displayNumber(gpaSummary.totalCredits, 2) }}</strong><small>所选课程</small></article>
            <article><span>成绩点</span><strong>{{ displayNumber(gpaSummary.totalGradePoints, 2) }}</strong><small>绩点 × 学分</small></article>
            <article class="highlight"><span>加权 GPA</span><strong>{{ displayNumber(gpaSummary.averageGpa, 3) }}</strong><small>满绩点 5.0</small></article>
          </div>
          <div class="gpa-controls"><button :class="{ active: allCoursesSelected }" @click="toggleAllCourses"><Check />{{ allCoursesSelected ? '取消全选' : '全选可计算课程' }}</button><label><Search /><input v-model="gpaQuery" placeholder="搜索课程" /></label></div>
          <div v-if="gpaWorkbook.warnings.length" class="notice error"><AlertCircle /><span><strong>{{ gpaWorkbook.warnings.length }} 门课程未自动计入</strong><small>请查看课程卡片中的具体原因。</small></span></div>
          <div class="gpa-course-list">
            <article v-for="course in visibleGpaCourses" :key="course.id" class="card gpa-course" :class="{ invalid: course.issue }">
              <button class="course-check" :class="{ active: course.included }" :disabled="Boolean(course.issue)" @click="toggleCourse(course)"><Check /></button>
              <div class="course-main"><strong>{{ course.name }}</strong><small>{{ [course.code, course.college, course.teachingClass].filter(Boolean).join(' · ') || '未提供课程信息' }}</small><small>{{ courseSemester(course) || '学期未知' }}</small></div>
              <div class="course-metrics"><span><small>学分</small><strong>{{ displayNumber(course.credit, 1) }}</strong></span><span><small>总评</small><strong>{{ course.finalScore || '—' }}</strong></span><span><small>绩点</small><strong>{{ displayNumber(course.gradePoint, 3) }}</strong></span></div>
              <div class="component-list"><span v-for="(component, index) in course.components" :key="`${course.id}-${index}`" :class="{ final: component.isFinal }">{{ component.name }}：<strong>{{ component.score || '—' }}</strong></span></div>
              <div v-if="course.issue" class="course-issue"><AlertCircle />{{ course.issue }}，未纳入 GPA 计算</div>
            </article>
            <div v-if="!visibleGpaCourses.length" class="empty compact">没有匹配的课程</div>
          </div>
        </template>
      </div>
    </section>

    <section v-else-if="page === 'tasks'" class="subpage">
      <MobileTopBar title="最近任务" back-label="返回查分" @back="selectPage('grade')" />
      <div class="page">
        <p class="page-lead">历史结果与文件保存状态分开记录。</p>
        <div v-if="!tasks.length" class="empty"><Archive /><strong>暂无任务</strong><span>完成一次成绩查询后会显示在这里。</span></div>
        <article v-for="item in tasks" :key="item.taskId" class="task-card"><div><strong>{{ item.academicYear }}-{{ Number(item.academicYear)+1 }} · {{ semesterName(item.semester) }}</strong><small>{{ item.message }}</small></div><span :class="['pill', item.outcome]">{{ item.outcome }}</span><button v-if="item.artifactState === 'temporary'" @click="retrySave(item)">保存</button><button v-if="item.artifactState === 'saved'" @click="openSaved(item)">打开</button><button v-if="item.artifact" @click="share(item)">分享</button><button v-if="item.artifact" @click="calculateFromTask(item)">计算 GPA</button></article>
      </div>
    </section>

    <section v-else-if="page === 'settings'" class="page primary-page">
      <header class="primary-header">
        <div class="primary-header-main">
          <div class="primary-title-copy">
            <h1>我的</h1>
            <p>外观、数据与本地偏好</p>
          </div>
        </div>
      </header>

      <div class="settings-group-block">
        <h2 class="settings-group-title">通用与外观</h2>
        <div class="settings-list">
          <div class="setting-row setting-row-theme">
            <div class="setting-row-theme-head">
              <Monitor />
              <span class="setting-row-copy"><strong>外观主题</strong><small>即时切换浅色、深色或跟随系统</small></span>
            </div>
            <div class="theme-segments" role="group" aria-label="外观主题">
              <button
                v-for="option in themeOptions"
                :key="option.value"
                type="button"
                :class="{ active: themeMode === option.value }"
                :aria-pressed="themeMode === option.value"
                @click="setThemeMode(option.value)"
              >
                <component :is="option.icon" />
                <span>{{ option.label }}</span>
              </button>
            </div>
          </div>
          <button class="setting-row" type="button" aria-haspopup="dialog" :aria-expanded="startPageDialogOpen" @click="startPageDialogOpen = true"><CalendarDays /><span class="setting-row-copy"><strong>应用启动页</strong><small>可单独选择课表、工具箱或上次页面</small></span><span class="start-page-current">{{ selectedStartPage.label }}<ChevronRight /></span></button>
        </div>
      </div>

      <div class="settings-group-block">
        <h2 class="settings-group-title">数据与更新</h2>
        <div class="settings-list">
          <button class="setting-row switch-card" type="button" role="switch" :aria-checked="keepLoginState" @click="toggleKeepLoginState"><LockKeyhole /><span class="setting-row-copy"><strong>保留教务登录状态</strong><small>会话通过 Android Keystore 加密保存在本机，关闭时立即清除</small></span><span class="switch-track" :class="{ on: keepLoginState }"><i class="switch-thumb"></i></span></button>
          <div class="setting-row setting-row-theme">
            <div class="setting-row-theme-head">
              <Zap />
              <span class="setting-row-copy"><strong>教务采集通道</strong><small>默认优先快速接口，课表、成绩与学分共享此偏好</small></span>
            </div>
            <div class="theme-segments channel-segments" role="group" aria-label="教务采集通道">
              <button type="button" :class="{ active: schoolFetchChannel === 'auto' }" :aria-pressed="schoolFetchChannel === 'auto'" @click="setSchoolFetchChannel('auto')">快速接口优先</button>
              <button type="button" :class="{ active: schoolFetchChannel === 'webview' }" :aria-pressed="schoolFetchChannel === 'webview'" @click="setSchoolFetchChannel('webview')">仅使用浏览器</button>
            </div>
          </div>
          <button class="setting-row" type="button" :disabled="loginClearing" @click="clearLogin"><Eraser /><span class="setting-row-copy"><strong>清除教务登录状态</strong><small>{{ loginClearing ? '正在清除本地加密会话、Cookie 与站点数据…' : '清除本地加密会话、Cookie、缓存与站点数据' }}</small></span></button>
          <button class="setting-row" type="button" :disabled="updateChecking || !buildInformation.updatesEnabled" @click="checkForUpdate(true)"><RefreshCw :class="{ spin: updateChecking }" /><span class="setting-row-copy"><strong>检查更新</strong><small>{{ updateMessage || `当前版本 v${mobilePackage.version}` }}</small></span><ChevronRight /></button>
          <a v-if="updateViaWebsite" class="setting-row" :href="WEBSITE_URL" rel="noreferrer"><Download /><span class="setting-row-copy"><strong>前往官网下载</strong><small>{{ WEBSITE_URL }}</small></span><ChevronRight /></a>
          <button class="setting-row switch-card" type="button" role="switch" :disabled="!buildInformation.updatesEnabled" :aria-checked="autoUpdateCheck" @click="toggleAutoUpdateCheck"><RefreshCw /><span class="setting-row-copy"><strong>自动检查更新</strong><small>启动时检查，成功后 6 小时内仍可手动检查</small></span><span class="switch-track" :class="{ on: autoUpdateCheck }"><i class="switch-thumb"></i></span></button>
          <button class="setting-row switch-card" type="button" role="switch" :disabled="!buildInformation.telemetryEnabled" :aria-checked="anonymousStats" @click="toggleAnonymousStats"><ShieldCheck /><span class="setting-row-copy"><strong>匿名使用统计</strong><small>正式版每天成功上报一次，仅含随机安装编号、版本、渠道和系统信息</small></span><span class="switch-track" :class="{ on: anonymousStats }"><i class="switch-thumb"></i></span></button>
          <template v-if="nativeAndroid">
            <button class="setting-row switch-card" type="button" role="switch" :disabled="diagnosticBusy || !diagnosticSettings" :aria-checked="diagnosticSettings?.enabled ?? false" @click="changeDiagnosticSettings()"><SquareActivity /><span class="setting-row-copy"><strong>本机诊断日志</strong><small>仅保存在本机 · 最近 7 天且最多 10 MiB · {{ diagnosticSettings?.bytes == null ? '占用不可用' : `已占 ${formatDiagnosticBytes(diagnosticSettings.bytes)}` }}</small></span><span class="switch-track" :class="{ on: diagnosticSettings?.enabled }"><i class="switch-thumb"></i></span></button>
            <button class="setting-row" type="button" :disabled="diagnosticBusy" @click="clearDiagnosticsOpen = true"><Eraser /><span class="setting-row-copy"><strong>清除本机诊断日志</strong><small>{{ diagnosticSettingsMessage || '关闭记录后仍可清除历史，不影响课表和已导出文件' }}</small></span></button>
          </template>
        </div>
      </div>

      <div class="settings-group-block">
        <h2 class="settings-group-title">支持与声明</h2>
        <div class="settings-list">
          <button class="setting-row" type="button" @click="feedbackOpen = true"><MessageSquareText /><span class="setting-row-copy"><strong>反馈与建议</strong><small>遇到问题或有个想法？一句话告诉我们</small></span><ChevronRight /></button>
          <button class="setting-row" type="button" @click="selectPage('about')"><Info /><span class="setting-row-copy"><strong>关于与声明</strong><small>查看非官方声明、职责声明和免责声明</small></span><ChevronRight /></button>
        </div>
      </div>

      <div class="settings-footnote"><ShieldAlert />非学校官方 · 仅供学习交流</div>
    </section>

    <section v-else class="subpage about-page">
      <MobileTopBar title="关于一格有光" back-label="返回设置" @back="selectPage('settings')" />
      <div class="page">
        <p class="page-lead">由学生开发者维护的本地校园效率工具。</p>
        <div class="card about-identity">
          <span class="about-logo"><img :src="brandIconUrl" alt="一格有光 Logo" /></span>
          <span><strong>一格有光 · {{ buildInformation.productName }}</strong><small>Android v{{ mobilePackage.version }} · {{ buildInformation.channel }}</small><small v-if="buildInformation.commit">{{ buildInformation.commit.slice(0, 7) }}</small><small>Vue 3 + TypeScript + Capacitor + Kotlin</small></span>
        </div>
        <div class="unofficial-banner prominent"><ShieldAlert /><span><strong>本应用并非齐鲁工业大学官方应用</strong><small>与齐鲁工业大学及其教务系统服务商不存在隶属、授权、合作或担保关系，也不代表学校官方立场。</small></span></div>
        <div class="about-values">
          <article class="card"><ShieldCheck /><div><h2>隐私说明</h2><p>工具箱不会要求你在应用界面填写账号、密码或验证码；登录在教务系统原始页面完成。成绩文件在本机处理，不会发送给开发者。</p></div></article>
          <article class="card"><Heart /><div><h2>仅供学习交流</h2><p>本项目仅供个人学习、交流和非商业用途。未经开发者明确书面许可，不得用于收费服务、商业产品、商业推广、代运营或其他营利活动。</p></div></article>
          <article class="card"><UserRoundCheck /><div><h2>职责声明</h2><p>本工具仅提供本地查询、导出和计算辅助，不参与账号管理、学业评定或任何学校业务决策。请仅处理本人有权访问的数据，并自行核对结果。</p></div></article>
        </div>
        <section class="card legal-section">
          <div class="legal-title"><BookOpen /><h2>免责声明</h2></div>
          <p>本软件按“现状”提供。受学校系统、网络环境、设备兼容性等因素影响，不保证功能持续可用，也不保证查询、导出或计算结果绝对完整、准确。</p>
          <p>使用者应自行承担使用、误用或无法使用本软件产生的风险和后果。在适用法律允许的范围内，开发者不承担由此造成的账号、数据、学业、设备或其他损失。</p>
          <p>应用中出现的学校名称仅用于说明工具的适用场景和兼容对象，不表示学校对本应用的认可、推荐或授权。</p>
        </section>
        <section class="settings-group-block">
          <h2 class="settings-group-title">项目与反馈</h2>
          <div class="settings-list">
            <a class="setting-row" href="https://github.com/C1ouDreamW/qlu-toolbox" rel="noreferrer"><Code2 /><span class="setting-row-copy"><strong>GitHub</strong><small>查看项目源码</small></span><ExternalLink /></a>
            <button class="setting-row" type="button" @click="copyQQGroupNumber"><Copy /><span class="setting-row-copy"><strong>复制 QQ 群号</strong><small>{{ qqGroupNumber }}</small></span></button>
            <a class="setting-row" href="mailto:cloud_aaa@163.com"><Mail /><span class="setting-row-copy"><strong>联系作者</strong><small>cloud_aaa@163.com</small></span></a>
            <button class="setting-row" type="button" @click="feedbackOpen = true"><MessageSquareText /><span class="setting-row-copy"><strong>反馈与建议</strong><small>在应用内告诉我们</small></span><ChevronRight /></button>
            <template v-if="remoteLinks">
              <a v-if="remoteLinks.qqGroup" class="setting-row" :href="remoteLinks.qqGroup" rel="noreferrer"><ExternalLink /><span class="setting-row-copy"><strong>QQ 群直达</strong></span></a>
              <a v-if="remoteLinks.helpDoc" class="setting-row" :href="remoteLinks.helpDoc" rel="noreferrer"><ExternalLink /><span class="setting-row-copy"><strong>帮助文档</strong></span></a>
              <a v-if="remoteLinks.baiduPan" class="setting-row" :href="remoteLinks.baiduPan" rel="noreferrer"><ExternalLink /><span class="setting-row-copy"><strong>百度网盘</strong></span></a>
              <a v-for="(link, index) in remoteLinks.extra" :key="index" class="setting-row" :href="link.url" rel="noreferrer"><ExternalLink /><span class="setting-row-copy"><strong>{{ link.label }}</strong><small v-if="link.description">{{ link.description }}</small></span></a>
            </template>
          </div>
          <p v-if="qqCopyMessage" role="status">{{ qqCopyMessage }}</p>
        </section>
      </div>
    </section>

    <nav v-if="['schedule', 'home', 'settings'].includes(page)" class="primary-nav">
      <button type="button" :class="{ active: page === 'schedule' }" @click="selectPage('schedule')"><span class="nav-icon"><CalendarDays /></span>课表</button>
      <button type="button" :class="{ active: page === 'home' }" @click="selectPage('home')"><span class="nav-icon"><Grid2X2 /></span>工具箱</button>
      <button type="button" :class="{ active: page === 'settings' }" @click="selectPage('settings')"><span class="nav-icon"><Settings /></span>我的</button>
    </nav>

    <Transition name="fade"><div v-if="exitHintVisible" class="exit-hint" role="status">再按一次返回键退出应用</div></Transition>
    <Transition name="fade"><div v-if="loginHint" class="soft-toast" :class="{ error: loginHint.error }" :role="loginHint.error ? 'alert' : 'status'">{{ loginHint.message }}</div></Transition>

    <FeedbackSheet v-if="feedbackOpen" ref="feedbackSheet" :version="mobilePackage.version" :native-android="nativeAndroid" @close="feedbackOpen = false" />
    <BottomSheet title="清除本机诊断日志" :open="clearDiagnosticsOpen" @close="!diagnosticBusy && (clearDiagnosticsOpen = false)">
      <p>将同时作废待发快照，不影响已导出的文件、学业数据或诊断发送的等待时间。</p>
      <p v-if="diagnosticSettingsMessage" role="status">{{ diagnosticSettingsMessage }}</p>
      <template #footer><button class="primary" :disabled="diagnosticBusy" @click="changeDiagnosticSettings(true)">{{ diagnosticBusy ? '正在清除…' : '确认清除' }}</button></template>
    </BottomSheet>

    <div v-if="startPageDialogOpen" class="start-page-backdrop" @click.self="startPageDialogOpen = false">
      <section class="start-page-dialog" role="dialog" aria-modal="true" aria-labelledby="start-page-dialog-title">
        <span class="sheet-handle" aria-hidden="true" />
        <p class="eyebrow">OPEN LUMATILE</p>
        <h1 id="start-page-dialog-title">打开时先去哪？</h1>
        <p class="start-page-lead">选择最顺手的起点，之后也可以随时更改。</p>
        <div class="start-page-options">
          <button v-for="option in startPageOptions" :key="option.value" type="button" :class="{ active: startPage === option.value }" :aria-pressed="startPage === option.value" @click="chooseStartPage(option.value)">
            <span class="start-page-option-icon"><component :is="option.icon" /></span>
            <span><strong>{{ option.label }}</strong><small>{{ option.description }}</small></span>
            <span class="start-page-check"><Check v-if="startPage === option.value" /></span>
          </button>
        </div>
        <button class="start-page-cancel" type="button" @click="startPageDialogOpen = false">取消</button>
      </section>
    </div>

    <div v-if="!legalNoticeAccepted" class="legal-backdrop">
      <section class="legal-dialog" role="dialog" aria-modal="true" aria-labelledby="legal-dialog-title">
        <span class="dialog-logo"><img :src="brandIconUrl" alt="" /></span>
        <p class="eyebrow">BEFORE YOU START</p>
        <h1 id="legal-dialog-title">免责声明与使用须知</h1>
        <p class="dialog-lead">请先了解本应用的性质和使用边界。</p>
        <div class="legal-notice-list">
          <article class="critical"><ShieldAlert /><span><strong>非学校官方</strong><small>本应用与齐鲁工业大学及教务系统服务商不存在隶属、授权、合作或担保关系，不代表学校官方立场。</small></span></article>
          <article><Heart /><span><strong>仅供学习交流</strong><small>仅限个人学习、交流和非商业用途，禁止用于收费服务、商业推广、代运营或其他营利活动。</small></span></article>
          <article><UserRoundCheck /><span><strong>职责与使用责任</strong><small>工具仅提供本地辅助；请仅处理本人有权访问的数据，遵守学校与目标系统规则，自行核对结果并承担使用风险。</small></span></article>
          <article><ShieldCheck /><span><strong>隐私与登录</strong><small>登录在教务系统原始页面完成；成绩仅在本机处理，不会上传给开发者。<template v-if="buildInformation.channel === 'stable'">匿名统计默认开启，每天仅发送随机安装编号、版本、渠道和系统信息，可在设置中关闭。</template></small></span></article>
        </div>
        <label class="legal-confirm"><input v-model="legalNoticeConfirmed" type="checkbox" /><span>我已阅读、理解并同意上述声明与使用须知</span></label>
        <button class="primary" :disabled="!legalNoticeConfirmed" @click="acceptLegalNotice"><Check />确认并开始使用</button>
      </section>
    </div>

    <div v-if="announcement" class="update-backdrop" @click.self="dismissAnnouncement">
      <section class="update-dialog" role="dialog" aria-modal="true" aria-labelledby="announcement-dialog-title">
        <p class="eyebrow">{{ announcement.level === 'warning' ? '重要公告' : '公告' }}</p>
        <h1 id="announcement-dialog-title">{{ announcement.title }}</h1>
        <p class="update-notes">{{ announcement.body }}</p>
        <div class="update-actions" :class="{ single: !announcement.url }">
          <a v-if="announcement.url" class="secondary update-action-link" :href="announcement.url" rel="noreferrer">查看详情</a>
          <button class="primary" @click="dismissAnnouncement">知道了</button>
        </div>
        <small class="update-safety">启动时按需读取公告，成功后缓存 1 小时，不受自动更新和匿名统计开关影响。</small>
      </section>
    </div>

    <div v-if="availableUpdate" class="update-backdrop">
      <section class="update-dialog" role="dialog" aria-modal="true" aria-labelledby="update-dialog-title">
        <span class="update-icon"><Download /></span>
        <p class="eyebrow">APP UPDATE</p>
        <h1 id="update-dialog-title">{{ availableUpdate.title }}</h1>
        <p class="update-version">v{{ availableUpdate.versionName }} · versionCode {{ availableUpdate.versionCode }} · {{ formatBytes(availableUpdate.size) }}</p>
        <MarkdownNotes class="update-notes" :text="availableUpdate.notes" />
        <div v-if="updateProgress" class="update-progress">
          <div><span>{{ updateProgress.message || (updateProgress.state === 'ready' ? '校验完成' : '正在下载并校验更新包') }}</span><strong v-if="updateProgress.percent !== undefined && updateProgress.percent >= 0">{{ updateProgress.percent }}%</strong></div>
          <progress v-if="updateProgress.percent !== undefined && updateProgress.percent >= 0" :value="updateProgress.percent" max="100" />
          <small v-if="updateProgress.received !== undefined">{{ formatBytes(updateProgress.received) }} / {{ formatBytes(updateProgress.total || availableUpdate.size) }}</small>
        </div>
        <div v-if="updateMessage" class="notice" :class="{ error: !updateMessage.includes('已打开') }">{{ updateMessage }}</div>
        <div v-if="updateDownloadFailed" class="update-actions single">
          <a class="secondary update-action-link" :href="WEBSITE_URL" rel="noreferrer">前往官网下载</a>
        </div>
        <div class="update-actions">
          <button v-if="!availableUpdate.mandatory" class="secondary" :disabled="updateInstalling" @click="availableUpdate = null">稍后提醒</button>
          <button class="primary" :disabled="updateInstalling" @click="installAvailableUpdate"><RefreshCw v-if="updateInstalling" class="spin" /><Download v-else />{{ updateInstalling ? '正在准备更新' : '下载并安装' }}</button>
        </div>
        <small class="update-safety">更新包将校验 applicationId、版本号、签名和 SHA-256，确认无误后才会交给 Android 系统安装。</small>
      </section>
    </div>
  </main>
</template>
