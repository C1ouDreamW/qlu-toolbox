import type {
  AcademicCalendarAdjustment,
  AcademicCalendarHoliday,
  AcademicCalendarModuleData,
  AcademicCalendarTerm,
  AcademicCalendarTermRef,
  RemoteConfigEnvelope,
  RemoteLinksExtraItem,
  RemoteLinksModuleData,
  ResolvedRemoteConfig,
} from '@lumatile/contracts'

export const MAX_REMOTE_CONFIG_BYTES = 256 * 1024
const DEFAULT_TTL_SECONDS = 21_600
const SEMVER = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z.-]+))?$/
const DIGITS = /^\d+$/
const DATE = /^\d{4}-\d{2}-\d{2}$/
const UTC_TIMESTAMP = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z$/

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function compareText(left: string, right: string): number {
  return left === right ? 0 : left < right ? -1 : 1
}

function compareIntegers(left: string, right: string): number {
  const a = left.replace(/^0+/, '')
  const b = right.replace(/^0+/, '')
  return Math.sign(a.length - b.length) || compareText(a, b)
}

/** 服务端接受无 build metadata 的版本，预发布数字段按整数比较。 */
export function compareSemver(left: string, right: string): number {
  const a = SEMVER.exec(left)
  const b = SEMVER.exec(right)
  if (!a || !b || a[0] !== left || b[0] !== right) throw new Error('版本号无效')
  for (let index = 1; index <= 3; index++) {
    const comparison = compareIntegers(a[index], b[index])
    if (comparison) return comparison
  }
  if (!a[4] || !b[4]) return Number(!a[4]) - Number(!b[4])
  const prereleaseA = a[4].split('.')
  const prereleaseB = b[4].split('.')
  for (let index = 0; index < Math.min(prereleaseA.length, prereleaseB.length); index++) {
    const aPart = prereleaseA[index]
    const bPart = prereleaseB[index]
    const aNumeric = DIGITS.test(aPart)
    const bNumeric = DIGITS.test(bPart)
    if (aNumeric !== bNumeric) return aNumeric ? -1 : 1
    const comparison = aNumeric ? compareIntegers(aPart, bPart) : compareText(aPart, bPart)
    if (comparison) return comparison
  }
  return Math.sign(prereleaseA.length - prereleaseB.length)
}

export function isVersionInRange(version: string, min?: string | null, max?: string | null): boolean {
  const lower = min?.trim()
  const upper = max?.trim()
  try {
    return SEMVER.exec(version)?.[0] === version &&
      (!lower || compareSemver(version, lower) >= 0) &&
      (!upper || compareSemver(version, upper) <= 0)
  } catch { return false }
}

function isDate(value: unknown): value is string {
  if (typeof value !== 'string' || value.length !== 10 || !DATE.test(value) || value.startsWith('0000')) return false
  const time = new Date(value)
  return Number.isFinite(time.getTime()) && time.toISOString().slice(0, 10) === value
}

function isUtcTimestamp(value: unknown): value is string {
  if (typeof value !== 'string' || !UTC_TIMESTAMP.test(value) || !value.endsWith('Z')) return false
  const time = new Date(value)
  return !value.startsWith('0000') && Number.isFinite(time.getTime()) && time.toISOString().slice(0, 19) === value.slice(0, 19)
}

function isInteger(value: unknown, min: number, max = Number.MAX_SAFE_INTEGER): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= min && value <= max
}

function parseTermRef(value: unknown): AcademicCalendarTermRef | null {
  if (!isRecord(value) || typeof value.academicYear !== 'string' || value.academicYear.length !== 9 ||
      (value.semester !== '1' && value.semester !== '2')) return null
  const years = /^(\d{4})-(\d{4})$/.exec(value.academicYear)
  if (!years || Number(years[1]) + 1 !== Number(years[2])) return null
  return { academicYear: value.academicYear, semester: value.semester }
}

function isShortLabel(value: unknown): value is string {
  return typeof value === 'string' && Boolean(value.trim()) && Array.from(value).length <= 64
}

export function validateAcademicCalendar(data: unknown): AcademicCalendarModuleData | null {
  if (!isRecord(data) || !Array.isArray(data.terms) || !data.terms.length) return null
  const currentTerm = parseTermRef(data.currentTerm)
  const holidaysData = data.holidays === undefined ? [] : data.holidays
  const adjustmentsData = data.adjustments === undefined ? [] : data.adjustments
  if (!currentTerm || !Array.isArray(holidaysData) || !Array.isArray(adjustmentsData)) return null

  const terms: AcademicCalendarTerm[] = []
  const termKey = ({ academicYear, semester }: AcademicCalendarTermRef) => `${academicYear}/${semester}`
  const termKeys = new Set<string>()
  for (const value of data.terms) {
    if (!isRecord(value)) return null
    const ref = parseTermRef(value)
    const { startDate, endDate, totalWeeks } = value
    if (!ref || !isDate(startDate) || !isDate(endDate) || endDate < startDate || !isInteger(totalWeeks, 1, 30)) return null
    const key = termKey(ref)
    if (termKeys.has(key)) return null
    termKeys.add(key)
    terms.push({ ...ref, startDate, endDate, totalWeeks })
  }
  if (!termKeys.has(termKey(currentTerm))) return null

  const holidays: AcademicCalendarHoliday[] = []
  for (const value of holidaysData) {
    if (!isRecord(value)) return null
    const { startDate, endDate, name, suspendClasses = true } = value
    if (!isDate(startDate) || !isDate(endDate) || endDate < startDate || !isShortLabel(name) ||
        typeof suspendClasses !== 'boolean') return null
    holidays.push({ startDate, endDate, name: name.trim(), suspendClasses })
  }

  const adjustments: AcademicCalendarAdjustment[] = []
  const adjustmentDates = new Set<string>()
  for (const value of adjustmentsData) {
    if (!isRecord(value)) return null
    const { date, label, sourceDate, sourceWeek, actsAsWeekday } = value
    if (!isDate(date) || !isShortLabel(label) || !isDate(sourceDate) ||
        !isInteger(sourceWeek, 1) || !isInteger(actsAsWeekday, 1, 7) ||
        adjustmentDates.has(date) || holidays.some(holiday => holiday.startDate <= date && date <= holiday.endDate)) return null
    adjustmentDates.add(date)
    adjustments.push({ date, label: label.trim(), sourceDate, sourceWeek, actsAsWeekday })
  }
  return { currentTerm, terms, holidays, adjustments }
}

function httpsLink(value: string, host?: string): string | null {
  const trimmed = value.trim()
  if (!/^https:\/\/[^/@\\?#]+(?:[/?#]|$)/i.test(trimmed) || /[\x00-\x20\\]/.test(trimmed)) return null
  try {
    const url = new URL(trimmed)
    if (url.protocol !== 'https:' || !url.hostname || url.username || url.password || (host && url.hostname !== host)) return null
    return trimmed
  } catch { return null }
}

export function validateRemoteLinks(data: unknown): RemoteLinksModuleData | null {
  if (!isRecord(data)) return null
  const links: RemoteLinksModuleData = { qqGroup: null, baiduPan: null, helpDoc: null, extra: [] }
  const hosts = { qqGroup: 'qm.qq.com', baiduPan: 'pan.baidu.com', helpDoc: undefined } as const
  for (const key of ['qqGroup', 'baiduPan', 'helpDoc'] as const) {
    const value = data[key]
    if (value === undefined || value === null || (typeof value === 'string' && !value.trim())) continue
    if (typeof value !== 'string') return null
    links[key] = httpsLink(value, hosts[key])
    if (!links[key]) return null
  }
  const extra = data.extra === undefined ? [] : data.extra
  if (!Array.isArray(extra)) return null
  for (const value of extra) {
    if (!isRecord(value)) return null
    const { label, url, description = '' } = value
    if (!isShortLabel(label) || typeof url !== 'string' || url.length < 8 || Array.from(url).length > 1024 ||
        typeof description !== 'string' || Array.from(description).length > 200) return null
    const safeUrl = httpsLink(url)
    if (!safeUrl) return null
    const item: RemoteLinksExtraItem = { label: label.trim(), url: safeUrl, description }
    links.extra.push(item)
  }
  return links
}

function resolveModule<T>(value: unknown, version: string, validate: (data: unknown) => T | null): T | null {
  if (!isRecord(value) || value.schemaVersion !== 1) return null
  const { minClientVersion, maxClientVersion } = value
  const isBound = (bound: unknown): bound is string | null | undefined =>
    bound === null || bound === undefined || typeof bound === 'string'
  if (!isBound(minClientVersion) || !isBound(maxClientVersion) ||
      !isVersionInRange(version, minClientVersion, maxClientVersion)) return null
  return validate(value.data)
}

export function parseRemoteConfigEnvelope(raw: unknown, options: {
  expectedChannel: 'stable' | 'alpha' | 'debug'
  clientVersion: string
}): ResolvedRemoteConfig | null {
  const { expectedChannel, clientVersion } = options
  if (expectedChannel === 'debug') return null
  let value: unknown
  try {
    const text = typeof raw === 'string' ? raw : JSON.stringify(raw)
    if (!text || text.length > MAX_REMOTE_CONFIG_BYTES || new TextEncoder().encode(text).byteLength > MAX_REMOTE_CONFIG_BYTES) return null
    value = typeof raw === 'string' ? JSON.parse(text) : raw
  } catch { return null }
  if (!isRecord(value) || value.schemaVersion !== 1 || value.channel !== expectedChannel ||
      !isInteger(value.revision, 0) || !isUtcTimestamp(value.publishedAt) || !isRecord(value.modules)) return null
  const ttlSeconds = typeof value.ttlSeconds === 'number' && Number.isInteger(value.ttlSeconds)
    ? Math.min(604_800, Math.max(300, value.ttlSeconds))
    : DEFAULT_TTL_SECONDS
  const envelope: RemoteConfigEnvelope = {
    schemaVersion: 1, channel: expectedChannel, revision: value.revision,
    publishedAt: value.publishedAt, ttlSeconds, modules: value.modules,
  }
  return {
    envelope,
    academicCalendar: resolveModule(value.modules.academicCalendar, clientVersion, validateAcademicCalendar),
    links: resolveModule(value.modules.links, clientVersion, validateRemoteLinks),
  }
}
