<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue'
import {
  AlertTriangle, ArrowLeft, BookOpenCheck, Check, ChevronDown, ChevronUp, Circle,
  Compass, GraduationCap, Loader2, LogIn, RefreshCw, Search, ShieldCheck, Square,
  Trash2, Wifi,
} from 'lucide-vue-next'
import AcademicTreeNode from '@/components/AcademicTreeNode.vue'
import BaseModal from '@/components/BaseModal.vue'
import { appStore } from '@/store'
import {
  filterAcademicTree,
  formatCredit,
  type AcademicCourseFilter,
  type AcademicProgressNode,
} from '@lumatile/academic-core'
import type { BootstrapData, PageName, SchoolFetchChannel } from '@/types'

const props = defineProps<{ data: BootstrapData }>()
const api = window.lumatile
const emit = defineEmits<{ navigate: [page: PageName] }>()

const credit = appStore.state.credit
const channel = ref<SchoolFetchChannel>(props.data.settings.school_fetch_channel || 'auto')
const activeRootId = ref('')
const filter = ref<AcademicCourseFilter>('all')
const query = ref('')
const expandedIds = reactive<Record<string, boolean>>({})
const showOutside = ref(false)
const showInnovation = ref(false)
const showLogs = ref(false)
const confirmClearOpen = ref(false)
const clearing = ref(false)

const filterOptions: Array<{ value: AcademicCourseFilter; label: string }> = [
  { value: 'all', label: '全部' },
  { value: 'unmet', label: '未达标' },
  { value: 'in_progress', label: '在修' },
  { value: 'failed', label: '未通过' },
  { value: 'untaken', label: '未修' },
  { value: 'passed', label: '已通过' },
  { value: 'substituted', label: '替代认定' },
]

const stages = [
  { id: 'index', label: '获取学业页' },
  { id: 'tree', label: '解析方案树' },
  { id: 'courses', label: '读取课程明细' },
  { id: 'save', label: '加密保存' },
]

const stageAlias = (stage: string) => {
  if (stage === 'login' || stage === 'environment' || stage === 'browser') return 'index'
  if (stage === 'analyze') return 'save'
  return stage
}
const activeIndex = computed(() => stages.findIndex(item => item.id === stageAlias(credit.stage)))
const channelBadgeLabel = computed(() => credit.channel === 'webview' ? '教务浏览器' : '快速接口')

function stageState(index: number) {
  if (credit.stage === 'success') return 'done'
  if (credit.stage === 'error' && index === Math.max(activeIndex.value, 0)) return 'error'
  if (index < activeIndex.value) return 'done'
  if (index === activeIndex.value && credit.running) return 'active'
  return 'waiting'
}

const report = computed(() => credit.report)
const primaryRootLabel = computed(() =>
  report.value?.roots.find(r => r.id === report.value?.primaryRootId)?.label || '培养方案总览',
)
const currentRoot = computed<AcademicProgressNode | null>(() => {
  if (!report.value) return null
  return report.value.roots.find(root => root.id === activeRootId.value)
    || report.value.roots.find(root => root.id === report.value!.primaryRootId)
    || report.value.roots[0]
    || null
})

const forceExpand = computed(() => filter.value !== 'all' || query.value.trim().length > 0)
const filteredTree = computed<AcademicProgressNode | null>(() => {
  if (!currentRoot.value) return null
  return filterAcademicTree(currentRoot.value, filter.value, query.value)
})

const timestampLabel = computed(() => {
  if (!report.value) return ''
  if (report.value.generatedAt) return `教务统计时间：${report.value.generatedAt}`
  if (report.value.capturedAt) {
    const parsed = new Date(report.value.capturedAt)
    if (Number.isFinite(parsed.getTime())) {
      return `获取时间：${parsed.toLocaleString('zh-CN', { hour12: false })}`
    }
  }
  return ''
})

function seedDefaultExpanded(root: AcademicProgressNode | null) {
  Object.keys(expandedIds).forEach(key => { delete expandedIds[key] })
  if (!root) return
  expandedIds[root.id] = true
  for (const child of root.children) {
    if (child.status === 'unmet' || child.status === 'children_unmet') {
      expandedIds[child.id] = true
    }
  }
}

onMounted(async () => {
  await appStore.loadCreditSnapshot()
  if (report.value) {
    activeRootId.value = report.value.primaryRootId
    seedDefaultExpanded(currentRoot.value)
  }
})

function collectNodeIds(root: AcademicProgressNode | null, out: Set<string>) {
  if (!root) return
  out.add(root.id)
  for (const child of root.children) collectNodeIds(child, out)
}

watch(report, next => {
  if (!next) return
  if (!next.roots.some(root => root.id === activeRootId.value)) {
    activeRootId.value = next.primaryRootId
  }
  const validIds = new Set<string>()
  for (const root of next.roots) collectNodeIds(root, validIds)
  const hasValidExpanded = Object.keys(expandedIds).some(key => expandedIds[key] && validIds.has(key))
  if (!hasValidExpanded) {
    const target = next.roots.find(root => root.id === activeRootId.value) || next.roots[0] || null
    seedDefaultExpanded(target)
  }
})

async function start() {
  credit.running = true
  credit.channel = channel.value === 'webview' ? 'webview' : 'api'
  credit.step = 0
  credit.totalSteps = channel.value === 'webview' ? 0 : 4
  credit.failed = false
  credit.logs = []
  credit.warnings = []
  credit.stage = 'index'
  credit.status = channel.value === 'webview' ? '正在打开教务窗口…' : '正在准备快速接口采集…'
  try {
    const result = await api.invoke<{ taskId: string }>('startCreditReport', { channel: channel.value })
    credit.taskId = result.taskId
  } catch (error) {
    credit.running = false
    credit.failed = true
    credit.stage = 'error'
    credit.status = error instanceof Error ? error.message : String(error)
    appStore.notify(credit.status, 'error')
  }
}

async function command(commandName: 'continue' | 'cancel') {
  try {
    await api.invoke('creditCommand', { command: commandName })
  } catch (error) {
    appStore.notify(error instanceof Error ? error.message : String(error), 'error')
  }
}

async function confirmClear() {
  if (clearing.value) return
  clearing.value = true
  try {
    await appStore.clearCreditSnapshot()
    activeRootId.value = ''
    Object.keys(expandedIds).forEach(key => { delete expandedIds[key] })
    confirmClearOpen.value = false
    appStore.notify('本地学业记录已清除', 'success')
  } catch (error) {
    appStore.notify(error instanceof Error ? error.message : String(error), 'error')
  } finally {
    clearing.value = false
  }
}

function selectRoot(id: string) {
  activeRootId.value = id
  const found = report.value?.roots.find(root => root.id === id) || null
  seedDefaultExpanded(found)
}

function toggleNode(id: string) {
  expandedIds[id] = !expandedIds[id]
}

function expandAll() {
  const root = currentRoot.value
  if (!root) return
  const walk = (node: AcademicProgressNode) => {
    expandedIds[node.id] = true
    for (const child of node.children) walk(child)
  }
  walk(root)
}

function collapseAll() {
  Object.keys(expandedIds).forEach(key => { delete expandedIds[key] })
  if (currentRoot.value) expandedIds[currentRoot.value.id] = true
}

function jumpToNode(nodeId: string) {
  filter.value = 'all'
  query.value = ''
  const root = currentRoot.value
  if (!root) return
  const expandPath = (node: AcademicProgressNode): boolean => {
    if (node.id === nodeId) {
      expandedIds[node.id] = true
      return true
    }
    for (const child of node.children) {
      if (expandPath(child)) {
        expandedIds[node.id] = true
        return true
      }
    }
    return false
  }
  expandPath(root)
  const el = document.getElementById('ap-tree-section')
  if (el) el.scrollIntoView({ behavior: 'smooth', block: 'start' })
}
</script>

<template>
  <div class="page ap-page">
    <button class="back-button" @click="emit('navigate', 'tools')">
      <ArrowLeft :size="17" /> 返回全部工具
    </button>

    <div class="grade-heading">
      <div class="tool-icon xl credit"><BookOpenCheck :size="29" /></div>
      <div>
        <span class="eyebrow">ACADEMIC PROGRESS</span>
        <h1>学分修读情况</h1>
        <p>直连教务「学生学业情况查询」（N105515），还原完整培养方案树并加密保存在本机以便离线查看。</p>
      </div>
      <div class="trust-badges">
        <span><ShieldCheck :size="15" /> 本地加密存储</span>
        <span><Wifi :size="15" /> 刷新需校园网或 VPN</span>
      </div>
    </div>

    <section class="ap-control-card">
      <div class="ap-control-top">
        <div class="ap-channel-wrap">
          <span class="ap-field-label">采集通道</span>
          <div class="segmented ap-channel-segments">
            <button type="button" :disabled="credit.running" :class="{ active: channel === 'auto' }" @click="channel = 'auto'">
              快速接口（默认）
            </button>
            <button type="button" :disabled="credit.running" :class="{ active: channel === 'webview' }" @click="channel = 'webview'">
              教务浏览器
            </button>
          </div>
        </div>
        <div class="ap-actions">
          <button
            v-if="report && !credit.running"
            type="button"
            class="danger-ghost"
            @click="confirmClearOpen = true"
          >
            <Trash2 :size="15" /> 清除本地记录
          </button>
          <button v-if="!credit.running" type="button" class="primary-button" @click="start">
            <RefreshCw :size="16" /> {{ report ? '更新最新数据' : '获取学业情况' }}
          </button>
          <button v-else type="button" class="cancel-button" @click="command('cancel')">
            <Square :size="14" fill="currentColor" /> 取消任务
          </button>
        </div>
      </div>

      <div class="ap-privacy-line">
        <ShieldCheck :size="15" />
        <span>
          {{
            channel === 'auto'
              ? '优先复用本地加密登录态直连后台接口，异常或未登录时自动打开独立教务窗口。学号、姓名与原始页面仅在内存解析后丢弃。'
              : '将在独立受限浏览器窗口完成登录并单页采集，学号、姓名与原始页面不会落盘。'
          }}
        </span>
      </div>

      <div v-if="credit.running || credit.failed" class="ap-progress-panel" :data-state="credit.failed ? 'error' : 'running'">
        <div class="ap-progress-head">
          <strong>
            <em v-if="credit.running && credit.channel" class="channel-badge" :data-channel="credit.channel">{{ channelBadgeLabel }}</em>
            <template v-if="credit.running && credit.totalSteps > 0">第 {{ credit.step }}/{{ credit.totalSteps }} 步 · </template>
            {{ credit.status }}
          </strong>
          <button
            v-if="credit.running && credit.channel === 'webview' && credit.stage === 'login'"
            type="button"
            class="login-button ap-login-inline"
            @click="command('continue')"
          >
            <LogIn :size="15" /> 我已完成登录，继续
          </button>
        </div>
        <div class="ap-step-row">
          <div v-for="(stage, index) in stages" :key="stage.id" class="ap-step-item" :data-state="stageState(index)">
            <Check v-if="stageState(index) === 'done'" :size="13" />
            <Loader2 v-else-if="stageState(index) === 'active'" class="spin" :size="13" />
            <Circle v-else :size="11" />
            <span>{{ stage.label }}</span>
          </div>
        </div>
      </div>
    </section>

    <section v-if="credit.warnings.length" class="ap-warnings">
      <div v-for="warning in credit.warnings" :key="warning" class="ap-warning-row">
        <AlertTriangle :size="15" />
        <span>{{ warning }}</span>
      </div>
    </section>

    <section v-if="!report && !credit.running && !credit.loadingSnapshot" class="empty-card ap-empty">
      <div class="empty-icon"><GraduationCap :size="26" /></div>
      <h3>还没有本地学业进度快照</h3>
      <p>点击上方「获取学业情况」即可同步本人培养方案树、各模块已修与在修学分、未通过课程与选课建议。</p>
    </section>

    <template v-if="report">
      <div v-if="report.roots.length > 1" class="ap-root-tabs">
        <button
          v-for="root in report.roots"
          :key="root.id"
          type="button"
          :class="{ active: currentRoot?.id === root.id }"
          @click="selectRoot(root.id)"
        >
          {{ root.label }}
        </button>
      </div>

      <!-- 第 1 层：总览进度卡 -->
      <section class="ap-overview-card">
        <div
          class="credit-ring ap-ring"
          :data-state="report.totalRemainingCredits <= 0 ? 'done' : 'pending'"
          :style="{ '--pct': report.progressPercent }"
        >
          <strong>{{ report.progressPercent }}%</strong>
          <span>已获 {{ formatCredit(report.totalEarnedCredits) }} / {{ formatCredit(report.totalRequiredCredits) }}<br />学分</span>
        </div>
        <div class="ap-overview-body">
          <div class="ap-overview-head">
            <div>
              <h2>{{ primaryRootLabel }}</h2>
              <p v-if="timestampLabel">{{ timestampLabel }}</p>
            </div>
            <span class="ap-status-badge" :data-status="report.totalRemainingCredits <= 0 ? 'met' : 'unmet'">
              {{ report.totalRemainingCredits <= 0 ? '总学分已修满' : `还差 ${formatCredit(report.totalRemainingCredits)} 学分` }}
            </span>
          </div>
          <div class="ap-stat-grid">
            <div class="ap-stat-box">
              <span>在修学分（不计入已获）</span>
              <strong>{{ formatCredit(report.totalInProgressCredits) }}</strong>
            </div>
            <div class="ap-stat-box" :data-tone="report.totalRemainingAfterInProgress <= 0 ? 'good' : 'warn'">
              <span>计入在修后仍需</span>
              <strong>{{ formatCredit(report.totalRemainingAfterInProgress) }}</strong>
            </div>
            <div v-if="report.summaryCounts?.planTotal != null" class="ap-stat-box">
              <span>计划内课程</span>
              <strong>{{ report.summaryCounts.planPassed ?? 0 }} / {{ report.summaryCounts.planTotal }} 门</strong>
            </div>
            <div v-if="report.summaryCounts?.planFailed != null" class="ap-stat-box" :data-tone="(report.summaryCounts.planFailed ?? 0) > 0 ? 'danger' : 'good'">
              <span>未通过 / 未修</span>
              <strong>{{ report.summaryCounts.planFailed ?? 0 }} / {{ report.summaryCounts.planUntaken ?? 0 }} 门</strong>
            </div>
          </div>
        </div>
      </section>

      <!-- 第 2 层：待完成焦点与综合素质选修课建议 -->
      <section class="ap-focus-grid">
        <article v-if="report.failedCourses.length || report.outsideFailedCourses.length" class="ap-card ap-card-danger">
          <header class="ap-card-head">
            <h3><AlertTriangle :size="16" /> 未通过课程预警</h3>
            <span class="ap-count-pill danger">{{ report.failedCourses.length + report.outsideFailedCourses.length }} 门</span>
          </header>
          <ul class="ap-alert-list">
            <li v-for="(item, idx) in report.failedCourses" :key="`pf-${item.course.code}-${idx}`">
              <div>
                <strong>{{ item.course.name }}</strong>
                <span>{{ item.path.slice(1).join(' / ') || item.path[0] }} · {{ formatCredit(item.course.credit) }} 学分<template v-if="item.course.termLabel"> · {{ item.course.termLabel }}</template></span>
              </div>
              <em class="ap-course-pill" data-status="failed">{{ item.course.score || '未通过' }}</em>
            </li>
            <li v-for="(course, idx) in report.outsideFailedCourses" :key="`of-${course.code}-${idx}`">
              <div>
                <strong>{{ course.name }}</strong>
                <span>计划外课程 · {{ formatCredit(course.credit) }} 学分<template v-if="course.termLabel"> · {{ course.termLabel }}</template></span>
              </div>
              <em class="ap-course-pill" data-status="failed">{{ course.score || '未通过' }}</em>
            </li>
          </ul>
        </article>

        <article v-if="report.generalElective" class="ap-card ap-ge-card">
          <header class="ap-card-head">
            <div>
              <h3><Compass :size="16" /> {{ report.generalElective.label }}专项核对</h3>
              <p class="ap-card-sub">
                已获 {{ formatCredit(report.generalElective.earnedCredits) }} / {{ formatCredit(report.generalElective.requiredCredits) }} 学分
                <template v-if="report.generalElective.inProgressCredits > 0">
                  · 在修 {{ formatCredit(report.generalElective.inProgressCredits) }}
                </template>
              </p>
            </div>
            <span class="ap-status-badge" :data-status="report.generalElective.status">
              {{ report.generalElective.statusLabel }}
            </span>
          </header>

          <div class="ap-ge-modules">
            <div
              v-for="mod in report.generalElective.modules"
              :key="mod.id"
              class="ap-ge-module"
              :data-status="mod.status"
            >
              <div class="ap-ge-module-head">
                <strong>{{ mod.label }}</strong>
                <span>{{ formatCredit(mod.earnedCredits) }} / {{ formatCredit(mod.requiredCredits) }}<em v-if="mod.inProgressCredits > 0">（在修 {{ formatCredit(mod.inProgressCredits) }}）</em></span>
                <span class="ap-status-badge" :data-status="mod.status">{{ mod.statusLabel }}</span>
              </div>
              <div v-if="mod.courseGroups.length" class="ap-group-list">
                <span v-for="group in mod.courseGroups" :key="group" class="ap-group-chip">{{ group }}</span>
              </div>
              <div v-if="mod.children.length" class="ap-ge-children">
                <div v-for="sub in mod.children" :key="sub.id" class="ap-ge-sub" :data-status="sub.status">
                  <span>{{ sub.label }}</span>
                  <b>{{ formatCredit(sub.earnedCredits) }}/{{ formatCredit(sub.requiredCredits) }}</b>
                  <em v-if="sub.courseGroups.length">{{ sub.courseGroups.join('、') }}</em>
                </div>
              </div>
            </div>
          </div>

          <div v-if="report.generalElective.recommendations.length" class="ap-ge-recs">
            <h4>官方课程组选课建议</h4>
            <div v-for="rec in report.generalElective.recommendations" :key="rec.key" class="ap-rec-row">
              <div>
                <strong>{{ rec.label }}</strong>
                <span>{{ rec.detail }}</span>
              </div>
              <em>需 {{ formatCredit(rec.credit) }} 学分</em>
            </div>
          </div>
          <p v-else-if="report.generalElective.status === 'met' || report.generalElective.status === 'exceeded'" class="ap-ok-note">
            <Check :size="14" /> 综合素质选修课及全部子模块均已达标。
          </p>
        </article>

        <article v-if="report.unmetNodes.length" class="ap-card">
          <header class="ap-card-head">
            <h3><GraduationCap :size="16" /> 未达标模块速览</h3>
            <span class="ap-count-pill warn">{{ report.unmetNodes.length }} 项</span>
          </header>
          <div class="ap-unmet-chips">
            <button
              v-for="item in report.unmetNodes"
              :key="item.id"
              type="button"
              class="ap-unmet-chip"
              :data-status="item.status"
              @click="jumpToNode(item.id)"
            >
              <strong>{{ item.label }}</strong>
              <span>
                {{ item.status === 'children_unmet' ? '节点未过' : `差 ${formatCredit(item.gapCredits)} 学分` }}
                <template v-if="item.inProgressCredits > 0">（在修 {{ formatCredit(item.inProgressCredits) }}）</template>
              </span>
            </button>
          </div>
        </article>
      </section>

      <!-- 第 3 层：可筛选搜索的完整培养方案树 -->
      <section id="ap-tree-section" class="ap-card ap-tree-card">
        <header class="ap-tree-head">
          <div>
            <h3>培养方案完整树</h3>
            <p class="ap-card-sub">点击模块展开子分支与课程明细，状态严格对齐教务判定。</p>
          </div>
          <div class="ap-tree-actions">
            <button type="button" class="text-button" @click="expandAll">展开全部</button>
            <button type="button" class="text-button" @click="collapseAll">收起全部</button>
          </div>
        </header>

        <div class="ap-toolbar">
          <div class="ap-filter-chips">
            <button
              v-for="opt in filterOptions"
              :key="opt.value"
              type="button"
              :class="{ active: filter === opt.value }"
              @click="filter = opt.value"
            >
              {{ opt.label }}
            </button>
          </div>
          <label class="search-box compact">
            <Search :size="14" />
            <input v-model="query" type="text" placeholder="搜索课程名、代码、模块或课程组…" />
          </label>
        </div>

        <AcademicTreeNode
          v-if="filteredTree"
          :node="filteredTree"
          :expanded-ids="expandedIds"
          :force-expand="forceExpand"
          @toggle="toggleNode"
        />
        <p v-else class="ap-empty-inline">没有符合当前筛选条件的模块或课程。</p>
      </section>

      <!-- 第 4 层：计划外课程与创新创业折叠区 -->
      <section class="ap-extra-grid">
        <div class="ap-card ap-collapse-card">
          <button type="button" class="ap-collapse-head" @click="showOutside = !showOutside">
            <span>计划外「其他课程」（{{ report.outsideCourses.length }} 门）</span>
            <ChevronUp v-if="showOutside" :size="16" />
            <ChevronDown v-else :size="16" />
          </button>
          <ul v-if="showOutside" class="ap-course-list">
            <li
              v-for="(course, idx) in report.outsideCourses"
              :key="`out-${course.code}-${idx}`"
              class="ap-course-row"
              :data-status="course.status"
            >
              <div class="ap-course-main">
                <strong>{{ course.name }}</strong>
                <div class="ap-course-sub">
                  <span v-if="course.code">{{ course.code }}</span>
                  <span>{{ formatCredit(course.credit) }} 学分</span>
                  <span v-if="course.termLabel">{{ course.termLabel }}</span>
                </div>
              </div>
              <div class="ap-course-right">
                <span v-if="course.score || course.maxScore" class="ap-course-score">{{ course.maxScore || course.score }}</span>
                <span class="ap-course-pill" :data-status="course.status">{{ course.statusLabel }}</span>
              </div>
            </li>
            <li v-if="!report.outsideCourses.length" class="ap-empty-inline">暂无计划外课程记录。</li>
          </ul>
        </div>

        <div class="ap-card ap-collapse-card">
          <button type="button" class="ap-collapse-head" @click="showInnovation = !showInnovation">
            <span>创新创业情况（{{ report.innovationItems.length }} 项）</span>
            <ChevronUp v-if="showInnovation" :size="16" />
            <ChevronDown v-else :size="16" />
          </button>
          <ul v-if="showInnovation" class="ap-course-list">
            <li
              v-for="(item, idx) in report.innovationItems"
              :key="`inno-${item.code}-${idx}`"
              class="ap-course-row"
              :data-status="item.status"
            >
              <div class="ap-course-main">
                <strong>{{ item.name }}</strong>
                <div class="ap-course-sub">
                  <span v-if="item.category">{{ item.category }}</span>
                  <span>{{ formatCredit(item.credit) }} 学分</span>
                  <span v-if="item.termLabel">{{ item.termLabel }}</span>
                  <span v-if="item.note">{{ item.note }}</span>
                </div>
              </div>
              <div class="ap-course-right">
                <span v-if="item.score" class="ap-course-score">{{ item.score }}</span>
                <span class="ap-course-pill" :data-status="item.status">{{ item.statusLabel }}</span>
              </div>
            </li>
            <li v-if="!report.innovationItems.length" class="ap-empty-inline">暂无创新创业学分记录。</li>
          </ul>
        </div>
      </section>
    </template>

    <div v-if="credit.logs.length" class="log-area">
      <button type="button" @click="showLogs = !showLogs">
        <span>运行详情（{{ credit.logs.length }}）</span>
        <ChevronUp v-if="showLogs" :size="16" />
        <ChevronDown v-else :size="16" />
      </button>
      <pre v-if="showLogs">{{ credit.logs.join('\n') }}</pre>
    </div>

    <BaseModal v-if="confirmClearOpen" class="modal-confirm" title="清除本地学业记录">
      <template #icon>
        <div class="modal-confirm-icon"><Trash2 :size="22" /></div>
      </template>
      <p class="modal-lead">清除后将删除本机加密保存的培养方案与学业进度快照，不影响教务系统原始数据与已保存课表。</p>
      <div class="modal-actions">
        <button type="button" class="secondary-button" :disabled="clearing" @click="confirmClearOpen = false">取消</button>
        <button type="button" class="danger-button" :disabled="clearing" @click="confirmClear">{{ clearing ? '正在清除…' : '确认清除' }}</button>
      </div>
    </BaseModal>
  </div>
</template>
