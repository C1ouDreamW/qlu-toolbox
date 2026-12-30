import type {
  GPACourse,
  GPAScoreRow,
  GPASummary,
  GPAWorkbook,
  GradeWorkbookRows,
  NoClassDate,
  PeriodTime,
  QluScheduleApiMeta,
  QluScheduleApiPayload,
  QluScheduleDomPayload,
  ScheduleBook,
  ScheduleCourse,
  ScheduleImportPreview,
  ScheduleMeeting,
  ScheduleDateOverride,
  SemesterCode,
} from '@lumatile/contracts'

export * from './remoteConfig'

export const GRADE_EXPORT_MAX_BYTES = 20 * 1024 * 1024
export const GRADE_EXPORT_CHUNK_CHARS = 128 * 1024

export const QLU_PERIODS: PeriodTime[] = [
  ['08:30', '09:15'], ['09:20', '10:05'], ['10:25', '11:10'], ['11:15', '12:00'],
  ['13:30', '14:15'], ['14:20', '15:05'], ['15:20', '16:05'], ['16:05', '16:50'],
  ['17:50', '18:35'], ['18:35', '19:20'], ['19:30', '20:15'],
].map(([start, end], index) => ({ period: index + 1, start, end }))

export const SCHEDULE_COLORS = [
  '#E26689', '#E68FA8', '#7099EF', '#61C6C9', '#A588E0', '#E5AB5C', '#E17A5F', '#67ACE4',
] as const

export function createShowcaseSchedule(now = new Date()): ScheduleBook {
  const allWeeks = Array.from({ length: 19 }, (_, index) => index + 1)
  const oddWeeks = allWeeks.filter(week => week % 2 === 1)
  const evenWeeks = allWeeks.filter(week => week % 2 === 0)
  const start = new Date(now.getFullYear(), now.getMonth(), now.getDate())
  start.setDate(start.getDate() - (start.getDay() + 6) % 7 - 14)
  const dateKey = (date: Date) => `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`
  const noClassDate = new Date(start.getFullYear(), start.getMonth(), start.getDate() + 18)
  const academicYear = start.getMonth() >= 7 ? start.getFullYear() : start.getFullYear() - 1
  const meeting = (
    id: string, weeks: number[], weekday: number, startPeriod: number, endPeriod: number,
    location: string, teachers: string[],
  ): ScheduleMeeting => ({ id, weeks, weekday, startPeriod, endPeriod, location, teachers, source: 'manual' })

  return {
    schemaVersion: 1,
    id: 'showcase-template',
    name: '全场景展示课表（虚拟）',
    academicYear: `${academicYear}-${academicYear + 1}`,
    semester: start.getMonth() >= 7 ? '1' : '2',
    startDate: dateKey(start),
    totalWeeks: 19,
    weekendMode: 'show',
    showOtherWeekCourses: true,
    periods: QLU_PERIODS.map(period => ({ ...period })),
    noClassDates: [{ date: dateKey(noClassDate), reason: '虚拟活动日（展示）' }],
    courses: [
      {
        id: 'showcase-course-regular', name: '界面构成基础', code: 'DEMO-1001', teachingClass: '虚拟展示班-01',
        teachers: ['演示教师·云舟'], credit: 2, color: SCHEDULE_COLORS[0], note: '普通双节课程',
        meetings: [meeting('showcase-meeting-regular', allWeeks, 1, 3, 4, '虚拟校区·星图楼 A201', ['演示教师·云舟'])],
      },
      {
        id: 'showcase-course-partial-conflict', name: '跨时段协作演练', code: 'DEMO-1002', teachingClass: '虚拟展示班-02',
        teachers: ['演示教师·青屿'], credit: 1, color: SCHEDULE_COLORS[5], note: '与相邻课程部分重叠',
        meetings: [meeting('showcase-meeting-partial-conflict', allWeeks, 1, 4, 5, '虚拟校区·协作室 C305', ['演示教师·青屿'])],
      },
      {
        id: 'showcase-course-odd', name: '数据叙事工作坊', code: 'DEMO-2001', teachingClass: '虚拟展示班-03',
        teachers: ['演示教师·见山'], credit: 1, color: SCHEDULE_COLORS[2], note: '单节 · 单周课程',
        meetings: [meeting('showcase-meeting-odd', oddWeeks, 2, 1, 1, '虚拟校区·创意工坊 B105', ['演示教师·见山'])],
      },
      {
        id: 'showcase-course-even', name: '原型设计实践', code: 'DEMO-2002', teachingClass: '虚拟展示班-04',
        teachers: ['演示教师·晴川'], credit: 2, color: SCHEDULE_COLORS[3], note: '双周课程，本周显示为非本周预览',
        meetings: [meeting('showcase-meeting-even', evenWeeks, 2, 5, 6, '虚拟校区·模型室 B206', ['演示教师·晴川'])],
      },
      {
        id: 'showcase-course-conflict-a', name: '信息可视化专题 A', code: 'DEMO-3001', teachingClass: '虚拟展示班-05',
        teachers: ['演示教师·望舒'], credit: 2, color: SCHEDULE_COLORS[4], note: '完全重叠课程之一',
        meetings: [meeting('showcase-meeting-conflict-a', allWeeks, 3, 3, 4, '虚拟校区·光谱厅 D301', ['演示教师·望舒'])],
      },
      {
        id: 'showcase-course-conflict-b', name: '信息可视化专题 B', code: 'DEMO-3002', teachingClass: '虚拟展示班-06',
        teachers: ['演示教师·星野'], credit: 2, color: SCHEDULE_COLORS[6], note: '完全重叠课程之二',
        meetings: [meeting('showcase-meeting-conflict-b', allWeeks, 3, 3, 4, '虚拟校区·数据室 D302', ['演示教师·星野'])],
      },
      {
        id: 'showcase-course-multiple', name: '交互系统实验', code: 'DEMO-4001', teachingClass: '虚拟展示班-07',
        teachers: ['演示教师·南枝', '演示教师·砚秋'], credit: 3, color: SCHEDULE_COLORS[7], note: '同一课程含多个上课时段',
        meetings: [
          meeting('showcase-meeting-multiple-a', allWeeks, 3, 7, 8, '虚拟校区·交互实验室 E407', ['演示教师·南枝']),
          meeting('showcase-meeting-multiple-b', allWeeks, 4, 1, 2, '虚拟校区·交互实验室 E407', ['演示教师·砚秋']),
        ],
      },
      {
        id: 'showcase-course-minimal', name: '自主研修', code: 'DEMO-4002', teachingClass: '虚拟展示班-08',
        teachers: [], credit: null, color: SCHEDULE_COLORS[1], note: '',
        meetings: [meeting('showcase-meeting-minimal', allWeeks, 4, 9, 9, '', [])],
      },
      {
        id: 'showcase-course-long', name: '跨学科创新项目：从问题发现到原型验证', code: 'DEMO-5001', teachingClass: '虚拟展示班-超长文本组',
        teachers: ['演示教师·长风', '演示教师·微澜'], credit: 4, color: SCHEDULE_COLORS[0], note: '用于验证长课程名、长地点、多教师与停课日显示',
        meetings: [meeting('showcase-meeting-long', allWeeks, 5, 3, 4, '虚拟校区·未来中心多功能联合创新实验空间 F508', ['演示教师·长风', '演示教师·微澜'])],
      },
      {
        id: 'showcase-course-weekend', name: '周末创客实践', code: 'DEMO-6001', teachingClass: '虚拟展示班-09',
        teachers: ['演示教师·木白'], credit: 1.5, color: SCHEDULE_COLORS[5], note: '周末四节连排 · 间隔周次',
        meetings: [meeting('showcase-meeting-weekend', [3, 6, 9, 12, 15, 18], 6, 5, 8, '虚拟校区·创客车间 G101', ['演示教师·木白'])],
      },
      {
        id: 'showcase-course-other-week', name: '阶段性公开课', code: 'DEMO-7001', teachingClass: '虚拟展示班-10',
        teachers: ['演示教师·初弦'], credit: 0.5, color: SCHEDULE_COLORS[4], note: '仅部分周次，用于展示非本周课程',
        meetings: [meeting('showcase-meeting-other-week', [4, 8, 12, 16], 7, 5, 8, '虚拟校区·开放讲堂 H202', ['演示教师·初弦'])],
      },
      {
        id: 'showcase-course-night', name: '夜间星图记录', code: 'DEMO-7002', teachingClass: '虚拟展示班-11',
        teachers: ['演示教师·北辰'], credit: 1, color: SCHEDULE_COLORS[2], note: '周日晚间课程',
        meetings: [meeting('showcase-meeting-night', allWeeks, 7, 10, 11, '虚拟校区·观测台 J顶层', ['演示教师·北辰'])],
      },
      {
        id: 'showcase-course-pending', name: '待定主题研讨', code: 'DEMO-8001', teachingClass: '虚拟展示班-12',
        teachers: ['演示教师·空青'], credit: 1, color: SCHEDULE_COLORS[3], note: '周次已知，时间与地点待安排',
        meetings: [{
          id: 'showcase-meeting-pending', weeks: [5, 10, 15], weekday: null, startPeriod: null, endPeriod: null,
          location: '', teachers: ['演示教师·空青'], source: 'manual',
        }],
      },
    ],
    updatedAt: now.toISOString(),
  }
}

const LEGACY_SCHEDULE_COLORS = [
  '#4F86C6', '#E77792', '#7B6FD0', '#2CA6A4', '#E4875D', '#5D9B76', '#A66DB0', '#C18B35',
] as const

export function normalizeScheduleColor(color: string): string {
  const index = LEGACY_SCHEDULE_COLORS.findIndex(item => item.toLowerCase() === color.toLowerCase())
  return index < 0 ? color : SCHEDULE_COLORS[index]
}

export const EXPORT_COLUMNS = [
  'kcmc@课程名称',
  'xnmmc@学年',
  'xqmmc@学期',
  'kkbmmc@开课学院',
  'kch@课程代码',
  'jxbmc@教学班',
  'xf@学分',
  'xmcj@成绩',
  'xmblmc@成绩分项',
] as const

export function defaultAcademicYear(now = new Date()): string {
  return String(now.getMonth() >= 7 ? now.getFullYear() : now.getFullYear() - 1)
}

export function isAcademicYear(value: string): boolean {
  return /^20\d{2}$/.test(value)
}

export function semesterNumber(value: SemesterCode): '1' | '2' {
  return value === '3' ? '1' : '2'
}

export function semesterName(value: SemesterCode): '第一学期' | '第二学期' {
  return value === '3' ? '第一学期' : '第二学期'
}

export function academicYearLabel(value: string): string {
  if (!isAcademicYear(value)) throw new Error('学年参数无效')
  return `${value}-${Number(value) + 1}`
}

export function suggestedGradeFileName(academicYear: string, semester: SemesterCode): string {
  return `齐鲁工业大学分项成绩_${academicYearLabel(academicYear)}_第${semesterNumber(semester)}学期.xlsx`
}

export function buildExportBody(academicYear: string, selectedTerm: string): URLSearchParams {
  if (!isAcademicYear(academicYear)) throw new Error('学年参数无效')
  const body = new URLSearchParams()
  body.append('gnmkdmKey', 'N305005')
  body.append('xnm', academicYear)
  body.append('xqm', selectedTerm)
  body.append('dcclbh', 'JW_N305005_GLY')
  for (const column of EXPORT_COLUMNS) body.append('exportModel.selectCol', column)
  body.append('exportModel.exportWjgs', 'xls')
  body.append('fileName', '成绩单')
  return body
}

const LETTER_POINTS: Record<string, number> = {
  'A+': 5,
  A: 4.5,
  'A-': 4.2,
  'B+': 3.8,
  B: 3.5,
  'B-': 3.2,
  'C+': 2.8,
  C: 2.5,
  'C-': 2.2,
  D: 1.5,
  F: 0,
}
const CHINESE_POINTS: Record<string, number> = { 优秀: 4.5, 良好: 3.5, 中等: 2.5, 及格: 1.5, 不及格: 0 }

const REQUIRED_GPA_HEADERS = ['课程名称', '学分', '成绩', '成绩分项'] as const

export class GPAParseError extends Error {
  constructor(message: string) {
    super(message)
    this.name = 'GPAParseError'
  }
}

function normalized(value: string): string {
  return value.replace(/\s+/g, '').replace(/^\ufeff/, '')
}

function finiteNumber(value: string): number | null {
  const candidate = value.trim()
  if (!/^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$/i.test(candidate)) return null
  const result = Number(candidate)
  return Number.isFinite(result) ? result : null
}

function unique<T>(values: T[]): T[] {
  return [...new Set(values)]
}

export function parseWeekExpression(value: string, totalWeeks = 30): number[] {
  const weeks = new Set<number>()
  const normalizedValue = value.replace(/[－—~～]/g, '-').replace(/[（]/g, '(').replace(/[）]/g, ')')
    .replace(/\s+/g, '').replace(/\([^()]*节[^()]*\)/g, '').replace(/第(?=\d)/g, '').replace(/[周()]/g, '')
  if (!normalizedValue) return []
  for (const token of normalizedValue.split(/[,，、;；]/)) {
    const match = token.match(/^(单|双)?(\d+)(?:-(\d+))?(单|双)?$/)
    if (!match) throw new ScheduleParseError(`无法识别周次：${token}`)
    const start = Number(match[2])
    const end = Number(match[3] || match[2])
    const parity = match[1] || match[4]
    if (start < 1 || end > totalWeeks || start > end) throw new ScheduleParseError(`周次需在 1-${totalWeeks} 内：${token}`)
    for (let week = start; week <= end; week += 1) {
      if (parity === '单' && week % 2 === 0) continue
      if (parity === '双' && week % 2 !== 0) continue
      weeks.add(week)
    }
  }
  return [...weeks].sort((left, right) => left - right)
}

function periodRanges(value: string, maxPeriod = QLU_PERIODS.length): Array<[number, number]> {
  const normalizedValue = value.replace(/[－—~～]/g, '-').replace(/[（]/g, '(').replace(/[）]/g, ')')
  const group = [...normalizedValue.matchAll(/\(([^()]*)\)/g)].map(match => match[1]).find(part => part.includes('节'))
  if (!group) return []
  return group.split(/[,，、;；]/).map(raw => {
    const token = raw.replace(/[第节\s]/g, '')
    const match = token.match(/^(\d+)(?:-(\d+))?$/)
    if (!match) throw new ScheduleParseError(`无法识别节次：${raw.trim()}`)
    const start = Number(match[1])
    const end = Number(match[2] || match[1])
    if (start < 1 || end > maxPeriod || start > end) throw new ScheduleParseError(`节次需在 1-${maxPeriod} 内：${raw.trim()}`)
    return [start, end]
  })
}

function defaultTermSettings(academicYear: string, semester: string): { startDate: string; totalWeeks: number } {
  if (academicYear === '2026-2027' && semester === '1') return { startDate: '2026-09-07', totalWeeks: 19 }
  const year = Number(academicYear.slice(0, 4)) || new Date().getFullYear()
  return { startDate: semester === '2' ? `${year + 1}-03-01` : `${year}-09-01`, totalWeeks: 20 }
}

function splitTeachers(value: string): string[] {
  return unique(value.split(/[,，、]/).map(item => item.trim()).filter(Boolean))
}

type ParsedCourseCell = {
  course: Omit<ScheduleCourse, 'id' | 'color' | 'meetings'>
  meetings: Array<Omit<ScheduleMeeting, 'id'>>
}

function parseCourseCell(value: string, weekday: number, totalWeeks: number): ParsedCourseCell | null {
  const parts = value.replace(/\r?\n/g, '').split('◇').map(item => item.trim()).filter(Boolean)
  if (parts.length < 2) return null
  const schedulePart = parts.find(part => /周.*节/.test(part)) || ''
  const scheduleIndex = parts.indexOf(schedulePart)
  const ranges = periodRanges(schedulePart)
  if (scheduleIndex < 0 || !ranges.length) return null
  const teachingClass = value.match(/教学班[：:]\s*([^◇]+)/)?.[1]?.trim() || ''
  const creditValue = finiteNumber(value.match(/学分[：:]\s*([\d.]+)/)?.[1] || '')
  const teachers = splitTeachers(parts[scheduleIndex + 2] || '')
  const weeks = parseWeekExpression(schedulePart, totalWeeks)
  return {
    course: {
      name: parts[0],
      code: '',
      teachingClass,
      teachers,
      credit: creditValue,
      note: '',
    },
    meetings: ranges.map(([startPeriod, endPeriod]) => ({
      weeks,
      weekday,
      startPeriod,
      endPeriod,
      location: parts[scheduleIndex + 1] || '',
      teachers,
      source: 'imported',
    })),
  }
}

function pendingNameAndTeachers(value: string, knownNames: string[]): { name: string; teachers: string[] } {
  const known = [...knownNames].sort((left, right) => right.length - left.length).find(name => {
    if (!value.startsWith(name)) return false
    const suffix = value.slice(name.length).trim()
    return !suffix || suffix.split(/[,，、]/).every(part => /^[\u4e00-\u9fff·]{2,4}$/.test(part.trim()))
  })
  if (known) return { name: known, teachers: splitTeachers(value.slice(known.length)) }
  const comma = value.search(/[,，、]/)
  if (comma > 3) {
    const firstPart = value.slice(0, comma)
    const teacherLength = firstPart.length >= 3 ? 3 : 2
    return {
      name: firstPart.slice(0, -teacherLength).trim(),
      teachers: splitTeachers(`${firstPart.slice(-teacherLength)},${value.slice(comma + 1)}`),
    }
  }
  const single = value.match(/^(.+)([\u4e00-\u9fff]{3})$/)
  return single ? { name: single[1].trim(), teachers: [single[2]] } : { name: value.trim(), teachers: [] }
}

function mergeCourse(courses: ScheduleCourse[], parsed: ParsedCourseCell, meetings: ScheduleMeeting[]) {
  const key = parsed.course.teachingClass || parsed.course.code || parsed.course.name
  let course = courses.find(item => (item.teachingClass || item.code || item.name) === key)
  if (!course) {
    course = {
      ...parsed.course,
      id: `course-${courses.length + 1}`,
      color: SCHEDULE_COLORS[courses.length % SCHEDULE_COLORS.length],
      meetings: [],
    }
    courses.push(course)
  }
  course.teachers = unique([...course.teachers, ...parsed.course.teachers])
  course.meetings.push(...meetings)
}

export class ScheduleParseError extends Error {
  constructor(message: string) {
    super(message)
    this.name = 'ScheduleParseError'
  }
}

function addPendingCourses(courses: ScheduleCourse[], items: string[], warnings: string[], meetingNumber: number): number {
  for (const item of items) {
    try {
      const [identity = '', weeksText = '', location = ''] = item.split('/').map(part => part.trim())
      const withoutCount = identity.replace(/\(共\d+周\)$/, '')
      const { name, teachers } = pendingNameAndTeachers(withoutCount, courses.map(course => course.name))
      if (!name) throw new ScheduleParseError('课程名称为空')
      let course = courses.find(candidate => candidate.name === name)
      if (!course) {
        course = {
          id: `course-${courses.length + 1}`,
          name,
          code: '',
          teachingClass: '',
          teachers,
          credit: null,
          color: SCHEDULE_COLORS[courses.length % SCHEDULE_COLORS.length],
          note: '',
          meetings: [],
        }
        courses.push(course)
      }
      course.teachers = unique([...course.teachers, ...teachers])
      course.meetings.push({
        id: `meeting-${++meetingNumber}`,
        weeks: parseWeekExpression(weeksText, 30),
        weekday: null,
        startPeriod: null,
        endPeriod: null,
        location: location === '无' ? '' : location,
        teachers,
        source: 'imported',
      })
    } catch (error) { warnings.push(`${item.slice(0, 40)}：${error instanceof Error ? error.message : String(error)}`) }
  }
  return meetingNumber
}

function mergeAdjacentMeetings(courses: ScheduleCourse[]): void {
  for (const course of courses) {
    const merged: ScheduleMeeting[] = []
    const meetings = [...course.meetings].sort((left, right) =>
      (left.weekday ?? 8) - (right.weekday ?? 8) || (left.startPeriod ?? 99) - (right.startPeriod ?? 99))
    for (const meeting of meetings) {
      const previous = merged[merged.length - 1]
      const sameSlot = previous && previous.weekday !== null && meeting.weekday === previous.weekday
        && previous.location === meeting.location
        && JSON.stringify(previous.weeks) === JSON.stringify(meeting.weeks)
        && JSON.stringify([...previous.teachers].sort()) === JSON.stringify([...meeting.teachers].sort())
      if (sameSlot && previous.endPeriod !== null && meeting.startPeriod !== null && meeting.endPeriod !== null
        && meeting.startPeriod <= previous.endPeriod + 1) {
        previous.endPeriod = Math.max(previous.endPeriod, meeting.endPeriod)
      } else {
        merged.push({ ...meeting })
      }
    }
    course.meetings = merged
  }
}

function schedulePreview(
  courses: ScheduleCourse[], warnings: string[], academicYear: string, semester: string, now: Date,
): ScheduleImportPreview {
  if (!courses.length) throw new ScheduleParseError('课表中没有可识别的课程')
  mergeAdjacentMeetings(courses)
  const defaults = defaultTermSettings(academicYear, semester)
  const schedule: ScheduleBook = {
    schemaVersion: 1,
    id: `schedule-${now.getTime()}`,
    name: `${academicYear} 第${semester}学期课表`,
    academicYear,
    semester,
    ...defaults,
    weekendMode: 'show',
    showOtherWeekCourses: true,
    periods: QLU_PERIODS.map(period => ({ ...period })),
    noClassDates: [],
    courses,
    updatedAt: now.toISOString(),
  }
  const meetings = courses.flatMap(course => course.meetings)
  const lastWeek = Math.max(0, ...meetings.flatMap(meeting => meeting.weeks))
  if (lastWeek > schedule.totalWeeks) {
    schedule.totalWeeks = lastWeek
    warnings.push(`检测到第 ${lastWeek} 周课程，已扩展学期周数，请确认校历。`)
  }
  if (!(academicYear === '2026-2027' && semester === '1')) warnings.push('开学日期为估计值，请按学校校历确认；星期列按所在周的周一对齐。')
  return {
    schedule,
    scheduledMeetings: meetings.filter(meeting => meeting.weekday !== null).length,
    pendingMeetings: meetings.filter(meeting => meeting.weekday === null).length,
    warnings,
  }
}

export function parseQluScheduleDom(dom: QluScheduleDomPayload, now = new Date()): ScheduleImportPreview {
  if (!dom || !Array.isArray(dom.records) || !Number.isInteger(dom.candidateCount) || dom.candidateCount < 1) {
    throw new ScheduleParseError('网页课表数据不完整')
  }
  if (dom.records.length !== dom.candidateCount) throw new ScheduleParseError('网页课表课程块数量不一致')
  if (!/^(20\d{2})-(20\d{2})$/.test(dom.academicYear) || !['1', '2'].includes(dom.semester)) {
    throw new ScheduleParseError('网页课表学年或学期无效')
  }
  const courses: ScheduleCourse[] = []
  const failures: string[] = []
  let meetingNumber = 0
  for (const record of dom.records) {
    try {
      const name = typeof record.name === 'string' ? record.name.trim() : ''
      const scheduleText = typeof record.scheduleText === 'string' ? record.scheduleText.trim() : ''
      if (!name) throw new ScheduleParseError('课程名称为空')
      if (!Number.isInteger(record.weekday) || record.weekday < 1 || record.weekday > 7) throw new ScheduleParseError('星期无效')
      const ranges = periodRanges(scheduleText)
      const weeks = parseWeekExpression(scheduleText, 30)
      if (!ranges.length || !weeks.length) throw new ScheduleParseError('周次或节次为空')
      const teacherText = typeof record.teacherText === 'string' ? record.teacherText : ''
      const teachers = splitTeachers(teacherText)
      const parsed: ParsedCourseCell = {
        course: {
          name,
          code: typeof record.code === 'string' ? record.code.trim() : '',
          teachingClass: typeof record.teachingClass === 'string' ? record.teachingClass.trim() : '',
          teachers,
          credit: finiteNumber(typeof record.creditText === 'string' ? record.creditText : ''),
          note: typeof record.note === 'string' ? record.note.trim() : '',
        },
        meetings: ranges.map(([startPeriod, endPeriod]) => ({
          weeks,
          weekday: record.weekday,
          startPeriod,
          endPeriod,
          location: typeof record.location === 'string' ? record.location.trim() : '',
          teachers,
          source: 'imported',
        })),
      }
      const meetings = parsed.meetings.map(meeting => ({ ...meeting, id: `meeting-${++meetingNumber}` }))
      mergeCourse(courses, parsed, meetings)
    } catch (error) {
      const label = typeof record?.rawText === 'string' ? record.rawText : typeof record?.name === 'string' ? record.name : '未知课程块'
      failures.push(`${label.slice(0, 40)}：${error instanceof Error ? error.message : String(error)}`)
    }
  }
  if (failures.length) throw new ScheduleParseError(`网页课表有 ${failures.length} 个课程块解析失败：${failures.join('；')}`)
  const warnings: string[] = []
  addPendingCourses(courses, Array.isArray(dom.pendingItems) ? dom.pendingItems : [], warnings, meetingNumber)
  return schedulePreview(courses, warnings, dom.academicYear, dom.semester, now)
}

function apiText(value: unknown): string {
  if (typeof value === 'string') return value.trim()
  if (typeof value === 'number' && Number.isFinite(value)) return String(value)
  return ''
}

function normalizeApiAcademicYear(raw: string): string {
  const value = raw.trim()
  const range = value.match(/^(20\d{2})\s*[-－—]\s*(20\d{2})$/)
  if (range && Number(range[2]) === Number(range[1]) + 1) return `${range[1]}-${range[2]}`
  if (/^20\d{2}$/.test(value)) return `${value}-${Number(value) + 1}`
  return ''
}

function normalizeApiSemester(raw: string): string {
  const value = raw.trim()
  if (!value) return ''
  if (value === '3' || value === '1' || value === '一' || value.includes('第一')) return '1'
  if (value === '12' || value === '2' || value === '二' || value.includes('第二')) return '2'
  return ''
}

function resolveApiTerm(payload: QluScheduleApiPayload): { academicYear: string; semester: string } {
  const meta: QluScheduleApiMeta = payload.xsxx && typeof payload.xsxx === 'object' ? payload.xsxx : {}
  const academicYear = [payload.academicYear, meta.XNMC, meta.XNM]
    .map(item => normalizeApiAcademicYear(apiText(item)))
    .find(Boolean) || ''
  const semester = [payload.semester, meta.XQMMC, meta.XQM]
    .map(item => normalizeApiSemester(apiText(item)))
    .find(Boolean) || ''
  if (!academicYear || !semester) throw new ScheduleParseError('教务课表学年或学期无效')
  return { academicYear, semester }
}

function parseApiPeriodRanges(raw: string, maxPeriod = QLU_PERIODS.length): Array<[number, number]> {
  const normalizedValue = raw.replace(/[－—~～]/g, '-').replace(/第|节|\s+/g, '')
  if (!normalizedValue) return []
  return normalizedValue.split(/[,，、;；]+/).filter(Boolean).map(token => {
    const match = token.match(/^(\d+)(?:-(\d+))?$/)
    if (!match) throw new ScheduleParseError(`无法识别节次：${token}`)
    const start = Number(match[1])
    const end = Number(match[2] || match[1])
    if (start < 1 || end > maxPeriod || start > end) {
      throw new ScheduleParseError(`节次需在 1-${maxPeriod} 内：${token}`)
    }
    return [start, end]
  })
}

function parseOldzcBitmask(raw: unknown, totalWeeks = 30): number[] | null {
  const text = apiText(raw)
  if (!/^\d+$/.test(text)) return null
  const mask = BigInt(text)
  if (mask <= 0n) return null
  const weeks: number[] = []
  for (let week = 1; week <= totalWeeks; week += 1) {
    if ((mask & (1n << BigInt(week - 1))) !== 0n) weeks.push(week)
  }
  return weeks.length ? weeks : null
}

function cleanApiOptionalText(raw: unknown): string {
  const value = apiText(raw)
  return value === '无' ? '' : value
}

export function parseQluScheduleApi(payload: QluScheduleApiPayload, now = new Date()): ScheduleImportPreview {
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    throw new ScheduleParseError('教务接口课表数据不完整')
  }
  const hasKbList = payload.kbList !== undefined
  const hasSjkList = payload.sjkList !== undefined
  if ((hasKbList && !Array.isArray(payload.kbList)) || (hasSjkList && !Array.isArray(payload.sjkList))) {
    throw new ScheduleParseError('教务接口课表数据格式无效')
  }
  if (!Array.isArray(payload.kbList) && !Array.isArray(payload.sjkList)) {
    throw new ScheduleParseError('教务接口课表数据不完整')
  }
  const { academicYear, semester } = resolveApiTerm(payload)
  const kbList = payload.kbList ?? []
  const sjkList = payload.sjkList ?? []
  const courses: ScheduleCourse[] = []
  const warnings: string[] = []
  const failures: string[] = []
  let meetingNumber = 0

  for (const item of kbList) {
    try {
      if (!item || typeof item !== 'object' || Array.isArray(item)) {
        throw new ScheduleParseError('课程条目无效')
      }
      const name = apiText(item.kcmc)
      if (!name) throw new ScheduleParseError('课程名称为空')
      const weekdayRaw = apiText(item.xqj)
      const weekday = /^[1-7]$/.test(weekdayRaw) ? Number(weekdayRaw) : NaN
      if (!Number.isInteger(weekday)) throw new ScheduleParseError(`星期无效：${weekdayRaw || '空'}`)
      const periodText = apiText(item.jcs) || apiText(item.jcor)
      const ranges = parseApiPeriodRanges(periodText)
      if (!ranges.length) throw new ScheduleParseError('节次为空')
      const zcdText = apiText(item.zcd)
      const oldzcWeeks = parseOldzcBitmask(item.oldzc, 30)
      let weeks: number[] = []
      if (zcdText) {
        weeks = parseWeekExpression(zcdText, 30)
        if (oldzcWeeks && JSON.stringify(weeks) !== JSON.stringify(oldzcWeeks)) {
          warnings.push(`${name}：周次文本「${zcdText}」与位掩码不一致，已采用周次文本。`)
        }
      } else if (oldzcWeeks) {
        weeks = oldzcWeeks
      }
      if (!weeks.length) throw new ScheduleParseError('周次为空')
      // 仅使用 xm 字段作为授课教师；zcmc 为教师职称，绝不能误作周次或教师。
      const teachers = splitTeachers(apiText(item.xm))
      const parsed: ParsedCourseCell = {
        course: {
          name,
          code: apiText(item.kch),
          teachingClass: apiText(item.jxbmc),
          teachers,
          credit: finiteNumber(apiText(item.xf)),
          note: cleanApiOptionalText(item.xkbz),
        },
        meetings: ranges.map(([startPeriod, endPeriod]) => ({
          weeks,
          weekday,
          startPeriod,
          endPeriod,
          location: cleanApiOptionalText(item.cdmc),
          teachers,
          source: 'imported',
        })),
      }
      const meetings = parsed.meetings.map(meeting => ({ ...meeting, id: `meeting-${++meetingNumber}` }))
      mergeCourse(courses, parsed, meetings)
    } catch (error) {
      const label = item && typeof item === 'object' ? (apiText(item.kcmc) || '未知课程') : '未知课程'
      failures.push(`${label.slice(0, 40)}：${error instanceof Error ? error.message : String(error)}`)
    }
  }
  if (failures.length) {
    throw new ScheduleParseError(`教务接口课表有 ${failures.length} 个课程条目解析失败：${failures.join('；')}`)
  }

  for (const item of sjkList) {
    if (!item || typeof item !== 'object' || Array.isArray(item)) continue
    const name = apiText(item.kcmc)
    const rawFallback = apiText(item.sjkcgs) || apiText(item.qtkcgs)
    if (!name) {
      if (rawFallback) {
        meetingNumber = addPendingCourses(courses, [rawFallback], warnings, meetingNumber)
      }
      continue
    }
    try {
      const teachers = splitTeachers(apiText(item.jsxm))
      const credit = finiteNumber(apiText(item.xf))
      const parts = rawFallback ? rawFallback.split('/').map(part => part.trim()) : []
      const weeksText = apiText(item.qsjsz) || parts[1] || ''
      const location = cleanApiOptionalText(parts[2] || '')
      const weeks = weeksText ? parseWeekExpression(weeksText, 30) : []
      if (!weeks.length) throw new ScheduleParseError('实践课周次为空')
      let course = courses.find(candidate => candidate.name === name)
      if (!course) {
        course = {
          id: `course-${courses.length + 1}`,
          name,
          code: '',
          teachingClass: '',
          teachers,
          credit,
          color: SCHEDULE_COLORS[courses.length % SCHEDULE_COLORS.length],
          note: '',
          meetings: [],
        }
        courses.push(course)
      } else if (course.credit === null && credit !== null) {
        course.credit = credit
      }
      course.teachers = unique([...course.teachers, ...teachers])
      course.meetings.push({
        id: `meeting-${++meetingNumber}`,
        weeks,
        weekday: null,
        startPeriod: null,
        endPeriod: null,
        location,
        teachers,
        source: 'imported',
      })
    } catch (error) {
      warnings.push(`${name.slice(0, 40)}：${error instanceof Error ? error.message : String(error)}`)
    }
  }

  return schedulePreview(courses, warnings, academicYear, semester, now)
}

export function parseScheduleRows(source: GradeWorkbookRows, now = new Date()): ScheduleImportPreview {
  const headerIndex = source.rows.slice(0, 10).findIndex(row => row.some(cell => normalized(cell) === '星期一'))
  if (headerIndex < 0) throw new ScheduleParseError('课表中没有找到星期表头')
  const headers = source.rows[headerIndex].map(normalized)
  const dayColumns = new Map<number, number>()
  const dayNames = ['星期一', '星期二', '星期三', '星期四', '星期五', '星期六', '星期日']
  dayNames.forEach((name, day) => {
    const column = headers.indexOf(name)
    if (column >= 0) dayColumns.set(column, day + 1)
  })

  const heading = source.rows.slice(0, headerIndex + 1).flat().join(' ')
  const term = heading.match(/(20\d{2})-(20\d{2})年第([12])学期/)
  const academicYear = term ? `${term[1]}-${term[2]}` : `${now.getFullYear()}-${now.getFullYear() + 1}`
  const semester = term?.[3] || '1'
  const courses: ScheduleCourse[] = []
  const warnings: string[] = []
  const scheduledFailures: string[] = []
  let meetingNumber = 0

  for (const row of source.rows.slice(headerIndex + 1)) {
    if (/^其[他它]课程/.test(normalized(row[0] || ''))) break
    for (const [column, weekday] of dayColumns) {
      const value = (row[column] || '').trim()
      if (!value) continue
      // 教务导出的 XLS 可能把课程名和后面的 ◇周次再拆成两行（"课程名\r\n◇周次"），
      // 手动构造或旧格式则是"课程名◇周次"，两种都要能切分：课程名后可跟任意空白/换行，
      // 周次可为"第N周/单/双/N-M周"等形态。否则同一单元格含多门课时会被整体丢弃。
      const blocks = value.split(/(?:\r?\n|[;；])+\s*(?=[^◇\r\n]+(?:\r?\n\s*)?◇\s*(?:第|单|双|\d)[^◇]*周)/)
      for (const block of blocks) {
        try {
          if ((block.match(/周[^◇]*节/g) || []).length > 1) throw new ScheduleParseError('同一单元格含多个时段，请核对原文件')
          const parsed = parseCourseCell(block, weekday, 30)
          if (parsed) {
            const meetings = parsed.meetings.map(meeting => ({ ...meeting, id: `meeting-${++meetingNumber}` }))
            mergeCourse(courses, parsed, meetings)
          }
          else scheduledFailures.push(`无法识别课程单元格：${block.slice(0, 40)}`)
        } catch (error) { scheduledFailures.push(`${block.slice(0, 40)}：${error instanceof Error ? error.message : String(error)}`) }
      }
    }
  }

  if (scheduledFailures.length) {
    throw new ScheduleParseError(`课表有 ${scheduledFailures.length} 个课程块解析失败：${scheduledFailures.join('；')}`)
  }
  const other = source.rows.find(row => /^其[他它]课程/.test(normalized(row[0] || '')))?.[0] || ''
  const pendingItems = other.replace(/^\s*其[他它]课程[：:]?/, '').split(/\s*;\s*/).map(item => item.trim()).filter(Boolean)
  addPendingCourses(courses, pendingItems, warnings, meetingNumber)
  return schedulePreview(courses, warnings, academicYear, semester, now)
}

export function weekForDate(schedule: ScheduleBook, date = new Date()): number {
  const start = datesForWeek(schedule, 1)[0]
  return Math.floor((Date.UTC(date.getFullYear(), date.getMonth(), date.getDate())
    - Date.UTC(start.getFullYear(), start.getMonth(), start.getDate())) / 604_800_000) + 1
}

export function datesForWeek(schedule: ScheduleBook, week: number): Date[] {
  const start = new Date(`${schedule.startDate}T00:00:00`)
  start.setDate(start.getDate() - (start.getDay() + 6) % 7)
  start.setDate(start.getDate() + (week - 1) * 7)
  return Array.from({ length: 7 }, (_, index) => new Date(start.getFullYear(), start.getMonth(), start.getDate() + index))
}

export function isNoClassDate(schedule: ScheduleBook, date: Date): NoClassDate | undefined {
  const key = `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`
  return schedule.noClassDates.find(item => item.date === key)
}

function dateKey(date: Date): string {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`
}

export function dateOverrideFor(schedule: ScheduleBook, date: Date): ScheduleDateOverride | undefined {
  return schedule.dateOverrides?.find(item => item.date === dateKey(date))
}

function isOverrideSourceDate(schedule: ScheduleBook, date: Date): boolean {
  const key = dateKey(date)
  return Boolean(schedule.dateOverrides?.some(item => item.sourceDate === key))
}

/** Returns the timetable source date for a displayed calendar date. */
export function effectiveScheduleDate(schedule: ScheduleBook, date: Date): Date {
  const override = dateOverrideFor(schedule, date)
  return override ? new Date(`${override.sourceDate}T00:00:00`) : date
}

export function visibleWeekdays(schedule: ScheduleBook, week: number): number[] {
  if (schedule.weekendMode === 'show') return [1, 2, 3, 4, 5, 6, 7]
  if (schedule.weekendMode === 'hide') return [1, 2, 3, 4, 5]
  const hasWeekend = schedule.courses.some(course => course.meetings.some(
    meeting => (meeting.weekday === 6 || meeting.weekday === 7) && meeting.weeks.includes(week),
  ))
  const weekDates = datesForWeek(schedule, week)
  const hasOverrideWeekend = weekDates.some((date, index) => index >= 5 && dateOverrideFor(schedule, date))
  if (hasOverrideWeekend) return [1, 2, 3, 4, 5, 6, 7]
  return hasWeekend ? [1, 2, 3, 4, 5, 6, 7] : [1, 2, 3, 4, 5]
}

export function meetingConflicts(meetings: ScheduleMeeting[]): [string, string][] {
  const scheduled = meetings.filter(meeting => meeting.weekday && meeting.startPeriod && meeting.endPeriod)
  const conflicts: [string, string][] = []
  for (let left = 0; left < scheduled.length; left += 1) {
    for (let right = left + 1; right < scheduled.length; right += 1) {
      const a = scheduled[left]
      const b = scheduled[right]
      if (a.weekday !== b.weekday || Math.max(a.startPeriod!, b.startPeriod!) > Math.min(a.endPeriod!, b.endPeriod!)) continue
      if (a.weeks.some(week => b.weeks.includes(week))) conflicts.push([a.id, b.id])
    }
  }
  return conflicts
}

export type SchedulePlacement = { course: ScheduleCourse; meeting: ScheduleMeeting }
export type ScheduleSegment = {
  key: string
  weekday: number
  startPeriod: number
  endPeriod: number
  candidates: SchedulePlacement[]
  item: SchedulePlacement
  continued: boolean
  otherWeek?: true
}

/** Display-only segments. Original meetings remain intact for editing and export. */
export function scheduleSegments(
  schedule: ScheduleBook, week: number, choices: Record<string, string> = {}, showOtherWeekCourse = false,
): ScheduleSegment[] {
  const result: ScheduleSegment[] = []
  const scheduled = schedule.courses.flatMap(course => course.meetings
    .filter(meeting => meeting.weekday !== null && meeting.startPeriod !== null && meeting.endPeriod !== null)
    .map(meeting => ({ course, meeting })))
  const dates = datesForWeek(schedule, week)
  for (const weekday of visibleWeekdays(schedule, week)) {
    const targetDate = dates[weekday - 1]
    const sourceDate = effectiveScheduleDate(schedule, targetDate)
    const sourceNoClass = Boolean(isNoClassDate(schedule, sourceDate) || isOverrideSourceDate(schedule, targetDate))
    const override = dateOverrideFor(schedule, targetDate)
    const sourceWeek = weekForDate(schedule, sourceDate)
    const sourceWeekday = sourceDate.getDay() === 0 ? 7 : sourceDate.getDay()
    if (sourceNoClass && !override) continue
    const meetings = schedule.courses.flatMap(course => course.meetings
      .filter(meeting => meeting.weekday === sourceWeekday && meeting.startPeriod !== null
        && meeting.endPeriod !== null && meeting.weeks.includes(sourceWeek))
      .map(meeting => ({ course, meeting })))
    const day = meetings.sort((a, b) =>
      a.meeting.startPeriod! - b.meeting.startPeriod!
      || a.meeting.id.localeCompare(b.meeting.id))
    const boundaries = [...new Set(day.flatMap(({ meeting }) => [meeting.startPeriod!, meeting.endPeriod! + 1]))]
      .sort((a, b) => a - b)
    let previousDefault: SchedulePlacement | undefined
    for (let index = 0; index < boundaries.length - 1; index += 1) {
      const startPeriod = boundaries[index]
      const endPeriod = boundaries[index + 1] - 1
      const candidates = day.filter(({ meeting }) => meeting.startPeriod! <= startPeriod && meeting.endPeriod! >= endPeriod)
      if (!candidates.length) { previousDefault = undefined; continue }
      // Defaults must not depend on user choices in a neighbouring segment.
      previousDefault = candidates.find(item => item === previousDefault) || candidates[0]
      const key = JSON.stringify([schedule.id, schedule.startDate, week, weekday, startPeriod, endPeriod,
        candidates.map(({ course, meeting }) => [course.id, meeting.id, meeting.startPeriod, meeting.endPeriod, [...meeting.weeks].sort((a, b) => a - b)])])
      const item = candidates.find(item => item.meeting.id === choices[key]) || previousDefault
      result.push({ key, weekday, startPeriod, endPeriod, candidates, item, continued: startPeriod > item.meeting.startPeriod! })
    }
    // A make-up day is a one-off copy of the source date, not a recurring weekday.
    // Both clients show only that date's actual courses, never other-week previews.
    if (!showOtherWeekCourse || override) continue
    const future = scheduled.filter(({ meeting }) => meeting.weekday === weekday
      && !meeting.weeks.includes(week) && meeting.weeks.some(item => item > week)).sort((a, b) =>
      Number(b.meeting.weeks.includes(week + 1)) - Number(a.meeting.weeks.includes(week + 1))
      || a.meeting.weeks.find(item => item > week)! - b.meeting.weeks.find(item => item > week)!
      || a.meeting.startPeriod! - b.meeting.startPeriod!
      || a.meeting.id.localeCompare(b.meeting.id))
    for (const item of future) {
      const startPeriod = item.meeting.startPeriod!
      const endPeriod = item.meeting.endPeriod!
      if (result.some(segment => segment.weekday === weekday
        && Math.max(segment.startPeriod, startPeriod) <= Math.min(segment.endPeriod, endPeriod))) continue
      result.push({
        key: JSON.stringify([schedule.id, schedule.startDate, week, weekday, 'other-week', item.meeting.id]),
        weekday, startPeriod, endPeriod, candidates: [item], item, continued: false, otherWeek: true,
      })
    }
  }
  return result
}

export function parseScheduleBackup(payload: string): ScheduleBook {
  if (new TextEncoder().encode(payload).length > 2 * 1024 * 1024) throw new ScheduleParseError('课表备份超过 2 MiB')
  let value: unknown
  try { value = JSON.parse(payload) } catch { throw new ScheduleParseError('课表备份不是有效的 JSON 文件') }
  validateSchedule(value)
  return value
}

export function validateSchedule(value: unknown): asserts value is ScheduleBook {
  const record = (v: unknown): v is Record<string, any> => !!v && typeof v === 'object' && !Array.isArray(v)
  const text = (v: unknown): v is string => typeof v === 'string'
  const name = (v: unknown) => text(v) && v.trim().length > 0 && v.length <= 120
  const integer = (v: unknown, max: number) => Number.isInteger(v) && Number(v) >= 1 && Number(v) <= max
  const texts = (v: unknown) => Array.isArray(v) && v.every(text)
  const date = (v: unknown) => text(v) && /^\d{4}-\d{2}-\d{2}$/.test(v)
    && Number.isFinite(Date.parse(v)) && new Date(v).toISOString().slice(0, 10) === v
  const time = (v: unknown) => text(v) && /^(?:[01]\d|2[0-3]):[0-5]\d$/.test(v)
  const require = (ok: boolean, message: string) => { if (!ok) throw new ScheduleParseError(message) }
  require(record(value), '课表格式不受支持')
  if (!record(value)) return
  const s = value
  require(s.schemaVersion === 1, '课表格式不受支持')
  require(name(s.id) && name(s.name) && text(s.academicYear) && text(s.semester)
    && text(s.updatedAt) && Number.isFinite(Date.parse(s.updatedAt)), '课表基本信息无效')
  require(date(s.startDate) && integer(s.totalWeeks, 30), '开学日期需有效，学期周数需为 1–30 的整数')
  require(['auto', 'show', 'hide'].includes(s.weekendMode), '周末显示设置无效')
  require(s.showOtherWeekCourses === undefined || typeof s.showOtherWeekCourses === 'boolean', '非本周课程显示设置无效')
  require(Array.isArray(s.periods) && s.periods.length === 11 && s.periods.every((p: unknown, i: number) =>
    record(p) && p.period === i + 1 && time(p.start) && time(p.end) && p.start < p.end), '需提供 11 节有效的上课时间，结束时间须晚于开始时间')
  require(Array.isArray(s.noClassDates) && s.noClassDates.every((d: unknown) => record(d) && date(d.date) && text(d.reason)), '停课日期格式无效')
  require(s.dateOverrides === undefined || (Array.isArray(s.dateOverrides) && s.dateOverrides.every((d: unknown) =>
    record(d) && date(d.date) && date(d.sourceDate) && text(d.reason) && d.date !== d.sourceDate)), '调休日期格式无效')
  require(Array.isArray(s.courses), '课程列表无效')
  const courseIds = new Set<string>(), meetingIds = new Set<string>()
  for (const c of s.courses) {
    require(record(c) && name(c.id) && !courseIds.has(c.id) && name(c.name) && texts(c.teachers)
      && text(c.code) && text(c.teachingClass) && text(c.note) && /^#[0-9a-f]{6}$/i.test(c.color)
      && (c.credit === null || (typeof c.credit === 'number' && Number.isFinite(c.credit) && c.credit >= 0))
      && Array.isArray(c.meetings), '课程信息不完整或编号重复')
    courseIds.add(c.id)
    for (const m of c.meetings) {
      require(record(m) && name(m.id) && !meetingIds.has(m.id) && texts(m.teachers) && text(m.location)
        && ['manual', 'imported'].includes(m.source) && Array.isArray(m.weeks)
        && m.weeks.every((w: unknown, i: number) => integer(w, 30) && (i === 0 || (w as number) > m.weeks[i - 1]))
        && (m.weekday === null ? m.startPeriod === null && m.endPeriod === null
          : integer(m.weekday, 7) && integer(m.startPeriod, 11) && integer(m.endPeriod, 11) && m.startPeriod <= m.endPeriod), '课程时段、周次或编号无效')
      meetingIds.add(m.id)
    }
  }
}

export function formatScheduleWeeks(weeks: number[]): string {
  return weeks.length ? `${weeks.join('、')} 周` : '未安排周次'
}

export function gradePoint(score: string): number | null {
  const normalizedScore = normalized(score).toUpperCase()
  if (normalizedScore in LETTER_POINTS) return LETTER_POINTS[normalizedScore]
  if (normalizedScore in CHINESE_POINTS) return CHINESE_POINTS[normalizedScore]
  const numeric = finiteNumber(score)
  if (numeric === null || numeric < 0 || numeric > 100) return null
  if (numeric >= 95) return 5
  if (numeric >= 60) return numeric / 10 - 4.5
  return 0
}

export function parseGradeRows(source: GradeWorkbookRows): GPAWorkbook {
  if (!source.rows.length) throw new GPAParseError('Excel 中没有成绩数据')

  let headerRowIndex = -1
  let headers: string[] = []
  for (let index = 0; index < Math.min(source.rows.length, 10); index += 1) {
    const candidate = source.rows[index].map(normalized)
    const names = new Set(candidate)
    if (REQUIRED_GPA_HEADERS.every(name => names.has(name))) {
      headerRowIndex = index
      headers = candidate
      break
    }
  }
  if (headerRowIndex < 0) throw new GPAParseError('文件缺少课程名称、学分、成绩或成绩分项列')

  const columns = new Map<string, number>()
  headers.forEach((name, index) => { if (name) columns.set(name, index) })
  const groups = new Map<string, Record<string, string>[]>()
  for (const row of source.rows.slice(headerRowIndex + 1)) {
    const record: Record<string, string> = {}
    for (const [name, index] of columns) record[name] = (row[index] ?? '').trim()
    if (!Object.values(record).some(Boolean) || !record['课程名称']) continue
    const key = JSON.stringify([
      record['学年'] ?? '',
      record['学期'] ?? '',
      record['课程代码'] ?? '',
      record['教学班'] ?? '',
      record['课程名称'] ?? '',
    ])
    const records = groups.get(key) ?? []
    records.push(record)
    groups.set(key, records)
  }

  const courses: GPACourse[] = []
  const warnings: string[] = []
  let number = 0
  for (const records of groups.values()) {
    number += 1
    const first = records[0]
    const components: GPAScoreRow[] = records.map(record => ({
      name: record['成绩分项'] || '未命名分项',
      score: record['成绩'] || '',
      isFinal: ['总评', '总评成绩'].includes(normalized(record['成绩分项'] || '')),
    }))
    const finals = components.filter(component => component.isFinal)
    const finalScore = finals[finals.length - 1]?.score ?? ''
    const credit = finiteNumber(first['学分'] || '')
    let point = finalScore ? gradePoint(finalScore) : null
    let issue = ''
    if (!finals.length) issue = '没有找到总评成绩'
    else if (new Set(finals.map(item => item.score)).size > 1) {
      issue = '存在多个不同的总评成绩'
      point = null
    } else if (credit === null || credit <= 0) issue = '学分无法识别'
    else if (point === null) issue = '总评成绩无法识别'

    const name = first['课程名称'] || '未命名课程'
    if (issue) warnings.push(`${name}：${issue}`)
    courses.push({
      id: `course-${number}`,
      name,
      code: first['课程代码'] || '',
      college: first['开课学院'] || '',
      teachingClass: first['教学班'] || '',
      academicYear: first['学年'] || '',
      semester: first['学期'] || '',
      credit,
      components,
      finalScore,
      gradePoint: point,
      included: !issue,
      issue,
    })
  }

  if (!courses.length) throw new GPAParseError('Excel 中没有可识别的课程')
  return {
    fileName: source.fileName,
    rowCount: [...groups.values()].reduce((sum, records) => sum + records.length, 0),
    courses,
    warnings,
  }
}

export function calculateGpa(courses: GPACourse[]): GPASummary {
  const selected = courses.filter(course => course.included && course.credit !== null && course.gradePoint !== null)
  const totalCredits = selected.reduce((sum, course) => sum + (course.credit ?? 0), 0)
  const totalGradePoints = selected.reduce(
    (sum, course) => sum + (course.credit ?? 0) * (course.gradePoint ?? 0),
    0,
  )
  return {
    selectedCourses: selected.length,
    totalCredits,
    totalGradePoints,
    averageGpa: totalCredits > 0 ? totalGradePoints / totalCredits : null,
  }
}
export * from './credit'
