import { describe, expect, it } from 'vitest'
import {
  datesForWeek,
  parseQluScheduleApi,
  parseQluScheduleDom,
  parseScheduleBackup,
  parseScheduleRows,
  parseWeekExpression,
  validateSchedule,
  weekForDate,
} from './index'

const cell = (name: string, weeks = '1-16') => `${name}◇${weeks}周(1-2节)◇教室◇教师◇教学班：${name}`
const preview = (value = cell('甲'), term = '2026-2027年第1学期') => parseScheduleRows({fileName:'test.xls',rows:[[term],['','星期一'],['',value]]})
describe('schedule input boundaries', () => {
  it('validates every consumed backup field and real dates', () => {
    const book = preview().schedule
    expect(parseScheduleBackup(JSON.stringify(book))).toEqual(book)
    for (const patch of [{periods:undefined},{noClassDates:undefined},{totalWeeks:0},{startDate:'2026-02-30'},{courses:[null]}]) {
      expect(() => validateSchedule({...book,...patch})).toThrow()
    }
    expect(() => parseScheduleBackup('null')).toThrow('格式')
    book.periods[0].end = '08:00'
    expect(() => validateSchedule(book)).toThrow('上课时间')
  })
  it('preserves discrete, mixed and late weeks without partial acceptance', () => {
    expect(parseWeekExpression('1,3,5周')).toEqual([1,3,5])
    expect(parseWeekExpression('1-3周,5')).toEqual([1,2,3,5])
    expect(() => parseWeekExpression('1,错误,5')).toThrow()
    expect(preview(cell('甲','20-22')).schedule.totalWeeks).toBe(22)
    expect(preview(cell('甲','20-22')).schedule.courses[0].meetings[0].weeks).toEqual([20,21,22])
    expect(preview(cell('甲')+'\n'+cell('乙')).schedule.courses).toHaveLength(2)
  })
  it('expands multiple period ranges without filling the gap', () => {
    const course = preview('高等数学◇1-4周,7-9周(1-2节，5～6节)◇教室◇教师◇教学班：高数').schedule.courses[0]
    expect(course.meetings).toMatchObject([
      { weeks: [1,2,3,4,7,8,9], startPeriod: 1, endPeriod: 2 },
      { weeks: [1,2,3,4,7,8,9], startPeriod: 5, endPeriod: 6 },
    ])
    expect(() => preview('坏课程◇1-4周(0-2节)◇教室◇教师')).toThrow('课表有 1 个课程块解析失败')
    expect(() => preview(`${cell('正常课程')}\n坏课程◇1-4周(4-2节)◇教室◇教师`))
      .toThrow('课表有 1 个课程块解析失败')
  })
it('splits wrapped course names in multi-course cells', () => {
    const course = (name: string, schedule: string, wrapped = false) =>
      `${name}${wrapped ? '\r\n' : ''}◇${schedule}(1-2节)◇教室◇教师◇教学班：${name}`
    const result = preview([
      course('高等数学', '1-15周(单)'),
      course('线性代数', '2-16周(双)', true),
      course('劳动教育', '第12周', true),
    ].join('\r\n'))
    expect(result.warnings).toEqual([])
    expect(result.schedule.courses.map(item => item.name)).toEqual(['高等数学', '线性代数', '劳动教育'])
    expect(result.schedule.courses[0].meetings[0].weeks).toEqual([1,3,5,7,9,11,13,15])
    expect(result.schedule.courses[1].meetings[0].weeks).toEqual([2,4,6,8,10,12,14,16])
    expect(result.schedule.courses[2].meetings[0].weeks).toEqual([12])
  })
  it('splits real教务 cells where course name is followed by a newline before ◇', () => {
    // 真实教务导出格式：课程名\r\n◇周次◇...，同一单元格可含多门课（单双周交替）
    const realCell = (name: string, weeks = '1-16周(1-2节)') =>
      `${name}\r\n◇${weeks}◇教室◇教师◇教学班：${name}`
    const single = preview(realCell('马克思主义基本原理', '1-14周(1-2节)')).schedule
    expect(single.courses).toHaveLength(1)
    expect(single.courses[0].meetings[0].weeks).toEqual(Array.from({ length: 14 }, (_, i) => i + 1))
    // 同一单元格两门课（单双周交替）
    const two = preview(
      realCell('毛概', '1-13周(单)(7-8节)') + '\r\n' + realCell('概率论', '2-16周(双)(7-8节)'),
    ).schedule
    expect(two.courses.map(c => c.name)).toEqual(['毛概', '概率论'])
    expect(two.courses[0].meetings[0].weeks).toEqual([1, 3, 5, 7, 9, 11, 13])
    expect(two.courses[1].meetings[0].weeks).toEqual([2, 4, 6, 8, 10, 12, 14, 16])
  })
  it('keeps 第N周 cells and trailing spaces before ◇ splittable', () => {
    const realCell = (name: string, weeks: string, tail = '') => `${name}${tail}\r\n◇${weeks}◇教室◇教师◇教学班：${name}`
    // 两门课都是「第N周」形态，不能被整体丢弃
    const singleWeeks = preview([realCell('形势与政策', '第3周(1-2节)'), realCell('劳动教育', '第12周(3-4节)')].join('\r\n'))
    expect(singleWeeks.warnings).toEqual([])
    expect(singleWeeks.schedule.courses.map(item => item.name)).toEqual(['形势与政策', '劳动教育'])
    expect(singleWeeks.schedule.courses[1].meetings[0].weeks).toEqual([12])
    // 同一单元格混合两种形态：直接跟 ◇ 与换行后跟 ◇ 混用
    const mixed = preview(['数据结构◇1-15周(1-2节)◇教室◇教师', realCell('操作系统', '2-16周(双)(3-4节)')].join('\r\n'))
    expect(mixed.warnings).toEqual([])
    expect(mixed.schedule.courses.map(item => item.name)).toEqual(['数据结构', '操作系统'])
    // 备注换行里的「… 3周 …」不得被误判为新课程块，仍按单门课解析
    const noted = preview(`${cell('甲')}\r\n备注：实习 3周 另行安排`)
    expect(noted.schedule.courses.map(item => item.name)).toEqual(['甲'])
    expect(singleWeeks.schedule.courses[0].meetings[0].weeks).toEqual([3])
    // 「◇ 前有空格」不得被误判为新课程块（英文说明里的 "xxx 3周" 不能触发切分）
    // 课程名后有行尾空格
    const trailing = preview([realCell('高等数学', '1-15周(单)(1-2节)', ' '), realCell('线性代数', '2-16周(双)(1-2节)')].join('\r\n'))
    expect(trailing.warnings).toEqual([])
    expect(trailing.schedule.courses.map(item => item.name)).toEqual(['高等数学', '线性代数'])
  })
  it('accepts 第N周 expressions and degrades bad other-course items to warnings', () => {
    expect(parseWeekExpression('第18周')).toEqual([18])
    expect(parseWeekExpression('第1-3周,第5周')).toEqual([1,2,3,5])
    const result = parseScheduleRows({ fileName: 'test.xls', rows: [
      ['2026-2027年第1学期'], ['', '星期一'], ['', cell('甲')],
      ['其他课程：保密技术专业高级实践1李健,马宾(共1周)/第18周/无  ;   坏课程张三(共1周)/错误周次/无'],
    ] })
    const practice = result.schedule.courses.find(course => course.name.includes('高级实践'))
    expect(practice?.meetings[0]?.weeks).toEqual([18])
    expect(result.pendingMeetings).toBe(1)
    expect(result.warnings.some(warning => warning.includes('错误周次'))).toBe(true)
  })
  it('parses semantic QLU DOM records strictly and keeps pending courses', () => {
    const result = parseQluScheduleDom({
      academicYear: '2026-2027', semester: '1', candidateCount: 1,
      records: [{
        name: '软件项目管理', weekday: 3, scheduleText: '(3-4节，7-8节)1-15周(单)',
        location: '彩石校区 彩石南215216', teacherText: '张老师，李老师', creditText: '2.5', note: '校企合作',
      }],
      pendingItems: [
        '专业实践王老师(共1周)/第18周/无',
        '软件项目管理综合设计吕老师,史老师(共1周)/第16周/无',
      ],
    }, new Date('2026-09-02T08:00:00Z'))
    expect(result.scheduledMeetings).toBe(2)
    expect(result.pendingMeetings).toBe(2)
    expect(result.schedule.courses.some(course => course.name === '软件项目管理综合设计')).toBe(true)
    expect(result.schedule.courses[0]).toMatchObject({
      name: '软件项目管理', credit: 2.5, teachers: ['张老师', '李老师'], note: '校企合作',
    })
    expect(result.schedule.courses[0].meetings).toMatchObject([
      { weekday: 3, startPeriod: 3, endPeriod: 4, weeks: [1,3,5,7,9,11,13,15] },
      { weekday: 3, startPeriod: 7, endPeriod: 8, weeks: [1,3,5,7,9,11,13,15] },
    ])
    expect(() => parseQluScheduleDom({
      academicYear: '2026-2027', semester: '1', candidateCount: 2,
      records: [{ name: '只提取到一门', weekday: 1, scheduleText: '(1-2节)1-16周' }],
    })).toThrow('课程块数量不一致')
    expect(() => parseQluScheduleDom({
      academicYear: '2026-2027', semester: '1', candidateCount: 1,
      records: [{ name: '坏课程', weekday: 1, scheduleText: '(1-2节)错误周次', rawText: '坏课程原文' }],
    })).toThrow('坏课程原文')
  })
  it('merges only adjacent meetings with identical scheduling attributes', () => {
    const result = parseQluScheduleDom({
      academicYear: '2026-2027', semester: '1', candidateCount: 4,
      records: [
        { name: '合并课程', weekday: 1, scheduleText: '(1-2节)1-8周', location: 'A101', teacherText: '张老师' },
        { name: '合并课程', weekday: 1, scheduleText: '(3-4节)1-8周', location: 'A101', teacherText: '张老师' },
        { name: '合并课程', weekday: 1, scheduleText: '(6-7节)1-8周', location: 'A101', teacherText: '张老师' },
        { name: '合并课程', weekday: 1, scheduleText: '(8节)1-8周', location: 'A102', teacherText: '张老师' },
      ],
    }).schedule.courses[0].meetings
    expect(result).toMatchObject([
      { startPeriod: 1, endPeriod: 4, location: 'A101' },
      { startPeriod: 6, endPeriod: 7, location: 'A101' },
      { startPeriod: 8, endPeriod: 8, location: 'A102' },
    ])
  })
  it('aligns to Monday and handles spring academic year', () => {
    const book = preview().schedule
    book.startDate='2026-09-01'
    expect(datesForWeek(book,1)[0]).toEqual(new Date(2026,7,31))
    expect(weekForDate(book,new Date(2026,8,7))).toBe(2)
    expect(preview(cell('甲'),'2025-2026年第2学期').schedule.startDate).toBe('2026-03-01')
  })
})

describe('parseQluScheduleApi', () => {
  it('parses kbList with multi-range odd/even zcd, validates oldzc, ignores zcmc and parses sjkList', () => {
    // 5-7周(单)=[5,7] => bits 4,6 (16+64=80); 8-15周 => bits 7..14 (32640); total=32720
    const mask = (1 << 4) | (1 << 6) | (((1 << 8) - 1) << 7)
    expect(mask).toBe(32720)
    const previewResult = parseQluScheduleApi({
      xsxx: { XNM: '2026', XQM: '3', XNMC: '2026-2027', XQMMC: '1' },
      zs: '3',
      kbList: [
        {
          kcmc: '操作系统',
          kch: 'B034910',
          jxbmc: '操作系统-01',
          xqj: '2',
          jcs: '3-4',
          zcd: '5-7周(单),8-15周',
          oldzc: String(mask),
          cdmc: '彩石北201',
          xm: '张老师,李老师',
          zcmc: '教授（不得当作周次）',
          xf: '3.5',
          xkbz: '专业核心',
        },
        {
          kcmc: '大学体育',
          kch: 'T1001',
          jxbmc: '体育-02',
          xqj: '4',
          jcor: '7',
          zcd: '',
          oldzc: '65535',
          cdmc: '无',
          xm: '王老师',
          xf: '1',
          xkbz: '无',
        },
        {
          kcmc: '实验物理',
          kch: 'P2001',
          jxbmc: '实验物理-01',
          xqj: '5',
          jcs: '1-2，5～6',
          zcd: '1-4周',
          oldzc: '7',
          cdmc: '实验楼102',
          xm: '赵老师',
          xf: '1.5',
        },
      ],
      sjkList: [
        {
          kcmc: '操作系统',
          jsxm: '张老师',
          qsjsz: '16-17周',
          xf: '3.5',
        },
        {
          qtkcgs: '综合设计周老师(共1周)/第18周/实训室A',
        },
        {
          kcmc: '坏实践课',
          jsxm: '刘老师',
          qsjsz: '错误周次',
        },
      ],
    }, new Date('2026-09-02T08:00:00Z'))

    expect(previewResult.schedule).toMatchObject({
      academicYear: '2026-2027',
      semester: '1',
      startDate: '2026-09-07',
      totalWeeks: 19,
    })
    expect(previewResult.scheduledMeetings).toBe(4)
    expect(previewResult.pendingMeetings).toBe(2)

    const os = previewResult.schedule.courses.find(course => course.name === '操作系统')!
    expect(os.teachers).toEqual(['张老师', '李老师'])
    expect(os.note).toBe('专业核心')
    expect(os.credit).toBe(3.5)
    expect(os.meetings[0]).toMatchObject({
      weekday: 2,
      startPeriod: 3,
      endPeriod: 4,
      location: '彩石北201',
      weeks: [5, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    })
    expect(os.meetings[1]).toMatchObject({ weekday: null, weeks: [16, 17] })

    const pe = previewResult.schedule.courses.find(course => course.name === '大学体育')!
    expect(pe.meetings[0]).toMatchObject({
      weekday: 4,
      startPeriod: 7,
      endPeriod: 7,
      location: '',
      weeks: Array.from({ length: 16 }, (_, i) => i + 1),
    })

    const physics = previewResult.schedule.courses.find(course => course.name === '实验物理')!
    expect(physics.meetings).toHaveLength(2)
    expect(physics.meetings[0]).toMatchObject({ startPeriod: 1, endPeriod: 2, weeks: [1, 2, 3, 4] })
    expect(physics.meetings[1]).toMatchObject({ startPeriod: 5, endPeriod: 6, weeks: [1, 2, 3, 4] })

    expect(previewResult.warnings.some(item => item.includes('位掩码不一致'))).toBe(true)
    expect(previewResult.warnings.some(item => item.includes('坏实践课'))).toBe(true)
    expect(previewResult.schedule.courses.find(course => course.name === '综合设计')?.meetings[0]?.weeks).toEqual([18])
  })

  it('parses sjkList fallback weeks from sjkcgs and rejects invalid terms or kbList items', () => {
    const valid = parseQluScheduleApi({
      academicYear: '2025-2026',
      semester: '12',
      kbList: [],
      sjkList: [{ kcmc: '金工实习', jsxm: '孙老师', sjkcgs: '金工实习/第3-4周/工程中心', xf: '2' }],
    })
    expect(valid.schedule.academicYear).toBe('2025-2026')
    expect(valid.schedule.semester).toBe('2')
    expect(valid.schedule.courses[0].meetings[0]).toMatchObject({ weekday: null, weeks: [3, 4], location: '工程中心' })

    expect(() => parseQluScheduleApi({ xsxx: {}, kbList: [] })).toThrow('学年或学期无效')
    expect(() => parseQluScheduleApi({
      academicYear: '2026-2027',
      semester: '1',
      kbList: [{ kcmc: '', xqj: '1', jcs: '1-2', zcd: '1-4周' }],
    })).toThrow('课程名称为空')
    expect(() => parseQluScheduleApi({
      academicYear: '2026-2027',
      semester: '1',
      kbList: [{ kcmc: '越界课', xqj: '8', jcs: '1-2', zcd: '1-4周' }],
    })).toThrow('星期无效')
    expect(() => parseQluScheduleApi({
      academicYear: '2026-2027',
      semester: '1',
      kbList: [{ kcmc: '越界节次', xqj: '1', jcs: '1-12', zcd: '1-4周' }],
    })).toThrow('节次需在 1-11 内')
    expect(() => parseQluScheduleApi({
      academicYear: '2026-2027',
      semester: '1',
      kbList: [{ kcmc: '无周次', xqj: '1', jcs: '1-2', zcd: '', oldzc: '' }],
    })).toThrow('周次为空')
  })
})
