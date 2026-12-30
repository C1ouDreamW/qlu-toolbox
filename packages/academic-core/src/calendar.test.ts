import { describe, expect, it } from 'vitest'
import type { AcademicCalendarModuleData } from '@lumatile/contracts'
import {
  calendarEventsForSchedule, createShowcaseSchedule, parseQluScheduleApi, parseQluScheduleDom, parseScheduleBackup,
  parseScheduleRows, resolveDefaultTerm, resolveScheduleDay, resolveTermSettings, validateSchedule,
} from './index'

const calendar: AcademicCalendarModuleData = {
  currentTerm: { academicYear: '2026-2027', semester: '2' },
  terms: [
    { academicYear: '2026-2027', semester: '1', startDate: '2026-09-08', endDate: '2027-01-10', totalWeeks: 18 },
    { academicYear: '2026-2027', semester: '2', startDate: '2027-03-08', endDate: '2027-07-11', totalWeeks: 18 },
  ],
  holidays: [
    { startDate: '2026-09-10', endDate: '2026-09-10', name: '测试假期', suspendClasses: true },
    { startDate: '2026-09-11', endDate: '2026-09-11', name: '测试纪念日', suspendClasses: false },
  ],
  adjustments: [{ date: '2026-09-20', label: '测试补课', sourceDate: '2026-09-07', sourceWeek: 2, actsAsWeekday: 4 }],
}
const workbook = (term = '2026-2027年第1学期') => ({ fileName: 'synthetic.xls', rows: [
  [term], ['星期一'], ['合成课程◇1-2周(1-2节)◇测试教室◇测试教师'],
] })
const book = () => parseScheduleRows(workbook()).schedule

describe('term defaults', () => {
  it('uses the official current term, otherwise switches semester on August 1', () => {
    const august = new Date(2026, 7, 1)
    expect(resolveDefaultTerm(calendar, august)).toEqual({
      academicYear: '2026-2027', startYear: 2026, semester: '2', semesterCode: '12', fromRemote: true,
    })
    expect(resolveDefaultTerm(null, august)).toEqual({
      academicYear: '2026-2027', startYear: 2026, semester: '1', semesterCode: '3', fromRemote: false,
    })
    expect(resolveDefaultTerm(null, new Date(2026, 6, 31))).toEqual({
      academicYear: '2025-2026', startYear: 2025, semester: '2', semesterCode: '12', fromRemote: false,
    })
  })

  it('matches both term fields, preferring official settings to builtin and estimated fallbacks', () => {
    expect(resolveTermSettings('2026-2027', '1', calendar)).toEqual({ startDate: '2026-09-08', totalWeeks: 18, source: 'remote' })
    expect(resolveTermSettings('2026-2027', '1')).toEqual({ startDate: '2026-09-07', totalWeeks: 19, source: 'builtin' })
    expect(resolveTermSettings('2025-2026', '2', calendar)).toEqual({ startDate: '2026-03-01', totalWeeks: 20, source: 'estimated' })
  })

  it('applies official settings to workbook, API and DOM imports without changing the imported term', () => {
    const now = new Date(2026, 8, 10)
    const api = { academicYear: '2026-2027', semester: '1', kbList: [{ kcmc: '合成课程', xqj: '1', jcs: '1-2', zcd: '1-2周' }] }
    const dom = { academicYear: '2026-2027', semester: '1', candidateCount: 1, records: [
      { name: '合成课程', weekday: 1, scheduleText: '1-2周(1-2节)' },
    ] }
    for (const preview of [parseScheduleRows(workbook(), now, calendar), parseQluScheduleApi(api, now, calendar), parseQluScheduleDom(dom, now, calendar)]) {
      expect(preview.schedule).toMatchObject({ academicYear: '2026-2027', semester: '1', startDate: '2026-09-08', totalWeeks: 18 })
      expect(preview.warnings).toEqual([])
    }
    const unnamed = parseScheduleRows(workbook('没有学期表头'), now, calendar)
    expect(unnamed.schedule).toMatchObject({ academicYear: '2026-2027', semester: '2', startDate: '2027-03-08', totalWeeks: 18 })
    expect(parseScheduleRows(workbook('2025-2026年第2学期'), now, calendar).warnings).toEqual([expect.stringContaining('估计值')])
    const late = parseQluScheduleApi({ ...api, kbList: [{ ...api.kbList[0], zcd: '19周' }] }, now, calendar)
    expect(late.schedule.totalWeeks).toBe(18)
    expect(late.schedule.courses[0].meetings[0].weeks).toEqual([19])
    expect(late.warnings).toEqual([expect.stringContaining('超出官方校历')])
  })
})

describe('calendar display rules', () => {
  const source = '2026-09-07'
  const target = '2026-09-20'
  const off = '2026-09-10'
  const festival = '2026-09-11'

  it('suspends holidays, labels working holidays and uses the explicit source tuple', () => {
    const schedule = book()
    expect(resolveScheduleDay(schedule, off, calendar)).toEqual({ kind: 'no-class', source: 'remote', label: '测试假期' })
    expect(resolveScheduleDay(schedule, festival, calendar)).toMatchObject({
      kind: 'normal', source: 'remote', week: 1, weekday: 5, holidayBanner: '测试纪念日',
    })
    expect(resolveScheduleDay(schedule, new Date(2026, 8, 20), calendar)).toEqual({
      kind: 'adjustment', source: 'remote', label: '测试补课', makeupTarget: { sourceDate: source, sourceWeek: 2, actsAsWeekday: 4 },
    })
    expect(resolveScheduleDay(schedule, source, calendar)).toMatchObject({ kind: 'no-class', source: 'remote', movedToDate: target })
  })

  it('honors manual overrides in priority order, including manual stops on a remote make-up day', () => {
    const schedule = book()
    schedule.noClassDates = [{ date: target, reason: '手工停课' }]
    expect(resolveScheduleDay(schedule, target, calendar)).toEqual({ kind: 'no-class', source: 'manual', label: '手工停课' })
    expect(resolveScheduleDay(schedule, source, calendar)).toMatchObject({ kind: 'normal', source: 'none' })
    schedule.dateOverrides = [{ date: target, sourceDate: festival, reason: '手工补课' }]
    expect(resolveScheduleDay(schedule, target, calendar)).toMatchObject({
      kind: 'adjustment', source: 'manual', makeupTarget: { sourceDate: festival, sourceWeek: 1, actsAsWeekday: 5 },
    })
    expect(resolveScheduleDay(schedule, festival, calendar)).toMatchObject({ kind: 'no-class', source: 'manual', movedToDate: target })
    schedule.dateOverrides = [{ date: off, sourceDate: target, reason: '手工补课' }]
    schedule.noClassDates = []
    expect(resolveScheduleDay(schedule, off, calendar)).toMatchObject({ kind: 'adjustment', source: 'manual' })
    expect(resolveScheduleDay(schedule, target, calendar)).toMatchObject({ kind: 'no-class', source: 'manual' })
    expect(resolveScheduleDay(schedule, source, calendar)).toMatchObject({ kind: 'normal' })
  })

  it('ignores and restores each date independently and disables all official rules per book', () => {
    const schedule = book()
    schedule.ignoredCalendarDates = [target]
    expect(resolveScheduleDay(schedule, target, calendar)).toMatchObject({ kind: 'normal' })
    expect(resolveScheduleDay(schedule, source, calendar)).toMatchObject({ kind: 'normal' })
    schedule.ignoredCalendarDates = [source, off]
    expect(resolveScheduleDay(schedule, source, calendar)).toMatchObject({ kind: 'normal' })
    expect(resolveScheduleDay(schedule, off, calendar)).toMatchObject({ kind: 'normal' })
    expect(resolveScheduleDay(schedule, target, calendar)).toMatchObject({ kind: 'adjustment' })
    schedule.ignoredCalendarDates = []
    expect(resolveScheduleDay(schedule, source, calendar)).toMatchObject({ kind: 'no-class' })
    expect(resolveScheduleDay(schedule, off, calendar)).toMatchObject({ kind: 'no-class' })
    schedule.followRemoteCalendar = false
    for (const date of [source, off, festival, target]) {
      expect(resolveScheduleDay(schedule, date, calendar)).toMatchObject({ kind: 'normal', source: 'none' })
    }
    schedule.noClassDates = [{ date: off, reason: '手工停课' }]
    expect(resolveScheduleDay(schedule, off, calendar)).toMatchObject({ kind: 'no-class', source: 'manual' })
    expect(createShowcaseSchedule().followRemoteCalendar).toBe(false)
  })

  it('lists only in-range event dates, retaining ignored sources so they can be restored', () => {
    const schedule = { ...book(), totalWeeks: 1, followRemoteCalendar: false, ignoredCalendarDates: [source] }
    const extended = { ...calendar, holidays: [...calendar.holidays, {
      startDate: '2026-09-12', endDate: '2026-09-14', name: '周末测试', suspendClasses: true,
    }] }
    const events = calendarEventsForSchedule(schedule, extended)
    expect(events.map(event => event.date)).toEqual([source, off, festival, '2026-09-12', '2026-09-13'])
    expect(events[0].movedTo.map(item => item.date)).toEqual([target])
    expect(calendarEventsForSchedule({ ...schedule, totalWeeks: 2 }, extended).at(-1)?.adjustment?.date).toBe(target)
    expect(calendarEventsForSchedule(schedule, null)).toEqual([])
  })

  it('accepts old backups and only valid, strictly ordered explicit preferences', () => {
    const schedule = book()
    expect(parseScheduleBackup(JSON.stringify(schedule))).toEqual(schedule)
    const preferences = { ...schedule, followRemoteCalendar: false, ignoredCalendarDates: [off, festival, target] }
    expect(parseScheduleBackup(JSON.stringify(preferences))).toEqual(preferences)
    for (const invalid of [
      { followRemoteCalendar: null }, { followRemoteCalendar: 'false' },
      { ignoredCalendarDates: '2026-09-10' }, { ignoredCalendarDates: [null] },
      { ignoredCalendarDates: [off, off] }, { ignoredCalendarDates: [target, off] },
      { ignoredCalendarDates: ['2026-02-30'] }, { ignoredCalendarDates: ['2026-9-10'] },
    ]) expect(() => validateSchedule({ ...schedule, ...invalid })).toThrow()
  })
})
