<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { BookOpenCheck, Play, RotateCcw, Save, ShieldCheck } from 'lucide-vue-next'
import { defaultCreditRules, normalizeCreditRules, parseCreditPlan, summarizeCredits } from '@lumatile/academic-core'
import type { ActiveSchoolChannel, SchoolFetchChannel } from '@lumatile/contracts'
import { creditReport } from './creditReport'
import { channelLabel, keepLoginState, schoolFetchChannel, stepProgress } from './schoolPreferences'
import MobileTopBar from './MobileTopBar.vue'

defineProps<{ nativeAndroid: boolean; gradeBusy: boolean }>()
const emit = defineEmits<{ back: [] }>()
const storageKey = 'lumatileCreditRules'
function loadRules() {
  try { return normalizeCreditRules(JSON.parse(localStorage.getItem(storageKey) || 'null')) }
  catch { return defaultCreditRules() }
}
const rules = ref(loadRules())
const channel = ref<SchoolFetchChannel>(schoolFetchChannel.value)
const activeChannel = ref<ActiveSchoolChannel | ''>('')
const currentStep = ref(0)
const totalSteps = ref(0)
const running = ref(false), error = ref(''), status = ref('确认专业类型，然后开始统计')
const report = ref<ReturnType<typeof summarizeCredits> | null>(null)
const warnings = ref<string[]>([])
const modules = computed(() => report.value?.modules.filter(module => module.required > 0 || module.earned > 0 || module.in_progress > 0) || [])
const percent = computed(() => report.value ? Math.min(100, Math.round(report.value.total_earned / report.value.total_required * 100)) : 0)
const activeChannelLabel = computed(() => channelLabel(activeChannel.value))
const stepLabel = computed(() => totalSteps.value > 0 && currentStep.value > 0 ? `第 ${currentStep.value}/${totalSteps.value} 步` : '')
const stepPercent = computed(() => stepProgress(currentStep.value, totalSteps.value))
const display = (value: number) => Number(value.toFixed(2))
let eventListener: { remove: () => Promise<void> } | undefined
let disposed = false

watch(schoolFetchChannel, value => {
  if (!running.value) channel.value = value
})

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
})
onBeforeUnmount(() => {
  disposed = true
  void eventListener?.remove()
})

function saveRules() {
  error.value = ''
  const requirements = [rules.value.total_required, ...rules.value.modules.map(module => module.required)]
  if (requirements.some(value => typeof value !== 'number' || !Number.isFinite(value) || value < 0) || rules.value.total_required <= 0) {
    error.value = '请输入有效学分：总要求须大于 0，模块要求不能为负数。'; return false
  }
  try {
    const normalized = normalizeCreditRules(rules.value)
    localStorage.setItem(storageKey, JSON.stringify(normalized))
    rules.value = normalized
    status.value = '学分要求已保存，下次统计时使用'
    return true
  } catch { error.value = '学分要求保存失败，请检查设备存储后重试。'; return false }
}
function resetRules() { rules.value = defaultCreditRules(); saveRules() }
function setMajor(value: boolean) { rules.value.art_major = value; saveRules() }
async function start() {
  if (!saveRules()) return
  running.value = true
  report.value = null
  warnings.value = []
  activeChannel.value = channel.value === 'webview' ? 'webview' : 'api'
  currentStep.value = 0
  totalSteps.value = channel.value === 'webview' ? 0 : 5
  status.value = channel.value === 'webview' ? '正在打开教务浏览器…' : '正在准备快速接口统计…'
  try {
    const { capture } = await creditReport.start({ keepLoginState: keepLoginState.value, channel: channel.value })
    if (!capture) { status.value = '统计已取消，可重新开始'; return }
    if (!Array.isArray(capture.items) || capture.items.some(item => !item || typeof item !== 'object' || Array.isArray(item)) || typeof capture.html !== 'string' || !capture.course_map || typeof capture.course_map !== 'object') throw Error('学分数据格式无效，请重新统计')
    const plan = parseCreditPlan(capture.html)
    if (plan) plan.course_map = Object.fromEntries(Object.entries(plan.node_ids).map(([key, id]) => {
      const courses = capture.course_map[id] || []
      if (!Array.isArray(courses) || courses.some(course => typeof course?.code !== 'string' || typeof course?.name !== 'string')) throw Error('课程映射格式无效，请重新统计')
      return [key, courses]
    }))
    warnings.value = Array.isArray(capture.warnings) ? capture.warnings.filter(item => typeof item === 'string') : []
    if (!plan && !warnings.value.length) warnings.value.push('未找到综合素质选修课培养方案，使用内置 24/25 级要求与已保存的调整值。')
    report.value = summarizeCredits(capture.items, rules.value, plan)
    status.value = '统计完成'
  } catch (reason) { error.value = reason instanceof Error ? reason.message : String(reason); status.value = '统计失败，请重试' }
  finally {
    running.value = false
    currentStep.value = 0
    totalSteps.value = 0
  }
}
async function cancel() {
  await creditReport.cancel()
}
</script>

<template>
  <section class="subpage credit-page">
    <MobileTopBar title="学分修读情况" back-label="返回工具箱" :back-disabled="running" @back="emit('back')" />
    <div class="page">
    <p class="page-lead">对照培养方案，核对综合素质选修课的已修、在修学分与各模块要求。</p>
    <section class="card credit-settings">
      <h2><BookOpenCheck />统计设置</h2>
      <div class="credit-major" role="group" aria-label="专业类型">
        <button v-for="option in [{ value: false, label: '非艺术类专业', hint: '须修公共艺术 2 学分' }, { value: true, label: '艺术类专业', hint: '公共艺术要求豁免' }]" :key="String(option.value)" :aria-pressed="rules.art_major === option.value" :disabled="running" @click="setMajor(option.value)"><strong>{{ option.label }}</strong><small>{{ option.hint }}</small></button>
      </div>
      <details class="credit-rules">
        <summary>学分要求调整<small>培养方案要求与本地要求取较高值</small></summary>
        <label><span>综合素质选修课总要求</span><input v-model.number="rules.total_required" type="number" min="0.5" step="0.5" :disabled="running" /></label>
        <label v-for="module in rules.modules" :key="module.key"><span>{{ module.label }}</span><input v-model.number="module.required" type="number" min="0" step="0.5" :disabled="running" /></label>
        <div class="credit-actions"><button class="secondary" :disabled="running" @click="resetRules"><RotateCcw />恢复默认</button><button class="secondary" :disabled="running" @click="saveRules"><Save />保存要求</button></div>
      </details>
      <div class="field-label credit-channel-label">采集通道</div>
      <div class="segments">
        <button type="button" :class="{ active: channel === 'auto' }" :disabled="running" @click="channel = 'auto'">快速接口（默认）</button>
        <button type="button" :class="{ active: channel === 'webview' }" :disabled="running" @click="channel = 'webview'">教务浏览器</button>
      </div>
      <p class="credit-privacy"><ShieldCheck />{{ channel === 'auto' ? '优先复用本地加密登录态直连后台接口，缺登录态时自动打开登录页，异常自动回退浏览器。数据仅在本机处理，不回传个人身份字段。' : '请连接校园网或学校 VPN，登录在学校原始页面完成，数据仅在本机处理。' }}</p>
      <button v-if="!running" class="primary" :disabled="!nativeAndroid || gradeBusy" @click="start"><Play />{{ report ? '重新统计' : '开始统计' }}</button>
      <button v-else class="secondary danger" @click="cancel">取消统计</button>
      <p v-if="!nativeAndroid" class="credit-note">请在 Android 应用中登录教务并统计。</p>
      <p v-else-if="gradeBusy" class="credit-note">请先完成或取消分项成绩导出任务。</p>
      <div v-if="running || status" class="credit-status-box" role="status">
        <div class="school-progress-head">
          <span class="credit-note">{{ status }}</span>
          <em v-if="running && activeChannelLabel" class="school-channel-badge" :data-channel="activeChannel">{{ activeChannelLabel }}</em>
        </div>
        <small v-if="running && stepLabel" class="credit-note">{{ stepLabel }}</small>
        <progress v-if="running && stepPercent !== null" class="school-progress-track" :value="stepPercent" max="100" />
      </div>
      <p v-if="error" role="alert" class="error">{{ error }}</p>
    </section>
    <template v-if="report">
      <p v-for="warning in warnings" :key="warning" class="credit-warning" role="status">{{ warning }}</p>
      <section class="card credit-overview">
        <span class="eyebrow">综合素质选修课</span><strong class="credit-total">{{ display(report.total_earned) }}<small> / {{ display(report.total_required) }} 学分</small></strong>
        <progress :value="percent" max="100" :aria-label="`已修进度 ${percent}%`" />
        <div class="credit-facts"><span>在修 <strong>{{ display(report.total_in_progress) }}</strong></span><span>还差 <strong>{{ display(report.total_gap) }}</strong></span></div>
        <p class="credit-note">{{ report.source === 'plan' ? '按培养方案与本地要求核对' : '使用内置 24/25 级模板与本地要求' }} · 在修学分不计入已修</p>
      </section>
      <section class="card credit-result"><h2>{{ report.unfulfilled.length ? '未修读完的项目' : '全部最低学分要求已满足' }}</h2><p v-for="item in report.unfulfilled" :key="item">{{ item }}</p></section>
      <section v-if="report.recommendations.length" class="card credit-result"><h2>推荐选课方向</h2><article v-for="rec in report.recommendations" :key="rec.key"><strong>{{ rec.label }} · {{ display(rec.credit) }} 学分</strong><p>{{ rec.detail }}</p></article><small>建议尽早选修，以学校最新选课通知为准。</small></section>
      <section v-for="module in modules" :key="module.key" class="card credit-module">
        <h2>{{ module.label }}</h2><p>已修 {{ display(module.earned) }} / {{ display(module.required) }} 学分<span v-if="module.in_progress"> · 在修 {{ display(module.in_progress) }}</span></p>
        <strong class="credit-badge" :data-satisfied="module.satisfied">{{ module.art_only && report.art_major ? '艺术类专业豁免' : module.required === 0 ? '计入总学分' : module.satisfied ? '已满足' : module.gap > 0 ? `还差 ${display(module.gap)} 学分` : '子类要求尚未满足' }}</strong>
        <ul v-if="module.subs.length && !(module.art_only && report.art_major)" class="credit-subs"><li v-for="sub in module.subs" :key="sub.key">{{ sub.label }} {{ display(sub.earned) }}/{{ display(sub.required) }}<span v-if="sub.in_progress">（在修 {{ display(sub.in_progress) }}）</span></li></ul>
        <details><summary>认定课程（{{ module.courses.length }}）</summary><ul class="credit-courses"><li v-for="(course, index) in module.courses" :key="index"><strong>{{ course.name }}</strong><span>{{ course.term }} · {{ course.credit }} 学分 · {{ course.state === 'passed' ? `成绩 ${course.score}` : course.state === 'in_progress' ? '在修' : '未通过' }}</span></li><li v-if="!module.courses.length">暂无匹配课程</li></ul></details>
      </section>
      <details v-for="group in [{ label: '其他公选课（计入总学分）', courses: report.extra_elective }, { label: '未归类课程（不计入以上模块）', courses: report.unmatched }]" :key="group.label" class="card credit-result"><summary>{{ group.label }} · {{ group.courses.length }} 门</summary><ul class="credit-courses"><li v-for="(course, index) in group.courses" :key="index"><strong>{{ course.name }}</strong><span>{{ course.term }} · {{ course.credit }} 学分 · {{ course.state === 'passed' ? `成绩 ${course.score}` : course.state === 'in_progress' ? '在修' : '未通过' }}</span></li></ul></details>
    </template>
    </div>
  </section>
</template>

<style scoped>
.credit-page .card{display:block;margin-bottom:14px}
.credit-page h2{display:flex;align-items:center;margin:0 0 14px;font-size:16px;color:var(--text)}
.credit-page h2 svg{width:19px;height:19px;margin-right:8px;color:var(--primary)}
.credit-major{display:grid;grid-template-columns:1fr 1fr;gap:10px}
.credit-major button{padding:12px 8px;border:1px solid var(--line-strong);border-radius:12px;background:var(--surface-2);color:var(--text)}
.credit-major button[aria-pressed=true]{border-color:var(--primary);color:var(--primary);background:var(--primary-soft)}
.credit-major strong,.credit-major small{display:block}
.credit-major strong{font-size:14px}
.credit-major small{margin-top:5px;font-size:11px;color:var(--muted)}
.credit-major button[aria-pressed=true] small{color:var(--primary);opacity:.88}
.credit-rules{margin-top:16px}
.credit-channel-label{margin-top:16px}
.credit-page summary{padding:10px 0;cursor:pointer;font-size:13px;font-weight:700;color:var(--text)}
.credit-rules summary small{display:block;margin-top:4px;color:var(--muted);font-weight:400}
.credit-rules label{display:grid;grid-template-columns:minmax(0,1fr) 80px;align-items:center;gap:10px;margin:12px 0;font-size:13px}
.credit-rules input{width:100%;padding:9px 10px;border:1px solid var(--line-strong);border-radius:9px;background:var(--surface-2);color:var(--text);font:inherit}
.credit-actions{display:grid;grid-template-columns:1fr 1fr;gap:10px}
.credit-actions .secondary{margin:0}
.credit-privacy{font-size:12px;line-height:1.65;color:var(--muted);margin:10px 0 16px}
.credit-privacy svg{width:15px;height:15px;vertical-align:middle;margin-right:5px;color:var(--primary)}
.credit-status-box{display:flex;flex-direction:column;gap:6px;margin-top:12px}
.credit-note{font-size:12px;line-height:1.6;color:var(--muted);margin:0}
.credit-page .error{padding:11px 12px;border:1px solid var(--red-line);border-radius:12px;background:var(--red-soft);color:var(--red);font-size:12px;line-height:1.55}
.credit-warning{padding:12px 14px;border:1px solid var(--amber-line);border-radius:12px;background:var(--amber-soft);color:var(--amber);font-size:13px;line-height:1.6}
.credit-total{display:block;margin:8px 0 16px;font-size:40px;letter-spacing:-1px;color:var(--primary);font-variant-numeric:tabular-nums}
.credit-total small{font-size:15px;letter-spacing:0;color:var(--muted);font-weight:400}
.credit-overview progress{width:100%;height:9px;accent-color:var(--primary-btn)}
.credit-facts{display:grid;grid-template-columns:1fr 1fr;margin-top:14px;font-size:13px;color:var(--muted)}
.credit-facts strong{margin-left:6px;font-size:21px;color:var(--primary)}
.credit-result p,.credit-module p{font-size:13px;line-height:1.65;color:var(--text)}
.credit-result article{padding:12px 0;border-top:1px solid var(--line);font-size:14px}
.credit-result article p{margin-bottom:0;color:var(--muted)}
.credit-result>small{color:var(--muted);font-size:11px}
.credit-badge{display:inline-block;padding:5px 10px;border-radius:8px;background:var(--amber-soft);color:var(--amber);font-size:12px}
.credit-badge[data-satisfied=true]{background:var(--green-soft);color:var(--green)}
.credit-subs{padding-left:18px;font-size:12px;line-height:1.9;color:var(--muted)}
.credit-courses{list-style:none;padding:0;margin:0}
.credit-courses li{padding:11px 0;border-top:1px solid var(--line);font-size:13px;overflow-wrap:anywhere}
.credit-courses strong,.credit-courses span{display:block}
.credit-courses span{margin-top:4px;color:var(--muted);font-size:12px;line-height:1.55}
</style>
