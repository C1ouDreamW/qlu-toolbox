import { expect, it } from 'vitest'
import { channelLabel, defaultSemesterCode, normalizeSchoolFetchChannel, stepProgress } from './schoolPreferences'

it('normalizes school fetch channels and falls back safely to auto', () => {
  expect(normalizeSchoolFetchChannel('auto')).toBe('auto')
  expect(normalizeSchoolFetchChannel('webview')).toBe('webview')
  expect(normalizeSchoolFetchChannel('invalid')).toBe('auto')
  expect(normalizeSchoolFetchChannel(undefined)).toBe('auto')
})

it('picks default semester code by calendar month', () => {
  expect(defaultSemesterCode(new Date('2026-09-01'))).toBe('3')
  expect(defaultSemesterCode(new Date('2026-08-15'))).toBe('3')
  expect(defaultSemesterCode(new Date('2026-03-01'))).toBe('12')
  expect(defaultSemesterCode(new Date('2026-07-31'))).toBe('12')
})

it('formats channel badges and bounded step progress', () => {
  expect(channelLabel('api')).toBe('快速接口')
  expect(channelLabel('auto')).toBe('快速接口')
  expect(channelLabel('webview')).toBe('教务浏览器')
  expect(channelLabel('')).toBe('')

  expect(stepProgress(0, 0)).toBeNull()
  expect(stepProgress(1, 3)).toBe(33)
  expect(stepProgress(5, 5)).toBe(100)
  expect(stepProgress(8, 5)).toBe(100)
})
