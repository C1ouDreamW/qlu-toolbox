import { buildInformation } from './build-info'
import { startupRequests } from './startupRequests'
import { API_ORIGIN } from '../../../packages/release-contract/update-contract.mjs'

const STATS_BEACON_URL = `${API_ORIGIN}/api/v1/telemetry/beacon`
const INSTALL_ID_KEY = 'installId'
const REQUEST_TIMEOUT_MS = 10_000

function createInstallId(): string {
  if (typeof crypto.randomUUID === 'function') return crypto.randomUUID()
  const bytes = crypto.getRandomValues(new Uint8Array(16))
  bytes[6] = (bytes[6] & 0x0f) | 0x40
  bytes[8] = (bytes[8] & 0x3f) | 0x80
  const hex = Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('')
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`
}

export function getInstallId(): string {
  let id = localStorage.getItem(INSTALL_ID_KEY)
  if (!id) {
    id = createInstallId()
    try { localStorage.setItem(INSTALL_ID_KEY, id) } catch { /* 忽略 */ }
  }
  return id
}

/** 只在设置允许的正式版上调用；每日成功一次，失败静默退避。 */
export async function sendStatsBeacon(version: string): Promise<void> {
  if (!buildInformation.telemetryEnabled || buildInformation.channel !== 'stable') return
  await startupRequests.beacon(() => requestBeacon(version))
}

async function requestBeacon(version: string): Promise<boolean> {
  const controller = new AbortController()
  const timeout = window.setTimeout(() => controller.abort(), REQUEST_TIMEOUT_MS)
  try {
    const url = new URL(STATS_BEACON_URL)
    url.searchParams.set('client', 'android')
    url.searchParams.set('channel', buildInformation.channel)
    url.searchParams.set('v', version)
    url.searchParams.set('os', 'android')
    url.searchParams.set('id', getInstallId())
    const response = await fetch(url, { cache: 'no-store', redirect: 'error', signal: controller.signal })
    return response.status === 204
  } finally { window.clearTimeout(timeout) }
}
