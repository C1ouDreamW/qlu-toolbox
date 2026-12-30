<script setup lang="ts">
import { computed, ref } from 'vue'
import { CalendarDays, CalendarOff, ChevronRight, Clock3, Plus, Trash2 } from 'lucide-vue-next'
import BaseModal from '@/components/BaseModal.vue'
import BaseSelect from '@/components/BaseSelect.vue'
import { calendarEventsForSchedule, validateSchedule } from '@lumatile/academic-core'
import type { AcademicCalendarModuleData, ScheduleBook, ScheduleCourse, WeekendMode } from '@lumatile/contracts'

const props = defineProps<{ book: ScheduleBook; initialTab: 'courses' | 'settings'; academicCalendar?: AcademicCalendarModuleData | null }>()
const emit = defineEmits<{
  cancel: []; add: []; edit: [course: ScheduleCourse]; saved: [book: ScheduleBook]; deleteBook: []
}>()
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
const weekendOptions = [
  { value: 'auto', label: '有课时显示' },
  { value: 'show', label: '始终显示' },
  { value: 'hide', label: '始终隐藏' },
]
const otherWeekOptions = [
  { value: 'show', label: '空闲时显示' },
  { value: 'hide', label: '不显示' },
]

function pending(course: ScheduleCourse) { return course.meetings.some(meeting => meeting.weekday === null) }
function save() {
  try {
    error.value = ''
    validateSchedule(draft.value)
    emit('saved', JSON.parse(JSON.stringify({ ...draft.value, updatedAt: new Date().toISOString() })))
  } catch (reason) { error.value = reason instanceof Error ? reason.message : String(reason) }
}
function setWeekendMode(value: string) {
  draft.value.weekendMode = value as WeekendMode
  save()
}
function setShowOtherWeekCourses(value: string) {
  draft.value.showOtherWeekCourses = value === 'show'
  save()
}
function addNoClassDate() {
  if (!newOffDate.value || draft.value.noClassDates.some(item => item.date === newOffDate.value)) return
  draft.value.noClassDates.push({ date: newOffDate.value, reason: newOffReason.value.trim() || '停课' })
  draft.value.noClassDates.sort((left, right) => left.date.localeCompare(right.date))
  newOffDate.value = ''
  save()
}
function removeNoClassDate(index: number) {
  draft.value.noClassDates.splice(index, 1)
  save()
}
function addDateOverride() {
  const date = newMakeUpDate.value
  const sourceDate = newMakeUpSourceDate.value
  if (!date || !sourceDate || date === sourceDate || draft.value.dateOverrides?.some(item => item.date === date)) return
  const overrides = draft.value.dateOverrides ??= []
  overrides.push({ date, sourceDate, reason: newMakeUpReason.value.trim() || '调休补课' })
  overrides.sort((left, right) => left.date.localeCompare(right.date))
  newMakeUpDate.value = ''
  newMakeUpSourceDate.value = ''
  save()
}
function removeDateOverride(index: number) {
  draft.value.dateOverrides?.splice(index, 1)
  save()
}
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
</script>

<template>
  <BaseModal class="modal-wide" title="课表管理" dismissible @close="emit('cancel')">
    <p v-if="error" class="form-error" role="alert">{{ error }}</p>
    <div class="manager-tabs" role="tablist">
      <button type="button" role="tab" :class="{ active: tab === 'courses' }" :aria-selected="tab === 'courses'" @click="tab = 'courses'">课程</button>
      <button type="button" role="tab" :class="{ active: tab === 'settings' }" :aria-selected="tab === 'settings'" @click="tab = 'settings'">课表设置</button>
    </div>

    <div v-if="tab === 'courses'" class="manager-courses">
      <button
        v-for="course in draft.courses" :key="course.id" type="button"
        class="manager-course-row" @click="emit('edit', course)"
      >
        <i :style="{ background: course.color }" />
        <span class="manager-course-main">
          <strong>{{ course.name }}</strong>
          <small>{{ course.teachers.join('、') || '教师待定' }} · {{ course.meetings.length }} 个时段</small>
        </span>
        <em v-if="pending(course)">待安排</em>
        <ChevronRight :size="16" />
      </button>
      <div v-if="!draft.courses.length" class="manager-empty">
        <p>暂无课程。可以手工添加，或稍后从教务文件导入。</p>
      </div>
    </div>

    <div v-else class="manager-settings">
      <section class="settings-group">
        <h2>学期</h2>
        <div class="settings-card">
          <label><span>课表名称</span><input v-model="draft.name" @change="save" /></label>
          <label><span>开学日期</span><input v-model="draft.startDate" type="date" @change="save" /></label>
          <label><span>学期周数</span><input v-model.number="draft.totalWeeks" type="number" min="1" max="30" @change="save" /></label>
          <div class="settings-select-row"><span>周末显示</span>
            <BaseSelect
              :model-value="draft.weekendMode" :options="weekendOptions"
              aria-label="选择周末显示方式" @update:model-value="setWeekendMode"
            />
          </div>
          <div class="settings-select-row"><span>非本周课程</span>
            <BaseSelect
              :model-value="draft.showOtherWeekCourses === false ? 'hide' : 'show'" :options="otherWeekOptions"
              aria-label="选择非本周课程显示方式" @update:model-value="setShowOtherWeekCourses"
            />
          </div>
        </div>
      </section>

      <section class="settings-group">
        <h2><CalendarDays :size="15" /> 官方校历</h2>
        <div class="settings-card">
          <label class="calendar-switch">
            <span>应用官方校历（放假与调休）</span>
            <input type="checkbox" role="switch" :checked="draft.followRemoteCalendar !== false" @change="setFollowRemoteCalendar" />
          </label>
          <div v-if="officialTerm" class="calendar-term-row">
            <span>官方学期 {{ officialTerm.startDate }} 至 {{ officialTerm.endDate }} · {{ officialTerm.totalWeeks }} 周</span>
            <button
              v-if="officialTerm.startDate !== draft.startDate || officialTerm.totalWeeks !== draft.totalWeeks"
              class="secondary-button" type="button" @click="applyOfficialTerm"
            >一键应用官方开学日期与周数</button>
          </div>
        </div>
        <p v-if="!academicCalendar" class="setting-hint">暂无可用的官方校历。</p>
        <p v-else-if="!calendarEvents.length" class="setting-hint">当前课表范围内暂无官方放假或调休。</p>
        <template v-else>
          <p class="setting-hint">手工设置优先。忽略补课日会解除这次补课对原日期的自动停课。</p>
          <div v-for="event in calendarEvents" :key="event.date" class="off-row calendar-event">
            <span class="off-info">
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
        <h2><CalendarOff :size="15" /> 整天停课</h2>
        <div class="off-adder">
          <input v-model="newOffDate" type="date" aria-label="停课日期" />
          <input v-model="newOffReason" placeholder="原因" aria-label="停课原因" />
          <button type="button" aria-label="添加停课日期" @click="addNoClassDate"><Plus :size="16" /></button>
        </div>
        <p v-if="!draft.noClassDates.length" class="setting-hint">尚未设置特殊停课日期</p>
        <div v-for="(item, index) in draft.noClassDates" :key="item.date" class="off-row">
          <span class="off-info"><strong>{{ item.date }}</strong><small>{{ item.reason }}</small></span>
          <button type="button" aria-label="移除停课日期" @click="removeNoClassDate(index)"><Trash2 :size="15" /></button>
        </div>
      </section>

      <section class="settings-group">
        <h2><CalendarOff :size="15" /> 调休/补课</h2>
        <p class="setting-hint">原日期自动停课。删除全部关联调休后恢复，手动设置的停课日期仍保留。补课日仅显示对应日期的课程。</p>
        <div class="settings-card makeup-adder">
          <label><span>实际补课日</span><input v-model="newMakeUpDate" type="date" /></label>
          <label><span>补哪一天的课</span><input v-model="newMakeUpSourceDate" type="date" /></label>
          <label><span>原因</span><input v-model="newMakeUpReason" placeholder="调休补课" /></label>
          <button class="secondary-button" type="button" @click="addDateOverride"><Plus :size="15" /> 添加调休</button>
        </div>
        <p v-if="!draft.dateOverrides?.length" class="setting-hint">尚未设置调休日期</p>
        <div v-for="(item, index) in draft.dateOverrides" :key="`${item.date}-${item.sourceDate}`" class="off-row">
          <span class="off-info"><strong>{{ item.date }} ← {{ item.sourceDate }}</strong><small>{{ item.reason }}</small></span>
          <button type="button" aria-label="移除调休日期" @click="removeDateOverride(index)"><Trash2 :size="15" /></button>
        </div>
      </section>

      <section class="settings-group">
        <h2><Clock3 :size="15" /> 上课时间</h2>
        <div class="period-list">
          <label v-for="period in draft.periods" :key="period.period">
            <strong>第 {{ period.period }} 节</strong>
            <input v-model="period.start" type="time" @change="save" />
            <span>—</span>
            <input v-model="period.end" type="time" @change="save" />
          </label>
        </div>
      </section>
    </div>

    <div class="modal-actions manager-actions">
      <button class="danger-ghost" @click="emit('deleteBook')"><Trash2 :size="15" /> 删除这份课表</button>
      <button class="primary-button" @click="emit('add')"><Plus :size="15" /> 添加课程</button>
    </div>
  </BaseModal>
</template>
