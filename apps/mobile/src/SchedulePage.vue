<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import {
  AlertCircle, BookOpen, CalendarDays, Check, Clock3, Download,
  FileSpreadsheet, FolderOpen, MapPin, MoreHorizontal, Plus, RefreshCw, School, Share2,
  SlidersHorizontal, Sparkles, Users, X,
} from 'lucide-vue-next'
import {
  createShowcaseSchedule, datesForWeek, parseQluScheduleApi, parseQluScheduleDom,
  parseScheduleBackup, parseScheduleRows, QLU_PERIODS, semesterName,
  visibleWeekdays, weekForDate, validateSchedule, formatScheduleWeeks, scheduleSegments, normalizeScheduleColor,
  resolveDefaultTerm, resolveScheduleDay, resolveTermSettings, scheduleDateKey,
} from '@lumatile/academic-core'
import type { ScheduleSegment, SchedulePlacement } from '@lumatile/academic-core'
import { readScheduleDisplayChoices, saveScheduleDisplayChoices } from '@lumatile/schedule-ui'
import type {
  AcademicCalendarModuleData, ActiveSchoolChannel, ResolvedScheduleDay, ScheduleBook, ScheduleCourse, ScheduleImportPreview, ScheduleImportSource,
  ScheduleMeeting, SchoolFetchChannel, SemesterCode, StoredSchedule,
} from '@lumatile/contracts'
import { diagnosticDuration, tryDiagnosticTrace } from '@lumatile/contracts'
import { logDiagnostic } from './diagnostics'
import { scheduleStorage } from './schedule'
import { nearbyWeeks, weekDeltaForSwipe } from './scheduleSwipe'
import { channelLabel, keepLoginState, schoolFetchChannel, stepProgress } from './schoolPreferences'
import BottomSheet from './BottomSheet.vue'
import ScheduleEditor from './ScheduleEditor.vue'
import ScheduleManager from './ScheduleManager.vue'

const props = defineProps<{ nativeAndroid: boolean; academicCalendar?: AcademicCalendarModuleData | null }>()

const stored = ref<StoredSchedule[]>([])
const schedule = ref<ScheduleBook | null>(null)
const week = ref(1)
const menuOpen = ref(false)
const importMenuOpen = ref(false)
const switching = ref(false)
const selectedSegmentKey = ref('')
const selectedWeek = ref(1)
const displayChoices = ref<Record<string, string>>({})
const displayChoiceError = ref('')
const selected = ref<{ course: ScheduleCourse; meeting: ScheduleMeeting } | null>(null)
const importPreview = ref<ScheduleImportPreview | null>(null)
const importMode = ref<'create' | 'overwrite'>('create')
const overwriteId = ref('')
const busy = ref(false)
const error = ref('')
const defaultTerm = computed(() => resolveDefaultTerm(props.academicCalendar))
const baseYear = resolveDefaultTerm().startYear
const recentYears = Array.from({ length: 8 }, (_, index) => baseYear - index)
const schoolImportSheetOpen = ref(false)
const schoolImportYear = ref(String(defaultTerm.value.startYear))
const schoolImportSemester = ref<SemesterCode>(defaultTerm.value.semesterCode)
const schoolYearOptions = computed(() =>
  [...new Set([...recentYears, defaultTerm.value.startYear, Number(schoolImportYear.value)])].sort((a, b) => b - a))
const schoolImportChannel = ref<SchoolFetchChannel>(schoolFetchChannel.value)
const schoolImporting = ref(false)
const userTouchedImportTerm = ref(false)
watch(defaultTerm, term => {
  if (!schoolImportSheetOpen.value || userTouchedImportTerm.value || busy.value) return
  schoolImportYear.value = String(term.startYear)
  schoolImportSemester.value = term.semesterCode
})
function selectImportSemester(code: SemesterCode) { userTouchedImportTerm.value = true; schoolImportSemester.value = code }
const userTouchedImportPreview = ref(false)
let rebuildImportPreview: (() => ScheduleImportPreview) | undefined
watch(() => props.academicCalendar, calendar => {
  if (calendar && importPreview.value && !userTouchedImportPreview.value && !busy.value && rebuildImportPreview) {
    importPreview.value = rebuildImportPreview()
  }
})
const importState = ref<{ channel: ActiveSchoolChannel | ''; stage: string; message: string; step: number; totalSteps: number }>({
  channel: '',
  stage: '',
  message: '',
  step: 0,
  totalSteps: 0,
})
const importChannelLabel = computed(() => channelLabel(importState.value.channel))
const importStepLabel = computed(() => importState.value.totalSteps > 0 && importState.value.step > 0 ? `第 ${importState.value.step}/${importState.value.totalSteps} 步` : '')
const importStepPercent = computed(() => stepProgress(importState.value.step, importState.value.totalSteps))
let importEventListener: { remove: () => Promise<void> } | undefined
let disposed = false
const workspace = ref<'calendar' | 'courses' | 'settings' | 'editor'>('calendar')
const editorReturnWorkspace = ref<'calendar' | 'courses' | 'settings'>('calendar')
const editingCourse = ref<ScheduleCourse | null>(null)
const editorRef = ref<InstanceType<typeof ScheduleEditor> | null>(null)
const scheduleTrack = ref<HTMLElement | null>(null)
let touchX = 0
let touchY = 0
let dragOffset = 0
let dragTarget: HTMLElement | null = null
let dragging = false
let settling = false
let touchAxis: 'pending' | 'horizontal' | 'vertical' = 'pending'

const dates = computed(() => schedule.value ? datesForWeek(schedule.value, week.value) : [])
const carouselWeeks = computed(() => schedule.value ? nearbyWeeks(week.value, schedule.value.totalWeeks) : [])
const todayKey = scheduleDateKey(new Date())
const pendingCount = computed(() => schedule.value?.courses.reduce(
  (sum, course) => sum + course.meetings.filter(meeting => meeting.weekday === null).length, 0,
) || 0)
watch(() => schedule.value?.id, id => {
  displayChoices.value = id ? readScheduleDisplayChoices(id) : {}
  selected.value = null
  selectedSegmentKey.value = ''
  displayChoiceError.value = ''
})
const weekViews = computed(() => {
  const book = schedule.value
  const calendar = props.academicCalendar
  if (!book) return []
  return carouselWeeks.value.map(targetWeek => {
    const weekDates = datesForWeek(book, targetWeek)
    const days = visibleWeekdays(book, targetWeek, calendar).map((weekday, index) => {
      const date = weekDates[weekday - 1]
      return {
        weekday, date, column: index + 2, today: scheduleDateKey(date) === todayKey,
        resolved: resolveScheduleDay(book, date, calendar),
      }
    })
    return {
      week: targetWeek, month: weekDates[0].getMonth() + 1, days,
      segments: scheduleSegments(book, targetWeek, displayChoices.value, book.showOtherWeekCourses !== false, calendar),
    }
  })
})
const selectedView = computed(() => weekViews.value.find(view => view.week === selectedWeek.value))
const selectedSegment = computed(() => selectedView.value?.segments.find(segment => segment.key === selectedSegmentKey.value))
const selectedDay = computed(() => selectedView.value?.days.find(day => day.weekday === selectedSegment.value?.weekday)?.resolved)
function openSegment(segment: ScheduleSegment, targetWeek: number) {
  if (settling) return
  selectedWeek.value = targetWeek
  selectedSegmentKey.value = segment.key
  selected.value = segment.item
  displayChoiceError.value = ''
}
function chooseDisplay(item: SchedulePlacement) {
  if (!schedule.value || !selectedSegment.value?.candidates.some(candidate => candidate.meeting.id === item.meeting.id)) return
  displayChoices.value = { ...displayChoices.value, [selectedSegment.value.key]: item.meeting.id }
  selected.value = item
  displayChoiceError.value = saveScheduleDisplayChoices(schedule.value.id, displayChoices.value)
    ? '' : '已切换显示，但未能记住选择；重启后可能恢复默认。'
}
const title = computed(() => {
  if (!schedule.value) return '我的课表'
  const current = weekForDate(schedule.value)
  if (week.value < 1) return '开学前'
  if (week.value > schedule.value.totalWeeks) return `第 ${schedule.value.totalWeeks} 周后`
  return `第 ${week.value} 周${current > schedule.value.totalWeeks ? '（学期结束）' : ''}`
})
const dateRange = computed(() => {
  if (!dates.value.length) return ''
  const first = dates.value[0]
  const last = dates.value[6]
  return `${first.getMonth() + 1}月${first.getDate()}日—${last.getMonth() + 1}月${last.getDate()}日`
})

function periodText(period: number) {
  const item = schedule.value?.periods.find(candidate => candidate.period === period)
  return item ? `${item.start}\n${item.end}` : ''
}
function meetingTime(meeting: ScheduleMeeting) {
  const start = schedule.value?.periods.find(item => item.period === meeting.startPeriod)?.start
  const end = schedule.value?.periods.find(item => item.period === meeting.endPeriod)?.end
  return start && end ? `${start}–${end}` : ''
}
function weekdayName(day: number) { return '一二三四五六日'[day - 1] }
function makeupContext(day: Extract<ResolvedScheduleDay, { kind: 'adjustment' }>) {
  const { sourceDate, sourceWeek, actsAsWeekday } = day.makeupTarget
  return `${day.label} · 补第 ${sourceWeek} 周周${weekdayName(actsAsWeekday)}的课（原日期 ${sourceDate}）`
}
function newId() { return `${Date.now()}-${Math.random().toString(36).slice(2, 10)}` }
function emptyBook(): ScheduleBook {
  const now = new Date()
  const { academicYear, semester } = resolveDefaultTerm(props.academicCalendar, now)
  const { startDate, totalWeeks } = resolveTermSettings(academicYear, semester, props.academicCalendar)
  return {
    schemaVersion: 1, id: newId(), name: '我的课表', academicYear, semester, startDate, totalWeeks,
    weekendMode: 'show', showOtherWeekCourses: true,
    periods: QLU_PERIODS.map(period => ({ ...period })), noClassDates: [], courses: [], updatedAt: now.toISOString(),
  }
}

function openEditor(course: ScheduleCourse | null = null) {
  if (!schedule.value) schedule.value = emptyBook()
  editorReturnWorkspace.value = workspace.value === 'editor' ? 'calendar' : workspace.value
  editingCourse.value = course
  workspace.value = 'editor'
}
function closeEditor() { workspace.value = editorReturnWorkspace.value }
let saveQueue = Promise.resolve(true)
function saveBook(next: ScheduleBook) {
  const snapshot = JSON.parse(JSON.stringify(next)) as ScheduleBook
  saveQueue = saveQueue.then(async () => {
  try {
    error.value = ''
    validateSchedule(snapshot)
    await scheduleStorage.save(snapshot, true)
    await loadSchedules(snapshot.id)
    return true
  } catch (reason) {
    error.value = reason instanceof Error ? reason.message : String(reason)
    return false
  }
  })
  return saveQueue
}
async function createBlank() {
  if (busy.value) return
  busy.value = true
  try { await saveBook(emptyBook()) }
  finally { busy.value = false }
}
async function saveCourse(course: ScheduleCourse) {
  if (!schedule.value) return
  const courses = schedule.value.courses.some(item => item.id === course.id)
    ? schedule.value.courses.map(item => item.id === course.id ? course : item)
    : [...schedule.value.courses, course]
  if (await saveBook({ ...schedule.value, courses, updatedAt: new Date().toISOString() })) closeEditor()
}
async function deleteCourse(id: string) {
  if (!schedule.value || !window.confirm('确定删除这门课程及其所有时段吗？')) return
  if (await saveBook({ ...schedule.value, courses: schedule.value.courses.filter(course => course.id !== id), updatedAt: new Date().toISOString() })) closeEditor()
}
async function deleteBook() {
  if (!schedule.value || !window.confirm('确定删除整份课表吗？此操作不可撤销。')) return
  await scheduleStorage.delete(schedule.value.id)
  closeWorkspace()
  await loadSchedules()
}
function closeWorkspace() {
  workspace.value = 'calendar'
  requestAnimationFrame(() => window.scrollTo({ top: 0 }))
}
async function saveSettings(next: ScheduleBook) {
  await saveBook(next)
}

async function loadSchedules(preferredId = '') {
  try {
  stored.value = await scheduleStorage.list()
  const item = stored.value.find(candidate => candidate.id === preferredId)
    || stored.value.find(candidate => candidate.isActive) || stored.value[0]
  schedule.value = item ? parseScheduleBackup(item.payload) : null
  if (schedule.value) week.value = Math.min(schedule.value.totalWeeks, Math.max(1, weekForDate(schedule.value)))
  await nextTick()
  resetTrack()
  } catch (reason) {
    schedule.value = null
    error.value = `无法读取课表：${reason instanceof Error ? reason.message : String(reason)}。请切换课表或删除损坏的数据后重新导入。`
  }
}

async function deleteBroken(item: StoredSchedule) {
  if (!window.confirm(`确定删除无法读取的课表「${item.name}」？`)) return
  try { await scheduleStorage.delete(item.id); error.value = ''; await loadSchedules() }
  catch (reason) { error.value = String(reason) }
}

async function chooseImport() {
  menuOpen.value = false
  importMenuOpen.value = false
  busy.value = true
  error.value = ''
  try {
    const source = await scheduleStorage.pickImport()
    if (source) previewImport(source)
    importMode.value = 'create'
    overwriteId.value = stored.value.find(item => item.isActive)?.id || stored.value[0]?.id || ''
  } catch (reason) { error.value = reason instanceof Error ? reason.message : String(reason) }
  finally { busy.value = false }
}

function importFromSchool() {
  menuOpen.value = false
  importMenuOpen.value = false
  userTouchedImportTerm.value = false
  schoolImportYear.value = String(defaultTerm.value.startYear)
  schoolImportSemester.value = defaultTerm.value.semesterCode
  schoolImportChannel.value = schoolFetchChannel.value
  schoolImportSheetOpen.value = true
}

async function confirmSchoolImport() {
  schoolImportSheetOpen.value = false
  busy.value = true
  schoolImporting.value = true
  error.value = ''
  importState.value = {
    channel: schoolImportChannel.value === 'webview' ? 'webview' : 'api',
    stage: 'environment',
    message: schoolImportChannel.value === 'webview' ? '正在打开教务浏览器…' : '正在准备快速接口导入…',
    step: 0,
    totalSteps: schoolImportChannel.value === 'webview' ? 0 : 3,
  }
  try {
    const source = await scheduleStorage.importFromSchool({
      academicYear: schoolImportYear.value,
      semester: schoolImportSemester.value,
      keepLoginState: keepLoginState.value,
      channel: schoolImportChannel.value,
    })
    if (source) previewImport(source)
  } catch (reason) { error.value = reason instanceof Error ? reason.message : String(reason) }
  finally {
    busy.value = false
    schoolImporting.value = false
    importState.value = { channel: '', stage: '', message: '', step: 0, totalSteps: 0 }
  }
}

async function cancelSchoolImport() {
  await scheduleStorage.cancelSchoolImport()
}

function importShowcase() {
  menuOpen.value = false
  importMenuOpen.value = false
  previewImport({
    kind: 'backup', fileName: '虚拟展示课表.json', payload: JSON.stringify(createShowcaseSchedule()),
  })
}

let previewTrace: string | undefined
function previewImport(source: ScheduleImportSource) {
  const traceId = source.diagnosticTraceId ?? tryDiagnosticTrace()
  const started = performance.now()
  try {
    buildImportPreview(source)
    previewTrace = traceId
    logDiagnostic('schedule', 'parse', 'succeeded', { traceId, durationMs: diagnosticDuration(started) })
    logDiagnostic('schedule', 'preview', 'started', { traceId })
  } catch (error) {
    logDiagnostic('schedule', 'parse', 'failed', {
      traceId, durationMs: diagnosticDuration(started), errorCode: 'parse_failed', environment: { runtime: 'vue' },
    })
    throw error
  }
}

function buildImportPreview(source: ScheduleImportSource) {
  const now = new Date()
  let parse: (() => ScheduleImportPreview) | undefined
  if (source.kind === 'qlu-api') {
    const api = source.api
    if (!api) throw new Error('教务接口课表数据为空')
    parse = () => parseQluScheduleApi(api, now, props.academicCalendar)
  } else if (source.kind === 'qlu-dom') {
    const dom = source.dom
    if (!dom) throw new Error('网页课表数据为空')
    parse = () => parseQluScheduleDom(dom, now, props.academicCalendar)
  } else if (source.kind === 'workbook' && source.rows) {
    const rows = source.rows
    parse = () => parseScheduleRows({ fileName: source.fileName, rows }, now, props.academicCalendar)
  } else if (source.kind === 'backup' && source.payload) {
    const imported = parseScheduleBackup(source.payload)
    const meetings = imported.courses.flatMap(course => course.meetings)
    importPreview.value = {
      schedule: imported,
      scheduledMeetings: meetings.filter(item => item.weekday !== null).length,
      pendingMeetings: meetings.filter(item => item.weekday === null).length,
      warnings: [],
    }
  }
  if (parse) importPreview.value = parse()
  rebuildImportPreview = parse
  userTouchedImportPreview.value = false
  importMode.value = 'create'
  overwriteId.value = stored.value.find(item => item.isActive)?.id || stored.value[0]?.id || ''
}

function closeImportPreview(saved = false) {
  if (previewTrace) logDiagnostic('schedule', 'preview', saved ? 'succeeded' : 'cancelled', { traceId: previewTrace })
  previewTrace = undefined
  importPreview.value = null
  rebuildImportPreview = undefined
}

async function confirmImport() {
  if (!importPreview.value) return
  busy.value = true
  error.value = ''
  try {
    const original = importPreview.value.schedule
    const target = importMode.value === 'overwrite' ? stored.value.find(item => item.id === overwriteId.value) : null
    const saved: ScheduleBook = {
      ...original,
      id: target?.id || newId(),
      name: target?.name || original.name,
      updatedAt: new Date().toISOString(),
    }
    const traceId = previewTrace ?? tryDiagnosticTrace()
    const started = performance.now()
    let errorCode: 'invalid_data' | 'write_failed' = 'invalid_data'
    try {
      validateSchedule(saved)
      errorCode = 'write_failed'
      await scheduleStorage.save(saved, true)
      logDiagnostic('schedule', 'save', 'succeeded', { traceId, durationMs: diagnosticDuration(started) })
    } catch (error) {
      logDiagnostic('schedule', 'save', 'failed', { traceId, errorCode, durationMs: diagnosticDuration(started) })
      throw error
    }
    closeImportPreview(true)
    await loadSchedules(saved.id)
    if (target) {
      displayChoices.value = {}
      if (!saveScheduleDisplayChoices(saved.id, {})) error.value = '课表已覆盖，但未能清除旧的显示偏好。'
    }
  } catch (reason) { error.value = reason instanceof Error ? reason.message : String(reason) }
  finally { busy.value = false }
}

async function switchSchedule(item: StoredSchedule) {
  await scheduleStorage.activate(item.id)
  switching.value = false
  await loadSchedules(item.id)
}

async function shareSchedule() {
  if (!schedule.value) return
  menuOpen.value = false
  try { await scheduleStorage.share(schedule.value) }
  catch (reason) { error.value = reason instanceof Error ? reason.message : String(reason) }
}

function changeWeek(delta: number) {
  if (!schedule.value) return
  week.value = Math.max(1, Math.min(schedule.value.totalWeeks, week.value + delta))
}
function currentWeek() {
  if (!schedule.value) return
  const target = Math.max(1, Math.min(schedule.value.totalWeeks, weekForDate(schedule.value)))
  week.value = target
  void nextTick(resetTrack)
}
function currentTrackIndex() { return week.value === 1 ? 0 : 1 }
function resetTrack(instant = true) {
  const track = scheduleTrack.value
  if (!track) return
  if (instant) track.classList.add('dragging')
  track.style.transform = `translate3d(${-currentTrackIndex() * track.parentElement!.clientWidth}px,0,0)`
  if (instant) {
    void track.offsetWidth
    track.classList.remove('dragging')
  }
}
function touchStart(event: PointerEvent) {
  if (settling || (event.pointerType === 'mouse' && event.button !== 0)) return
  const track = scheduleTrack.value
  if (!track) return
  touchX = event.clientX
  touchY = event.clientY
  touchAxis = 'pending'
  dragging = true
  dragOffset = 0
  dragTarget = track
  track.classList.add('dragging')
}
function touchMove(event: PointerEvent) {
  if (!dragging || !schedule.value || !dragTarget) return
  const dx = event.clientX - touchX
  const dy = event.clientY - touchY
  if (touchAxis === 'pending' && Math.max(Math.abs(dx), Math.abs(dy)) > 7) {
    touchAxis = Math.abs(dx) > Math.abs(dy) ? 'horizontal' : 'vertical'
    if (touchAxis === 'horizontal') (event.currentTarget as HTMLElement).setPointerCapture?.(event.pointerId)
  }
  if (touchAxis !== 'horizontal') return
  event.preventDefault()
  const atEdge = (week.value === 1 && dx > 0) || (week.value === schedule.value.totalWeeks && dx < 0)
  dragOffset = atEdge ? dx * 0.22 : dx
  const width = (event.currentTarget as HTMLElement).clientWidth
  dragTarget.style.transform = `translate3d(${-currentTrackIndex() * width + dragOffset}px,0,0)`
}
function touchEnd(event: PointerEvent) {
  if (!dragging) return
  const width = (event.currentTarget as HTMLElement).clientWidth
  const delta = weekDeltaForSwipe(dragOffset, width, week.value, schedule.value?.totalWeeks || 1)
  const change = touchAxis === 'horizontal' && delta
  dragging = false
  dragTarget?.classList.remove('dragging')
  if (change) {
    settling = true
    if (dragTarget) dragTarget.style.transform = `translate3d(${-(currentTrackIndex() + delta) * width}px,0,0)`
    window.setTimeout(async () => { changeWeek(delta); await nextTick(); resetTrack(); settling = false }, 220)
  } else resetTrack(false)
  dragOffset = 0
  dragTarget = null
  touchAxis = 'pending'
}
function touchCancel() {
  dragging = false
  dragTarget?.classList.remove('dragging')
  resetTrack(false)
  dragOffset = 0
  dragTarget = null
  touchAxis = 'pending'
}

function handleBack() {
  if (schoolImportSheetOpen.value) { schoolImportSheetOpen.value = false; return true }
  if (importPreview.value) { closeImportPreview(); return true }
  if (selected.value) { selected.value = null; return true }
  if (switching.value) { switching.value = false; return true }
  if (importMenuOpen.value) { importMenuOpen.value = false; return true }
  if (menuOpen.value) { menuOpen.value = false; return true }
  if (workspace.value === 'editor') {
    if (editorRef.value?.handleBack()) return true
    closeEditor()
    return true
  }
  if (workspace.value !== 'calendar') { closeWorkspace(); return true }
  return false
}

defineExpose({ handleBack })
onMounted(async () => {
  const handle = await scheduleStorage.onImportEvent(event => {
    importState.value = {
      channel: event.channel,
      stage: event.stage,
      message: event.message,
      step: event.step || 0,
      totalSteps: event.totalSteps || 0,
    }
  })
  if (disposed) {
    void handle.remove()
    return
  }
  importEventListener = handle
  void loadSchedules()
})
onBeforeUnmount(() => {
  disposed = true
  void importEventListener?.remove()
})
</script>

<template>
  <section class="schedule-page">
    <header class="schedule-header">
      <div><div class="schedule-title-row"><h1>{{ title }}</h1><button v-if="schedule && week !== Math.max(1, Math.min(schedule.totalWeeks, weekForDate(schedule)))" class="current-week-button" @click="currentWeek">回到本周</button></div><p><span class="schedule-kicker">{{ schedule?.name || 'LUMATILE SCHEDULE' }}</span><i v-if="dateRange">·</i><span>{{ dateRange || '把教务课表装进口袋' }}</span></p></div>
      <div class="schedule-actions"><button aria-label="添加课程" @click="openEditor()"><Plus /></button><button aria-label="导入课表" :aria-expanded="importMenuOpen" @click="menuOpen = false; importMenuOpen = !importMenuOpen"><Download /></button><button aria-label="更多" @click="importMenuOpen = false; menuOpen = !menuOpen"><MoreHorizontal /></button></div>
    </header>

    <Transition name="fade"><button v-if="importMenuOpen" class="import-menu-scrim" aria-label="关闭导入菜单" @click="importMenuOpen = false" /></Transition>
    <Transition name="import-pop"><section v-if="importMenuOpen" class="import-menu">
      <button :disabled="!nativeAndroid || busy" @click="importFromSchool"><School /><span><strong>从教务导入</strong><small>登录教务并读取当前课表</small></span></button>
      <button :disabled="!nativeAndroid || busy" @click="chooseImport"><FileSpreadsheet /><span><strong>从文件导入</strong><small>Excel 或课表备份</small></span></button>
      <button :disabled="busy" @click="importShowcase"><Sparkles /><span><strong>导入展示课表</strong><small>内置全虚拟场景样本</small></span></button>
    </section></Transition>

    <div v-if="schoolImporting" class="school-progress-banner" role="status">
      <div class="school-progress-head">
        <strong>{{ importState.message || '正在导入课表…' }}</strong>
        <em v-if="importChannelLabel" class="school-channel-badge" :data-channel="importState.channel">{{ importChannelLabel }}</em>
      </div>
      <div class="school-progress-meta">
        <span v-if="importStepLabel">{{ importStepLabel }}</span>
        <button type="button" class="school-progress-cancel" @click="cancelSchoolImport">取消导入</button>
      </div>
      <progress v-if="importStepPercent !== null" class="school-progress-track" :value="importStepPercent" max="100" />
    </div>

    <div v-if="error" class="schedule-alert"><AlertCircle />{{ error }}<button @click="error = ''"><X /></button></div>

    <template v-if="schedule">
      <div
        class="schedule-viewport"
        @pointerdown="touchStart" @pointermove="touchMove" @pointerup="touchEnd" @pointercancel="touchCancel"
      ><div ref="scheduleTrack" class="schedule-track"><div v-for="view in weekViews" :key="view.week" class="schedule-slide"><div
        class="schedule-grid" :style="{ '--day-count': view.days.length }"
      >
        <div class="grid-corner">{{ view.month }}月</div>
        <div
          v-for="day in view.days" :key="`head-${day.weekday}`" class="day-head"
          :class="{ today: day.today, 'has-day-badge': day.resolved.label }" :style="{ gridColumn: day.column }"
        >
          <span>周{{ weekdayName(day.weekday) }}</span><strong>{{ day.date.getDate() }}</strong>
          <span v-if="day.resolved.kind === 'no-class'" class="day-badge day-off" :title="day.resolved.label" :aria-label="`停课：${day.resolved.label}`">休</span>
          <span v-else-if="day.resolved.kind === 'adjustment'" class="day-badge day-makeup" :title="makeupContext(day.resolved)" :aria-label="makeupContext(day.resolved)">补周{{ weekdayName(day.resolved.makeupTarget.actsAsWeekday) }}</span>
          <span v-else-if="day.resolved.holidayBanner" class="day-badge day-festival" :title="day.resolved.holidayBanner">{{ day.resolved.holidayBanner }}</span>
        </div>
        <template v-for="period in 11" :key="`period-${period}`">
          <div class="period-label" :style="{ gridRow: period + 1 }"><strong>{{ period }}</strong><span>{{ periodText(period) }}</span></div>
          <div
            v-for="day in view.days" :key="`${day.weekday}-${period}`" class="grid-cell"
            :class="{ today: day.today, 'grid-cell-makeup': day.resolved.kind === 'adjustment' }"
            :style="{ gridColumn: day.column, gridRow: period + 1 }"
          />
        </template>
        <template v-for="day in view.days" :key="`off-${day.weekday}`">
          <div v-if="day.resolved.kind === 'no-class'" class="no-class-column" :style="{ gridColumn: day.column }">
            <span>停课</span><small>{{ day.resolved.label }}</small>
          </div>
        </template>
        <button
          v-for="segment in view.segments" :key="segment.key" class="meeting-card"
          :class="{ 'meeting-card-short': segment.startPeriod === segment.endPeriod, 'meeting-card-two-periods': segment.endPeriod - segment.startPeriod === 1, 'meeting-card-conflict': segment.candidates.length > 1, 'meeting-card-other-week': segment.otherWeek }"
          :style="{
            '--course-color': normalizeScheduleColor(segment.item.course.color),
            gridColumn: view.days.find(day => day.weekday === segment.weekday)?.column,
            gridRow: `${segment.startPeriod + 1} / ${segment.endPeriod + 2}`,
          }"
          :aria-label="`${segment.otherWeek ? '非本周课程，' : ''}${segment.item.course.name}，完整第${segment.item.meeting.startPeriod}–${segment.item.meeting.endPeriod}节${segment.candidates.length > 1 ? `，第${segment.startPeriod}–${segment.endPeriod}节有${segment.candidates.length}项重叠安排，点击切换显示` : ''}`"
          @click="openSegment(segment, view.week)"
        >
          <strong><em v-if="segment.continued" class="course-continuation">续</em>{{ segment.item.course.name }}</strong>
          <small v-if="segment.startPeriod !== segment.item.meeting.startPeriod || segment.endPeriod !== segment.item.meeting.endPeriod">完整{{ segment.item.meeting.startPeriod }}–{{ segment.item.meeting.endPeriod }}节</small>
          <span v-if="segment.item.meeting.location" class="course-location">@{{ segment.item.meeting.location }}</span>
          <span v-if="segment.otherWeek" class="course-other-week-label">非本周</span>
          <span v-if="segment.candidates.length > 1" class="course-conflict-badge" aria-hidden="true"><b>{{ segment.candidates.length }}</b></span>
        </button>
      </div></div></div></div>
    </template>

    <div v-else class="schedule-empty">
      <div v-if="stored.length">
        <p>已保存的课表</p>
        <div v-for="item in stored" :key="item.id">
          <button class="secondary" @click="switchSchedule(item)">{{ item.name }}</button>
          <button class="secondary" @click="deleteBroken(item)">删除此课表</button>
        </div>
      </div>
      <span><CalendarDays /></span><h1>还没有课表</h1><p>从教务导入 XLS 或 XLSX，也可以从同学分享的备份开始。</p>
      <button class="primary" :disabled="!nativeAndroid || busy" @click="importFromSchool"><School />{{ busy ? '正在读取…' : '从教务导入' }}</button>
      <button class="secondary" :disabled="!nativeAndroid || busy" @click="chooseImport"><FolderOpen />从文件导入</button>
      <button class="secondary" :disabled="busy" @click="importShowcase"><Sparkles />导入展示课表</button>
      <button class="secondary" :disabled="busy" @click="createBlank"><Plus />新建空白课表</button>
    </div>

    <Transition name="fade"><button v-if="menuOpen" class="sheet-scrim" aria-label="关闭菜单" @click="menuOpen = false" /></Transition>
    <Transition name="sheet"><section v-if="menuOpen" class="schedule-menu">
      <div class="sheet-handle" />
      <button @click="chooseImport"><FileSpreadsheet />从文件导入</button>
      <button v-if="stored.length > 1" @click="menuOpen = false; switching = true"><RefreshCw />切换课表</button>
      <button @click="menuOpen = false; workspace = 'courses'"><Users />管理课程 <em v-if="pendingCount">{{ pendingCount }} 待安排</em></button>
      <button @click="menuOpen = false; workspace = 'settings'"><SlidersHorizontal />课表设置</button>
      <button @click="shareSchedule"><Share2 />导出并分享</button>
    </section></Transition>

    <Transition name="fade"><button v-if="selected" class="sheet-scrim" aria-label="关闭详情" @click="selected = null" /></Transition>
    <Transition name="sheet"><section v-if="selected" class="course-detail" role="dialog" aria-modal="true" :aria-label="selected.course.name">
      <div class="sheet-handle" /><header><i :style="{ background: normalizeScheduleColor(selected.course.color) }" /><h2>{{ selected.course.name }}</h2><button aria-label="关闭课程详情" @click="selected = null"><X /></button></header>
      <p v-if="selectedSegment" class="course-segment-context">第 {{ selectedWeek }} 周 · 周{{ weekdayName(selectedSegment.weekday) }} · 当前片段 {{ selectedSegment.startPeriod }}–{{ selectedSegment.endPeriod }}节<span v-if="selectedSegment.otherWeek"> · 非本周预览</span></p>
      <p v-if="selectedDay?.kind === 'adjustment'" class="course-segment-context">{{ makeupContext(selectedDay) }}</p>
      <p v-else-if="selectedDay?.kind === 'normal' && selectedDay.holidayBanner" class="course-segment-context">{{ selectedDay.holidayBanner }} · 照常上课</p>
      <p><CalendarDays />{{ formatScheduleWeeks(selected.meeting.weeks) }}</p>
      <p><Clock3 />周{{ weekdayName(selected.meeting.weekday!) }} 第 {{ selected.meeting.startPeriod }}–{{ selected.meeting.endPeriod }} 节 <small>{{ meetingTime(selected.meeting) }}</small></p>
      <p><MapPin />{{ selected.meeting.location || '地点待定' }}</p>
      <p v-if="selected.course.note"><BookOpen />{{ selected.course.note }}</p>
      <p><Users />{{ selected.meeting.teachers.join('、') || selected.course.teachers.join('、') || '教师待定' }}</p>
      <fieldset v-if="selectedSegment && selectedSegment.candidates.length > 1" class="course-conflict-picker">
        <legend>重叠时段 · 第{{ selectedSegment.startPeriod }}–{{ selectedSegment.endPeriod }}节</legend>
        <p>选择在课表中显示的课程，仅本周生效，不改变课程安排。</p>
        <label v-for="item in selectedSegment.candidates" :key="item.meeting.id" class="course-conflict-option" :class="{ active: selectedSegment.item.meeting.id === item.meeting.id }">
          <i :style="{ background: normalizeScheduleColor(item.course.color) }" />
          <span><strong>{{ item.course.name }}</strong><small>完整 {{ item.meeting.startPeriod }}–{{ item.meeting.endPeriod }}节 · {{ item.meeting.location || '地点待定' }}</small><small>{{ item.meeting.teachers.join('、') || item.course.teachers.join('、') || '教师待定' }}</small></span>
          <input type="radio" name="schedule-display" :value="item.meeting.id" :checked="selectedSegment.item.meeting.id === item.meeting.id" :aria-label="`在课表中显示${item.course.name}，第${item.meeting.startPeriod}–${item.meeting.endPeriod}节`" @change="chooseDisplay(item)" />
        </label>
        <p v-if="displayChoiceError" role="status">{{ displayChoiceError }}</p>
      </fieldset>
      <button class="primary" @click="openEditor(selected.course); selected = null"><BookOpen />查看与编辑课程</button>
    </section></Transition>

    <Transition name="fade"><button v-if="switching" class="sheet-scrim" aria-label="关闭切换" @click="switching = false" /></Transition>
    <Transition name="sheet"><section v-if="switching" class="switch-sheet">
      <div class="sheet-handle" /><h2>切换课表</h2>
      <button v-for="item in stored" :key="item.id" @click="switchSchedule(item)"><span><strong>{{ item.name }}</strong><small>{{ new Date(item.updatedAt).toLocaleDateString() }} 更新</small></span><Check v-if="item.isActive" /></button>
    </section></Transition>

    <BottomSheet title="从教务导入课表" :open="schoolImportSheetOpen" @close="schoolImportSheetOpen = false">
      <div class="school-import-form">
        <label>
          <span>学年</span>
          <select v-model="schoolImportYear" @change="userTouchedImportTerm = true">
            <option v-for="year in schoolYearOptions" :key="year" :value="String(year)">{{ year }}-{{ year + 1 }} 学年</option>
          </select>
        </label>
        <div class="field-label">学期</div>
        <div class="segments">
          <button v-for="code in (['3', '12'] as SemesterCode[])" :key="code" type="button" :class="{ active: schoolImportSemester === code }" @click="selectImportSemester(code)">{{ semesterName(code) }}</button>
        </div>
        <div class="field-label">采集通道</div>
        <div class="segments">
          <button type="button" :class="{ active: schoolImportChannel === 'auto' }" @click="schoolImportChannel = 'auto'">快速接口（默认）</button>
          <button type="button" :class="{ active: schoolImportChannel === 'webview' }" @click="schoolImportChannel = 'webview'">教务浏览器</button>
        </div>
        <p class="field-hint">{{ schoolImportChannel === 'auto' ? '优先复用本地加密登录态直连后台接口，缺登录态时自动打开登录页，异常自动回退浏览器。' : '在独立受限浏览器中手动查询并导入当前课表。' }}</p>
      </div>
      <template #footer>
        <button class="primary" :disabled="!nativeAndroid || busy" @click="confirmSchoolImport">开始导入</button>
      </template>
    </BottomSheet>

    <Transition name="fade"><div v-if="importPreview" class="dialog-scrim"><section class="import-dialog">
      <header><span><Download /></span><div><small>已识别课表</small><h2>{{ importPreview.schedule.name }}</h2></div><button @click="closeImportPreview()"><X /></button></header>
      <div class="import-stats"><span><strong>{{ importPreview.schedule.courses.length }}</strong>门课程</span><span><strong>{{ importPreview.scheduledMeetings }}</strong>个时段</span><span><strong>{{ importPreview.pendingMeetings }}</strong>待安排</span></div>
      <p v-for="warning in importPreview.warnings" :key="warning" role="alert">{{ warning }}</p>
      <p v-if="error" role="alert">{{ error }}</p>
      <label>开学日期<input v-model="importPreview.schedule.startDate" type="date" @input="userTouchedImportPreview = true" /></label>
      <label>学期周数<input v-model.number="importPreview.schedule.totalWeeks" type="number" min="1" max="30" @input="userTouchedImportPreview = true" /></label>
      <div v-if="stored.length" class="mode-tabs"><button :class="{ active: importMode === 'create' }" @click="importMode = 'create'">创建新课表</button><button :class="{ active: importMode === 'overwrite' }" @click="importMode = 'overwrite'">覆盖已有课表</button></div>
      <label v-if="importMode === 'overwrite'">覆盖目标<select v-model="overwriteId"><option v-for="item in stored" :key="item.id" :value="item.id">{{ item.name }}</option></select></label>
      <p v-if="importMode === 'overwrite'" class="overwrite-note"><AlertCircle />目标课表中的手工修改会被完整替换。</p>
      <button class="primary" :disabled="busy" @click="confirmImport">{{ busy ? '正在保存…' : importMode === 'create' ? '创建并使用' : '覆盖并使用' }}</button>
    </section></div></Transition>

    <ScheduleManager
      v-if="schedule && (workspace === 'courses' || workspace === 'settings')"
      :book="schedule" :initial-tab="workspace" :save-error="error" :academic-calendar="academicCalendar"
      @close="closeWorkspace" @add="openEditor()" @edit="openEditor"
      @saved="saveSettings" @delete-book="deleteBook"
    />
    <ScheduleEditor
      ref="editorRef"
      v-if="schedule && workspace === 'editor'" :key="editingCourse?.id || 'new'"
      :book="schedule" :course="editingCourse" :save-error="error"
      @close="closeEditor" @saved="saveCourse" @deleted="deleteCourse"
    />
  </section>
</template>

<style scoped>
.schedule-page{min-height:100vh;padding:calc(8px + var(--safe-area-inset-top)) 4px calc(84px + var(--safe-area-inset-bottom));overflow:hidden;background:var(--bg);color:var(--text)}
.schedule-header{display:flex;align-items:flex-start;justify-content:space-between;padding:4px 13px 10px}
.schedule-header>div:first-child{min-width:0}
.schedule-title-row{display:flex;align-items:center;gap:9px}
.schedule-header h1{margin:0 0 2px;font-size:25px;letter-spacing:-.04em}
.schedule-header p{display:flex;align-items:center;gap:5px;min-width:0;margin:0;color:var(--muted);font-size:11px;white-space:nowrap}
.schedule-header p i{font-style:normal}
.schedule-header p>span:last-child{overflow:hidden;text-overflow:ellipsis}
.schedule-kicker{display:block;max-width:125px;overflow:hidden;color:var(--muted);font-size:inherit;font-weight:700;text-overflow:ellipsis;white-space:nowrap}
.current-week-button{margin-left:10px;padding:5px 9px;border:1px solid var(--primary-line);border-radius:99px;color:var(--primary);background:var(--primary-soft);font-size:10px;font-weight:800;white-space:nowrap}
.schedule-actions{display:flex;gap:4px}
.schedule-actions button,.course-detail header button{display:grid;place-items:center;width:42px;height:42px;border:0;border-radius:13px;background:transparent;color:var(--text)}
.schedule-actions svg{width:24px}
.schedule-alert{display:flex;align-items:center;gap:8px;margin:0 7px 8px;padding:10px 12px;border:1px solid var(--red-line);border-radius:12px;color:var(--red);background:var(--red-soft);font-size:12px}
.schedule-alert>svg{width:17px;flex:none}
.schedule-alert button{display:grid;place-items:center;margin-left:auto;border:0;color:inherit;background:none}
.schedule-alert button svg{width:15px}
.pending-chip,.today-chip{display:flex;align-items:center;gap:6px;margin:0 7px 8px;padding:7px 10px;border:0;border-radius:999px;color:var(--primary);background:var(--primary-soft);font-size:11px;font-weight:700}
.pending-chip svg{width:14px}
.pending-chip svg:last-child{margin-left:auto}
.today-chip{position:absolute;z-index:4;right:10px;margin-top:1px;color:#fff;background:var(--primary-btn)}
.schedule-viewport{position:relative;overflow:hidden;border-radius:12px}
.schedule-track{display:flex;will-change:transform;transition:transform .22s cubic-bezier(.22,.75,.28,1)}
.schedule-track.dragging{transition:none}
.schedule-slide{position:relative;min-width:0;flex:0 0 100%}
.schedule-grid{--row-height:66px;position:relative;display:grid;grid-template-columns:34px repeat(var(--day-count),minmax(0,1fr));grid-template-rows:48px repeat(11,var(--row-height));min-width:0;border:1px solid var(--line);border-radius:12px;overflow:hidden;background:var(--surface);box-shadow:var(--shadow-sm);touch-action:pan-y;transform:translate3d(var(--drag-x),0,0);transition:transform .18s cubic-bezier(.22,.75,.28,1)}
.schedule-grid.dragging{transition:none;will-change:transform}
.grid-corner,.day-head,.period-label,.grid-cell{border-right:1px solid var(--line);border-bottom:1px solid var(--line)}
.grid-corner{display:grid;place-items:center;color:var(--faint);font-size:11px;font-weight:700}
.day-head{grid-row:1;display:flex;align-items:center;justify-content:center;flex-direction:column;gap:2px;color:var(--muted)}
.day-head span{font-size:10px}
.day-head strong{font-size:15px}
.day-head.today{color:var(--primary);background:var(--primary-soft)}
.day-head.today strong{display:grid;min-width:26px;height:26px;place-items:center;padding:0 5px;border-radius:999px;background:var(--today-chip-bg)}
.day-head.has-day-badge{line-height:1.15}
.day-head.today.has-day-badge strong{min-width:20px;height:20px}
.day-head .day-badge{display:block;max-width:calc(100% - 4px);padding:1px 3px;overflow:hidden;border-radius:4px;font-size:9px;font-weight:800;line-height:1.1;text-overflow:ellipsis;white-space:nowrap}
.day-off{color:var(--no-class-fg);background:var(--red-soft)}
.day-makeup{color:var(--primary);background:var(--primary-soft)}
.day-festival{color:var(--muted);background:var(--surface-3)}
.period-label{grid-column:1;display:flex;align-items:center;justify-content:center;flex-direction:column;white-space:pre-line;color:var(--text)}
.period-label strong{font-size:16px}
.period-label span{margin-top:2px;color:var(--faint);font-size:8px;line-height:1.25;text-align:center}
.grid-cell.today{background:var(--today-soft)}
.grid-cell.grid-cell-makeup{background:var(--primary-soft)}
.meeting-card{position:relative;z-index:2;min-width:0;min-height:0;display:flex;flex-direction:column;justify-content:flex-start;gap:3px;margin:1px;padding:6px 4px;border:1px solid rgba(255,255,255,.72);border-radius:6px;overflow:hidden;color:#fff;background:var(--course-color);text-align:left;box-shadow:0 3px 8px rgba(23,38,70,.14);text-shadow:0 1px 1px rgba(23,32,51,.22)}
.meeting-card strong,.meeting-card span,.meeting-card small{display:block;overflow:hidden;text-overflow:ellipsis}
.meeting-card>strong{flex-shrink:0;display:-webkit-box;overflow-wrap:anywhere;-webkit-line-clamp:3;-webkit-box-orient:vertical;font-size:12px;line-height:1.32}
.meeting-card>span,.meeting-card>small{margin-top:0;font-size:10px;line-height:1.25}
.meeting-card>.course-location{flex-shrink:0;display:-webkit-box;overflow-wrap:anywhere;-webkit-line-clamp:8;-webkit-box-orient:vertical}
.meeting-card.meeting-card-conflict{padding-bottom:21px}
.meeting-card.meeting-card-short>strong{-webkit-line-clamp:2}
.meeting-card.meeting-card-short>.course-location{-webkit-line-clamp:1}
.meeting-card.meeting-card-short>small{display:none}
.meeting-card.meeting-card-two-periods>strong{-webkit-line-clamp:2}
.meeting-card.meeting-card-two-periods>.course-location{-webkit-line-clamp:6}
.meeting-card.meeting-card-two-periods.meeting-card-conflict>.course-location{-webkit-line-clamp:5}
.meeting-card:focus-visible{outline:2px solid var(--primary);outline-offset:-2px}
.course-continuation{margin-right:3px;font-size:9px;font-style:normal;font-weight:500;opacity:.85}
.meeting-card>.course-conflict-badge{position:absolute;right:5px;bottom:5px;display:block;width:24px;height:24px;margin:0;background:rgba(255,255,255,.55);color:#172033;clip-path:path('M24 4.8 Q24 0 20.6 3.4 L3.4 20.6 Q0 24 4.8 24 H21.5 Q24 24 24 21.5 Z');text-shadow:none;pointer-events:none}
.course-conflict-badge>b{position:absolute;right:2px;bottom:1px;text-align:right;font-size:9px;font-weight:600;line-height:10px}
.meeting-card-other-week{opacity:.5;filter:saturate(.68);box-shadow:none;text-shadow:none}
.meeting-card-other-week>strong{-webkit-line-clamp:2}
.meeting-card-other-week:focus-visible{opacity:.72}
.meeting-card>.course-other-week-label{flex-shrink:0;align-self:center;margin-top:auto;padding:1px 4px;border-radius:4px;background:rgba(255,255,255,.46);font-size:8px;line-height:1.35}
.no-class-column{z-index:3;grid-row:2/13;display:flex;min-width:0;align-items:center;justify-content:center;flex-direction:column;gap:4px;padding:4px;color:var(--no-class-fg);background:repeating-linear-gradient(-45deg,var(--no-class-stripe),var(--no-class-stripe) 5px,var(--no-class-base) 5px,var(--no-class-base) 10px);pointer-events:none}
.no-class-column span{font-size:11px;font-weight:800}
.no-class-column small{max-width:100%;padding:2px;border-radius:4px;background:var(--surface);font-size:9px;text-align:center;overflow-wrap:anywhere}
.schedule-empty{display:flex;min-height:calc(100vh - 220px);align-items:center;justify-content:center;flex-direction:column;padding:30px;text-align:center}
.schedule-empty>span{display:grid;place-items:center;width:72px;height:72px;border-radius:23px;color:var(--primary);background:var(--primary-soft);box-shadow:var(--shadow-sm)}
.schedule-empty>span svg{width:34px}
.schedule-empty h1{margin:18px 0 7px;font-size:23px}
.schedule-empty p{max-width:310px;margin:0 0 20px;color:var(--muted);font-size:13px;line-height:1.65}
.schedule-empty .primary,.schedule-empty .secondary{max-width:310px}
.sheet-scrim,.dialog-scrim{position:fixed;z-index:20;top:0;right:0;bottom:0;left:0;border:0;background:var(--scrim);-webkit-backdrop-filter:blur(4px);backdrop-filter:blur(4px)}
.schedule-menu,.course-detail,.switch-sheet{position:fixed;z-index:21;right:0;bottom:0;left:0;max-width:680px;margin:auto;padding:8px 16px calc(18px + var(--safe-area-inset-bottom));border-radius:24px 24px 0 0;color:var(--text);background:var(--surface);box-shadow:var(--shadow-sheet)}
.sheet-handle{width:40px;height:4px;margin:0 auto 10px;border-radius:9px;background:var(--sheet-handle)}
.schedule-menu button,.switch-sheet button{display:flex;width:100%;align-items:center;gap:13px;padding:15px 8px;border:0;border-bottom:1px solid var(--line);color:var(--text);background:none;text-align:left;font-weight:700}
.schedule-menu button:last-child,.switch-sheet button:last-child{border-bottom:0}
.schedule-menu svg{width:20px;color:var(--primary)}
.schedule-menu em{margin-left:auto;padding:4px 7px;border-radius:99px;color:var(--amber);background:var(--amber-soft);font-size:10px;font-style:normal}
.course-detail{max-height:calc(100vh - var(--safe-area-inset-top) - 24px);max-height:calc(100dvh - var(--safe-area-inset-top) - 24px);overflow-y:auto;overscroll-behavior:contain}
.course-detail header{display:grid;grid-template-columns:auto 1fr auto;align-items:center;gap:10px;padding:8px 0 12px;border-bottom:1px solid var(--line)}
.course-detail header i{width:5px;height:28px;border-radius:9px}
.course-detail h2,.switch-sheet h2{margin:0;min-width:0;overflow-wrap:anywhere;font-size:20px}
.course-detail p{display:flex;align-items:center;gap:11px;margin:0;padding:13px 4px;border-bottom:1px solid var(--line)}
.course-detail p svg{width:19px;color:var(--faint)}
.course-detail p small{margin-left:auto;color:var(--muted)}
.course-detail .course-segment-context{display:block;padding:9px 4px;color:var(--muted);font-size:11px;line-height:1.6;overflow-wrap:anywhere}
.course-detail>.primary{margin-top:16px}
.course-conflict-picker{min-width:0;margin:18px 0 0;padding:0;border:0;text-align:left}
.course-conflict-picker legend{padding:0;font-size:13px;font-weight:700}
.course-detail .course-conflict-picker>p{display:block;margin:7px 0 10px;padding:0;border:0;color:var(--muted);font-size:11px;line-height:1.6}
.course-conflict-option{display:flex;align-items:center;gap:10px;min-height:58px;margin-top:8px;padding:11px 12px;border:1px solid var(--line);border-radius:13px;background:var(--surface-2);cursor:pointer}
.course-conflict-option.active{border-color:var(--primary-line);background:var(--primary-soft)}
.course-conflict-option>i{flex:0 0 4px;height:30px;border-radius:4px}
.course-conflict-option>span{display:grid;flex:1;min-width:0;gap:4px;overflow-wrap:anywhere}
.course-conflict-option strong{font-size:13px;line-height:1.4}
.course-conflict-option small{color:var(--muted);font-size:11px;line-height:1.4}
.course-conflict-option input{flex:0 0 19px;width:19px;height:19px;margin:0;accent-color:var(--primary-btn)}
.course-conflict-option:focus-within{outline:2px solid var(--primary);outline-offset:2px}
.switch-sheet h2{padding:7px 5px 13px}
.switch-sheet button span{display:flex;flex:1;flex-direction:column;gap:4px}
.switch-sheet button small{color:var(--muted);font-weight:400}
.switch-sheet button>svg{width:20px;color:var(--primary)}
.dialog-scrim{z-index:30;display:flex;align-items:flex-end;justify-content:center}
.import-dialog{width:min(680px,100%);max-height:calc(100vh - 26px);overflow:auto;padding:18px 18px calc(20px + var(--safe-area-inset-bottom));border-radius:26px 26px 0 0;color:var(--text);background:var(--surface)}
.import-dialog header{display:grid;grid-template-columns:auto 1fr auto;align-items:center;gap:12px}
.import-dialog header>span{display:grid;place-items:center;width:47px;height:47px;border-radius:15px;color:var(--primary);background:var(--primary-soft)}
.import-dialog header h2{margin:2px 0 0;font-size:17px}
.import-dialog header small{color:var(--muted)}
.import-dialog header button{border:0;color:var(--muted);background:none}
.import-dialog header button svg{width:20px}
.import-stats{display:grid;grid-template-columns:repeat(3,1fr);gap:8px;margin:17px 0}
.import-stats span{display:flex;align-items:baseline;justify-content:center;gap:3px;padding:12px 6px;border-radius:12px;color:var(--muted);background:var(--surface-2);font-size:10px}
.import-stats strong{color:var(--text);font-size:18px}
.import-dialog label{display:grid;grid-template-columns:1fr auto;align-items:center;gap:12px;padding:12px 2px;border-bottom:1px solid var(--line);font-size:13px;font-weight:700}
.import-dialog input,.import-dialog select{max-width:190px;padding:9px 10px;border:1px solid var(--line-strong);border-radius:10px;color:var(--text);background:var(--surface-2)}
.mode-tabs{display:grid;grid-template-columns:1fr 1fr;gap:6px;margin-top:16px;padding:4px;border:1px solid var(--line);border-radius:12px;background:var(--surface-2)}
.mode-tabs button{padding:10px;border:0;border-radius:9px;color:var(--muted);background:transparent;font-weight:700}
.mode-tabs button.active{color:var(--primary);background:var(--surface);box-shadow:var(--shadow-sm)}
.overwrite-note{display:flex;align-items:center;gap:7px;color:var(--red);font-size:11px}
.overwrite-note svg{width:16px}
.import-dialog>.primary{margin-top:14px}
.import-menu-scrim{position:fixed;z-index:20;top:0;right:0;bottom:0;left:0;border:0;background:transparent}
.import-menu{position:fixed;z-index:21;top:calc(57px + var(--safe-area-inset-top));right:53px;width:220px;padding:6px;border:1px solid var(--line);border-radius:17px;background:var(--surface);box-shadow:var(--shadow);transform-origin:top right}
.import-menu button{display:flex;width:100%;align-items:center;gap:11px;padding:12px;border:0;border-radius:12px;color:var(--text);background:transparent;text-align:left}
.import-menu button:active{background:var(--surface-3)}
.import-menu svg{width:21px;color:var(--primary)}
.import-menu span{display:flex;min-width:0;flex-direction:column;gap:2px}
.import-menu strong{font-size:13px}
.import-menu small{color:var(--muted);font-size:10px}
.sheet-enter-active,.sheet-leave-active,.fade-enter-active,.fade-leave-active{transition:.2s ease}
.sheet-enter-from,.sheet-leave-to{transform:translateY(100%)}
.fade-enter-from,.fade-leave-to{opacity:0}
.week-next-enter-active,.week-next-leave-active,.week-prev-enter-active,.week-prev-leave-active{transition:transform .25s cubic-bezier(.22,.75,.28,1)}
.week-next-leave-active,.week-prev-leave-active{position:absolute;top:0;right:0;left:0}
.week-next-enter-from,.week-prev-leave-to{transform:translateX(100%)}
.week-next-leave-to,.week-prev-enter-from{transform:translateX(-100%)}
.import-pop-enter-active,.import-pop-leave-active{transition:.16s ease}
.import-pop-enter-from,.import-pop-leave-to{opacity:0;transform:translateY(-5px) scale(.96)}
:root[data-theme="dark"] .meeting-card{border-color:rgba(255,255,255,.18);background:var(--course-color);background:color-mix(in srgb,var(--course-color) 82%,#0f1420)}
@media(max-width:390px){
  .schedule-grid{--row-height:66px}
  .meeting-card{margin:1px;padding:6px 4px}
  .meeting-card>strong{font-size:11px}
  .meeting-card>span,.meeting-card>small{font-size:9px}
}
@media(prefers-reduced-motion:reduce){.schedule-grid,.schedule-track,.week-next-enter-active,.week-next-leave-active,.week-prev-enter-active,.week-prev-leave-active,.sheet-enter-active,.sheet-leave-active,.fade-enter-active,.fade-leave-active{transition:none}}
</style>
