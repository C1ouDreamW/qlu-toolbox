import { ref } from 'vue'
import type { ActiveSchoolChannel, SchoolFetchChannel, SemesterCode } from '@lumatile/contracts'

const KEEP_LOGIN_KEY = 'keepLoginState'
const CHANNEL_KEY = 'schoolFetchChannel'

export function normalizeSchoolFetchChannel(raw: unknown): SchoolFetchChannel {
  return raw === 'webview' ? 'webview' : 'auto'
}

export function defaultSemesterCode(now = new Date()): SemesterCode {
  return now.getMonth() >= 7 ? '3' : '12'
}

export function channelLabel(channel: ActiveSchoolChannel | SchoolFetchChannel | '' | undefined): string {
  if (channel === 'webview') return '教务浏览器'
  if (channel === 'api' || channel === 'auto') return '快速接口'
  return ''
}

export function stepProgress(step?: number, totalSteps?: number): number | null {
  if (!totalSteps || totalSteps <= 0 || !step || step < 0) return null
  return Math.min(100, Math.round((step / totalSteps) * 100))
}

function readKeepLoginState(): boolean {
  try {
    return typeof localStorage === 'undefined' ? true : localStorage.getItem(KEEP_LOGIN_KEY) !== 'false'
  } catch {
    return true
  }
}

function readSchoolFetchChannel(): SchoolFetchChannel {
  try {
    return typeof localStorage === 'undefined' ? 'auto' : normalizeSchoolFetchChannel(localStorage.getItem(CHANNEL_KEY))
  } catch {
    return 'auto'
  }
}

export const keepLoginState = ref<boolean>(readKeepLoginState())
export const schoolFetchChannel = ref<SchoolFetchChannel>(readSchoolFetchChannel())

export function setKeepLoginState(value: boolean) {
  keepLoginState.value = value
  try {
    localStorage.setItem(KEEP_LOGIN_KEY, String(value))
  } catch {
    // 忽略受限环境存储异常，保持内存状态一致
  }
}

export function setSchoolFetchChannel(value: SchoolFetchChannel) {
  const normalized = normalizeSchoolFetchChannel(value)
  schoolFetchChannel.value = normalized
  try {
    localStorage.setItem(CHANNEL_KEY, normalized)
  } catch {
    // 忽略受限环境存储异常，保持内存状态一致
  }
}
