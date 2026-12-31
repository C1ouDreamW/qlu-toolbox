import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  androidArtifactName, androidBackupManifestSources, androidReleaseTag,
} from '../../../../packages/release-contract/android-update-contract.mjs'
import {
  API_ORIGIN, GITHUB_REPOSITORY, publicChannelAnnouncementUrl, publicPlatformReleaseUrl,
} from '../../../../packages/release-contract/update-contract.mjs'

const { native, http, platform, information } = vi.hoisted(() => ({
  native: { downloadAndInstall: vi.fn(), getCurrentVersion: vi.fn() },
  http: { get: vi.fn() },
  platform: { android: false },
  information: { channel: 'stable', applicationId: 'io.github.c1oudreamw.lumatile', version: '2.0.0', updatesEnabled: true },
}))
vi.mock('@capacitor/core', () => ({
  Capacitor: { isNativePlatform: () => platform.android, getPlatform: () => 'android' },
  CapacitorHttp: http,
  registerPlugin: () => native,
}))
vi.mock('../build-info', () => ({ buildInformation: information }))
vi.mock('../diagnostics', () => ({ logDiagnostic: vi.fn() }))

import { logDiagnostic } from '../diagnostics'
import { checkAndroidUpdate, DISTRIBUTION_URL, fetchAndroidDistributionMode, fetchAnnouncement, findAvailableUpdate, UPDATE_NETWORK_ERROR } from './updateService'
import { appUpdate, updateDownloadDiagnostic } from './appUpdate'
import type { CurrentAppVersion, UpdateManifest } from './types'

const api = `https://api.github.com/repos/${GITHUB_REPOSITORY}`
const listUrl = (page = 1) => `${api}/releases?per_page=100&page=${page}`
const primaryUrl = (channel = 'stable') => publicPlatformReleaseUrl(channel, 'android')
const commit = 'c'.repeat(40)
let current: CurrentAppVersion
const cache = new Map<string, string>()

function manifest(channel: 'stable' | 'alpha' = 'stable', version = channel === 'stable' ? '2.0.1' : '2.1.0-alpha.2', code = 11): UpdateManifest {
  const tag = androidReleaseTag(version, channel)
  return {
    schemaVersion: 1, applicationId: `io.github.c1oudreamw.lumatile${channel === 'alpha' ? '.alpha' : ''}`,
    versionCode: code, versionName: version, channel, title: 'update', notes: '- Fix',
    publishedAt: '2026-12-30T00:00:00Z',
    apkUrl: `https://github.com/${GITHUB_REPOSITORY}/releases/download/${tag}/${androidArtifactName(version, channel)}`,
    sha256: 'a'.repeat(64), size: 100, mandatory: false, tag, commit,
  }
}

function directUrl(item: UpdateManifest) {
  return `${API_ORIGIN}/releases/${item.tag}/${androidArtifactName(item.versionName, item.channel)}`
}

function publicManifest(item = manifest()) {
  return {
    schemaVersion: 1, applicationId: item.applicationId, versionCode: item.versionCode,
    version: item.versionName, tag: item.tag, channel: item.channel, platform: 'android',
    notes: item.notes, commit, publishedAt: item.publishedAt, artifacts: {
      apk: {
        filename: androidArtifactName(item.versionName, item.channel), sha256: item.sha256, size: item.size,
        hosted: true, directUrl: directUrl(item), githubUrl: item.apkUrl,
      },
    },
  }
}

function record(item: UpdateManifest) {
  return {
    tag_name: item.tag, draft: false, prerelease: item.channel === 'alpha',
    assets: [
      { name: 'update-android.json', browser_download_url: item.apkUrl.replace(/[^/]+$/, 'update-android.json'), size: 500, state: 'uploaded' },
      { name: androidArtifactName(item.versionName, item.channel), browser_download_url: item.apkUrl, size: item.size, state: 'uploaded', digest: `sha256:${item.sha256}` },
    ],
  }
}

type Route = unknown | ((init: RequestInit) => Promise<Response>)
function network(routes = new Map<string, Route>()) {
  const mock = vi.fn(async (url: string, init: RequestInit) => {
    const value = routes.get(String(url))
    if (typeof value === 'function') return (value as (init: RequestInit) => Promise<Response>)(init)
    if (value instanceof Response) return value.clone()
    return new Response(value === undefined ? 'missing' : JSON.stringify(value), { status: value === undefined ? 404 : 200 })
  })
  vi.stubGlobal('fetch', mock)
  return mock
}

function useAlpha() {
  Object.assign(information, { channel: 'alpha', applicationId: 'io.github.c1oudreamw.lumatile.alpha', version: '2.1.0-alpha.1' })
  current = { applicationId: information.applicationId, versionName: information.version, versionCode: 10, channel: 'alpha' }
}

function releaseRoutes(item: UpdateManifest) {
  const release = record(item)
  return new Map<string, Route>([
    [listUrl(), [release]], [release.assets[0].browser_download_url, item],
    [`${api}/commits/${item.tag}`, { sha: commit }],
  ])
}

beforeEach(() => {
  vi.mocked(logDiagnostic).mockClear()
  cache.clear()
  vi.stubGlobal('localStorage', {
    getItem: (key: string) => cache.get(key) ?? null,
    setItem: (key: string, value: string) => cache.set(key, value),
  })
  platform.android = false
  http.get.mockReset()
  native.downloadAndInstall.mockReset()
  Object.assign(information, { channel: 'stable', applicationId: 'io.github.c1oudreamw.lumatile', version: '2.0.0', updatesEnabled: true })
  current = { applicationId: information.applicationId, versionName: information.version, versionCode: 10, channel: 'stable' }
  native.getCurrentVersion.mockReset().mockResolvedValue(current)
})
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals() })

describe('public release and distribution', () => {
  it.each([
    [() => new Response(new ReadableStream({ start(controller) { controller.error(new TypeError('stream closed')) } })), 'network_unavailable'],
    [() => new Response('{'), 'parse_failed'],
  ] as const)('distinguishes a broken response stream from invalid JSON: %s', async (response, code) => {
    const routes = releaseRoutes(manifest())
    routes.set(primaryUrl(), async () => response())
    network(routes)
    expect((await checkAndroidUpdate(false)).status).toBe('checked')
    expect(logDiagnostic).toHaveBeenNthCalledWith(1, 'update', 'check', 'fallback', expect.objectContaining({ errorCode: code }))
  })

  it('preserves manifest conflicts, HTTP and download integrity failures without logging the original error', async () => {
    const [first, second] = androidBackupManifestSources('stable')
    const item = manifest()
    network(new Map<string, Route>([
      [primaryUrl(), new Response('', { status: 503 })], [first, item], [second, { ...item, size: 200 }], [listUrl(), []],
    ]))
    expect((await checkAndroidUpdate(false)).status).toBe('failed')
    expect(logDiagnostic).toHaveBeenCalledTimes(2)
    expect(logDiagnostic).toHaveBeenNthCalledWith(1, 'update', 'check', 'fallback', expect.objectContaining({ errorCode: 'http_error' }))
    expect(logDiagnostic).toHaveBeenLastCalledWith('update', 'check', 'failed', expect.objectContaining({
      errorCode: 'integrity_failed', durationMs: expect.any(Number),
    }))
    expect(JSON.stringify(vi.mocked(logDiagnostic).mock.calls)).not.toContain('https://')
    expect(updateDownloadDiagnostic({ code: 'UPDATE_SIGNATURE_MISMATCH' })).toBe('integrity_failed')
    expect(updateDownloadDiagnostic({ code: 'UNTRUSTED_UPDATE_URL' })).toBe('permission_denied')
    expect(updateDownloadDiagnostic({ code: 'UPDATE_HTTP_ERROR' })).toBe('http_error')
    expect(updateDownloadDiagnostic({ code: 'UPDATE_DOWNLOAD_FAILED' })).toBe('network_unavailable')
  })

  it('skips both native and network calls during cooldown, keeping manual checks available', async () => {
    const fetcher = network(new Map([[primaryUrl(), publicManifest()]]))
    expect(await checkAndroidUpdate(false)).toMatchObject({ status: 'checked', item: { versionCode: 11 } })
    expect((await checkAndroidUpdate(false)).status).toBe('cooldown')
    expect((await checkAndroidUpdate(true)).status).toBe('checked')
    expect((await checkAndroidUpdate(true)).status).toBe('cooldown')
    information.channel = 'debug'
    expect((await checkAndroidUpdate(true)).status).toBe('disabled')
    expect(native.getCurrentVersion).toHaveBeenCalledTimes(2)
    expect(fetcher).toHaveBeenCalledTimes(2)
    expect([...cache.values()].join('')).not.toContain('https://')
  })

  it('rechecks mandatory GitHub updates instead of allowing a restart to hide them', async () => {
    const item = { ...manifest(), mandatory: true }
    network(releaseRoutes(item))
    for (const manual of [true, false]) {
      expect(await checkAndroidUpdate(manual)).toMatchObject({ status: 'checked', item: { mandatory: true } })
    }
    expect(native.getCurrentVersion).toHaveBeenCalledTimes(2)
  })

  it('returns a valid self-hosted update and never reads the distribution policy or GitHub', async () => {
    const item = manifest()
    const fetcher = network(new Map([[primaryUrl(), publicManifest(item)]]))
    expect(await findAvailableUpdate(current)).toMatchObject({
      directApkUrl: directUrl(item), githubApkUrl: item.apkUrl, versionName: item.versionName,
    })
    expect(fetcher.mock.calls.map(([url]) => url)).toEqual([primaryUrl()])
    expect(http.get).not.toHaveBeenCalled()
  })

  it('returns current immediately for matching or older self-hosted versions', async () => {
    for (const item of [manifest('stable', '2.0.0', 10), manifest('stable', '1.9.0', 9)]) {
      const fetcher = network(new Map([[primaryUrl(), publicManifest(item)]]))
      expect(await findAvailableUpdate(current)).toBeNull()
      expect(fetcher.mock.calls.map(([url]) => url)).toEqual([primaryUrl()])
    }
  })

  it('falls back on 404, invalid metadata, or inconsistent version ordering', async () => {
    const item = manifest()
    for (const primary of [
      undefined, { ...publicManifest(), platform: 'windows-x64' },
      publicManifest(manifest('stable', '2.0.0', 11)), publicManifest(manifest('stable', '2.0.1', 10)),
    ]) {
      const fetcher = network(new Map<string, Route>([
        [primaryUrl(), primary], [androidBackupManifestSources('stable')[0], item], [listUrl(), []],
      ]))
      expect(await findAvailableUpdate(current)).toMatchObject({ githubApkUrl: item.apkUrl, directApkUrl: null })
      expect(fetcher.mock.calls[0][0]).toBe(primaryUrl())
      expect(fetcher.mock.calls.some(([url]) => url === listUrl())).toBe(true)
    }
  })

  it('waits for the primary timeout before requesting a backup', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] })
    const item = manifest()
    const fetcher = network(new Map<string, Route>([
      [primaryUrl(), (init: RequestInit) => new Promise<Response>((_, reject) => {
        init.signal!.addEventListener('abort', () => reject(new DOMException('timeout', 'AbortError')))
      })],
      [androidBackupManifestSources('stable')[0], item], [listUrl(), []],
    ]))
    const check = findAvailableUpdate(current)
    await vi.advanceTimersByTimeAsync(4_999)
    expect(fetcher).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(1)
    await expect(check).resolves.toMatchObject({ githubApkUrl: item.apkUrl })
  })

  it('Alpha never uses Stable sources and Debug or identity mismatch never calls a source', async () => {
    useAlpha()
    const wrong = publicManifest()
    const fetcher = network(new Map([[primaryUrl('alpha'), wrong]]))
    await expect(findAvailableUpdate(current)).rejects.toThrow(UPDATE_NETWORK_ERROR)
    expect(fetcher.mock.calls.some(([url]) => url.includes('/stable/') || url.endsWith('/updates/android.json'))).toBe(false)
    fetcher.mockClear()
    await expect(findAvailableUpdate({ ...current, channel: 'stable' })).rejects.toThrow('ID')
    Object.assign(information, { channel: 'debug', updatesEnabled: false })
    await expect(findAvailableUpdate(current)).rejects.toThrow('Debug')
    expect(fetcher).not.toHaveBeenCalled()
  })

  it('uses only Android distribution mode and defaults to website on error', async () => {
    for (const mode of ['website', 'server'] as const) {
      const fetcher = network(new Map([[DISTRIBUTION_URL, {
        schemaVersion: 1, updatedAt: '2026-12-30T00:00:00Z',
        groups: {
          android: { mode, websiteUrl: 'https://lumatile.cn/download/#download-android' },
          desktop: { mode: mode === 'website' ? 'server' : 'website', websiteUrl: 'https://lumatile.cn' },
        },
      }]]))
      expect(await fetchAndroidDistributionMode()).toBe(mode)
      expect(fetcher.mock.calls[0][1]).toMatchObject({ cache: 'no-store' })
      expect(fetcher.mock.calls[0][1].headers).toBeUndefined()
    }
    network()
    expect(await fetchAndroidDistributionMode()).toBe('website')
  })

  it('tries only GitHub in website mode and retries direct downloads only on transport or HTTP errors', async () => {
    const item = manifest()
    network(new Map([[primaryUrl(), publicManifest(item)]]))
    const update = (await findAvailableUpdate(current))!
    native.downloadAndInstall.mockResolvedValue({ ready: true })
    await appUpdate.downloadAndInstall(update, 'website')
    expect(native.downloadAndInstall.mock.calls.map(([options]) => options.apkUrl)).toEqual([item.apkUrl])
    for (const code of ['UPDATE_HTTP_ERROR', 'UPDATE_DOWNLOAD_FAILED']) {
      native.downloadAndInstall.mockClear().mockRejectedValueOnce({ code })
      await appUpdate.downloadAndInstall(update, 'server')
      expect(native.downloadAndInstall.mock.calls.map(([options]) => options.apkUrl)).toEqual([directUrl(item), item.apkUrl])
    }
    for (const code of ['UPDATE_SIGNATURE_MISMATCH', 'UPDATE_HASH_MISMATCH', 'UPDATE_VERSION_MISMATCH', 'UPDATE_SIZE_MISMATCH', 'INVALID_REDIRECT', undefined]) {
      native.downloadAndInstall.mockClear().mockRejectedValueOnce({ code })
      await expect(appUpdate.downloadAndInstall(update, 'server')).rejects.toMatchObject({ code })
      expect(native.downloadAndInstall).toHaveBeenCalledTimes(1)
    }
  })
})

describe('GitHub backup', () => {
  it('does not report current or cache success when only malformed release entries remain', async () => {
    const fetcher = network(new Map([[listUrl(), [{}]]]))
    expect((await checkAndroidUpdate(false)).status).toBe('failed')
    const calls = fetcher.mock.calls.length
    expect((await checkAndroidUpdate(false)).status).toBe('cooldown')
    expect(fetcher).toHaveBeenCalledTimes(calls)
    expect((await checkAndroidUpdate(true)).status).toBe('failed')
    expect(cache.get('lumatile:request:stable:update')).not.toContain('successAt')
    for (const releases of [[], [record(manifest('alpha')), { ...record(manifest()), draft: true }]]) {
      network(new Map([[listUrl(), releases]]))
      expect(await findAvailableUpdate(current)).toBeNull()
    }
    const item = manifest()
    network(releaseRoutes(item).set(listUrl(), [{}, record(item)]))
    expect(await findAvailableUpdate(current)).toMatchObject({ versionCode: item.versionCode })
  })

  it('keeps cross-source APK conflicts as errors, including for the installed version', async () => {
    for (const item of [manifest(), manifest('stable', '2.0.0', 10)]) {
      const [first, second] = androidBackupManifestSources('stable')
      network(new Map<string, Route>([[first, item], [second, { ...item, size: 200 }], [listUrl(), []]]))
      await expect(findAvailableUpdate(current)).rejects.toThrow('冲突')
    }
  })

  it('paginates, checks prereleases, and selects the highest verified Alpha code', async () => {
    useAlpha()
    const lower = manifest('alpha', '2.1.0-alpha.2', 12)
    const higher = manifest('alpha', '2.1.0-alpha.10', 20)
    const routes = releaseRoutes(lower)
    for (const [url, value] of releaseRoutes(higher)) routes.set(url, value)
    routes.set(listUrl(), Array.from({ length: 100 }, () => record(manifest('stable', '99.0.0', 999))))
    routes.set(listUrl(2), [record(lower), { ...record(higher), prerelease: false }, record(higher)])
    const fetcher = network(routes)
    expect(await findAvailableUpdate(current)).toMatchObject({ versionName: higher.versionName, githubApkUrl: higher.apkUrl })
    expect(fetcher.mock.calls.some(([url]) => url === listUrl(2))).toBe(true)
    expect(http.get).not.toHaveBeenCalled()
  })

  it('pairs an older direct mirror only with a matching trusted GitHub artifact', async () => {
    useAlpha()
    const item = manifest('alpha')
    const routes = releaseRoutes(item)
    routes.set(androidBackupManifestSources('alpha')[0], { ...item, apkUrl: directUrl(item).replace(API_ORIGIN, 'https://lumatile.ishua.cloud') })
    network(routes)
    expect(await findAvailableUpdate(current)).toMatchObject({ directApkUrl: directUrl(item), githubApkUrl: item.apkUrl })
  })

  it('rejects invalid GitHub commits, size, digest, missing assets or rate limits', async () => {
    useAlpha()
    for (const fault of ['commit', 'size', 'digest', 'asset', 'rate']) {
      const item = manifest('alpha')
      const release = record(item)
      const routes = releaseRoutes(item).set(listUrl(), [release])
      if (fault === 'commit') routes.set(`${api}/commits/${item.tag}`, { sha: 'd'.repeat(40) })
      if (fault === 'size') release.assets[1].size++
      if (fault === 'digest') release.assets[1].digest = `sha256:${'b'.repeat(64)}`
      if (fault === 'asset') release.assets.pop()
      if (fault === 'rate') routes.set(listUrl(), new Response('limit', { status: 403 }))
      network(routes)
      await expect(findAvailableUpdate(current)).rejects.toThrow(UPDATE_NETWORK_ERROR)
    }
  })

  it('treats an unavailable later page as failure instead of a current version', async () => {
    network(new Map([[listUrl(), Array.from({ length: 100 }, () => record(manifest('alpha')))]]))
    await expect(findAvailableUpdate(current)).rejects.toThrow(UPDATE_NETWORK_ERROR)
  })
})

describe('native GitHub Release asset', () => {
  beforeEach(() => { platform.android = true })

  it.each(['string', 'object'])('follows a case-insensitive Location and parses a %s with the same validation', async shape => {
    const item = manifest()
    const asset = record(item).assets[0].browser_download_url
    const fetcher = network(releaseRoutes(item))
    http.get.mockResolvedValueOnce({
      status: 302, headers: { lOcAtIoN: 'https://release-assets.githubusercontent.com/sample?token=mock' },
    }).mockResolvedValueOnce({ status: 200, headers: {}, data: shape === 'string' ? JSON.stringify(item) : item })
    expect(await findAvailableUpdate(current)).toMatchObject({ githubApkUrl: item.apkUrl })
    expect(http.get.mock.calls.map(([request]) => request.url)).toEqual([asset, 'https://release-assets.githubusercontent.com/sample?token=mock'])
    for (const [request] of http.get.mock.calls) {
      expect(request).toMatchObject({ disableRedirects: true, responseType: 'text' })
      expect(request.connectTimeout).toBeLessThanOrEqual(5_000)
      expect(request.readTimeout).toBeLessThanOrEqual(5_000)
    }
    expect(fetcher.mock.calls.some(([url]) => url === asset)).toBe(false)
    expect(fetcher.mock.calls.some(([url]) => url === `${api}/commits/${item.tag}`)).toBe(true)
  })

  it.each([
    'http://release-assets.githubusercontent.com/asset',
    'https://release-assets.githubusercontent.com:8443/asset',
    'https://release-assets.githubusercontent.com.example.test/asset',
    'https://user:pass@release-assets.githubusercontent.com/asset',
    'https://@release-assets.githubusercontent.com/asset',
    'https:////@release-assets.githubusercontent.com/asset',
    'https://github.com/other/project/releases/download/v2.0.1/update-android.json',
    'https://github.com/C1ouDreamW/qlu-toolbox/releases/download/v2.0.1/another.json',
  ])('rejects redirect %s before issuing another HTTP request', async location => {
    const item = manifest()
    const fetcher = network(releaseRoutes(item))
    http.get.mockResolvedValue({ status: 302, headers: { Location: location } })
    await expect(findAvailableUpdate(current)).rejects.toThrow(UPDATE_NETWORK_ERROR)
    expect(http.get).toHaveBeenCalledTimes(1)
    expect(fetcher.mock.calls.some(([url]) => url === `${api}/commits/${item.tag}`)).toBe(false)
  })

  it('allows only five redirects', async () => {
    network(releaseRoutes(manifest()))
    http.get.mockResolvedValue({ status: 302, headers: { Location: 'https://github-releases.githubusercontent.com/sample' } })
    await expect(findAvailableUpdate(current)).rejects.toThrow(UPDATE_NETWORK_ERROR)
    expect(http.get).toHaveBeenCalledTimes(6)
  })

  it('keeps one five-second deadline across redirects and stops when the native call hangs', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] })
    network(releaseRoutes(manifest()))
    http.get.mockImplementationOnce(() => new Promise(resolve => {
      setTimeout(() => resolve({ status: 302, headers: { Location: 'https://objects.githubusercontent.com/sample' } }), 3_000)
    })).mockImplementationOnce(() => new Promise(() => {}))
    const failure = expect(findAvailableUpdate(current)).rejects.toThrow(UPDATE_NETWORK_ERROR)
    await vi.advanceTimersByTimeAsync(3_000)
    expect(http.get).toHaveBeenCalledTimes(2)
    expect(http.get.mock.calls[1][0]).toMatchObject({ connectTimeout: 2_000, readTimeout: 2_000 })
    await vi.advanceTimersByTimeAsync(2_000)
    await failure
  })

  it('retains an already verified release if a later GitHub asset times out', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] })
    const newer = manifest('stable', '2.0.2', 12)
    const older = manifest()
    network(releaseRoutes(newer).set(listUrl(), [record(newer), record(older)]))
    http.get.mockResolvedValueOnce({ status: 200, headers: {}, data: newer })
      .mockImplementationOnce(() => new Promise(() => {}))
    const check = findAvailableUpdate(current)
    await vi.advanceTimersByTimeAsync(5_000)
    expect(await check).toMatchObject({ githubApkUrl: newer.apkUrl })
  })

  it('rejects an attachment already declared oversized before calling native HTTP', async () => {
    const item = manifest()
    const release = record(item)
    release.assets[0].size = 262145
    network(releaseRoutes(item).set(listUrl(), [release]))
    await expect(findAvailableUpdate(current)).rejects.toThrow(UPDATE_NETWORK_ERROR)
    expect(http.get).not.toHaveBeenCalled()
  })

  it.each(['string', 'object', 'content-length'])('rejects an oversized %s response before commit validation', async shape => {
    const item = manifest()
    const body = { ...item, extra: '字'.repeat(90_000) }
    const fetcher = network(releaseRoutes(item))
    http.get.mockResolvedValue({
      status: 200, headers: shape === 'content-length' ? { 'Content-Length': '262145' } : {},
      data: shape === 'content-length' ? item : shape === 'string' ? JSON.stringify(body) : body,
    })
    await expect(findAvailableUpdate(current)).rejects.toThrow(UPDATE_NETWORK_ERROR)
    expect(fetcher.mock.calls.some(([url]) => url === `${api}/commits/${item.tag}`)).toBe(false)
  })
})

describe('announcement', () => {
  it('backs off failed envelopes, then caches only a valid empty announcement for one hour', async () => {
    vi.useFakeTimers()
    const url = publicChannelAnnouncementUrl('stable')
    for (const value of [
      { schemaVersion: 1, active: false }, { schemaVersion: 1, active: true, announcement: null },
      { schemaVersion: 1, active: false, announcement: {} }, new Response(null, { status: 503 }),
    ]) {
      const fetcher = network(new Map([[url, value]]))
      expect(await fetchAnnouncement()).toBeNull()
      await vi.advanceTimersByTimeAsync(299_999)
      expect(await fetchAnnouncement()).toBeNull()
      expect(fetcher).toHaveBeenCalledTimes(1)
      await vi.advanceTimersByTimeAsync(1)
    }
    const fetcher = network(new Map([[url, { schemaVersion: 1, active: false, announcement: null }]]))
    expect(await fetchAnnouncement()).toBeNull()
    await vi.advanceTimersByTimeAsync(3_599_999)
    expect(await fetchAnnouncement()).toBeNull()
    expect(fetcher).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(1)
    await fetchAnnouncement()
    expect(fetcher).toHaveBeenCalledTimes(2)
  })

  it('resolves published envelopes and discards invalid dates, levels and unsafe links', async () => {
    const url = publicChannelAnnouncementUrl('stable')
    const item = { id: 'notice', title: '公告', body: '示例', level: 'warning', url: 'https://lumatile.cn' }
    network(new Map([[url, { schemaVersion: 1, active: true, announcement: item }]]))
    expect(await fetchAnnouncement()).toMatchObject(item)
    for (const raw of [
      { schemaVersion: 1, active: false, announcement: null },
      { schemaVersion: 1, active: true, announcement: { ...item, expiresAt: 'not a date' } },
      { schemaVersion: 1, active: true, announcement: { ...item, expiresAt: '2030-02-30T00:00:00Z' } },
      { schemaVersion: 1, active: true, announcement: { ...item, expiresAt: '2000-01-01T00:00:00Z' } },
      { schemaVersion: 1, active: true, announcement: { ...item, level: 'unknown' } },
    ]) {
      cache.clear()
      network(new Map([[url, raw]]))
      expect(await fetchAnnouncement()).toBeNull()
    }
    cache.clear()
    network(new Map([[url, { schemaVersion: 1, active: true, announcement: { ...item, url: 'https://user@example.org' } }]]))
    expect((await fetchAnnouncement())?.url).toBeUndefined()
    Object.assign(information, { channel: 'debug' })
    const fetcher = network()
    expect(await fetchAnnouncement()).toBeNull()
    expect(fetcher).not.toHaveBeenCalled()
  })
})
