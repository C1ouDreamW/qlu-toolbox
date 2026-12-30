export type PageName = 'home' | 'tools' | 'tasks' | 'settings' | 'about' | 'grade' | 'gpa' | 'schedule' | 'credit'
export type Theme = 'light' | 'dark' | 'system'
export type SchoolFetchChannel = 'auto' | 'webview'
export type ActiveFetchChannel = 'api' | 'webview'

import type {
  AcademicProgressCapture, QluScheduleApiPayload, QluScheduleDomPayload, StoredSchedule,
} from '@lumatile/contracts'
import type { AcademicProgressReport } from '@lumatile/academic-core'

export type {
  NoClassDate, PeriodTime, QluScheduleApiPayload, QluScheduleDomPayload, ScheduleBook, ScheduleCourse,
  ScheduleImportPreview, ScheduleImportSource, ScheduleMeeting, StoredSchedule, WeekendMode,
} from '@lumatile/contracts'

export interface Settings {
  schema_version: number
  welcome_accepted: boolean
  default_output_dir: string
  keep_login_state: boolean
  school_fetch_channel: SchoolFetchChannel
  theme: Theme
  check_updates: boolean
  anonymous_stats: boolean
  start_page: 'schedule' | 'home' | 'last'
}

export interface Announcement {
  id: string
  title: string
  body: string
  level: 'info' | 'warning'
  url?: string
  expiresAt?: string
}

export interface UpdateInfo {
  version: string
  name: string
  notes: string
  url: string
}

export interface TaskRecord {
  id: string; tool_id: string; tool_name: string; tool_version: string
  status: 'running' | 'success' | 'failed' | 'cancelled' | 'interrupted'
  summary: string; result_path: string; error_message: string
  created_at: string; started_at: string; finished_at: string
}

export interface ToolManifest {
  id: string; name: string; description: string; category: string; version: string; icon_text: string
}

export interface BootstrapData {
  version: string
  channel?: 'debug' | 'alpha' | 'stable'
  settings: Settings
  tasks: TaskRecord[]
  schedules: StoredSchedule[]
  defaultAcademicYear: string
  semesters: Record<string, string>
  tool: ToolManifest
  tools: ToolManifest[]
  paths: Record<'settings' | 'tasks' | 'schedules' | 'logs' | 'profiles' | 'data', string>
  metadata: Record<'author' | 'email' | 'github' | 'repository' | 'issues' | 'releases', string>
}

export interface GradeEvent {
  type: 'status' | 'log' | 'success' | 'error' | 'cancelled' | 'interrupted'
  stage?: string; message?: string; path?: string; code?: string
  channel?: ActiveFetchChannel; step?: number; totalSteps?: number
}

export interface ScheduleImportEvent {
  type: GradeEvent['type']
  stage?: string; message?: string; code?: string
  channel?: ActiveFetchChannel; step?: number; totalSteps?: number
  kind?: 'workbook' | 'qlu-dom' | 'qlu-api'; fileName?: string; rows?: string[][]
  dom?: QluScheduleDomPayload; api?: QluScheduleApiPayload
}

export type CreditReport = AcademicProgressReport & { snapshotDir?: string }

export interface CreditEvent {
  type: GradeEvent['type'] | 'captured'
  stage?: string; message?: string; code?: string; capture?: AcademicProgressCapture; path?: string
  channel?: ActiveFetchChannel; step?: number; totalSteps?: number
}
