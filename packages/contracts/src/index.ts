export * from './diagnostics'
export * from './diagnosticDraft'

export type Theme = 'light' | 'dark' | 'system'
export type SemesterCode = '3' | '12'

export interface RemoteConfigModuleEnvelope {
  schemaVersion: number
  minClientVersion?: string | null
  maxClientVersion?: string | null
  data: unknown
}

export interface RemoteConfigEnvelope {
  schemaVersion: 1
  channel: 'stable' | 'alpha'
  revision: number
  publishedAt: string
  ttlSeconds: number
  modules: Record<string, unknown>
}

export interface AcademicCalendarTermRef {
  academicYear: string
  semester: '1' | '2'
}

export interface AcademicCalendarTerm extends AcademicCalendarTermRef {
  startDate: string
  endDate: string
  totalWeeks: number
}

export interface AcademicCalendarHoliday {
  startDate: string
  endDate: string
  name: string
  suspendClasses: boolean
}

export interface AcademicCalendarAdjustment {
  date: string
  label: string
  sourceDate: string
  sourceWeek: number
  actsAsWeekday: number
}

export interface AcademicCalendarModuleData {
  currentTerm: AcademicCalendarTermRef
  terms: AcademicCalendarTerm[]
  holidays: AcademicCalendarHoliday[]
  adjustments: AcademicCalendarAdjustment[]
}

export interface ResolvedDefaultTerm extends AcademicCalendarTermRef {
  startYear: number
  semesterCode: SemesterCode
  fromRemote: boolean
}

export interface ResolvedTermSettings {
  startDate: string
  totalWeeks: number
  source: 'remote' | 'builtin' | 'estimated'
}

export type ResolvedScheduleDay =
  | { kind: 'normal'; source: 'none' | 'remote'; label: string; week: number; weekday: number; holidayBanner?: string }
  | { kind: 'no-class'; source: 'manual' | 'remote'; label: string; movedToDate?: string }
  | { kind: 'adjustment'; source: 'manual' | 'remote'; label: string; makeupTarget: Pick<AcademicCalendarAdjustment, 'sourceDate' | 'sourceWeek' | 'actsAsWeekday'> }

export interface RemoteLinksExtraItem {
  label: string
  url: string
  description: string
}

export interface RemoteLinksModuleData {
  qqGroup: string | null
  baiduPan: string | null
  helpDoc: string | null
  extra: RemoteLinksExtraItem[]
}

export interface ResolvedRemoteConfig {
  envelope: RemoteConfigEnvelope
  academicCalendar: AcademicCalendarModuleData | null
  links: RemoteLinksModuleData | null
}

export type SchoolFetchChannel = 'auto' | 'webview'
export type ActiveSchoolChannel = 'api' | 'webview'
export type GradeStage =
  | 'idle'
  | 'checking_access'
  | 'opening_login'
  | 'waiting_login'
  | 'opening_scores'
  | 'querying'
  | 'downloading'
  | 'validating'
  | 'artifact_ready'
  | 'awaiting_save'
  | 'success'
  | 'cancelled'
  | 'failed'
  | 'interrupted'

export type TaskOutcome = 'running' | 'success' | 'failed' | 'cancelled' | 'interrupted'
export type ArtifactState = 'none' | 'temporary' | 'saved' | 'unavailable'

export interface GradeExportOptions {
  academicYear: string
  semester: SemesterCode
  keepLoginState: boolean
  channel?: SchoolFetchChannel
}

export interface ArtifactHandle {
  id: string
  displayName: string
  mimeType: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet'
  size: number
  sha256: string
  expiresAt: string | null
}

export interface SavedArtifact {
  uri: string
  displayName: string
  mimeType: string
  size: number
}

export interface GradeTaskSnapshot {
  taskId: string
  academicYear: string
  semester: SemesterCode
  stage: GradeStage
  outcome: TaskOutcome
  artifactState: ArtifactState
  message: string
  errorCode: string
  artifact: ArtifactHandle | null
  savedArtifact: SavedArtifact | null
  createdAt: string
  updatedAt: string
}

export interface GradeEvent {
  type: 'snapshot' | 'status' | 'transfer_progress' | 'artifact_ready' | 'artifact_saved' | 'save_cancelled' | 'cancelled' | 'interrupted' | 'error'
  seq: number
  taskId: string
  stage: GradeStage
  message: string
  code?: string
  loaded?: number
  total?: number
  channel?: ActiveSchoolChannel
  step?: number
  totalSteps?: number
  artifact?: ArtifactHandle
  savedArtifact?: SavedArtifact
}

export interface ScheduleImportOptions {
  academicYear?: string
  semester?: SemesterCode
  keepLoginState?: boolean
  channel?: SchoolFetchChannel
}

export interface ScheduleImportEvent {
  taskId: string
  channel: ActiveSchoolChannel
  stage: string
  message: string
  step?: number
  totalSteps?: number
}

export interface CreditReportOptions {
  keepLoginState?: boolean
  channel?: SchoolFetchChannel
}

export interface CreditReportEvent {
  taskId: string
  channel: ActiveSchoolChannel
  stage: string
  message: string
  step?: number
  totalSteps?: number
}

export interface MobileSettings {
  theme: Theme
  keepLoginState: boolean
  schoolFetchChannel?: SchoolFetchChannel
}

export interface GradeWorkbookRows {
  fileName: string
  rows: string[][]
}

export interface GPAScoreRow {
  name: string
  score: string
  isFinal: boolean
}

export interface GPACourse {
  id: string
  name: string
  code: string
  college: string
  teachingClass: string
  academicYear: string
  semester: string
  credit: number | null
  components: GPAScoreRow[]
  finalScore: string
  gradePoint: number | null
  included: boolean
  issue: string
}

export interface GPAWorkbook {
  fileName: string
  rowCount: number
  courses: GPACourse[]
  warnings: string[]
}

export interface GPASummary {
  selectedCourses: number
  totalCredits: number
  totalGradePoints: number
  averageGpa: number | null
}

export type WeekendMode = 'auto' | 'show' | 'hide'
export type ScheduleStartPage = 'schedule' | 'toolbox' | 'last'

export interface PeriodTime {
  period: number
  start: string
  end: string
}

export interface NoClassDate {
  date: string
  reason: string
}

/** A calendar-date substitution, e.g. Sunday follows a Wednesday timetable. */
export interface ScheduleDateOverride {
  date: string
  sourceDate: string
  reason: string
}

export interface ScheduleMeeting {
  id: string
  weeks: number[]
  weekday: number | null
  startPeriod: number | null
  endPeriod: number | null
  location: string
  teachers: string[]
  source: 'imported' | 'manual'
}

export interface ScheduleCourse {
  id: string
  name: string
  code: string
  teachingClass: string
  teachers: string[]
  credit: number | null
  color: string
  note: string
  meetings: ScheduleMeeting[]
}

export interface ScheduleBook {
  schemaVersion: 1
  id: string
  name: string
  academicYear: string
  semester: string
  startDate: string
  totalWeeks: number
  weekendMode: WeekendMode
  showOtherWeekCourses?: boolean
  periods: PeriodTime[]
  noClassDates: NoClassDate[]
  dateOverrides?: ScheduleDateOverride[]
  followRemoteCalendar?: boolean
  ignoredCalendarDates?: string[]
  courses: ScheduleCourse[]
  updatedAt: string
}

export interface ScheduleImportPreview {
  schedule: ScheduleBook
  scheduledMeetings: number
  pendingMeetings: number
  warnings: string[]
}

export interface StoredSchedule {
  id: string
  name: string
  payload: string
  updatedAt: string
  isActive: boolean
}

export interface QluScheduleDomRecord {
  name: string
  weekday: number
  scheduleText: string
  location?: string
  teacherText?: string
  creditText?: string
  note?: string
  teachingClass?: string
  code?: string
  rawText?: string
}

export interface QluScheduleDomPayload {
  academicYear: string
  semester: string
  candidateCount: number
  records: QluScheduleDomRecord[]
  pendingItems?: string[]
}

export interface QluScheduleApiMeta {
  XNM?: string | number | null
  XQM?: string | number | null
  XNMC?: string | null
  XQMMC?: string | number | null
  [key: string]: unknown
}

export interface QluScheduleApiCourse {
  kcmc?: string | null
  kch?: string | null
  jxbmc?: string | null
  xqj?: string | number | null
  jcs?: string | null
  jcor?: string | null
  zcd?: string | null
  oldzc?: string | number | null
  cdmc?: string | null
  xqmc?: string | null
  xm?: string | null
  xf?: string | number | null
  xkbz?: string | null
  [key: string]: unknown
}

export interface QluScheduleApiPractice {
  kcmc?: string | null
  jsxm?: string | null
  qsjsz?: string | null
  qtkcgs?: string | null
  sjkcgs?: string | null
  xf?: string | number | null
  [key: string]: unknown
}

export interface QluScheduleApiPayload {
  academicYear?: string
  semester?: string
  xsxx?: QluScheduleApiMeta | null
  zs?: string | number | null
  kbList?: QluScheduleApiCourse[]
  sjkList?: QluScheduleApiPractice[]
}

export interface ScheduleImportSource {
  kind: 'workbook' | 'backup' | 'qlu-dom' | 'qlu-api'
  diagnosticTraceId?: string
  fileName: string
  rows?: string[][]
  payload?: string
  dom?: QluScheduleDomPayload
  api?: QluScheduleApiPayload
}

export interface AcademicSummaryCounts {
  planTotal?: number
  planPassed?: number
  planFailed?: number
  planUntaken?: number
  planInProgress?: number
  outsidePassed?: number
  outsideFailed?: number
}

export interface AcademicProgressCourseRaw {
  code: string
  name: string
  credit: number
  hours: string
  statusCode: string
  score: string
  maxScore: string
  makeupScore: string
  retakeScore: string
  gradePoint: string
  termYear: string
  termSemester: string
  nature: string
  category: string
  groupName: string
  inPlan: string
  suggestedYear: string
  suggestedSemester: string
}

export interface AcademicInnovationItemRaw {
  code: string
  name: string
  credit: number
  statusCode: string
  score: string
  termYear: string
  termSemester: string
  category: string
  note: string
}

export interface AcademicProgressNodeRaw {
  id: string
  parentId: string | null
  label: string
  relationCode: string
  courseAttr: string
  isLeaf: boolean
  requiredCredits: number | null
  earnedCredits: number | null
  passedFlag: boolean | null
  courseGroups: string[]
  courses: AcademicProgressCourseRaw[]
}

export interface AcademicProgressCapture {
  schemaVersion: 2
  generatedAt: string
  capturedAt: string
  summaryCounts?: AcademicSummaryCounts
  nodes: AcademicProgressNodeRaw[]
  outsideCourses: AcademicProgressCourseRaw[]
  innovationItems: AcademicInnovationItemRaw[]
  warnings: string[]
}
