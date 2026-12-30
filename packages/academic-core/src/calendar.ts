import type {
  AcademicCalendarAdjustment,
  AcademicCalendarHoliday,
  AcademicCalendarModuleData,
  NoClassDate,
  ResolvedDefaultTerm,
  ResolvedScheduleDay,
  ResolvedTermSettings,
  ScheduleBook,
  ScheduleDateOverride,
} from '@lumatile/contracts'

export function defaultAcademicYear(now = new Date()): string {
  return String(now.getMonth() >= 7 ? now.getFullYear() : now.getFullYear() - 1)
}

export function resolveDefaultTerm(calendar?: AcademicCalendarModuleData | null, now = new Date()): ResolvedDefaultTerm {
  const fallbackYear = Number(defaultAcademicYear(now))
  const { academicYear, semester } = calendar?.currentTerm ?? {
    academicYear: `${fallbackYear}-${fallbackYear + 1}`,
    semester: now.getMonth() >= 7 ? '1' : '2',
  }
  return {
    academicYear, startYear: Number(academicYear.slice(0, 4)), semester,
    semesterCode: semester === '1' ? '3' : '12', fromRemote: Boolean(calendar?.currentTerm),
  }
}

export function resolveTermSettings(
  academicYear: string, semester: string, calendar?: AcademicCalendarModuleData | null,
): ResolvedTermSettings {
  const official = calendar?.terms.find(term => term.academicYear === academicYear && term.semester === semester)
  if (official) return { startDate: official.startDate, totalWeeks: official.totalWeeks, source: 'remote' }
  if (academicYear === '2026-2027' && semester === '1') {
    return { startDate: '2026-09-07', totalWeeks: 19, source: 'builtin' }
  }
  const year = Number(academicYear.slice(0, 4)) || new Date().getFullYear()
  return { startDate: semester === '2' ? `${year + 1}-03-01` : `${year}-09-01`, totalWeeks: 20, source: 'estimated' }
}

export function datesForWeek(schedule: ScheduleBook, week: number): Date[] {
  const start = new Date(`${schedule.startDate}T00:00:00`)
  start.setDate(start.getDate() - (start.getDay() + 6) % 7)
  start.setDate(start.getDate() + (week - 1) * 7)
  return Array.from({ length: 7 }, (_, index) => new Date(start.getFullYear(), start.getMonth(), start.getDate() + index))
}

export function weekForDate(schedule: ScheduleBook, date = new Date()): number {
  const start = datesForWeek(schedule, 1)[0]
  return Math.floor((Date.UTC(date.getFullYear(), date.getMonth(), date.getDate())
    - Date.UTC(start.getFullYear(), start.getMonth(), start.getDate())) / 604_800_000) + 1
}

export function scheduleDateKey(date: Date): string {
  return `${String(date.getFullYear()).padStart(4, '0')}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`
}

export function isNoClassDate(schedule: ScheduleBook, date: Date): NoClassDate | undefined {
  const key = scheduleDateKey(date)
  return schedule.noClassDates.find(item => item.date === key)
}

export function dateOverrideFor(schedule: ScheduleBook, date: Date): ScheduleDateOverride | undefined {
  const key = scheduleDateKey(date)
  return schedule.dateOverrides?.find(item => item.date === key)
}

/** Returns the timetable source date for a manually moved calendar date. */
export function effectiveScheduleDate(schedule: ScheduleBook, date: Date): Date {
  const override = dateOverrideFor(schedule, date)
  return override ? new Date(`${override.sourceDate}T00:00:00`) : date
}

export function resolveScheduleDay(
  schedule: ScheduleBook, date: Date | string, calendar?: AcademicCalendarModuleData | null,
): ResolvedScheduleDay {
  const key = typeof date === 'string' ? date : scheduleDateKey(date)
  const overrides = schedule.dateOverrides ?? []
  const manualTarget = overrides.find(item => item.date === key)
  if (manualTarget) {
    const source = new Date(`${manualTarget.sourceDate}T00:00:00`)
    return {
      kind: 'adjustment', source: 'manual', label: manualTarget.reason || '调休补课',
      makeupTarget: { sourceDate: manualTarget.sourceDate, sourceWeek: weekForDate(schedule, source), actsAsWeekday: source.getDay() || 7 },
    }
  }
  const manualOff = schedule.noClassDates.find(item => item.date === key)
  if (manualOff) return { kind: 'no-class', source: 'manual', label: manualOff.reason || '本日停课' }
  const manualSource = overrides.find(item => item.sourceDate === key)
  if (manualSource) return { kind: 'no-class', source: 'manual', label: `已调休至 ${manualSource.date}`, movedToDate: manualSource.date }

  let holidayBanner: string | undefined
  const ignored = schedule.ignoredCalendarDates
  if (calendar && schedule.followRemoteCalendar !== false && !ignored?.includes(key)) {
    const target = calendar.adjustments.find(item => item.date === key)
    if (target) {
      const { sourceDate, sourceWeek, actsAsWeekday, label } = target
      return { kind: 'adjustment', source: 'remote', label, makeupTarget: { sourceDate, sourceWeek, actsAsWeekday } }
    }
    const holidays = calendar.holidays.filter(item => item.startDate <= key && key <= item.endDate)
    const holidayOff = holidays.find(item => item.suspendClasses)
    if (holidayOff) return { kind: 'no-class', source: 'remote', label: holidayOff.name }
    const moved = calendar.adjustments.find(item => item.sourceDate === key
      && !ignored?.includes(item.date)
      && !schedule.noClassDates.some(manual => manual.date === item.date)
      && !overrides.some(manual => manual.date === item.date || manual.sourceDate === item.date))
    if (moved) return { kind: 'no-class', source: 'remote', label: `已调休至 ${moved.date}`, movedToDate: moved.date }
    holidayBanner = holidays[0]?.name
  }
  const day = typeof date === 'string' ? new Date(`${date}T00:00:00`) : date
  return {
    kind: 'normal', source: holidayBanner ? 'remote' : 'none', label: holidayBanner ?? '',
    week: weekForDate(schedule, day), weekday: day.getDay() || 7,
    ...(holidayBanner ? { holidayBanner } : {}),
  }
}

type CalendarDayEvents = {
  date: string
  holidays: AcademicCalendarHoliday[]
  adjustment?: AcademicCalendarAdjustment
  movedTo: AcademicCalendarAdjustment[]
}

/** Lists events by displayed date, including ignored or overridden dates so they can be restored. */
export function calendarEventsForSchedule(schedule: ScheduleBook, calendar?: AcademicCalendarModuleData | null): CalendarDayEvents[] {
  if (!calendar || !Number.isInteger(schedule.totalWeeks) || schedule.totalWeeks < 1 || schedule.totalWeeks > 30) return []
  const events: CalendarDayEvents[] = []
  for (let week = 1; week <= schedule.totalWeeks; week += 1) {
    for (const day of datesForWeek(schedule, week)) {
      const date = scheduleDateKey(day)
      const holidays = calendar.holidays.filter(item => item.startDate <= date && date <= item.endDate)
      const adjustment = calendar.adjustments.find(item => item.date === date)
      const movedTo = calendar.adjustments.filter(item => item.sourceDate === date)
      if (holidays.length || adjustment || movedTo.length) events.push({ date, holidays, adjustment, movedTo })
    }
  }
  return events
}
