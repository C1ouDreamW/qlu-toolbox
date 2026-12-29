import type {
  AcademicInnovationItemRaw,
  AcademicProgressCapture,
  AcademicProgressCourseRaw,
  AcademicProgressNodeRaw,
  AcademicSummaryCounts,
} from '@lumatile/contracts'

export type AcademicCourseStatus = 'in_progress' | 'failed' | 'untaken' | 'passed' | 'substituted' | 'exempt'
export type AcademicNodeStatus = 'unmet' | 'children_unmet' | 'met' | 'exceeded'
export type AcademicRelationKind = 'all' | 'any_one' | 'pick_n' | 'sum_all'
export type AcademicCourseFilter = 'all' | 'unmet' | 'in_progress' | 'failed' | 'untaken' | 'passed' | 'substituted'

export interface AcademicProgressCourse extends AcademicProgressCourseRaw {
  status: AcademicCourseStatus
  statusLabel: string
  termLabel: string
  suggestedTermLabel: string
  dedupKey: string
}

export interface AcademicProgressNode {
  id: string
  parentId: string | null
  label: string
  path: string[]
  depth: number
  relationCode: string
  relationKind: AcademicRelationKind
  relationLabel: string
  pickCount: number
  courseAttr: string
  isLeaf: boolean
  requiredCredits: number
  earnedCredits: number
  inProgressCredits: number
  remainingCredits: number
  rawRequiredCredits: number | null
  rawEarnedCredits: number | null
  passedFlag: boolean | null
  effectivePassedFlag: boolean
  status: AcademicNodeStatus
  statusLabel: string
  courseGroups: string[]
  courses: AcademicProgressCourse[]
  children: AcademicProgressNode[]
  totalCoursesCount: number
  passedCoursesCount: number
  failedCoursesCount: number
  inProgressCoursesCount: number
  untakenCoursesCount: number
}

export interface FailedCourseAlert {
  course: AcademicProgressCourse
  nodeId: string
  path: string[]
}

export interface UnmetNodeSummary {
  id: string
  label: string
  path: string[]
  status: AcademicNodeStatus
  statusLabel: string
  requiredCredits: number
  earnedCredits: number
  inProgressCredits: number
  gapCredits: number
  courseGroups: string[]
  isLeaf: boolean
}

export interface GeneralElectiveModuleView {
  id: string
  label: string
  path: string[]
  depth: number
  requiredCredits: number
  earnedCredits: number
  inProgressCredits: number
  gapCredits: number
  status: AcademicNodeStatus
  statusLabel: string
  courseGroups: string[]
  courses: AcademicProgressCourse[]
  children: GeneralElectiveModuleView[]
}

export interface GeneralElectiveRecommendation {
  key: string
  label: string
  credit: number
  courseGroups: string[]
  detail: string
  isFlex: boolean
}

export interface GeneralElectiveSummary {
  nodeId: string
  label: string
  requiredCredits: number
  earnedCredits: number
  inProgressCredits: number
  gapCredits: number
  remainingAfterInProgress: number
  status: AcademicNodeStatus
  statusLabel: string
  modules: GeneralElectiveModuleView[]
  recommendations: GeneralElectiveRecommendation[]
}

export interface AcademicInnovationItem extends AcademicInnovationItemRaw {
  status: AcademicCourseStatus
  statusLabel: string
  termLabel: string
}

export interface AcademicProgressReport {
  schemaVersion: 2
  generatedAt: string
  capturedAt: string
  summaryCounts?: AcademicSummaryCounts
  warnings: string[]
  roots: AcademicProgressNode[]
  primaryRootId: string
  totalRequiredCredits: number
  totalEarnedCredits: number
  totalInProgressCredits: number
  totalRemainingCredits: number
  totalRemainingAfterInProgress: number
  progressPercent: number
  failedCourses: FailedCourseAlert[]
  outsideFailedCourses: AcademicProgressCourse[]
  unmetNodes: UnmetNodeSummary[]
  generalElective: GeneralElectiveSummary | null
  outsideCourses: AcademicProgressCourse[]
  innovationItems: AcademicInnovationItem[]
}

export class AcademicProgressError extends Error {
  constructor(message: string) {
    super(message)
    this.name = 'AcademicProgressError'
  }
}

const EPS = 1e-6

const PASS_TEXT_KEYWORDS = ['优秀', '良好', '中等', '及格', '合格', '通过']
const SUBSTITUTED_LABELS: Record<string, string> = {
  '5': '校内被替代',
  '6': '校内替代',
  '7': '校外替代',
  '8': '学分认定',
  '9': '其他认定',
}

export const NODE_STATUS_LABELS: Record<AcademicNodeStatus, string> = {
  unmet: '未修满',
  children_unmet: '节点未过',
  met: '已修满',
  exceeded: '已超出',
}

function roundCredit(value: number): number {
  if (!Number.isFinite(value)) return 0
  return Math.round(value * 100) / 100
}

function asText(value: unknown): string {
  if (typeof value === 'string') return value.trim()
  if (typeof value === 'number' && Number.isFinite(value)) return String(value)
  return ''
}

function asCredit(value: unknown): number {
  if (typeof value === 'number' && Number.isFinite(value) && value >= 0) return roundCredit(value)
  if (typeof value === 'string') {
    const trimmed = value.trim()
    if (/^\d+(?:\.\d+)?$/.test(trimmed)) {
      const parsed = Number(trimmed)
      if (Number.isFinite(parsed) && parsed >= 0) return roundCredit(parsed)
    }
  }
  return 0
}

function asOptionalCredit(value: unknown): number | null {
  if (value === null || value === undefined || value === '') return null
  if (typeof value === 'number' && Number.isFinite(value) && value >= 0) return roundCredit(value)
  if (typeof value === 'string') {
    const trimmed = value.trim()
    if (/^\d+(?:\.\d+)?$/.test(trimmed)) {
      const parsed = Number(trimmed)
      if (Number.isFinite(parsed) && parsed >= 0) return roundCredit(parsed)
    }
  }
  return null
}

function formatTerm(year: string, semester: string): string {
  const cleanYear = year.trim()
  const cleanSem = semester.trim()
  if (!cleanYear && !cleanSem) return ''
  let semText = cleanSem
  if (cleanSem === '3' || cleanSem === '1') semText = '第1学期'
  else if (cleanSem === '12' || cleanSem === '2') semText = '第2学期'
  else if (cleanSem && !cleanSem.includes('学期') && /^\d+$/.test(cleanSem)) semText = `第${cleanSem}学期`
  if (cleanYear && semText) return `${cleanYear} ${semText}`
  return cleanYear || semText
}

function courseDedupKey(course: Pick<AcademicProgressCourseRaw, 'code' | 'name'>): string {
  const code = course.code.trim()
  if (code) return `code:${code}`
  return `name:${course.name.replace(/[（(][^（）()]*[）)]/g, '').replace(/\s+/g, '')}`
}

function resolveRelation(code: string): { kind: AcademicRelationKind; label: string; pickCount: number } {
  const trimmed = code.trim()
  if (trimmed === '0') return { kind: 'any_one', label: '任选其一', pickCount: 1 }
  if (trimmed === '2' || trimmed === '3' || trimmed === '4') {
    const count = Number(trimmed)
    return { kind: 'pick_n', label: `任选其${count}`, pickCount: count }
  }
  if (trimmed === '11' || trimmed === '12' || trimmed === '13' || trimmed === '14') {
    return { kind: 'sum_all', label: '学分全计', pickCount: Number(trimmed) - 10 }
  }
  return { kind: 'all', label: '', pickCount: 0 }
}

export function mapAcademicCourseStatus(
  course: Pick<AcademicProgressCourseRaw, 'statusCode' | 'score' | 'maxScore'>,
): { status: AcademicCourseStatus; statusLabel: string } {
  const code = asText(course.statusCode)
  const maxScore = asText(course.maxScore)
  const score = asText(course.score)

  if (code === '1' || maxScore === '未开放') {
    return { status: 'in_progress', statusLabel: '在修' }
  }
  if (code === '2') return { status: 'failed', statusLabel: '未通过' }
  if (code === '3') return { status: 'untaken', statusLabel: '未修' }
  if (code === '4' || code === '21') return { status: 'passed', statusLabel: '已通过' }
  if (code && Object.prototype.hasOwnProperty.call(SUBSTITUTED_LABELS, code)) {
    return { status: 'substituted', statusLabel: SUBSTITUTED_LABELS[code] }
  }
  if (code === '10') return { status: 'exempt', statusLabel: '不审核' }

  const candidate = score || maxScore
  if (!candidate) return { status: 'untaken', statusLabel: '未修' }
  if (/^\d+(?:\.\d+)?$/.test(candidate)) {
    const num = Number(candidate)
    return num >= 60 ? { status: 'passed', statusLabel: '已通过' } : { status: 'failed', statusLabel: '未通过' }
  }
  for (let i = 0; i < PASS_TEXT_KEYWORDS.length; i += 1) {
    if (candidate.indexOf(PASS_TEXT_KEYWORDS[i]) >= 0) {
      return { status: 'passed', statusLabel: '已通过' }
    }
  }
  return { status: 'failed', statusLabel: '未通过' }
}

function normalizeCourseRaw(input: unknown): AcademicProgressCourseRaw | null {
  if (!input || typeof input !== 'object' || Array.isArray(input)) return null
  const record = input as Record<string, unknown>
  const name = asText(record.name)
  const code = asText(record.code)
  if (!name && !code) return null
  return {
    code,
    name: name || code,
    credit: asCredit(record.credit),
    hours: asText(record.hours),
    statusCode: asText(record.statusCode),
    score: asText(record.score),
    maxScore: asText(record.maxScore),
    makeupScore: asText(record.makeupScore),
    retakeScore: asText(record.retakeScore),
    gradePoint: asText(record.gradePoint),
    termYear: asText(record.termYear),
    termSemester: asText(record.termSemester),
    nature: asText(record.nature),
    category: asText(record.category),
    groupName: asText(record.groupName),
    inPlan: asText(record.inPlan),
    suggestedYear: asText(record.suggestedYear),
    suggestedSemester: asText(record.suggestedSemester),
  }
}

function enrichCourse(raw: AcademicProgressCourseRaw): AcademicProgressCourse {
  const mapped = mapAcademicCourseStatus(raw)
  return {
    ...raw,
    status: mapped.status,
    statusLabel: mapped.statusLabel,
    termLabel: formatTerm(raw.termYear, raw.termSemester),
    suggestedTermLabel: formatTerm(raw.suggestedYear, raw.suggestedSemester),
    dedupKey: courseDedupKey(raw),
  }
}

function normalizeInnovationRaw(input: unknown): AcademicInnovationItem | null {
  if (!input || typeof input !== 'object' || Array.isArray(input)) return null
  const record = input as Record<string, unknown>
  const name = asText(record.name)
  const code = asText(record.code)
  if (!name && !code) return null
  const raw: AcademicInnovationItemRaw = {
    code,
    name: name || code,
    credit: asCredit(record.credit),
    statusCode: asText(record.statusCode),
    score: asText(record.score),
    termYear: asText(record.termYear),
    termSemester: asText(record.termSemester),
    category: asText(record.category),
    note: asText(record.note),
  }
  const mapped = mapAcademicCourseStatus({ statusCode: raw.statusCode, score: raw.score, maxScore: '' })
  return {
    ...raw,
    status: mapped.status,
    statusLabel: mapped.statusLabel,
    termLabel: formatTerm(raw.termYear, raw.termSemester),
  }
}

function normalizeSummaryCounts(input: unknown): AcademicSummaryCounts | undefined {
  if (!input || typeof input !== 'object' || Array.isArray(input)) return undefined
  const record = input as Record<string, unknown>
  const out: AcademicSummaryCounts = {}
  const keys: Array<keyof AcademicSummaryCounts> = [
    'planTotal',
    'planPassed',
    'planFailed',
    'planUntaken',
    'planInProgress',
    'outsidePassed',
    'outsideFailed',
  ]
  let hasAny = false
  for (let i = 0; i < keys.length; i += 1) {
    const key = keys[i]
    const raw = record[key]
    if (typeof raw === 'number' && Number.isFinite(raw) && raw >= 0) {
      out[key] = Math.round(raw)
      hasAny = true
    }
  }
  return hasAny ? out : undefined
}

function normalizeNodeRaw(input: unknown): AcademicProgressNodeRaw | null {
  if (!input || typeof input !== 'object' || Array.isArray(input)) return null
  const record = input as Record<string, unknown>
  const id = asText(record.id)
  if (!id) return null
  const parentRaw = asText(record.parentId)
  const groups: string[] = []
  if (Array.isArray(record.courseGroups)) {
    for (let i = 0; i < record.courseGroups.length; i += 1) {
      const value = asText(record.courseGroups[i])
      if (value && groups.indexOf(value) < 0) groups.push(value)
    }
  }
  const courses: AcademicProgressCourseRaw[] = []
  if (Array.isArray(record.courses)) {
    for (let i = 0; i < record.courses.length; i += 1) {
      const normalized = normalizeCourseRaw(record.courses[i])
      if (normalized) courses.push(normalized)
    }
  }
  let passedFlag: boolean | null = null
  if (typeof record.passedFlag === 'boolean') passedFlag = record.passedFlag
  return {
    id,
    parentId: parentRaw && parentRaw !== id ? parentRaw : null,
    label: asText(record.label) || '未命名模块',
    relationCode: asText(record.relationCode),
    courseAttr: asText(record.courseAttr),
    isLeaf: record.isLeaf === true,
    requiredCredits: asOptionalCredit(record.requiredCredits),
    earnedCredits: asOptionalCredit(record.earnedCredits),
    passedFlag,
    courseGroups: groups,
    courses,
  }
}

function aggregateByRelation(
  children: AcademicProgressNode[],
  relationKind: AcademicRelationKind,
  pickCount: number,
): { required: number; earned: number; inProgress: number; childrenPassed: boolean } {
  if (children.length === 0) {
    return { required: 0, earned: 0, inProgress: 0, childrenPassed: true }
  }
  if (relationKind === 'any_one') {
    let best = children[0]
    let bestScore = best.earnedCredits + best.inProgressCredits
    let anyPassed = false
    for (let i = 0; i < children.length; i += 1) {
      const child = children[i]
      if (child.status === 'met' || child.status === 'exceeded') anyPassed = true
      const score = child.earnedCredits + child.inProgressCredits
      if (score > bestScore + EPS || (Math.abs(score - bestScore) <= EPS && child.inProgressCredits > best.inProgressCredits)) {
        best = child
        bestScore = score
      }
    }
    return {
      required: roundCredit(best.requiredCredits),
      earned: roundCredit(best.earnedCredits),
      inProgress: roundCredit(best.inProgressCredits),
      childrenPassed: anyPassed,
    }
  }
  if (relationKind === 'pick_n') {
    const count = Math.max(1, Math.min(pickCount || 1, children.length))
    const ranked = children.slice().sort((left, right) => {
      const diff = (right.earnedCredits + right.inProgressCredits) - (left.earnedCredits + left.inProgressCredits)
      if (Math.abs(diff) > EPS) return diff
      return right.inProgressCredits - left.inProgressCredits
    })
    let required = 0
    let earned = 0
    let inProgress = 0
    let passedCount = 0
    for (let i = 0; i < children.length; i += 1) {
      if (children[i].status === 'met' || children[i].status === 'exceeded') passedCount += 1
    }
    for (let i = 0; i < count; i += 1) {
      required += ranked[i].requiredCredits
      earned += ranked[i].earnedCredits
      inProgress += ranked[i].inProgressCredits
    }
    return {
      required: roundCredit(required),
      earned: roundCredit(earned),
      inProgress: roundCredit(inProgress),
      childrenPassed: passedCount >= count,
    }
  }
  let required = 0
  let earned = 0
  let inProgress = 0
  let allPassed = true
  for (let i = 0; i < children.length; i += 1) {
    const child = children[i]
    required += child.requiredCredits
    earned += child.earnedCredits
    inProgress += child.inProgressCredits
    if (child.status !== 'met' && child.status !== 'exceeded') allPassed = false
  }
  return {
    required: roundCredit(required),
    earned: roundCredit(earned),
    inProgress: roundCredit(inProgress),
    childrenPassed: allPassed,
  }
}

function evaluateNodeStatus(required: number, earned: number, effectivePassed: boolean): AcademicNodeStatus {
  if (required > 0 && earned + EPS < required) return 'unmet'
  if (!effectivePassed) return 'children_unmet'
  if (Math.abs(earned - required) <= EPS) return 'met'
  return 'exceeded'
}

function detectCycleIds(nodeMap: Map<string, AcademicProgressNodeRaw>): void {
  const state = new Map<string, number>() // 0 unvisited, 1 visiting, 2 visited
  const visit = (id: string) => {
    const mark = state.get(id) || 0
    if (mark === 2) return
    if (mark === 1) throw new AcademicProgressError('培养方案树存在循环父子关系')
    state.set(id, 1)
    const node = nodeMap.get(id)
    if (node && node.parentId && nodeMap.has(node.parentId)) {
      visit(node.parentId)
    }
    state.set(id, 2)
  }
  nodeMap.forEach((_value, id) => visit(id))
}

function buildNode(
  raw: AcademicProgressNodeRaw,
  childrenMap: Map<string, AcademicProgressNodeRaw[]>,
  parentPath: string[],
  depth: number,
): AcademicProgressNode {
  const path = parentPath.concat(raw.label)
  const relation = resolveRelation(raw.relationCode)
  const childRaws = childrenMap.get(raw.id) || []
  const children: AcademicProgressNode[] = []
  for (let i = 0; i < childRaws.length; i += 1) {
    children.push(buildNode(childRaws[i], childrenMap, path, depth + 1))
  }

  const courses: AcademicProgressCourse[] = []
  const inProgressKeys = new Set<string>()
  let ownInProgress = 0
  let totalCoursesCount = 0
  let passedCoursesCount = 0
  let failedCoursesCount = 0
  let inProgressCoursesCount = 0
  let untakenCoursesCount = 0

  for (let i = 0; i < raw.courses.length; i += 1) {
    const course = enrichCourse(raw.courses[i])
    courses.push(course)
    totalCoursesCount += 1
    if (course.status === 'passed' || course.status === 'substituted') passedCoursesCount += 1
    else if (course.status === 'failed') failedCoursesCount += 1
    else if (course.status === 'in_progress') {
      inProgressCoursesCount += 1
      if (!inProgressKeys.has(course.dedupKey)) {
        inProgressKeys.add(course.dedupKey)
        ownInProgress += course.credit
      }
    } else if (course.status === 'untaken') {
      untakenCoursesCount += 1
    }
  }

  for (let i = 0; i < children.length; i += 1) {
    totalCoursesCount += children[i].totalCoursesCount
    passedCoursesCount += children[i].passedCoursesCount
    failedCoursesCount += children[i].failedCoursesCount
    inProgressCoursesCount += children[i].inProgressCoursesCount
    untakenCoursesCount += children[i].untakenCoursesCount
  }

  const agg = aggregateByRelation(children, relation.kind, relation.pickCount)
  const requiredCredits = raw.requiredCredits !== null
    ? roundCredit(raw.requiredCredits)
    : children.length > 0 ? agg.required : 0
  const earnedCredits = raw.earnedCredits !== null
    ? roundCredit(raw.earnedCredits)
    : children.length > 0 ? agg.earned : 0
  const inProgressCredits = children.length > 0
    ? roundCredit(ownInProgress + agg.inProgress)
    : roundCredit(ownInProgress)

  const effectivePassedFlag = raw.passedFlag !== null
    ? raw.passedFlag
    : children.length > 0
      ? agg.childrenPassed
      : requiredCredits <= EPS || earnedCredits + EPS >= requiredCredits

  const status = evaluateNodeStatus(requiredCredits, earnedCredits, effectivePassedFlag)
  const remainingCredits = roundCredit(Math.max(0, requiredCredits - earnedCredits))

  return {
    id: raw.id,
    parentId: raw.parentId,
    label: raw.label,
    path,
    depth,
    relationCode: raw.relationCode,
    relationKind: relation.kind,
    relationLabel: relation.label,
    pickCount: relation.pickCount,
    courseAttr: raw.courseAttr,
    isLeaf: raw.isLeaf || children.length === 0,
    requiredCredits,
    earnedCredits,
    inProgressCredits,
    remainingCredits,
    rawRequiredCredits: raw.requiredCredits,
    rawEarnedCredits: raw.earnedCredits,
    passedFlag: raw.passedFlag,
    effectivePassedFlag,
    status,
    statusLabel: NODE_STATUS_LABELS[status],
    courseGroups: raw.courseGroups.slice(),
    courses,
    children,
    totalCoursesCount,
    passedCoursesCount,
    failedCoursesCount,
    inProgressCoursesCount,
    untakenCoursesCount,
  }
}

function collectFocusItems(
  node: AcademicProgressNode,
  suppressUnmet: boolean,
  failedCourses: FailedCourseAlert[],
  unmetNodes: UnmetNodeSummary[],
): void {
  const isUnmet = node.status === 'unmet' || node.status === 'children_unmet'
  const skipChildrenUnmet = suppressUnmet || (
    !isUnmet && (node.relationKind === 'any_one' || node.relationKind === 'pick_n')
  )

  for (let i = 0; i < node.courses.length; i += 1) {
    const course = node.courses[i]
    if (course.status === 'failed') {
      failedCourses.push({ course, nodeId: node.id, path: node.path.slice() })
    }
  }

  if (node.depth > 0 && isUnmet && !suppressUnmet) {
    unmetNodes.push({
      id: node.id,
      label: node.label,
      path: node.path.slice(),
      status: node.status,
      statusLabel: node.statusLabel,
      requiredCredits: node.requiredCredits,
      earnedCredits: node.earnedCredits,
      inProgressCredits: node.inProgressCredits,
      gapCredits: node.remainingCredits,
      courseGroups: node.courseGroups.slice(),
      isLeaf: node.isLeaf,
    })
  }

  for (let i = 0; i < node.children.length; i += 1) {
    collectFocusItems(node.children[i], skipChildrenUnmet, failedCourses, unmetNodes)
  }
}

function findGeneralElectiveNode(root: AcademicProgressNode): AcademicProgressNode | null {
  const search = (node: AcademicProgressNode, keyword: string): AcademicProgressNode | null => {
    if (node.label.indexOf(keyword) >= 0) return node
    for (let i = 0; i < node.children.length; i += 1) {
      const hit = search(node.children[i], keyword)
      if (hit) return hit
    }
    return null
  }
  return search(root, '综合素质选修') || search(root, '通识选修')
}

function buildGeneralElectiveModule(node: AcademicProgressNode, depth: number): GeneralElectiveModuleView {
  const children: GeneralElectiveModuleView[] = []
  for (let i = 0; i < node.children.length; i += 1) {
    children.push(buildGeneralElectiveModule(node.children[i], depth + 1))
  }
  return {
    id: node.id,
    label: node.label,
    path: node.path.slice(),
    depth,
    requiredCredits: node.requiredCredits,
    earnedCredits: node.earnedCredits,
    inProgressCredits: node.inProgressCredits,
    gapCredits: node.remainingCredits,
    status: node.status,
    statusLabel: node.statusLabel,
    courseGroups: node.courseGroups.slice(),
    courses: node.courses.slice(),
    children,
  }
}

function collectElectiveRecommendations(
  node: GeneralElectiveModuleView,
  isRoot: boolean,
  out: GeneralElectiveRecommendation[],
): number {
  let childHardSum = 0
  for (let i = 0; i < node.children.length; i += 1) {
    childHardSum += collectElectiveRecommendations(node.children[i], false, out)
  }
  if (isRoot) return childHardSum

  const ownNeed = roundCredit(Math.max(0, node.requiredCredits - node.earnedCredits - node.inProgressCredits))
  if (node.children.length === 0) {
    if (node.requiredCredits > 0 && ownNeed > 0.005) {
      const groupHint = node.courseGroups.length
        ? `可选课程组：${node.courseGroups.join('、')}`
        : `修读「${node.label}」模块下的课程`
      out.push({
        key: node.id,
        label: node.label,
        credit: ownNeed,
        courseGroups: node.courseGroups.slice(),
        detail: groupHint,
        isFlex: false,
      })
      return ownNeed
    }
    return 0
  }

  const extraNeed = roundCredit(ownNeed - childHardSum)
  if (node.requiredCredits > 0 && extraNeed > 0.005) {
    const groupHint = node.courseGroups.length
      ? `可选课程组：${node.courseGroups.join('、')}`
      : `在「${node.label}」下任选课程补足剩余要求`
    out.push({
      key: node.id,
      label: node.label,
      credit: extraNeed,
      courseGroups: node.courseGroups.slice(),
      detail: groupHint,
      isFlex: false,
    })
    return roundCredit(childHardSum + extraNeed)
  }
  return roundCredit(childHardSum)
}

function buildGeneralElectiveSummary(root: AcademicProgressNode): GeneralElectiveSummary | null {
  const geNode = findGeneralElectiveNode(root)
  if (!geNode) return null
  const modules: GeneralElectiveModuleView[] = []
  for (let i = 0; i < geNode.children.length; i += 1) {
    modules.push(buildGeneralElectiveModule(geNode.children[i], 0))
  }
  const recommendations: GeneralElectiveRecommendation[] = []
  let hardSum = 0
  for (let i = 0; i < modules.length; i += 1) {
    hardSum += collectElectiveRecommendations(modules[i], false, recommendations)
  }
  const remainingAfterInProgress = roundCredit(
    Math.max(0, geNode.requiredCredits - geNode.earnedCredits - geNode.inProgressCredits),
  )
  const flex = roundCredit(Math.max(0, remainingAfterInProgress - hardSum))
  if (flex > 0.005) {
    const allGroups: string[] = []
    const gatherGroups = (view: GeneralElectiveModuleView) => {
      for (let i = 0; i < view.courseGroups.length; i += 1) {
        if (allGroups.indexOf(view.courseGroups[i]) < 0) allGroups.push(view.courseGroups[i])
      }
      for (let i = 0; i < view.children.length; i += 1) gatherGroups(view.children[i])
    }
    for (let i = 0; i < modules.length; i += 1) gatherGroups(modules[i])
    recommendations.push({
      key: `${geNode.id}-flex`,
      label: `任选${geNode.label}`,
      credit: flex,
      courseGroups: allGroups,
      detail: allGroups.length
        ? `可在任意课程组（${allGroups.join('、')}）中任选，超出模块下限的部分也计入`
        : '在任意子模块中任选课程补足总学分要求',
      isFlex: true,
    })
  }
  return {
    nodeId: geNode.id,
    label: geNode.label,
    requiredCredits: geNode.requiredCredits,
    earnedCredits: geNode.earnedCredits,
    inProgressCredits: geNode.inProgressCredits,
    gapCredits: geNode.remainingCredits,
    remainingAfterInProgress,
    status: geNode.status,
    statusLabel: geNode.statusLabel,
    modules,
    recommendations,
  }
}

export function analyzeAcademicProgress(input: unknown): AcademicProgressReport {
  if (!input || typeof input !== 'object' || Array.isArray(input)) {
    throw new AcademicProgressError('学业进度数据格式无效')
  }
  const capture = input as Partial<AcademicProgressCapture> & Record<string, unknown>
  if (capture.schemaVersion !== 2) {
    throw new AcademicProgressError('不支持的学业进度数据版本，请重新获取')
  }
  if (!Array.isArray(capture.nodes) || capture.nodes.length === 0) {
    throw new AcademicProgressError('培养方案树为空，请重新从教务系统获取')
  }

  const nodeMap = new Map<string, AcademicProgressNodeRaw>()
  const nodeOrder: AcademicProgressNodeRaw[] = []
  for (let i = 0; i < capture.nodes.length; i += 1) {
    const normalized = normalizeNodeRaw(capture.nodes[i])
    if (!normalized) continue
    if (!nodeMap.has(normalized.id)) {
      nodeMap.set(normalized.id, normalized)
      nodeOrder.push(normalized)
    }
  }
  if (nodeOrder.length === 0) {
    throw new AcademicProgressError('未解析到有效的培养方案节点')
  }
  detectCycleIds(nodeMap)

  const childrenMap = new Map<string, AcademicProgressNodeRaw[]>()
  const rootRaws: AcademicProgressNodeRaw[] = []
  for (let i = 0; i < nodeOrder.length; i += 1) {
    const node = nodeOrder[i]
    if (node.parentId && nodeMap.has(node.parentId)) {
      const bucket = childrenMap.get(node.parentId) || []
      bucket.push(node)
      childrenMap.set(node.parentId, bucket)
    } else {
      rootRaws.push(node)
    }
  }

  const roots: AcademicProgressNode[] = []
  for (let i = 0; i < rootRaws.length; i += 1) {
    roots.push(buildNode(rootRaws[i], childrenMap, [], 0))
  }
  let primaryRoot = roots[0]
  for (let i = 0; i < roots.length; i += 1) {
    if (roots[i].label.indexOf('主修') >= 0) {
      primaryRoot = roots[i]
      break
    }
  }

  const failedCourses: FailedCourseAlert[] = []
  const unmetNodes: UnmetNodeSummary[] = []
  collectFocusItems(primaryRoot, false, failedCourses, unmetNodes)

  const outsideCourses: AcademicProgressCourse[] = []
  const outsideFailedCourses: AcademicProgressCourse[] = []
  if (Array.isArray(capture.outsideCourses)) {
    for (let i = 0; i < capture.outsideCourses.length; i += 1) {
      const normalized = normalizeCourseRaw(capture.outsideCourses[i])
      if (!normalized) continue
      const enriched = enrichCourse(normalized)
      outsideCourses.push(enriched)
      if (enriched.status === 'failed') outsideFailedCourses.push(enriched)
    }
  }

  const innovationItems: AcademicInnovationItem[] = []
  if (Array.isArray(capture.innovationItems)) {
    for (let i = 0; i < capture.innovationItems.length; i += 1) {
      const normalized = normalizeInnovationRaw(capture.innovationItems[i])
      if (normalized) innovationItems.push(normalized)
    }
  }

  const warnings: string[] = []
  if (Array.isArray(capture.warnings)) {
    for (let i = 0; i < capture.warnings.length; i += 1) {
      const item = asText(capture.warnings[i])
      if (item && warnings.indexOf(item) < 0) warnings.push(item)
    }
  }

  const totalRequiredCredits = primaryRoot.requiredCredits
  const totalEarnedCredits = primaryRoot.earnedCredits
  const totalInProgressCredits = primaryRoot.inProgressCredits
  const totalRemainingCredits = roundCredit(Math.max(0, totalRequiredCredits - totalEarnedCredits))
  const totalRemainingAfterInProgress = roundCredit(
    Math.max(0, totalRequiredCredits - totalEarnedCredits - totalInProgressCredits),
  )
  const progressPercent = totalRequiredCredits > 0
    ? Math.min(100, Math.round((totalEarnedCredits / totalRequiredCredits) * 100))
    : 0

  return {
    schemaVersion: 2,
    generatedAt: asText(capture.generatedAt),
    capturedAt: asText(capture.capturedAt),
    summaryCounts: normalizeSummaryCounts(capture.summaryCounts),
    warnings,
    roots,
    primaryRootId: primaryRoot.id,
    totalRequiredCredits,
    totalEarnedCredits,
    totalInProgressCredits,
    totalRemainingCredits,
    totalRemainingAfterInProgress,
    progressPercent,
    failedCourses,
    outsideFailedCourses,
    unmetNodes,
    generalElective: buildGeneralElectiveSummary(primaryRoot),
    outsideCourses,
    innovationItems,
  }
}

export function formatCredit(value: number): string {
  if (!Number.isFinite(value)) return '0'
  return String(Number(value.toFixed(2)))
}

function courseMatchesFilter(course: AcademicProgressCourse, filter: AcademicCourseFilter): boolean {
  if (filter === 'all') return true
  if (filter === 'unmet') return course.status === 'failed' || course.status === 'untaken' || course.status === 'in_progress'
  if (filter === 'passed') return course.status === 'passed'
  return course.status === filter
}

function courseMatchesQuery(course: AcademicProgressCourse, query: string): boolean {
  if (!query) return true
  return course.name.toLowerCase().indexOf(query) >= 0
    || course.code.toLowerCase().indexOf(query) >= 0
    || course.groupName.toLowerCase().indexOf(query) >= 0
    || course.category.toLowerCase().indexOf(query) >= 0
}

export function filterAcademicTree(
  node: AcademicProgressNode,
  filter: AcademicCourseFilter,
  rawQuery: string,
): AcademicProgressNode | null {
  const query = rawQuery.trim().toLowerCase()
  if (filter === 'all' && !query) return node

  const labelHit = query
    ? node.label.toLowerCase().indexOf(query) >= 0
      || node.courseGroups.join(' ').toLowerCase().indexOf(query) >= 0
    : false
  const nodeUnmet = node.status === 'unmet' || node.status === 'children_unmet'

  const filteredChildren: AcademicProgressNode[] = []
  for (let i = 0; i < node.children.length; i += 1) {
    const child = filterAcademicTree(node.children[i], filter, labelHit ? '' : query)
    if (child) filteredChildren.push(child)
  }

  const filteredCourses: AcademicProgressCourse[] = []
  for (let i = 0; i < node.courses.length; i += 1) {
    const course = node.courses[i]
    const statusOk = courseMatchesFilter(course, filter)
    const queryOk = !query || labelHit || courseMatchesQuery(course, query)
    if (statusOk && queryOk) filteredCourses.push(course)
  }

  const selfMatches = (
    (filter === 'all' || (filter === 'unmet' && nodeUnmet))
    && (!query || labelHit)
  )

  if (filteredChildren.length === 0 && filteredCourses.length === 0 && !selfMatches) {
    return null
  }

  return {
    ...node,
    children: filteredChildren,
    courses: filteredCourses,
  }
}
