<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import {
  AlertTriangle, BookOpenCheck, Check, ChevronDown, ChevronUp, Compass,
  GraduationCap, RefreshCw, Search, ShieldCheck, Trash2,
} from 'lucide-vue-next'
import {
  analyzeAcademicProgress,
  filterAcademicTree,
  formatCredit,
  type AcademicCourseFilter,
  type AcademicProgressNode,
  type AcademicProgressReport,
} from '@lumatile/academic-core'
import type { ActiveSchoolChannel, SchoolFetchChannel } from '@lumatile/contracts'
import AcademicTreeNode from './AcademicTreeNode.vue'
import BottomSheet from './BottomSheet.vue'
import MobileTopBar from './MobileTopBar.vue'
import { creditReport } from './creditReport'
import { logDiagnostic } from './diagnostics'
import { channelLabel, keepLoginState, schoolFetchChannel, stepProgress } from './schoolPreferences'

defineProps<{ nativeAndroid: boolean; gradeBusy: boolean }>()
const emit = defineEmits<{ back: [] }>()

const channel = ref<SchoolFetchChannel>(schoolFetchChannel.value)
const activeChannel = ref<ActiveSchoolChannel | ''>('')
const currentStep = ref(0)
const totalSteps = ref(0)
const running = ref(false)
const loadingSnapshot = ref(true)
const error = ref('')
const status = ref('准备就绪')
const report = ref<AcademicProgressReport | null>(null)
const warnings = ref<string[]>([])
const activeRootId = ref('')
const filter = ref<AcademicCourseFilter>('all')
const query = ref('')
const expandedIds = reactive<Record<string, boolean>>({})
const showOutside = ref(false)
const showInnovation = ref(false)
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

const activeChannelLabel = computed(() => channelLabel(activeChannel.value))
const stepLabel = computed(() => totalSteps.value > 0 && currentStep.value > 0 ? `第 ${currentStep.value}/${totalSteps.value} 步` : '')
const stepPercent = computed(() => stepProgress(currentStep.value, totalSteps.value))

const primaryRootLabel = computed(() =>
  report.value?.roots.find(root => root.id === report.value?.primaryRootId)?.label || '培养方案总览',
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

let eventListener: { remove: () => Promise<void> } | undefined
let disposed = false

watch(schoolFetchChannel, value => {
  if (!running.value) channel.value = value
})

function seedDefaultExpanded(root: AcademicProgressNode | null) {
  Object.keys(expandedIds).forEach(key => { delete expandedIds[key] })
  if (!root) return
  expandedIds[root.id] = true
  for (let i = 0; i < root.children.length; i += 1) {
    const child = root.children[i]
    if (child.status === 'unmet' || child.status === 'children_unmet') {
      expandedIds[child.id] = true
    }
  }
}

function applyReport(next: AcademicProgressReport) {
  report.value = next
  warnings.value = next.warnings
  activeRootId.value = next.primaryRootId
  const target = next.roots.find(root => root.id === next.primaryRootId) || next.roots[0] || null
  seedDefaultExpanded(target)
}

onMounted(async () => {
  const handle = await creditReport.onEvent(event => {
    activeChannel.value = event.channel
    currentStep.value = event.step || 0
    totalSteps.value = event.totalSteps || 0
    if (event.message) status.value = event.message
  })
  if (disposed) {
    void handle.remove()
    return
  }
  eventListener = handle
  try {
    const { capture } = await creditReport.getSnapshot()
    if (!disposed && capture) {
      const parsed = analyzeAcademicProgress(capture)
      applyReport(parsed)
      status.value = parsed.generatedAt ? `已加载离线记录（${parsed.generatedAt}）` : '已加载上次离线记录'
    }
  } catch {
    if (!disposed) report.value = null
  } finally {
    if (!disposed) loadingSnapshot.value = false
  }
})

onBeforeUnmount(() => {
  disposed = true
  void eventListener?.remove()
})

async function start() {
  running.value = true
  error.value = ''
  activeChannel.value = channel.value === 'webview' ? 'webview' : 'api'
  currentStep.value = 0
  totalSteps.value = channel.value === 'webview' ? 0 : 4
  status.value = channel.value === 'webview' ? '正在打开教务浏览器…' : '正在准备快速接口采集…'
  try {
    const { capture, diagnosticTraceId: traceId } = await creditReport.start({ keepLoginState: keepLoginState.value, channel: channel.value })
    if (!capture) {
      status.value = '已取消，可重新更新'
      return
    }
    let parsed
    try {
      parsed = analyzeAcademicProgress(capture)
      logDiagnostic('credits', 'calculate', 'succeeded', { traceId })
    } catch (reason) {
      logDiagnostic('credits', 'calculate', 'failed', { traceId, errorCode: 'parse_failed' })
      throw reason
    }
    applyReport(parsed)
    status.value = '统计完成并已加密保存'
  } catch (reason) {
    error.value = reason instanceof Error ? reason.message : String(reason)
    status.value = '获取失败，请重试'
  } finally {
    running.value = false
    currentStep.value = 0
    totalSteps.value = 0
  }
}

async function cancel() {
  await creditReport.cancel()
}

async function confirmClear() {
  if (clearing.value) return
  clearing.value = true
  try {
    await creditReport.clearSnapshot()
    report.value = null
    warnings.value = []
    activeRootId.value = ''
    Object.keys(expandedIds).forEach(key => { delete expandedIds[key] })
    confirmClearOpen.value = false
    status.value = '本地学业记录已清除'
  } catch (reason) {
    error.value = reason instanceof Error ? reason.message : String(reason)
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
    for (let i = 0; i < node.children.length; i += 1) walk(node.children[i])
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
    for (let i = 0; i < node.children.length; i += 1) {
      if (expandPath(node.children[i])) {
        expandedIds[node.id] = true
        return true
      }
    }
    return false
  }
  expandPath(root)
  const el = document.getElementById('m-ap-tree-card')
  if (el) el.scrollIntoView({ behavior: 'smooth', block: 'start' })
}
</script>

<template>
  <section class="subpage m-ap-page">
    <MobileTopBar title="学分修读情况" back-label="返回工具箱" :back-disabled="running" @back="emit('back')" />
    <div class="page">
      <p class="page-lead">直连教务「学生学业情况查询」（N105515），加密保存在本机以便离线查看。</p>

      <section class="card m-ap-control">
        <h2><BookOpenCheck />数据同步</h2>
        <div class="field-label">采集通道</div>
        <div class="segments">
          <button type="button" :class="{ active: channel === 'auto' }" :disabled="running" @click="channel = 'auto'">
            快速接口（默认）
          </button>
          <button type="button" :class="{ active: channel === 'webview' }" :disabled="running" @click="channel = 'webview'">
            教务浏览器
          </button>
        </div>
        <p class="m-ap-privacy">
          <ShieldCheck />
          {{
            channel === 'auto'
              ? '优先复用本地加密登录态直连后台接口，异常或未登录时自动跳转。学号、姓名与原始页面仅在内存解析后丢弃。'
              : '将在独立受限浏览器中完成登录并单页采集，学号、姓名与原始页面不会落盘。'
          }}
        </p>

        <button v-if="!running" type="button" class="primary" :disabled="!nativeAndroid || gradeBusy" @click="start">
          <RefreshCw />{{ report ? '更新最新数据' : '获取学业情况' }}
        </button>
        <button v-else type="button" class="secondary danger" @click="cancel">取消采集</button>
        <button
          v-if="report && !running"
          type="button"
          class="secondary danger"
          @click="confirmClearOpen = true"
        >
          <Trash2 />清除本地记录
        </button>

        <p v-if="!nativeAndroid" class="m-ap-note">请在 Android 应用中登录教务并获取学业情况。</p>
        <p v-else-if="gradeBusy" class="m-ap-note">请先完成或取消分项成绩导出任务。</p>
        <div v-if="running || (status && status !== '准备就绪')" class="m-ap-status-box" role="status">
          <div class="school-progress-head">
            <span class="m-ap-note">{{ status }}</span>
            <em v-if="running && activeChannelLabel" class="school-channel-badge" :data-channel="activeChannel">{{ activeChannelLabel }}</em>
          </div>
          <small v-if="running && stepLabel" class="m-ap-note">{{ stepLabel }}</small>
          <progress v-if="running && stepPercent !== null" class="school-progress-track" :value="stepPercent" max="100" />
        </div>
        <p v-if="error" role="alert" class="m-ap-error">{{ error }}</p>
      </section>

      <section v-if="!report && !running && !loadingSnapshot" class="card m-ap-empty">
        <GraduationCap :size="30" />
        <strong>还没有本地学业进度快照</strong>
        <p>连接校园网或 VPN 后点击上方「获取学业情况」，即可查看完整培养方案树、在修学分与选课建议。</p>
      </section>

      <template v-if="report">
        <p v-for="warning in warnings" :key="warning" class="m-ap-warning" role="status">{{ warning }}</p>

        <div v-if="report.roots.length > 1" class="m-ap-roots">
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

        <!-- 第 1 层：总览卡 -->
        <section class="card m-ap-overview">
          <div class="m-ap-overview-head">
            <span class="eyebrow">{{ primaryRootLabel }}</span>
            <span class="m-ap-badge" :data-status="report.totalRemainingCredits <= 0 ? 'met' : 'unmet'">
              {{ report.totalRemainingCredits <= 0 ? '总学分已修满' : `差 ${formatCredit(report.totalRemainingCredits)} 学分` }}
            </span>
          </div>
          <strong class="m-ap-total">
            {{ formatCredit(report.totalEarnedCredits) }}
            <small>/ {{ formatCredit(report.totalRequiredCredits) }} 学分</small>
          </strong>
          <progress :value="report.progressPercent" max="100" :aria-label="`已获进度 ${report.progressPercent}%`" />
          <div class="m-ap-stat-grid">
            <div>
              <span>在修（不计入已获）</span>
              <strong>{{ formatCredit(report.totalInProgressCredits) }}</strong>
            </div>
            <div>
              <span>计入在修后仍需</span>
              <strong>{{ formatCredit(report.totalRemainingAfterInProgress) }}</strong>
            </div>
            <div v-if="report.summaryCounts?.planTotal != null">
              <span>计划内已通过</span>
              <strong>{{ report.summaryCounts.planPassed ?? 0 }} / {{ report.summaryCounts.planTotal }} 门</strong>
            </div>
            <div v-if="report.summaryCounts?.planFailed != null">
              <span>未通过 / 未修</span>
              <strong>{{ report.summaryCounts.planFailed ?? 0 }} / {{ report.summaryCounts.planUntaken ?? 0 }} 门</strong>
            </div>
          </div>
          <p v-if="timestampLabel" class="m-ap-note">{{ timestampLabel }}</p>
        </section>

        <!-- 第 2 层：待完成焦点与公选建议 -->
        <section v-if="report.failedCourses.length || report.outsideFailedCourses.length" class="card m-ap-danger">
          <h2><AlertTriangle />未通过课程预警（{{ report.failedCourses.length + report.outsideFailedCourses.length }}）</h2>
          <ul class="m-ap-alert-list">
            <li v-for="(item, idx) in report.failedCourses" :key="`pf-${item.course.code}-${idx}`">
              <div>
                <strong>{{ item.course.name }}</strong>
                <small>{{ item.path.slice(1).join(' / ') || item.path[0] }} · {{ formatCredit(item.course.credit) }} 学分</small>
              </div>
              <em>{{ item.course.score || '未通过' }}</em>
            </li>
            <li v-for="(course, idx) in report.outsideFailedCourses" :key="`of-${course.code}-${idx}`">
              <div>
                <strong>{{ course.name }}</strong>
                <small>计划外课程 · {{ formatCredit(course.credit) }} 学分</small>
              </div>
              <em>{{ course.score || '未通过' }}</em>
            </li>
          </ul>
        </section>

        <section v-if="report.generalElective" class="card m-ap-ge">
          <div class="m-ap-ge-top">
            <h2><Compass />{{ report.generalElective.label }}</h2>
            <span class="m-ap-badge" :data-status="report.generalElective.status">
              {{ report.generalElective.statusLabel }}
            </span>
          </div>
          <p class="m-ap-note">
            已获 {{ formatCredit(report.generalElective.earnedCredits) }} / {{ formatCredit(report.generalElective.requiredCredits) }} 学分
            <template v-if="report.generalElective.inProgressCredits > 0">
              · 在修 {{ formatCredit(report.generalElective.inProgressCredits) }}
            </template>
          </p>

          <div class="m-ap-ge-list">
            <div v-for="mod in report.generalElective.modules" :key="mod.id" class="m-ap-ge-mod" :data-status="mod.status">
              <div class="m-ap-ge-mod-head">
                <strong>{{ mod.label }}</strong>
                <span class="m-ap-badge" :data-status="mod.status">{{ mod.statusLabel }}</span>
              </div>
              <small>
                {{ formatCredit(mod.earnedCredits) }} / {{ formatCredit(mod.requiredCredits) }} 学分
                <template v-if="mod.inProgressCredits > 0"> · 在修 {{ formatCredit(mod.inProgressCredits) }}</template>
              </small>
              <div v-if="mod.courseGroups.length" class="m-ap-group-wrap">
                <span v-for="group in mod.courseGroups" :key="group" class="m-ap-group-chip">{{ group }}</span>
              </div>
              <ul v-if="mod.children.length" class="m-ap-ge-subs">
                <li v-for="sub in mod.children" :key="sub.id">
                  {{ sub.label }} {{ formatCredit(sub.earnedCredits) }}/{{ formatCredit(sub.requiredCredits) }}
                  <span v-if="sub.courseGroups.length">（{{ sub.courseGroups.join('、') }}）</span>
                </li>
              </ul>
            </div>
          </div>

          <div v-if="report.generalElective.recommendations.length" class="m-ap-recs">
            <h3>官方课程组选课建议</h3>
            <article v-for="rec in report.generalElective.recommendations" :key="rec.key">
              <strong>{{ rec.label }} · 需 {{ formatCredit(rec.credit) }} 学分</strong>
              <p>{{ rec.detail }}</p>
            </article>
          </div>
          <p v-else-if="report.generalElective.status === 'met' || report.generalElective.status === 'exceeded'" class="m-ap-ok">
            <Check :size="15" />综合素质选修课及全部子模块均已达标。
          </p>
        </section>

        <section v-if="report.unmetNodes.length" class="card">
          <h2><GraduationCap />未达标模块速览（{{ report.unmetNodes.length }}）</h2>
          <div class="m-ap-unmet-wrap">
            <button
              v-for="item in report.unmetNodes"
              :key="item.id"
              type="button"
              class="m-ap-unmet-chip"
              :data-status="item.status"
              @click="jumpToNode(item.id)"
            >
              <strong>{{ item.label }}</strong>
              <small>{{ item.status === 'children_unmet' ? '节点未过' : `差 ${formatCredit(item.gapCredits)} 学分` }}</small>
            </button>
          </div>
        </section>

        <!-- 第 3 层：培养方案完整树 -->
        <section id="m-ap-tree-card" class="card m-ap-tree-card">
          <div class="m-ap-tree-head">
            <h2>培养方案完整树</h2>
            <div class="m-ap-tree-btns">
              <button type="button" @click="expandAll">展开全部</button>
              <button type="button" @click="collapseAll">收起全部</button>
            </div>
          </div>

          <label class="m-ap-search">
            <Search :size="15" />
            <input v-model="query" type="text" placeholder="搜索课程名、代码、模块或课程组…" />
          </label>

          <div class="m-ap-filters">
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

          <AcademicTreeNode
            v-if="filteredTree"
            :node="filteredTree"
            :expanded-ids="expandedIds"
            :force-expand="forceExpand"
            @toggle="toggleNode"
          />
          <p v-else class="m-ap-note">没有符合当前筛选条件的模块或课程。</p>
        </section>

        <!-- 第 4 层：计划外课程与创新创业折叠区 -->
        <section class="card m-ap-collapse">
          <button type="button" class="m-ap-collapse-btn" @click="showOutside = !showOutside">
            <span>计划外「其他课程」（{{ report.outsideCourses.length }} 门）</span>
            <ChevronUp v-if="showOutside" :size="17" />
            <ChevronDown v-else :size="17" />
          </button>
          <ul v-if="showOutside" class="m-ap-extra-list">
            <li v-for="(course, idx) in report.outsideCourses" :key="`out-${course.code}-${idx}`">
              <div>
                <strong>{{ course.name }}</strong>
                <small>{{ formatCredit(course.credit) }} 学分<template v-if="course.termLabel"> · {{ course.termLabel }}</template></small>
              </div>
              <em :data-status="course.status">{{ course.statusLabel }}</em>
            </li>
            <li v-if="!report.outsideCourses.length" class="m-ap-note">暂无计划外课程记录。</li>
          </ul>
        </section>

        <section class="card m-ap-collapse">
          <button type="button" class="m-ap-collapse-btn" @click="showInnovation = !showInnovation">
            <span>创新创业情况（{{ report.innovationItems.length }} 项）</span>
            <ChevronUp v-if="showInnovation" :size="17" />
            <ChevronDown v-else :size="17" />
          </button>
          <ul v-if="showInnovation" class="m-ap-extra-list">
            <li v-for="(item, idx) in report.innovationItems" :key="`inno-${item.code}-${idx}`">
              <div>
                <strong>{{ item.name }}</strong>
                <small>{{ formatCredit(item.credit) }} 学分<template v-if="item.category"> · {{ item.category }}</template><template v-if="item.termLabel"> · {{ item.termLabel }}</template></small>
              </div>
              <em :data-status="item.status">{{ item.score || item.statusLabel }}</em>
            </li>
            <li v-if="!report.innovationItems.length" class="m-ap-note">暂无创新创业学分记录。</li>
          </ul>
        </section>
      </template>
    </div>

    <BottomSheet title="清除本地学业记录" :open="confirmClearOpen" @close="!clearing && (confirmClearOpen = false)">
      <p class="m-ap-sheet-text">清除后将删除本机加密保存的培养方案与学业进度快照，不影响教务系统原始数据与已保存课表。</p>
      <template #footer>
        <button type="button" class="secondary danger" :disabled="clearing" @click="confirmClear">
          {{ clearing ? '正在清除…' : '确认清除' }}
        </button>
        <button type="button" class="secondary" :disabled="clearing" @click="confirmClearOpen = false">取消</button>
      </template>
    </BottomSheet>
  </section>
</template>

<style scoped>
.m-ap-page .card{display:block;margin-bottom:14px}
.m-ap-page h2{display:flex;align-items:center;margin:0 0 12px;font-size:16px;color:var(--text)}
.m-ap-page h2 svg{width:18px;height:18px;margin-right:7px;color:var(--primary);flex:none}
.m-ap-privacy{font-size:12px;line-height:1.6;color:var(--muted);margin:8px 0 14px}
.m-ap-privacy svg{width:14px;height:14px;vertical-align:middle;margin-right:4px;color:var(--primary)}
.m-ap-note{font-size:12px;line-height:1.55;color:var(--muted);margin:8px 0 0}
.m-ap-status-box{display:grid;row-gap:6px;margin-top:12px}
.m-ap-error{margin:10px 0 0;padding:10px 12px;border:1px solid var(--red-line);border-radius:11px;background:var(--red-soft);color:var(--red);font-size:12px;line-height:1.55}
.m-ap-warning{margin:0 0 12px;padding:11px 13px;border:1px solid var(--amber-line);border-radius:12px;background:var(--amber-soft);color:var(--amber);font-size:12px;line-height:1.55}
.m-ap-empty{text-align:center;padding:28px 18px;color:var(--muted)}
.m-ap-empty svg{color:var(--primary);margin-bottom:8px}
.m-ap-empty strong{display:block;font-size:15px;color:var(--text)}
.m-ap-empty p{margin:8px 0 0;font-size:12px;line-height:1.6}
.m-ap-roots{display:block;margin-bottom:12px}
.m-ap-roots button{margin:0 8px 6px 0;padding:6px 14px;border:1px solid var(--line-strong);border-radius:99px;background:var(--surface);color:var(--muted);font-size:12px;font-weight:600}
.m-ap-roots button.active{border-color:var(--primary);background:var(--primary-soft);color:var(--primary)}
.m-ap-overview-head{display:grid;grid-template-columns:minmax(0,1fr) auto;align-items:center;column-gap:8px}
.m-ap-total{display:block;margin:8px 0 14px;font-size:36px;letter-spacing:-1px;color:var(--primary);font-variant-numeric:tabular-nums}
.m-ap-total small{font-size:14px;letter-spacing:0;color:var(--muted);font-weight:400}
.m-ap-overview progress{width:100%;height:9px;accent-color:var(--primary-btn)}
.m-ap-stat-grid{display:grid;grid-template-columns:1fr 1fr;gap:8px;margin-top:14px}
.m-ap-stat-grid>div{padding:10px;border:1px solid var(--line);border-radius:11px;background:var(--surface-2)}
.m-ap-stat-grid span{display:block;font-size:11px;color:var(--muted)}
.m-ap-stat-grid strong{display:block;margin-top:3px;font-size:17px;color:var(--text);font-variant-numeric:tabular-nums}
.m-ap-badge{display:inline-block;padding:3px 9px;border-radius:99px;background:var(--surface-2);color:var(--muted);font-size:11px;font-weight:700;white-space:nowrap}
.m-ap-badge[data-status="met"],.m-ap-badge[data-status="exceeded"]{background:var(--green-soft);color:var(--green)}
.m-ap-badge[data-status="children_unmet"]{background:var(--amber-soft);color:var(--amber)}
.m-ap-badge[data-status="unmet"]{background:var(--red-soft);color:var(--red)}
.m-ap-danger{border-color:var(--red-line)}
.m-ap-danger h2 svg{color:var(--red)}
.m-ap-alert-list{list-style:none;margin:0;padding:0}
.m-ap-alert-list li{display:grid;grid-template-columns:minmax(0,1fr) auto;align-items:center;column-gap:8px;padding:10px;margin-bottom:6px;border-radius:10px;background:var(--red-soft)}
.m-ap-alert-list strong{display:block;font-size:13px;overflow-wrap:anywhere}
.m-ap-alert-list small{display:block;margin-top:2px;font-size:11px;color:var(--muted)}
.m-ap-alert-list em{padding:2px 8px;border-radius:99px;background:var(--surface);color:var(--red);font-size:11px;font-style:normal;font-weight:700}
.m-ap-ge-top{display:grid;grid-template-columns:minmax(0,1fr) auto;align-items:center;column-gap:8px}
.m-ap-ge-top h2{margin-bottom:0}
.m-ap-ge-list{display:grid;row-gap:8px;margin-top:12px}
.m-ap-ge-mod{padding:10px 12px;border:1px solid var(--line);border-radius:11px;background:var(--surface-2)}
.m-ap-ge-mod[data-status="unmet"],.m-ap-ge-mod[data-status="children_unmet"]{border-color:var(--amber-line)}
.m-ap-ge-mod-head{display:grid;grid-template-columns:minmax(0,1fr) auto;align-items:center;column-gap:8px}
.m-ap-ge-mod strong{font-size:13px}
.m-ap-ge-mod small{display:block;margin-top:3px;font-size:12px;color:var(--muted)}
.m-ap-group-wrap{margin-top:5px}
.m-ap-group-chip{display:inline-block;margin:2px 5px 0 0;padding:2px 8px;border-radius:99px;background:var(--primary-soft);color:var(--primary);font-size:11px;font-weight:600}
.m-ap-ge-subs{margin:6px 0 0;padding-left:16px;font-size:12px;color:var(--muted);line-height:1.7}
.m-ap-recs{margin-top:12px;padding-top:10px;border-top:1px solid var(--line)}
.m-ap-recs h3{margin:0 0 8px;font-size:13px;color:var(--primary)}
.m-ap-recs article{padding:9px 11px;margin-bottom:6px;border-radius:10px;background:var(--primary-soft)}
.m-ap-recs strong{display:block;font-size:13px;color:var(--text)}
.m-ap-recs p{margin:3px 0 0;font-size:12px;color:var(--muted);line-height:1.5}
.m-ap-ok{display:flex;align-items:center;margin:10px 0 0;color:var(--green);font-size:13px;font-weight:600}
.m-ap-ok svg{margin-right:5px}
.m-ap-unmet-wrap{display:block}
.m-ap-unmet-chip{display:inline-block;margin:0 6px 6px 0;padding:7px 11px;border:1px solid var(--line-strong);border-radius:10px;background:var(--surface-2);color:var(--text);text-align:left}
.m-ap-unmet-chip[data-status="unmet"]{border-color:var(--red-line)}
.m-ap-unmet-chip[data-status="children_unmet"]{border-color:var(--amber-line)}
.m-ap-unmet-chip strong,.m-ap-unmet-chip small{display:block}
.m-ap-unmet-chip strong{font-size:12px}
.m-ap-unmet-chip small{margin-top:2px;font-size:11px;color:var(--muted)}
.m-ap-tree-head{display:grid;grid-template-columns:minmax(0,1fr) auto;align-items:center;column-gap:8px;margin-bottom:10px}
.m-ap-tree-head h2{margin:0}
.m-ap-tree-btns button{margin-left:8px;padding:4px 8px;border:0;background:transparent;color:var(--primary);font-size:12px;font-weight:700}
.m-ap-search{display:grid;grid-template-columns:16px minmax(0,1fr);align-items:center;column-gap:8px;padding:8px 11px;margin-bottom:10px;border:1px solid var(--line-strong);border-radius:11px;background:var(--surface-2);color:var(--muted)}
.m-ap-search input{width:100%;border:0;outline:0;background:transparent;color:var(--text);font-size:13px}
.m-ap-filters{display:block;margin-bottom:12px}
.m-ap-filters button{margin:0 6px 6px 0;padding:5px 11px;border:1px solid var(--line);border-radius:99px;background:var(--surface-2);color:var(--muted);font-size:12px;font-weight:600}
.m-ap-filters button.active{border-color:var(--primary);background:var(--primary-soft);color:var(--primary)}
.m-ap-collapse{padding:12px 16px}
.m-ap-collapse-btn{display:grid;grid-template-columns:minmax(0,1fr) auto;align-items:center;width:100%;padding:4px 0;border:0;background:transparent;color:var(--text);font-size:14px;font-weight:700;text-align:left}
.m-ap-extra-list{list-style:none;margin:8px 0 0;padding:0}
.m-ap-extra-list li{display:grid;grid-template-columns:minmax(0,1fr) auto;align-items:center;column-gap:8px;padding:9px 0;border-top:1px solid var(--line)}
.m-ap-extra-list strong{display:block;font-size:13px;overflow-wrap:anywhere}
.m-ap-extra-list small{display:block;margin-top:2px;font-size:11px;color:var(--muted)}
.m-ap-extra-list em{padding:2px 8px;border-radius:99px;background:var(--surface-2);color:var(--muted);font-size:11px;font-style:normal;font-weight:700;white-space:nowrap}
.m-ap-extra-list em[data-status="passed"],.m-ap-extra-list em[data-status="substituted"]{background:var(--green-soft);color:var(--green)}
.m-ap-extra-list em[data-status="failed"]{background:var(--red-soft);color:var(--red)}
.m-ap-extra-list em[data-status="in_progress"]{background:var(--primary-soft);color:var(--primary)}
.m-ap-sheet-text{margin:6px 0 12px;font-size:13px;line-height:1.6;color:var(--muted)}
</style>
