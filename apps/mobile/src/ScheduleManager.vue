<script setup lang="ts">
import { computed, ref } from 'vue'
import { ArrowLeft, BookOpen, CalendarDays, CalendarOff, ChevronRight, Clock3, Plus, Trash2 } from 'lucide-vue-next'
import type { AcademicCalendarModuleData, ScheduleBook, ScheduleCourse } from '@lumatile/contracts'
import { calendarEventsForSchedule, validateSchedule } from '@lumatile/academic-core'

const props = defineProps<{ book: ScheduleBook; initialTab: 'courses' | 'settings'; saveError?: string; academicCalendar?: AcademicCalendarModuleData | null }>()
const emit = defineEmits<{ close: []; add: []; edit: [course: ScheduleCourse]; saved: [book: ScheduleBook]; deleteBook: [] }>()
const tab = ref(props.initialTab)
const draft = ref<ScheduleBook>({
  ...JSON.parse(JSON.stringify(props.book)), showOtherWeekCourses: props.book.showOtherWeekCourses !== false,
})
const newOffDate = ref('')
const newOffReason = ref('停课')
const newMakeUpDate = ref('')
const newMakeUpSourceDate = ref('')
const newMakeUpReason = ref('调休补课')
const error = ref('')
const officialTerm = computed(() => props.academicCalendar?.terms.find(
  term => term.academicYear === draft.value.academicYear && term.semester === draft.value.semester,
))
const calendarEvents = computed(() => calendarEventsForSchedule(draft.value, props.academicCalendar))

function pending(course: ScheduleCourse) { return course.meetings.some(meeting => meeting.weekday === null) }
function addNoClassDate() {
  if (!newOffDate.value || draft.value.noClassDates.some(item => item.date === newOffDate.value)) return
  draft.value.noClassDates.push({ date: newOffDate.value, reason: newOffReason.value.trim() || '停课' })
  draft.value.noClassDates.sort((a, b) => a.date.localeCompare(b.date))
  newOffDate.value = ''
  save()
}
function removeNoClassDate(index: number) { draft.value.noClassDates.splice(index, 1); save() }
function addDateOverride() {
  if (!newMakeUpDate.value || !newMakeUpSourceDate.value || newMakeUpDate.value === newMakeUpSourceDate.value) return
  if (!draft.value.dateOverrides) draft.value.dateOverrides = []
  if (draft.value.dateOverrides.some(item => item.date === newMakeUpDate.value)) return
  const reason = newMakeUpReason.value.trim() || '调休补课'
  draft.value.dateOverrides.push({ date: newMakeUpDate.value, sourceDate: newMakeUpSourceDate.value, reason })
  // 原日期停课由 dateOverrides 推导，避免删除调休后留下重复的停课状态。
  // noClassDates 只保存用户手动设置的停课日期。
  draft.value.dateOverrides.sort((a, b) => a.date.localeCompare(b.date))
  newMakeUpDate.value = ''
  newMakeUpSourceDate.value = ''
  save()
}
function removeDateOverride(index: number) { draft.value.dateOverrides?.splice(index, 1); save() }
function setFollowRemoteCalendar(event: Event) {
  draft.value.followRemoteCalendar = (event.target as HTMLInputElement).checked
  save()
}
function applyOfficialTerm() {
  if (!officialTerm.value) return
  const { startDate, totalWeeks } = officialTerm.value
  Object.assign(draft.value, { startDate, totalWeeks })
  save()
}
function toggleIgnoredDate(date: string) {
  const dates = new Set(draft.value.ignoredCalendarDates)
  if (dates.has(date)) dates.delete(date)
  else dates.add(date)
  draft.value.ignoredCalendarDates = [...dates].sort()
  save()
}
function save() {
  try {
    error.value = ''
    validateSchedule(draft.value)
    emit('saved', JSON.parse(JSON.stringify({ ...draft.value, updatedAt: new Date().toISOString() })))
  } catch (reason) { error.value = reason instanceof Error ? reason.message : String(reason) }
}
</script>

<template>
  <section class="manager-page">
    <header><button @click="emit('close')"><ArrowLeft /></button><h1>课表管理</h1><span /></header>
    <div class="tabs"><button :class="{ active: tab === 'courses' }" @click="tab = 'courses'">课程</button><button :class="{ active: tab === 'settings' }" @click="tab = 'settings'">设置</button></div>
    <main v-if="tab === 'courses'">
      <button class="primary add-course" @click="emit('add')"><Plus />添加课程</button>
      <div v-if="!book.courses.length" class="manager-empty"><BookOpen /><strong>暂无课程</strong><span>可以手工添加，或回到课表页从教务文件导入。</span></div>
      <button v-for="course in book.courses" :key="course.id" class="course-row" @click="emit('edit', course)">
        <i :style="{ background: course.color }" /><span><strong>{{ course.name }}</strong><small>{{ course.teachers.join('、') || '教师待定' }} · {{ course.meetings.length }} 个时段</small></span><em v-if="pending(course)">待安排</em><ChevronRight />
      </button>
    </main>
    <main v-else>
      <p v-if="error || saveError" class="form-error" role="alert">{{ error || saveError }}</p>
      <section class="settings-group">
        <h2>学期</h2>
        <div class="settings-card">
          <label><span>课表名称</span><input v-model="draft.name" @change="save" /></label>
          <label><span>开学日期</span><input v-model="draft.startDate" type="date" @change="save" /></label>
          <label><span>学期周数</span><input v-model.number="draft.totalWeeks" type="number" min="1" max="30" @change="save" /></label>
          <label><span>周末显示</span><select v-model="draft.weekendMode" @change="save"><option value="auto">有课时显示</option><option value="show">始终显示</option><option value="hide">始终隐藏</option></select></label>
          <label><span>非本周课程</span><select v-model="draft.showOtherWeekCourses" @change="save"><option :value="true">空闲时显示</option><option :value="false">不显示</option></select></label>
        </div>
      </section>
      <section class="settings-group">
        <h2><CalendarDays />官方校历</h2>
        <div class="settings-card">
          <label class="calendar-switch">
            <span>应用官方校历（放假与调休）</span>
            <input type="checkbox" role="switch" :checked="draft.followRemoteCalendar !== false" @change="setFollowRemoteCalendar" />
          </label>
          <div v-if="officialTerm" class="calendar-term-row">
            <span>官方学期 {{ officialTerm.startDate }} 至 {{ officialTerm.endDate }} · {{ officialTerm.totalWeeks }} 周</span>
            <button
              v-if="officialTerm.startDate !== draft.startDate || officialTerm.totalWeeks !== draft.totalWeeks"
              type="button" class="secondary" @click="applyOfficialTerm"
            >一键应用官方开学日期与周数</button>
          </div>
        </div>
        <p v-if="!academicCalendar" class="setting-hint">暂无可用的官方校历。</p>
        <p v-else-if="!calendarEvents.length" class="setting-hint">当前课表范围内暂无官方放假或调休。</p>
        <template v-else>
          <p class="setting-hint">手工设置优先。忽略补课日会解除这次补课对原日期的自动停课。</p>
          <div v-for="event in calendarEvents" :key="event.date" class="off-row calendar-event">
            <span>
              <strong>{{ event.date }}</strong>
              <small v-for="(holiday, index) in event.holidays" :key="index">{{ holiday.name }} · {{ holiday.suspendClasses ? '停课' : '照常上课' }}</small>
              <small v-if="event.adjustment">{{ event.adjustment.label }} · 补 {{ event.adjustment.sourceDate }} 的课</small>
              <small v-for="adjustment in event.movedTo" :key="adjustment.date">原日停课 · 调至 {{ adjustment.date }}</small>
            </span>
            <button type="button" :aria-label="`${draft.ignoredCalendarDates?.includes(event.date) ? '恢复' : '忽略'} ${event.date} 的官方校历`" @click="toggleIgnoredDate(event.date)">
              {{ draft.ignoredCalendarDates?.includes(event.date) ? '恢复' : '忽略' }}
            </button>
          </div>
        </template>
      </section>
      <section class="settings-group">
        <h2><CalendarOff />整天停课</h2>
        <div class="settings-card off-adder"><input v-model="newOffDate" type="date" /><input v-model="newOffReason" placeholder="原因" /><button @click="addNoClassDate"><Plus /></button></div>
        <div v-if="!draft.noClassDates.length" class="setting-hint">尚未设置特殊停课日期</div>
        <div v-for="(item, index) in draft.noClassDates" :key="item.date" class="off-row"><span><strong>{{ item.date }}</strong><small>{{ item.reason }}</small></span><button @click="removeNoClassDate(index)"><Trash2 /></button></div>
      </section>
      <section class="settings-group">
        <h2><CalendarOff />调休/补课</h2>
        <p class="setting-hint">原日期自动停课；删除全部关联调休后恢复，手动设置的停课日期仍保留。补课日仅显示对应日期的课程。</p>
        <div class="settings-card makeup-adder">
          <label><span>实际补课日</span><input v-model="newMakeUpDate" type="date" /></label>
          <label><span>补哪一天的课</span><input v-model="newMakeUpSourceDate" type="date" /></label>
          <label><span>原因</span><input v-model="newMakeUpReason" placeholder="调休补课" /></label>
          <button class="primary" @click="addDateOverride"><Plus />添加调休</button>
        </div>
        <div v-if="!draft.dateOverrides?.length" class="setting-hint">尚未设置调休日期</div>
        <div v-for="(item, index) in draft.dateOverrides" :key="`${item.date}-${item.sourceDate}`" class="off-row"><span><strong>{{ item.date }} ← {{ item.sourceDate }}</strong><small>{{ item.reason }}</small></span><button @click="removeDateOverride(index)"><Trash2 /></button></div>
      </section>
      <section class="settings-group">
        <h2><Clock3 />上课时间</h2>
        <div class="period-list"><label v-for="period in draft.periods" :key="period.period"><strong>{{ period.period }}</strong><input v-model="period.start" type="time" @change="save" /><span>—</span><input v-model="period.end" type="time" @change="save" /></label></div>
      </section>
      <button class="delete-book" @click="emit('deleteBook')"><Trash2 />删除这份课表</button>
    </main>
  </section>
</template>

<style scoped>
.manager-page{position:fixed;z-index:14;top:0;right:0;bottom:0;left:0;overflow:auto;color:var(--text);background:var(--bg)}
.manager-page>header{position:sticky;z-index:3;top:0;display:grid;grid-template-columns:48px 1fr 48px;align-items:center;padding:calc(10px + var(--safe-area-inset-top)) 15px 10px;border-bottom:1px solid var(--line);background:var(--topbar-glass);-webkit-backdrop-filter:blur(14px);backdrop-filter:blur(14px)}
.manager-page>header button{display:grid;place-items:center;width:40px;height:40px;border:0;color:var(--text);background:none}
.manager-page>header svg{width:21px}
.manager-page h1{margin:0;text-align:center;font-size:18px}
.tabs{position:sticky;z-index:3;top:calc(60px + var(--safe-area-inset-top));display:grid;grid-template-columns:1fr 1fr;padding:5px 16px 9px;background:var(--bg)}
.tabs button{padding:10px;border:0;border-bottom:2px solid transparent;color:var(--muted);background:none;font-weight:800}
.tabs button.active{color:var(--primary);border-color:var(--primary)}
.manager-page main{max-width:680px;margin:auto;padding:12px 16px calc(28px + var(--safe-area-inset-bottom))}
.form-error{margin:0 0 12px;padding:11px 13px;border:1px solid var(--red-line);border-radius:12px;color:var(--red);background:var(--red-soft);font-size:13px}
.add-course{margin-bottom:14px}
.course-row{display:grid;width:100%;grid-template-columns:6px 1fr auto auto;align-items:center;gap:12px;margin-bottom:10px;padding:15px;border:1px solid var(--line);border-radius:15px;color:var(--text);background:var(--surface);text-align:left;box-shadow:var(--shadow-sm)}
.course-row i{width:6px;height:38px;border-radius:9px}
.course-row>span{display:flex;min-width:0;flex-direction:column;gap:4px}
.course-row small{overflow:hidden;color:var(--muted);text-overflow:ellipsis;white-space:nowrap}
.course-row em{padding:4px 7px;border-radius:99px;color:var(--amber);background:var(--amber-soft);font-size:10px;font-style:normal}
.course-row>svg{width:18px;color:var(--faint)}
.manager-empty{display:flex;min-height:300px;align-items:center;justify-content:center;flex-direction:column;gap:8px;color:var(--muted);text-align:center}
.manager-empty svg{width:38px}
.manager-empty span{max-width:280px;font-size:12px}
.settings-group{margin-bottom:20px}
.settings-group h2{display:flex;align-items:center;gap:7px;margin:0 3px 8px;color:var(--muted);font-size:12px}
.settings-group h2 svg{width:16px}
.settings-card,.period-list,.off-row{border:1px solid var(--line);border-radius:15px;background:var(--surface);box-shadow:var(--shadow-sm)}
.settings-card label{display:grid;grid-template-columns:105px 1fr;align-items:center;min-height:52px;padding:0 14px;border-bottom:1px solid var(--line);font-size:13px;font-weight:700}
.settings-card label:last-child{border-bottom:0}
.settings-card input,.settings-card select{min-width:0;padding:9px 0;border:0;outline:0;color:var(--text);background:transparent;text-align:right}
.off-adder{display:grid;grid-template-columns:1.2fr 1fr 42px;gap:7px;padding:9px}
.off-adder input{min-width:0;padding:9px 5px;border:1px solid var(--line-strong);border-radius:9px;color:var(--text);background:var(--surface-2)}
.off-adder button,.off-row button{display:grid;place-items:center;border:0;border-radius:9px;color:var(--primary);background:var(--primary-soft)}
.off-adder svg,.off-row svg{width:17px}
.setting-hint{padding:15px;color:var(--muted);font-size:12px;text-align:center}
.off-row{display:flex;align-items:center;margin-top:8px;padding:11px 12px}
.off-row span{display:flex;flex:1;flex-direction:column;gap:3px}
.off-row small{color:var(--muted)}
.off-row button{width:38px;height:38px;color:var(--red);background:var(--red-soft)}
.settings-card .calendar-switch{grid-template-columns:minmax(0,1fr) auto;gap:10px;border-bottom:0}
.calendar-switch input{width:20px;height:20px;margin:0;accent-color:var(--primary-btn)}
.calendar-switch input:focus-visible{outline:2px solid var(--primary);outline-offset:2px}
.calendar-term-row{padding:10px 14px;border-top:1px solid var(--line);color:var(--muted);font-size:12px}
.calendar-term-row .secondary{margin-top:8px}
.calendar-event{gap:8px}
.calendar-event>span{min-width:0;overflow-wrap:anywhere}
.calendar-event button{flex:none;width:auto;min-width:44px;padding:0 10px;color:var(--primary);background:var(--primary-soft);font-size:12px;font-weight:700}
.period-list{overflow:hidden}
.period-list label{display:grid;grid-template-columns:24px minmax(0,1fr) auto minmax(0,1fr);align-items:center;gap:5px;padding:8px 9px;border-bottom:1px solid var(--line)}
.period-list label:last-child{border-bottom:0}
.period-list input{width:100%;max-width:100%;min-width:0;padding:7px 3px;border:1px solid var(--line-strong);border-radius:8px;color:var(--text);background:var(--surface-2)}
.delete-book{display:flex;width:100%;align-items:center;justify-content:center;gap:7px;margin-top:10px;padding:13px;border:0;color:var(--red);background:transparent;font-weight:800}
.delete-book svg{width:18px}
</style>
