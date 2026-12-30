import { beforeEach, expect, it, vi } from 'vitest'
import type { AcademicCalendarModuleData } from '@lumatile/contracts'
import { MAX_REMOTE_CONFIG_BYTES, parseRemoteConfigEnvelope } from '@lumatile/academic-core'
import { scheduleStorage } from './schedule'

const native = vi.hoisted(() => ({ isNativePlatform: vi.fn(), syncRemoteCalendar: vi.fn() }))
vi.mock('@capacitor/core', () => ({
  Capacitor: { isNativePlatform: native.isNativePlatform },
  registerPlugin: () => ({ syncRemoteCalendar: native.syncRemoteCalendar }),
}))

const currentTerm = { academicYear: '2026-2027', semester: '1' } as const
const calendar: AcademicCalendarModuleData = {
  currentTerm,
  terms: [{ ...currentTerm, startDate: '2026-09-07', endDate: '2027-01-17', totalWeeks: 19 }],
  holidays: [
    { startDate: '2026-09-10', endDate: '2026-09-10', name: '测试假期', suspendClasses: true },
    { startDate: '2026-09-11', endDate: '2026-09-11', name: '测试纪念日', suspendClasses: false },
  ],
  adjustments: [{ date: '2026-09-20', label: '测试补课', sourceDate: '2026-09-07', sourceWeek: 2, actsAsWeekday: 4 }],
}

beforeEach(() => native.syncRemoteCalendar.mockReset())

it('syncs only the holidays and adjustments needed by Android widgets, and clears absent calendar data', async () => {
  native.isNativePlatform.mockReturnValue(true)
  await scheduleStorage.syncRemoteCalendar(calendar)
  await scheduleStorage.syncRemoteCalendar(null)
  expect(JSON.parse(native.syncRemoteCalendar.mock.calls[0][0].calendar)).toEqual({
    holidays: [
      { startDate: '2026-09-10', endDate: '2026-09-10', name: '测试假期' },
      calendar.holidays[1],
    ],
    adjustments: calendar.adjustments,
  })
  expect(native.syncRemoteCalendar.mock.calls[1]).toEqual([{ calendar: null }])
})

it('keeps a valid near-limit config with implicit holiday defaults below the native limit', async () => {
  native.isNativePlatform.mockReturnValue(true)
  const holidays = Array.from({ length: 3500 }, () => ({ startDate: '2026-09-10', endDate: '2026-09-10', name: '假' }))
  const parsed = parseRemoteConfigEnvelope({
    schemaVersion: 1, channel: 'stable', revision: 1, publishedAt: '2026-09-07T00:00:00Z',
    modules: { academicCalendar: { schemaVersion: 1, data: { ...calendar, holidays } } },
  }, { expectedChannel: 'stable', clientVersion: '2.0.4' })?.academicCalendar
  expect(parsed).toBeTruthy()
  await scheduleStorage.syncRemoteCalendar(parsed!)
  const payload = native.syncRemoteCalendar.mock.calls[0][0].calendar
  expect(new TextEncoder().encode(payload).byteLength).toBeLessThanOrEqual(MAX_REMOTE_CONFIG_BYTES)
  expect(JSON.parse(payload).holidays).toEqual(holidays)
})

it('does not call the native calendar bridge in Web preview mode', async () => {
  native.isNativePlatform.mockReturnValue(false)
  await scheduleStorage.syncRemoteCalendar(calendar)
  await scheduleStorage.syncRemoteCalendar(null)
  expect(native.syncRemoteCalendar).not.toHaveBeenCalled()
})
