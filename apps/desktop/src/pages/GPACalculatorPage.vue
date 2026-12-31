<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { calculateGpa, parseGradeRows } from '@lumatile/academic-core'
import { tryDiagnosticTrace, type GPACourse, type GPAWorkbook, type GradeWorkbookRows } from '@lumatile/contracts'
import { logDiagnostic, timeDiagnostic } from '@/diagnostics'
import {
  ArrowLeft, Calculator, Check, FileSpreadsheet, FolderOpen, Search,
  ShieldCheck, UploadCloud, AlertCircle, RefreshCw,
} from 'lucide-vue-next'
import { appStore } from '@/store'
import type { BootstrapData, PageName } from '@/types'

const props = defineProps<{ data: BootstrapData }>()
const emit = defineEmits<{ navigate: [page: PageName] }>()
const workbook = ref<GPAWorkbook | null>(null)
const loading = ref(false)
const dragging = ref(false)
const dropZone = ref<HTMLElement | null>(null)
const error = ref('')
const query = ref('')

const calculable = computed(() => workbook.value?.courses.filter(
  course => course.gradePoint !== null && course.credit !== null,
) || [])
const summary = computed(() => calculateGpa(workbook.value?.courses ?? []))
const allSelected = computed(() => calculable.value.length > 0 && summary.value.selectedCourses === calculable.value.length)
const visibleCourses = computed(() => {
  const courses = workbook.value?.courses || []
  const keyword = query.value.trim().toLowerCase()
  if (!keyword) return courses
  return courses.filter(course => `${course.name}${course.code}${course.college}${course.teachingClass}`.toLowerCase().includes(keyword))
})

const display = (value: number | null, digits: number) => value === null ? '—' : value.toFixed(digits)
const semesterText = (course: GPACourse) => [course.academicYear, course.semester ? `第 ${course.semester} 学期` : ''].filter(Boolean).join(' · ')

async function chooseFile() {
  if (loading.value) return
  const selectedPath = await window.lumatile.selectFile({ defaultPath: props.data.settings.default_output_dir, filterName: 'Excel 成绩文件', extensions: ['xlsx'] })
  if (selectedPath) await loadFile(selectedPath)
}

async function loadFile(filePath: string) {
  if (!filePath) {
    error.value = '无法获取拖入文件的路径，请点击选择文件。'
    return
  }
  loading.value = true
  error.value = ''
  const traceId = tryDiagnosticTrace()
  logDiagnostic('gpa', 'parse', 'started', { traceId })
  const finish = timeDiagnostic('gpa', 'parse', traceId)
  let read = false
  try {
    const rows = await window.lumatile.invoke<GradeWorkbookRows>('parseGradeWorkbook', { filePath, diagnosticTraceId: traceId })
    read = true
    workbook.value = parseGradeRows(rows)
    finish()
  } catch (reason) {
    if (read) finish('parse_failed')
    error.value = reason instanceof Error ? reason.message : String(reason)
    appStore.notify(error.value, 'error')
    return
  } finally {
    loading.value = false
  }
  query.value = ''
  appStore.notify(`已读取 ${workbook.value.courses.length} 门课程`, 'success')
}

let offDrop: (() => void) | undefined
let unmounted = false
onMounted(async () => {
  try {
    offDrop = await window.lumatile.onFileDrop?.(event => {
      if (event.type === 'leave') { dragging.value = false; return }
      const rect = dropZone.value?.getBoundingClientRect()
      const x = event.position.x / window.devicePixelRatio
      const y = event.position.y / window.devicePixelRatio
      const inZone = Boolean(rect && x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom)
      dragging.value = event.type !== 'drop' && inZone
      if (event.type !== 'drop' || !inZone || loading.value) return
      const file = event.paths[0]
      if (!file?.toLowerCase().endsWith('.xlsx')) {
        error.value = '请选择 .xlsx 格式的分项成绩文件。'
        return
      }
      void loadFile(file)
    })
    if (unmounted) offDrop?.()
  } catch { /* 系统拖放不可用时仍可选择文件。 */ }
})
onUnmounted(() => { unmounted = true; offDrop?.() })

function toggleAll() {
  const next = !allSelected.value
  for (const course of calculable.value) course.included = next
}

function toggleCourse(course: GPACourse) {
  if (!course.issue) course.included = !course.included
}

</script>

<template>
  <div class="page gpa-page">
    <button class="back-button" @click="emit('navigate', 'tools')"><ArrowLeft :size="17" /> 返回全部工具</button>
    <div class="grade-heading">
      <div class="tool-icon xl gpa"><Calculator :size="29" /></div>
      <div><span class="eyebrow">ACADEMIC TOOL</span><h1>绩点计算器</h1><p>导入分项成绩 Excel，勾选需要的课程并实时计算 GPA。</p></div>
      <div class="trust-badges"><span><ShieldCheck :size="15" /> 成绩仅在本地读取</span></div>
    </div>

    <section
      v-if="!workbook"
      ref="dropZone"
      class="gpa-dropzone"
      :class="{ dragging, loading }"
      @click="chooseFile"
    >
      <div class="drop-orb"><RefreshCw v-if="loading" class="spin" :size="30" /><UploadCloud v-else :size="31" /></div>
      <h2>{{ loading ? '正在读取成绩…' : '拖放 XLSX 文件到这里' }}</h2>
      <p>使用“分项成绩导出”工具生成的文件，或点击此处选择文件</p>
      <button class="primary-button" :disabled="loading" @click.stop="chooseFile"><FolderOpen :size="16" /> 选择 XLSX 文件</button>
      <div v-if="error" class="gpa-error"><AlertCircle :size="16" /> {{ error }}</div>
    </section>

    <template v-else>
      <section class="gpa-filebar">
        <div class="file-mark"><FileSpreadsheet :size="22" /></div>
        <div><strong>{{ workbook.fileName }}</strong><span>{{ workbook.rowCount }} 条成绩数据 · {{ workbook.courses.length }} 门课程</span></div>
        <button class="secondary-button" :disabled="loading" @click="chooseFile"><RefreshCw :class="{ spin: loading }" :size="15" /> 更换文件</button>
      </section>

      <section class="gpa-summary">
        <article><span>所选课程</span><strong>{{ summary.selectedCourses }}</strong><small>/ {{ workbook.courses.length }} 门</small></article>
        <article><span>总学分</span><strong>{{ display(summary.totalCredits, 2) }}</strong><small>所选课程</small></article>
        <article><span>总成绩点</span><strong>{{ display(summary.totalGradePoints, 2) }}</strong><small>绩点 × 学分</small></article>
        <article class="primary"><span>加权平均 GPA</span><strong>{{ display(summary.averageGpa, 3) }}</strong><small>满绩点 5.0</small></article>
      </section>

      <section class="gpa-controls">
        <button class="check-all" :class="{ active: allSelected }" @click="toggleAll"><span><Check :size="14" /></span>{{ allSelected ? '取消全选' : '选择全部可计算课程' }}</button>
        <label class="search-box compact"><Search :size="17" /><input v-model="query" placeholder="搜索课程…" /></label>
      </section>

      <div v-if="workbook.warnings.length" class="gpa-notice"><AlertCircle :size="16" /><span>有 {{ workbook.warnings.length }} 门课程无法自动计算，已保留原始成绩并取消勾选。</span></div>

      <section class="gpa-course-list">
        <article v-for="course in visibleCourses" :key="course.id" class="gpa-course" :class="{ invalid: course.issue }">
          <header>
            <button
              type="button"
              class="course-check"
              :class="{ active: course.included }"
              :aria-label="course.included ? `不计算${course.name}` : `计算${course.name}`"
              :aria-pressed="course.included"
              :disabled="Boolean(course.issue)"
              :title="course.issue || '纳入 GPA 计算'"
              @click="toggleCourse(course)"
            ><Check :size="14" /></button>
            <div class="course-title"><strong>{{ course.name }}</strong><span>{{ [course.code, course.college, course.teachingClass].filter(Boolean).join(' · ') || '未提供课程信息' }}</span></div>
            <span class="course-semester">{{ semesterText(course) || '学期未知' }}</span>
            <div class="course-number"><span>学分</span><strong>{{ display(course.credit, 1) }}</strong></div>
            <div class="course-number"><span>总评</span><strong>{{ course.finalScore || '—' }}</strong></div>
            <div class="course-number point"><span>绩点</span><strong>{{ display(course.gradePoint, 3) }}</strong></div>
          </header>
          <div class="score-table">
            <div class="score-head"><span>成绩分项</span><span>成绩</span></div>
            <div v-for="(component, index) in course.components" :key="`${course.id}-${index}`" class="score-row" :class="{ final: component.isFinal }">
              <span>{{ component.name }}</span><strong>{{ component.score || '—' }}</strong>
            </div>
          </div>
          <div v-if="course.issue" class="course-issue"><AlertCircle :size="14" /> {{ course.issue }}，未纳入 GPA 计算</div>
        </article>
        <div v-if="!visibleCourses.length" class="gpa-empty">没有匹配的课程</div>
      </section>
    </template>
  </div>
</template>
