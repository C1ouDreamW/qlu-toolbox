import { describe, expect, it } from 'vitest'
import { compareSemver, isVersionInRange, parseRemoteConfigEnvelope, validateAcademicCalendar, validateRemoteLinks } from './remoteConfig'

const term = { academicYear: '2026-2027', semester: '1', startDate: '2026-09-07', endDate: '2027-01-17', totalWeeks: 19 }
const holiday = { startDate: '2026-10-01', endDate: '2026-10-07', name: '国庆节' }
const adjustment = { date: '2026-09-27', label: '国庆调休', sourceDate: '2026-10-05', sourceWeek: 5, actsAsWeekday: 1 }
const calendar = { currentTerm: term, terms: [term], holidays: [holiday], adjustments: [adjustment] }
const links = { qqGroup: 'https://qm.qq.com/q/example', helpDoc: 'https://example.org/help', extra: [{ label: ' 帮助 ', url: 'https://example.org/faq', futureField: true }] }
const mod = (data: unknown) => ({ schemaVersion: 1, minClientVersion: '2.1.0-alpha.2', maxClientVersion: '2.1.0', data, future: 1 })
const config = {
  schemaVersion: 1, channel: 'alpha', revision: 0, publishedAt: '2026-12-30T00:00:00Z',
  modules: { academicCalendar: mod(calendar), links: mod(links), futureModule: true },
  future: 1,
}
const parse = (value: unknown, clientVersion = '2.1.0-alpha.2') => parseRemoteConfigEnvelope(value, { expectedChannel: 'alpha', clientVersion })

describe('remote config versions', () => {
  it('matches inclusive boundaries and Python numeric prerelease ordering', () => {
    expect(compareSemver('2.1.0-alpha.10', '2.1.0-alpha.2')).toBeGreaterThan(0)
    expect(compareSemver('2.1.0-alpha.02', '2.1.0-alpha.2')).toBe(0)
    expect(compareSemver('2.1.0-alpha.2', '2.1.0-alpha.beta')).toBeLessThan(0)
    expect(compareSemver('2.1.0-alpha', '2.1.0-alpha.2')).toBeLessThan(0)
    expect(compareSemver('2.1.0', '2.1.0-rc.9')).toBeGreaterThan(0)
    expect(compareSemver('9007199254740993.0.0', '9007199254740992.0.0')).toBeGreaterThan(0)
    expect(isVersionInRange('2.1.0', ' 2.1.0 ', '2.1.0')).toBe(true)
    expect(isVersionInRange('2.1.0-alpha.2', '2.1.0-alpha.2', '2.1.0')).toBe(true)
    expect(isVersionInRange('2.1.0-alpha.2', '2.1.0', null)).toBe(false)
    expect(isVersionInRange('2.1.0', '2.2.0', '2.0.0')).toBe(false)
    expect(isVersionInRange('2.1.0', '02.1.0')).toBe(false)
    expect(isVersionInRange('2.1.0+metadata')).toBe(false)
    expect(isVersionInRange('')).toBe(false)
  })
})

describe('remote config envelope', () => {
  it('ignores new fields and modules and resolves the known fields', () => {
    const result = parse(JSON.stringify(config))
    expect(result?.envelope).toMatchObject({ channel: 'alpha', revision: 0, ttlSeconds: 21600 })
    expect(result?.envelope).not.toHaveProperty('future')
    expect(result).not.toHaveProperty('futureModule')
    expect(result?.academicCalendar?.currentTerm).toEqual({ academicYear: '2026-2027', semester: '1' })
    expect(result?.links?.extra).toEqual([{ label: '帮助', url: 'https://example.org/faq', description: '' }])
  })

  it('isolates unsupported, invalid and out-of-range known modules', () => {
    for (const links of [
      null, { ...mod({}), schemaVersion: 2 }, mod({ qqGroup: 'https://evil.example' }),
      { ...mod({}), maxClientVersion: '2.1.0-alpha.1' }, { ...mod({}), minClientVersion: 1 },
    ]) {
      const result = parse({ ...config, modules: { ...config.modules, links } })
      expect(result?.links).toBeNull()
      expect(result?.academicCalendar?.terms).toHaveLength(1)
    }
    expect(parse(config, '2.1.1')?.links).toBeNull()
  })

  it('bounds TTL, rejects invalid envelopes, Debug and oversized input', () => {
    expect(parse({ ...config, ttlSeconds: -9 })?.envelope.ttlSeconds).toBe(300)
    expect(parse({ ...config, ttlSeconds: 1e10 })?.envelope.ttlSeconds).toBe(604800)
    expect(parse({ ...config, ttlSeconds: 0.5 })?.envelope.ttlSeconds).toBe(21600)
    expect(parse({ ...config, ttlSeconds: '300' })?.envelope.ttlSeconds).toBe(21600)
    for (const raw of [
      '{', [], { ...config, schemaVersion: 2 }, { ...config, channel: 'stable' },
      { ...config, revision: -1 }, { ...config, publishedAt: '2026-02-29T00:00:00Z' }, { ...config, modules: [] },
      { ...config, future: '字'.repeat(90_000) }, ` ${' '.repeat(256 * 1024)}${JSON.stringify(config)}`,
    ]) expect(parse(raw)).toBeNull()
    expect(parseRemoteConfigEnvelope(config, { expectedChannel: 'debug', clientVersion: '2.1.0-debug.1' })).toBeNull()
  })
})

describe('built-in remote config validators', () => {
  it('validates calendar invariants, real dates and optional defaults', () => {
    expect(validateAcademicCalendar(calendar)?.holidays).toEqual([{ ...holiday, suspendClasses: true }])
    expect(validateAcademicCalendar({ currentTerm: term, terms: [term] })).toMatchObject({ holidays: [], adjustments: [] })
    for (const invalid of [
      { terms: [] }, { terms: [term, term] }, { currentTerm: { ...term, semester: '2' } },
      { currentTerm: { ...term, academicYear: '2026-2028' } }, { holidays: null },
      { terms: [{ ...term, startDate: '2026-02-29' }] }, { terms: [{ ...term, endDate: '2026-09-01' }] },
      { terms: [{ ...term, totalWeeks: 31 }] }, { holidays: [{ ...holiday, name: ' ' }] },
      { holidays: [{ ...holiday, suspendClasses: 'true' }] }, { adjustments: [adjustment, adjustment] },
      { adjustments: [{ ...adjustment, date: holiday.endDate }] }, { adjustments: [{ ...adjustment, sourceWeek: 0 }] },
      { adjustments: [{ ...adjustment, actsAsWeekday: 8 }] },
    ]) expect(validateAcademicCalendar({ ...calendar, ...invalid })).toBeNull()
  })

  it('rejects spoofed hosts, embedded credentials and non-HTTPS links', () => {
    expect(validateRemoteLinks({ qqGroup: ' ', baiduPan: 'https://pan.baidu.com/s/example' })).toEqual({
      qqGroup: null, baiduPan: 'https://pan.baidu.com/s/example', helpDoc: null, extra: [],
    })
    for (const invalid of [
      { qqGroup: 'https://qm.qq.com.example.org/q' }, { qqGroup: 'https://qm.qq.com@evil.example/q' },
      { baiduPan: 'http://pan.baidu.com/q' }, { baiduPan: 'https://baidu.com' }, { helpDoc: 'https://user:pass@example.org' },
      { helpDoc: 'https://@example.org' }, { helpDoc: 'https:///example.org' }, { helpDoc: 'https://example.org\\directory' },
      { extra: [{ label: '旧链接', url: 'javascript:alert(1)' }] }, { extra: [{ label: ' ', url: 'https://example.org' }] },
      { extra: [{ label: '帮助', url: 'https://example.org', description: '字'.repeat(201) }] },
    ]) expect(validateRemoteLinks(invalid)).toBeNull()
  })
})
