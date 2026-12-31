import { CapacitorHttp } from '@capacitor/core'
import { diagnosticDuration, tryDiagnosticTrace, type DiagnosticError } from '@lumatile/contracts'
import type { AndroidDistributionMode, Announcement, AvailableUpdate, CurrentAppVersion, UpdateManifest } from './types'
import {
  androidBackupManifestSources, androidTagVersion, validateAndroidManifest, validatePublicAndroidManifest,
} from '../../../../packages/release-contract/android-update-contract.mjs'
import { assertChannelVersion, compareChannelVersions } from '../../../../packages/release-contract/version-contract.mjs'
import {
  API_ORIGIN, GITHUB_REPOSITORY, isArtifactUrl, publicChannelAnnouncementUrl,
  publicDistributionUrl, publicPlatformReleaseUrl, UPDATE_ORIGIN, validateDistributionPolicy, WEBSITE_ORIGIN,
} from '../../../../packages/release-contract/update-contract.mjs'
import { buildInformation } from '../build-info'
import { logDiagnostic } from '../diagnostics'
import { startupRequests } from '../startupRequests'
import { appUpdate } from './appUpdate'

const REQUEST_TIMEOUT_MS = 5_000
const MAX_MANIFEST_BYTES = 256 * 1024
const MAX_RELEASE_PAGES = 5
const MAX_ASSET_REDIRECTS = 5
const GITHUB_API = `https://api.github.com/repos/${GITHUB_REPOSITORY}`
const GITHUB_ASSET_HOSTS = new Set(['release-assets.githubusercontent.com', 'objects.githubusercontent.com', 'github-releases.githubusercontent.com'])
export const WEBSITE_URL = WEBSITE_ORIGIN
export const UPDATE_NETWORK_ERROR = '无法检查更新，请检查网络连接'
export const DISTRIBUTION_URL = publicDistributionUrl()

class GithubUnavailable extends Error {
  constructor(message: string, readonly diagnosticCode: DiagnosticError = 'network_unavailable') { super(message) }
}
class TransportError extends Error {
  constructor(readonly timedOut: boolean) { super(UPDATE_NETWORK_ERROR) }
}
class ManifestConflict extends Error {}
class HttpError extends Error {
  constructor(readonly status: number) { super(`更新源返回 HTTP ${status}`) }
}

function checkFailure(error: unknown): DiagnosticError {
  if (error instanceof GithubUnavailable) return error.diagnosticCode
  if (error instanceof TransportError) return error.timedOut ? 'timeout' : 'network_unavailable'
  if (error instanceof HttpError) return error.status === 429 ? 'rate_limited' : 'http_error'
  if (error instanceof ManifestConflict) return 'integrity_failed'
  if (error instanceof SyntaxError) return 'parse_failed'
  if (error instanceof DOMException && error.name === 'AbortError') return 'timeout'
  return 'invalid_response'
}

function remaining(deadline: number): number {
  const milliseconds = deadline - performance.now()
  if (milliseconds <= 0) throw new GithubUnavailable('更新请求超时', 'timeout')
  return Math.ceil(milliseconds)
}

const newDeadline = () => performance.now() + REQUEST_TIMEOUT_MS

async function requestJson(url: string, deadline: number, options: RequestInit = {}): Promise<{ value: unknown; response: Response }> {
  const controller = new AbortController()
  const timer = setTimeout(() => controller.abort(), remaining(deadline))
  try {
    const response = await fetch(url, { cache: 'no-store', redirect: 'error', ...options, signal: controller.signal })
      .catch(() => { throw new TransportError(controller.signal.aborted) })
    if (response.status !== 200) throw new HttpError(response.status)
    const value: unknown = await response.json().catch((error: unknown) => {
      if (error instanceof TypeError) throw new TransportError(controller.signal.aborted)
      throw error
    })
    remaining(deadline)
    return { value, response }
  } finally { clearTimeout(timer) }
}

export async function fetchAndroidDistributionMode(): Promise<AndroidDistributionMode> {
  if (buildInformation.channel === 'debug') return 'website'
  try {
    const { value } = await requestJson(DISTRIBUTION_URL, newDeadline())
    return validateDistributionPolicy(value).groups.android.mode
  } catch { return 'website' }
}

/** 无公告、过期或联网失败时均静默。 */
export async function fetchAnnouncement(): Promise<Announcement | null> {
  const { channel } = buildInformation
  if (channel === 'debug') return null
  return startupRequests.announcement(channel, async () => {
    const { value } = await requestJson(publicChannelAnnouncementUrl(channel), newDeadline())
    const envelope = value as { schemaVersion?: unknown; active?: unknown; announcement?: unknown } | null
    if (envelope?.schemaVersion !== 1) return undefined
    if (envelope.active === false && envelope.announcement === null) return null
    return envelope.active === true ? envelope.announcement ?? undefined : undefined
  })
}

export async function checkAndroidUpdate(manual: boolean) {
  const { channel, updatesEnabled } = buildInformation
  if (!updatesEnabled || channel === 'debug') return { status: 'disabled' } as const
  return startupRequests.update(channel, manual, async () => {
    const started = performance.now()
    const traceId = tryDiagnosticTrace()
    try {
      const current = await appUpdate.getCurrentVersion()
      const item = await findAvailableUpdate(current, errorCode => logDiagnostic('update', 'check', 'fallback', { traceId, errorCode }))
      logDiagnostic('update', 'check', 'succeeded', { traceId, durationMs: diagnosticDuration(started) })
      return item
    } catch (error) {
      logDiagnostic('update', 'check', 'failed', { traceId, errorCode: checkFailure(error), durationMs: diagnosticDuration(started) })
      throw error
    }
  }, update => update.mandatory)
}

function updateOrder(item: Pick<UpdateManifest, 'versionCode' | 'versionName'>, current: CurrentAppVersion, channel: 'stable' | 'alpha') {
  const version = compareChannelVersions(item.versionName, current.versionName, channel)
  if (Math.sign(item.versionCode - current.versionCode) !== version) throw new ManifestConflict('更新清单的版本与 code 顺序不一致')
  return version
}

export async function findAvailableUpdate(current: CurrentAppVersion, onFallback?: (code: DiagnosticError) => void): Promise<AvailableUpdate | null> {
  const { channel } = buildInformation
  if (!buildInformation.updatesEnabled || channel === 'debug') throw new Error('Debug 版本不提供在线更新')
  if (current.applicationId !== buildInformation.applicationId || current.channel !== channel ||
      current.versionName !== buildInformation.version || !Number.isSafeInteger(current.versionCode) || current.versionCode < 1) {
    throw new Error(`当前应用 ID 不受更新器支持：${current.applicationId}`)
  }

  assertChannelVersion(current.versionName, channel)
  const primary = publicPlatformReleaseUrl(channel, 'android')
  try {
    const { value } = await requestJson(primary, newDeadline())
    const item = validatePublicAndroidManifest(value, channel)
    return updateOrder(item, current, channel) > 0 ? { ...item, source: primary } : null
  } catch (error) { onFallback?.(checkFailure(error)) }

  return findGithubBackup(current, channel)
}

async function findGithubBackup(current: CurrentAppVersion, channel: 'stable' | 'alpha'): Promise<AvailableUpdate | null> {
  const deadline = newDeadline()
  const sources = androidBackupManifestSources(channel)
  const results = await Promise.allSettled([
    ...sources.map(async source => {
      try {
        const { value } = await requestJson(source, deadline)
        return { ...validateAndroidManifest(value, channel) as UpdateManifest, source }
      } catch (error) {
        if (error instanceof HttpError && error.status === 404) return null
        throw error
      }
    }),
    fetchGithubManifests(current, channel, deadline),
  ])
  const candidates: (UpdateManifest & { source: string })[] = []
  let unavailable: DiagnosticError | undefined
  for (const result of results) {
    if (result.status === 'rejected') {
      if (result.reason instanceof ManifestConflict) throw result.reason
      unavailable ??= checkFailure(result.reason)
    } else if (Array.isArray(result.value)) {
      candidates.push(...result.value.map(item => ({ ...item, source: 'GitHub Releases' })))
    } else if (result.value) {
      candidates.push(result.value)
    }
  }
  const identities = new Map<number, string>()
  for (const item of candidates) {
    const identity = `${item.versionName}:${item.sha256}:${item.size}`
    const seen = identities.get(item.versionCode)
    if (seen && seen !== identity) throw new ManifestConflict(`更新清单冲突：versionCode ${item.versionCode} 对应多个不同的 APK`)
    identities.set(item.versionCode, identity)
  }
  const newer = candidates.filter(item => updateOrder(item, current, channel) > 0)
  if (!newer.length) {
    if (unavailable) throw new GithubUnavailable(UPDATE_NETWORK_ERROR, unavailable)
    return null
  }
  const highest = Math.max(...newer.map(item => item.versionCode))
  const versions = newer.filter(item => item.versionCode === highest)
  const selected = versions.find(item => item.apkUrl.startsWith('https://github.com/'))
  if (!selected) throw new GithubUnavailable(UPDATE_NETWORK_ERROR, 'invalid_response')
  const { apkUrl, ...manifest } = selected
  // 兼容仍指向历史直连域名的 GitHub raw 镜像，仅与同一已核验 APK 配对。
  const direct = versions.find(item => item.apkUrl.startsWith(`${API_ORIGIN}/`) || item.apkUrl.startsWith(`${UPDATE_ORIGIN}/`))?.apkUrl
  const directApkUrl = direct ? API_ORIGIN + new URL(direct).pathname : null
  return { ...manifest, directApkUrl, githubApkUrl: apkUrl }
}

type GithubAsset = { name: string; browser_download_url: string; size: number; state: string; digest?: string | null }
type GithubRelease = { tag_name: string; draft: boolean; prerelease: boolean; assets: GithubAsset[] }

async function githubJson(url: string, deadline: number) {
  try {
    return await requestJson(url, deadline, { headers: { Accept: 'application/vnd.github+json' } })
  } catch (error) {
    if (error instanceof HttpError && ![403, 429].includes(error.status) && error.status < 500) throw error
    throw new GithubUnavailable(UPDATE_NETWORK_ERROR, checkFailure(error))
  }
}

function trustedAssetUrl(value: string, githubPath: string, base?: URL): URL {
  const authority = /^(?:[a-z][a-z\d+.-]*:)?\/\/([^/?#]*)/i.exec(value)?.[1]
  const absolute = /^(?:[a-z][a-z\d+.-]*:|\/\/)/i.test(value)
  if (!value || /[\x00-\x20\\]/.test(value) || (absolute && (!authority || authority.includes('@')))) {
    throw new Error('GitHub 清单地址不受信任')
  }
  const url = new URL(value, base)
  if (url.protocol !== 'https:' || url.username || url.password || url.port || url.hash ||
      (url.hostname === 'github.com' ? url.pathname !== githubPath : !GITHUB_ASSET_HOSTS.has(url.hostname))) {
    throw new Error('GitHub 清单地址不受信任')
  }
  return url
}

async function fetchGithubAsset(url: string, tag: string, deadline: number): Promise<unknown> {
  const path = `/${GITHUB_REPOSITORY}/releases/download/${tag}/update-android.json`
  if (url !== `https://github.com${path}`) throw new Error('GitHub 清单地址不受信任')
  if (!appUpdate.isNativeAndroid()) {
    const { value, response } = await requestJson(url, deadline, { redirect: 'follow' })
    if (response.url) trustedAssetUrl(response.url, path)
    return value
  }

  // WebView 无法跨域读取 GitHub 附件；仅在这里显式使用已有的原生 HTTP。
  const assetDeadline = Math.min(deadline, newDeadline())
  let timer: ReturnType<typeof setTimeout> | undefined
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new GithubUnavailable(UPDATE_NETWORK_ERROR, 'timeout')), remaining(assetDeadline))
  })
  try {
    const load = async () => {
      let target = trustedAssetUrl(url, path)
      for (let hop = 0; ; hop++) {
        const milliseconds = remaining(assetDeadline)
        let result
        try {
          result = await CapacitorHttp.get({
            url: target.href, disableRedirects: true, connectTimeout: milliseconds, readTimeout: milliseconds,
            responseType: 'text',
          })
        } catch { throw new GithubUnavailable(UPDATE_NETWORK_ERROR) }
        remaining(assetDeadline)
        if ([301, 302, 303, 307, 308].includes(result.status)) {
          const location = Object.entries(result.headers).find(([key]) => key.toLowerCase() === 'location')?.[1]
          if (!location || hop === MAX_ASSET_REDIRECTS) throw new Error('GitHub 清单重定向无效')
          target = trustedAssetUrl(location, path, target)
          continue
        }
        if (result.status !== 200) {
          if ([403, 429].includes(result.status) || result.status >= 500) {
            throw new GithubUnavailable(UPDATE_NETWORK_ERROR, checkFailure(new HttpError(result.status)))
          }
          throw new HttpError(result.status)
        }
        const length = Object.entries(result.headers).find(([key]) => key.toLowerCase() === 'content-length')?.[1]
        if (Number(length) > MAX_MANIFEST_BYTES) throw new Error('GitHub 清单超过体积上限')
        const data: unknown = result.data
        const text = typeof data === 'string' ? data : JSON.stringify(data)
        if (!text || text.length > MAX_MANIFEST_BYTES ||
            new TextEncoder().encode(text).byteLength > MAX_MANIFEST_BYTES) throw new Error('GitHub 清单超过体积上限')
        return typeof data === 'string' ? JSON.parse(data) as unknown : data
      }
    }
    return await Promise.race([timeout, load()])
  } finally { clearTimeout(timer) }
}

async function fetchGithubManifests(current: CurrentAppVersion, channel: 'stable' | 'alpha', deadline: number): Promise<UpdateManifest[]> {
  const candidates: GithubRelease[] = []
  let invalid: DiagnosticError | undefined
  for (let page = 1; page <= MAX_RELEASE_PAGES; page++) {
    const { value, response } = await githubJson(`${GITHUB_API}/releases?per_page=100&page=${page}`, deadline)
    if (!Array.isArray(value)) throw new Error('GitHub 发布列表无效')
    for (const item of value) {
      if (!item || typeof item.draft !== 'boolean' || typeof item.prerelease !== 'boolean' ||
          typeof item.tag_name !== 'string' || !item.tag_name.trim()) {
        invalid = 'invalid_response'
        continue
      }
      if (item.draft || item.prerelease !== (channel === 'alpha')) continue
      const version = androidTagVersion(item.tag_name, channel)
      if (!version || compareChannelVersions(version, current.versionName, channel) <= 0) continue
      // 无独立清单的历史共享 Stable 发布仍由两份 raw 清单覆盖。
      if (channel === 'stable' && item.tag_name === `v${version}` && Array.isArray(item.assets) &&
          !item.assets.some((asset: GithubAsset) => asset?.name === 'update-android.json' || asset?.name === 'release-record.json')) continue
      candidates.push(item)
    }
    if (value.length < 100 && !response.headers.get('link')?.includes('rel="next"')) break
    if (page === MAX_RELEASE_PAGES) throw new GithubUnavailable(UPDATE_NETWORK_ERROR, 'invalid_response')
  }
  const manifests: UpdateManifest[] = []
  for (const release of candidates) {
    try {
      const assets = release.assets
      if (!Array.isArray(assets)) throw new Error('GitHub 发布缺少资产列表')
      const found = assets.filter(asset => asset?.name === 'update-android.json')
      if (found.length !== 1 || !isArtifactUrl(found[0].browser_download_url, release.tag_name, 'update-android.json', true)) throw new Error('GitHub 发布缺少 Android 清单')
      if (!Number.isSafeInteger(found[0].size) || found[0].size < 1 || found[0].size > MAX_MANIFEST_BYTES) throw new Error('GitHub 清单超过体积上限')
      const manifest = validateAndroidManifest(await fetchGithubAsset(found[0].browser_download_url, release.tag_name, deadline), channel) as UpdateManifest
      if (androidTagVersion(release.tag_name, channel) !== manifest.versionName || manifest.tag !== release.tag_name ||
          typeof manifest.commit !== 'string' || !/^[a-f0-9]{40}$/.test(manifest.commit)) throw new Error('GitHub 清单与发布标签不一致')
      const { value } = await githubJson(`${GITHUB_API}/commits/${encodeURIComponent(release.tag_name)}`, deadline)
      if ((value as { sha?: unknown } | null)?.sha !== manifest.commit) throw new Error('GitHub 清单与标签 commit 不一致')
      const packages = assets.filter(asset => asset?.browser_download_url === manifest.apkUrl)
      if (!isArtifactUrl(manifest.apkUrl, release.tag_name, manifest.apkUrl.split('/').pop()!, true) || packages.length !== 1 ||
          packages[0].size !== manifest.size || packages[0].state !== 'uploaded' ||
          (packages[0].digest != null && packages[0].digest !== `sha256:${manifest.sha256}`)) throw new Error('GitHub APK 资产与清单不一致')
      if (updateOrder(manifest, current, channel) <= 0) throw new ManifestConflict('GitHub 更新版本 code 未递增')
      manifests.push(manifest)
    } catch (error) {
      if (error instanceof ManifestConflict) throw error
      if (error instanceof GithubUnavailable) {
        if (manifests.length === 0) throw error
        break
      }
      invalid = checkFailure(error)
    }
  }
  if (!manifests.length && invalid) throw new GithubUnavailable(UPDATE_NETWORK_ERROR, invalid)
  return manifests
}
