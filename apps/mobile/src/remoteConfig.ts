import { MAX_REMOTE_CONFIG_BYTES, parseRemoteConfigEnvelope } from '@lumatile/academic-core'
import type { ResolvedRemoteConfig } from '@lumatile/contracts'
import { publicChannelConfigUrl } from '../../../packages/release-contract/update-contract.mjs'
import { buildInformation } from './build-info'
import { logDiagnostic } from './diagnostics'
import { startupRequests } from './startupRequests'

const REQUEST_TIMEOUT_MS = 5_000

async function readConfigBody(response: Response): Promise<string | null> {
  if (Number(response.headers.get('content-length')) > MAX_REMOTE_CONFIG_BYTES || !response.body) return null
  const reader = response.body.getReader()
  const decoder = new TextDecoder('utf-8', { fatal: true })
  let text = ''
  let size = 0
  try {
    for (;;) {
      const chunk = await reader.read()
      if (chunk.done) {
        try { return text + decoder.decode() } catch { return null }
      }
      size += chunk.value.byteLength
      if (size > MAX_REMOTE_CONFIG_BYTES) {
        void reader.cancel().catch(() => {})
        return null
      }
      try { text += decoder.decode(chunk.value, { stream: true }) }
      catch { return null }
    }
  } finally { reader.releaseLock() }
}

export async function loadRemoteConfig(): Promise<ResolvedRemoteConfig | null> {
  const { channel } = buildInformation
  if (channel === 'debug') return null
  return startupRequests.config(channel, cacheOnly => readRemoteConfig(channel, cacheOnly))
}

async function readRemoteConfig(channel: 'stable' | 'alpha', cacheOnly: boolean) {
  const key = `lumatile:remote-config:${channel}`
  const options = { expectedChannel: channel, clientVersion: buildInformation.version }
  let cached: ResolvedRemoteConfig | null = null
  try {
    const text = localStorage.getItem(key)
    if (text && text.length <= MAX_REMOTE_CONFIG_BYTES + 1024) {
      const entry = JSON.parse(text)
      cached = parseRemoteConfigEnvelope(entry?.envelope, options)
      if (cached && Number.isSafeInteger(entry.fetchedAt) && entry.fetchedAt >= 0 &&
          entry.ttlSeconds === cached.envelope.ttlSeconds &&
          Date.now() >= entry.fetchedAt && Date.now() - entry.fetchedAt < entry.ttlSeconds * 1000) {
        return { value: cached, failed: false }
      }
    }
  } catch { /* 缓存不可读时尝试公开配置。 */ }

  if (cacheOnly) return { value: cached, failed: false }
  const failed = { value: cached, failed: true }
  const controller = new AbortController()
  const timer = setTimeout(() => controller.abort(), REQUEST_TIMEOUT_MS)
  try {
    const response = await fetch(publicChannelConfigUrl(channel), {
      cache: 'no-cache', redirect: 'error', signal: controller.signal,
    })
    if (response.status !== 200) {
      logDiagnostic('config', 'refresh', 'failed', { errorCode: response.status === 429 ? 'rate_limited' : 'http_error' })
      return failed
    }
    const next = parseRemoteConfigEnvelope(await readConfigBody(response), options)
    if (!next) {
      logDiagnostic('config', 'refresh', 'failed', { errorCode: 'invalid_response' })
      return failed
    }
    try {
      localStorage.setItem(key, JSON.stringify({
        fetchedAt: Date.now(), ttlSeconds: next.envelope.ttlSeconds, envelope: next.envelope,
      }))
    } catch {
      logDiagnostic('config', 'refresh', 'partial', { errorCode: 'write_failed' })
      return { value: next, failed: false }
    }
    logDiagnostic('config', 'refresh', 'succeeded')
    return { value: next, failed: false }
  } catch {
    logDiagnostic('config', 'refresh', 'failed', { errorCode: controller.signal.aborted ? 'timeout' : 'network_unavailable' })
    return failed
  }
  finally { clearTimeout(timer) }
}
