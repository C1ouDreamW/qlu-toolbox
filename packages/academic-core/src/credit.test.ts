import { describe, expect, it } from 'vitest'
import type { AcademicProgressCapture } from '@lumatile/contracts'
import fixtures from './credit-fixtures.json'
import {
  AcademicProgressError,
  analyzeAcademicProgress,
  filterAcademicTree,
  formatCredit,
  mapAcademicCourseStatus,
} from './credit'

function cloneFixture(): AcademicProgressCapture {
  return JSON.parse(JSON.stringify(fixtures)) as AcademicProgressCapture
}

describe('analyzeAcademicProgress (N105515 v2)', () => {
  it('computes full major tree totals, keeps in-progress separate, and detects children_unmet on 10/10 general electives', () => {
    const report = analyzeAcademicProgress(cloneFixture())

    expect(report.schemaVersion).toBe(2)
    expect(report.generatedAt).toBe('2026-12-29 10:00')
    expect(report.roots).toHaveLength(2)
    expect(report.primaryRootId).toBe('MAJOR_ROOT')

    // 主修根无自身 yqzdxf，按一级子节点聚合：12 + 6 + 10 = 28；已获：8 + 6 + 10 = 24
    expect(report.totalRequiredCredits).toBe(28)
    expect(report.totalEarnedCredits).toBe(24)
    // 专业方向课为任选其一（已选方向一 6/6，方向二在修 2 学分不得重复计入）
    expect(report.totalInProgressCredits).toBe(3)
    expect(report.totalRemainingCredits).toBe(4)
    expect(report.totalRemainingAfterInProgress).toBe(1)
    expect(report.progressPercent).toBe(86)

    // 关键回归：综合素质选修课虽然 10/10，但“其他模块”仅 2/4 且 sftg=0，必须判定节点未过
    const ge = report.generalElective!
    expect(ge).not.toBeNull()
    expect(ge.earnedCredits).toBe(10)
    expect(ge.requiredCredits).toBe(10)
    expect(ge.status).toBe('children_unmet')
    expect(ge.statusLabel).toBe('节点未过')

    const other = ge.modules.find(item => item.id === 'GE_OTHER')!
    expect(other.gapCredits).toBe(2)
    expect(other.courseGroups).toEqual(['体育类', '自然科学类', '人文社科类', '外语类', '经济管理类'])
    expect(ge.recommendations).toEqual([
      {
        key: 'GE_OTHER',
        label: '其他模块',
        credit: 2,
        courseGroups: ['体育类', '自然科学类', '人文社科类', '外语类', '经济管理类'],
        detail: '可选课程组：体育类、自然科学类、人文社科类、外语类、经济管理类',
        isFlex: false,
      },
    ])

    // 未通过课程提醒覆盖计划内和计划外
    expect(report.failedCourses.map(item => item.course.code)).toEqual(['MATH102'])
    expect(report.failedCourses[0].path).toEqual(['主修', '公共必修课'])
    expect(report.outsideFailedCourses.map(item => item.code)).toEqual(['OUT001'])

    // 已达标的“或者”分支不应误报未选中的平行子方向
    expect(report.unmetNodes.map(item => item.id)).not.toContain('DIR_B')
    expect(report.unmetNodes.map(item => item.id)).toEqual(['GEN_EDU', 'GE_ROOT', 'GE_OTHER'])

    expect(report.innovationItems).toHaveLength(1)
    expect(report.innovationItems[0].status).toBe('passed')
  })

  it('maps every XDZT status code and MAXCJ=未开放 accurately', () => {
    expect(mapAcademicCourseStatus({ statusCode: '1', score: '', maxScore: '' })).toEqual({ status: 'in_progress', statusLabel: '在修' })
    expect(mapAcademicCourseStatus({ statusCode: '3', score: '', maxScore: '未开放' })).toEqual({ status: 'in_progress', statusLabel: '在修' })
    expect(mapAcademicCourseStatus({ statusCode: '2', score: '58', maxScore: '58' })).toEqual({ status: 'failed', statusLabel: '未通过' })
    expect(mapAcademicCourseStatus({ statusCode: '3', score: '', maxScore: '' })).toEqual({ status: 'untaken', statusLabel: '未修' })
    expect(mapAcademicCourseStatus({ statusCode: '4', score: '88', maxScore: '88' })).toEqual({ status: 'passed', statusLabel: '已通过' })
    expect(mapAcademicCourseStatus({ statusCode: '21', score: '合格', maxScore: '合格' })).toEqual({ status: 'passed', statusLabel: '已通过' })
    expect(mapAcademicCourseStatus({ statusCode: '5', score: '80', maxScore: '80' })).toEqual({ status: 'substituted', statusLabel: '校内被替代' })
    expect(mapAcademicCourseStatus({ statusCode: '6', score: '80', maxScore: '80' })).toEqual({ status: 'substituted', statusLabel: '校内替代' })
    expect(mapAcademicCourseStatus({ statusCode: '7', score: '80', maxScore: '80' })).toEqual({ status: 'substituted', statusLabel: '校外替代' })
    expect(mapAcademicCourseStatus({ statusCode: '8', score: '80', maxScore: '80' })).toEqual({ status: 'substituted', statusLabel: '学分认定' })
    expect(mapAcademicCourseStatus({ statusCode: '9', score: '80', maxScore: '80' })).toEqual({ status: 'substituted', statusLabel: '其他认定' })
    expect(mapAcademicCourseStatus({ statusCode: '10', score: '', maxScore: '' })).toEqual({ status: 'exempt', statusLabel: '不审核' })
  })

  it('aggregates pick_n (2/3) and sum_all (11) nodes without double counting and handles missing general electives', () => {
    const capture: AcademicProgressCapture = {
      schemaVersion: 2,
      generatedAt: '',
      capturedAt: '2026-12-29T00:00:00Z',
      warnings: [],
      outsideCourses: [],
      innovationItems: [],
      nodes: [
        { id: 'R', parentId: null, label: '培养方案', relationCode: '1', courseAttr: '', isLeaf: false, requiredCredits: null, earnedCredits: null, passedFlag: null, courseGroups: [], courses: [] },
        { id: 'P2', parentId: 'R', label: '模块三选二', relationCode: '2', courseAttr: '', isLeaf: false, requiredCredits: null, earnedCredits: null, passedFlag: null, courseGroups: [], courses: [] },
        {
          id: 'P2_A', parentId: 'P2', label: '分支A', relationCode: '1', courseAttr: '1', isLeaf: true, requiredCredits: 4, earnedCredits: 4, passedFlag: true, courseGroups: [], courses: [],
        },
        {
          id: 'P2_B', parentId: 'P2', label: '分支B', relationCode: '1', courseAttr: '1', isLeaf: true, requiredCredits: 4, earnedCredits: 2, passedFlag: false, courseGroups: [],
          courses: [{ code: 'B1', name: '在修课B', credit: 2, hours: '', statusCode: '1', score: '', maxScore: '', makeupScore: '', retakeScore: '', gradePoint: '', termYear: '', termSemester: '', nature: '', category: '', groupName: '', inPlan: '是', suggestedYear: '', suggestedSemester: '' }],
        },
        {
          id: 'P2_C', parentId: 'P2', label: '分支C', relationCode: '1', courseAttr: '1', isLeaf: true, requiredCredits: 4, earnedCredits: 0, passedFlag: false, courseGroups: [],
          courses: [{ code: 'C1', name: '在修课C', credit: 1, hours: '', statusCode: '1', score: '', maxScore: '', makeupScore: '', retakeScore: '', gradePoint: '', termYear: '', termSemester: '', nature: '', category: '', groupName: '', inPlan: '是', suggestedYear: '', suggestedSemester: '' }],
        },
        { id: 'S11', parentId: 'R', label: '全计模块', relationCode: '11', courseAttr: '', isLeaf: false, requiredCredits: null, earnedCredits: null, passedFlag: null, courseGroups: [], courses: [] },
        { id: 'S11_A', parentId: 'S11', label: '子A', relationCode: '1', courseAttr: '1', isLeaf: true, requiredCredits: 2, earnedCredits: 2, passedFlag: true, courseGroups: [], courses: [] },
        { id: 'S11_B', parentId: 'S11', label: '子B', relationCode: '1', courseAttr: '1', isLeaf: true, requiredCredits: 1, earnedCredits: 0, passedFlag: false, courseGroups: [], courses: [{ code: 'S1', name: '在修S', credit: 1, hours: '', statusCode: '1', score: '', maxScore: '', makeupScore: '', retakeScore: '', gradePoint: '', termYear: '', termSemester: '', nature: '', category: '', groupName: '', inPlan: '是', suggestedYear: '', suggestedSemester: '' }] },
      ],
    }

    const report = analyzeAcademicProgress(capture)
    expect(report.generalElective).toBeNull()
    expect(report.primaryRootId).toBe('R')
    // P2 取前 2 大分支 (A:4+0=4, B:2+2=4) -> required=8, earned=6, inProgress=2
    const p2 = report.roots[0].children[0]
    expect(p2.relationKind).toBe('pick_n')
    expect(p2.relationLabel).toBe('任选其2')
    expect(p2.earnedCredits).toBe(6)
    expect(p2.inProgressCredits).toBe(2)
    // S11 学分全计 -> required=3, earned=2, inProgress=1
    const s11 = report.roots[0].children[1]
    expect(s11.relationKind).toBe('sum_all')
    expect(s11.requiredCredits).toBe(3)
    expect(s11.earnedCredits).toBe(2)
    expect(s11.inProgressCredits).toBe(1)
    expect(report.totalInProgressCredits).toBe(3)
  })

  it('deduplicates repeated in-progress course codes inside the same leaf and supports tree filtering', () => {
    const capture = cloneFixture()
    const genEdu = capture.nodes.find(item => item.id === 'GEN_EDU')!
    genEdu.courses.push({ ...genEdu.courses[4] })
    const report = analyzeAcademicProgress(capture)
    expect(report.totalInProgressCredits).toBe(3)

    const primary = report.roots.find(root => root.id === report.primaryRootId)!
    const filteredFailed = filterAcademicTree(primary, 'failed', '')!
    expect(filteredFailed.children.map(child => child.id)).toEqual(['GEN_EDU'])
    expect(filteredFailed.children[0].courses.map(course => course.code)).toEqual(['MATH102'])

    const filteredGroup = filterAcademicTree(primary, 'all', '人文社科类')!
    expect(filteredGroup.children.map(child => child.id)).toEqual(['GE_ROOT'])
    expect(formatCredit(2.50001)).toBe('2.5')
  })

  it('rejects unsupported schema versions, empty trees, and parentId cycles', () => {
    expect(() => analyzeAcademicProgress({ schemaVersion: 1, nodes: [] })).toThrow(AcademicProgressError)
    expect(() => analyzeAcademicProgress({ schemaVersion: 2, nodes: [] })).toThrow(AcademicProgressError)
    expect(() => analyzeAcademicProgress({
      schemaVersion: 2,
      generatedAt: '',
      capturedAt: '',
      warnings: [],
      outsideCourses: [],
      innovationItems: [],
      nodes: [
        { id: 'A', parentId: 'B', label: 'A', relationCode: '1', courseAttr: '', isLeaf: false, requiredCredits: 1, earnedCredits: 0, passedFlag: false, courseGroups: [], courses: [] },
        { id: 'B', parentId: 'A', label: 'B', relationCode: '1', courseAttr: '', isLeaf: false, requiredCredits: 1, earnedCredits: 0, passedFlag: false, courseGroups: [], courses: [] },
      ],
    })).toThrow(/循环/)
  })
})
