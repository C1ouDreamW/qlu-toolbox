<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import {
  ArrowLeft, FileSpreadsheet, FolderOpen, Play, Square, Check, Circle,
  Loader2, LogIn, ExternalLink, RotateCcw, ChevronDown, ChevronUp,
  ShieldCheck, Wifi, Calculator, ArrowRight, Sparkles,
} from 'lucide-vue-next'
import { resolveDefaultTerm } from '@lumatile/academic-core'
import BaseSelect from '@/components/BaseSelect.vue'
import { appStore } from '@/store'
import type { BootstrapData, PageName, SchoolFetchChannel } from '@/types'

const props = defineProps<{ data: BootstrapData }>()
const api = window.lumatile
const emit = defineEmits<{ navigate: [page: PageName] }>()
const baseYear = Number(props.data.defaultAcademicYear)
const recentYears = Array.from({ length: 8 }, (_, index) => {
  const year = baseYear - index
  return `${year}-${year + 1}`
})
const defaultTerm = computed(() => resolveDefaultTerm(appStore.state.remoteConfig?.academicCalendar))
const form = reactive({
  academicYear: defaultTerm.value.academicYear,
  semester: defaultTerm.value.semesterCode as string,
  outputDir: props.data.settings.default_output_dir,
  channel: (props.data.settings.school_fetch_channel || 'auto') as SchoolFetchChannel,
})
const showLogs = ref(false)
const grade = appStore.state.grade
const academicYearOptions = computed(() => [...new Set([...recentYears, defaultTerm.value.academicYear, form.academicYear])]
  .sort((a, b) => b.localeCompare(a)).map(year => ({ value: year, label: `${year} 学年` })))
let userTouchedTerm = false
watch(defaultTerm, term => {
  if (userTouchedTerm || grade.running) return
  form.academicYear = term.academicYear
  form.semester = term.semesterCode
})
function selectAcademicYear(year: string) { userTouchedTerm = true; form.academicYear = year }
function selectSemester(code: string) { userTouchedTerm = true; form.semester = code }
const apiStages = [
  { id: 'query', label: '直拉分项成绩' },
  { id: 'validate', label: '校验 Excel' },
  { id: 'save', label: '保存结果' },
]
const webviewStages = [
  { id: 'environment', label: '检查环境' },
  { id: 'browser', label: '打开教务窗口' },
  { id: 'login', label: '登录教务系统' },
  { id: 'query', label: '查询成绩' },
  { id: 'validate', label: '校验文件' },
  { id: 'save', label: '保存结果' },
]
const usingApiChannel = computed(() => grade.running || grade.resultPath
  ? grade.channel === 'api'
  : form.channel === 'auto')
const stages = computed(() => usingApiChannel.value ? apiStages : webviewStages)
const channelBadgeLabel = computed(() => grade.channel === 'webview' ? '教务浏览器' : '快速接口')
const activeIndex = computed(() => stages.value.findIndex(stage => stage.id === grade.stage))

function stageState(index: number) {
  if (grade.stage === 'success') return 'done'
  if (grade.stage === 'error' && index === Math.max(activeIndex.value, 0)) return 'error'
  if (index < activeIndex.value) return 'done'
  if (index === activeIndex.value && grade.running) return 'active'
  return 'waiting'
}

async function browse() {
  const selected = await api.selectDirectory(form.outputDir)
  if (selected) form.outputDir = selected
}

async function start() {
  grade.running = true
  grade.channel = form.channel === 'webview' ? 'webview' : 'api'
  grade.step = 0
  grade.totalSteps = 0
  grade.failed = false
  grade.logs = []
  grade.resultPath = ''
  grade.stage = form.channel === 'webview' ? 'environment' : 'query'
  grade.status = form.channel === 'webview' ? '正在打开教务窗口…' : '正在准备快速接口导出…'
  try {
    const params = {
      academicYear: form.academicYear,
      semester: form.semester,
      outputDir: form.outputDir,
      channel: form.channel,
    }
    const result = await api.invoke<{ taskId: string }>('startGradeExport', params)
    grade.taskId = result.taskId
  } catch (error) {
    grade.running = false
    grade.failed = true
    grade.status = error instanceof Error ? error.message : String(error)
    appStore.notify(grade.status, 'error')
  }
}

async function command(commandName: 'continue' | 'cancel') {
  try { await api.invoke('gradeCommand', { command: commandName }) }
  catch (error) { appStore.notify(error instanceof Error ? error.message : String(error), 'error') }
}

function reset() {
  grade.running = false
  grade.failed = false
  grade.logs = []
  grade.resultPath = ''
  grade.stage = 'environment'
  grade.status = '准备就绪'
}
</script>

<template>
  <div class="page grade-page">
    <button class="back-button" @click="emit('navigate', 'tools')"><ArrowLeft :size="17" /> 返回全部工具</button>
    <div class="grade-heading">
      <div class="tool-icon xl excel"><FileSpreadsheet :size="29" /></div>
      <div><span class="eyebrow">ACADEMIC TOOL</span><h1>分项成绩导出</h1><p>从教务系统获取经过校验的成绩明细 Excel。</p></div>
      <div class="trust-badges"><span><ShieldCheck :size="15" /> 本地处理</span><span><Wifi :size="15" /> 需要校园网或 VPN</span></div>
    </div>
    <div class="grade-layout">
      <section class="form-panel">
        <div class="panel-heading"><span>01</span><div><h2>导出设置</h2><p>选择需要查询的学期和保存位置</p></div></div>
        <div class="field">
          <span>学年</span>
          <BaseSelect :model-value="form.academicYear" :options="academicYearOptions" :disabled="grade.running" aria-label="选择学年" @update:model-value="selectAcademicYear" />
        </div>
        <label class="field">
          <span>学期</span>
          <div class="semester-options">
            <button v-for="(value, label) in data.semesters" :key="value" :class="{ active: form.semester === value }" :disabled="grade.running" @click="selectSemester(value)">
              <strong>第 {{ label }} 学期</strong><small>{{ label === '1' ? '秋季学期' : '春季学期' }}</small>
            </button>
          </div>
        </label>
        <label class="field">
          <span>保存位置</span>
          <div class="path-picker large"><input v-model="form.outputDir" :disabled="grade.running" /><button :disabled="grade.running" @click="browse"><FolderOpen :size="17" /></button></div>
        </label>
        <div class="field">
          <span>采集通道</span>
          <div class="segmented theme-segments">
            <button type="button" :disabled="grade.running" :class="{ active: form.channel === 'auto' }" @click="form.channel = 'auto'">快速接口（默认）</button>
            <button type="button" :disabled="grade.running" :class="{ active: form.channel === 'webview' }" @click="form.channel = 'webview'">教务浏览器</button>
          </div>
        </div>
        <div class="privacy-strip"><ShieldCheck :size="19" /><p><strong>账号信息不会被工具箱收集</strong><span>{{ form.channel === 'auto' ? '优先复用本地加密登录态直连后台接口，需要登录或异常时自动打开独立教务窗口。' : '你将在独立浏览器窗口中完成登录。' }}</span></p></div>
        <button v-if="!grade.running && !grade.resultPath" class="primary-button wide large-button" @click="start"><Play :size="18" fill="currentColor" /> 开始导出</button>
        <button v-if="grade.running" class="cancel-button wide" @click="command('cancel')"><Square :size="16" fill="currentColor" /> 取消任务</button>
      </section>
      <section class="status-panel" :data-state="grade.failed ? 'error' : grade.resultPath ? 'success' : grade.running ? 'running' : 'idle'">
        <div class="panel-heading"><span>02</span><div><h2>任务进度 <em v-if="grade.running && grade.channel" class="channel-badge" :data-channel="grade.channel">{{ channelBadgeLabel }}</em></h2><p><template v-if="grade.running && grade.totalSteps > 0">第 {{ grade.step }}/{{ grade.totalSteps }} 步 · </template>{{ grade.status }}</p></div></div>
        <div class="steps">
          <div v-for="(stage, index) in stages" :key="stage.id" class="step" :data-state="stageState(index)">
            <div class="step-line" />
            <div class="step-icon"><Check v-if="stageState(index) === 'done'" :size="15" /><Loader2 v-else-if="stageState(index) === 'active'" class="spin" :size="17" /><Circle v-else :size="13" /></div>
            <div><strong>{{ stage.label }}</strong><span>{{ stageState(index) === 'done' ? '已完成' : stageState(index) === 'active' ? '正在进行' : '等待中' }}</span></div>
          </div>
        </div>
        <button v-if="grade.running && grade.channel === 'webview' && grade.stage === 'login'" class="login-button" @click="command('continue')"><LogIn :size="18" /> 我已完成登录，继续</button>
        <div v-if="grade.resultPath" class="result-card">
          <div class="success-orb"><Check :size="28" /></div><h3>导出完成</h3><p>{{ grade.resultPath }}</p>
          <div><button class="primary-button" @click="api.openPath(grade.resultPath)"><ExternalLink :size="16" /> 打开文件</button><button class="secondary-button" @click="api.showItem(grade.resultPath)"><FolderOpen :size="16" /> 所在文件夹</button></div>
          <button class="gpa-guide" @click="emit('navigate', 'gpa')">
            <span class="gpa-guide-icon"><Calculator :size="21" /></span>
            <span class="gpa-guide-copy"><small><Sparkles :size="13" /> 下一步</small><strong>用刚导出的成绩计算 GPA</strong></span>
            <span class="gpa-guide-action">前往绩点计算器 <ArrowRight :size="17" /></span>
          </button>
          <button class="text-button" @click="reset"><RotateCcw :size="15" /> 再次导出</button>
        </div>
        <div v-if="grade.logs.length" class="log-area">
          <button @click="showLogs = !showLogs"><span>运行详情（{{ grade.logs.length }}）</span><ChevronUp v-if="showLogs" :size="16" /><ChevronDown v-else :size="16" /></button>
          <pre v-if="showLogs">{{ grade.logs.join('\n') }}</pre>
        </div>
      </section>
    </div>
  </div>
</template>
