import { assertStableVersion, assertChannelVersion } from './version-contract.mjs'
export { assertStableVersion, compareVersions } from './version-contract.mjs'

// Pure release contract shared by the publisher and the desktop updater.
/** @typedef {{ platform: 'windows' | 'macos', arch: 'x64' | 'arm64', id: string, prefix: string, primary: 'installer' | 'dmg' }} DesktopTarget */
/** @typedef {{ url: string, fallbackUrl: string, sha256: string, size: number }} UpdateArtifact */
/** @typedef {{ schemaVersion: number, platform: string, arch: string, channel: string, version: string, tag: string, commit: string, name: string, notes: string, publishedAt: string, buildNumber?: number, nativeBuildVersion?: string, artifacts: Record<string, UpdateArtifact> }} DesktopManifest */

export const API_ORIGIN = 'https://api.lumatile.cn'
export const UPDATE_ORIGIN = 'https://lumatile.ishua.cloud'
export const WEBSITE_ORIGIN = 'https://lumatile.cn'
export const GITHUB_REPOSITORY = 'C1ouDreamW/qlu-toolbox'
export const UPDATE_REPOSITORIES = [GITHUB_REPOSITORY, 'C1ouDreamW/lumatile']

/** @param {string} channel */
function publicChannelPath(channel) {
  if (channel !== 'stable' && channel !== 'alpha') throw new Error('Debug 版本不访问公开渠道')
  return `${API_ORIGIN}/public/channels/${channel}`
}

export function publicDistributionUrl() {
  return `${API_ORIGIN}/public/distribution.json`
}

/** @param {string} channel */
export function publicChannelAnnouncementUrl(channel) {
  return `${publicChannelPath(channel)}/announcement.json`
}

/** @param {string} channel */
export function publicChannelConfigUrl(channel) {
  return `${publicChannelPath(channel)}/config.json`
}

/** @param {string} channel @param {string} platform */
export function publicPlatformReleaseUrl(channel, platform) {
  if (!['android', 'windows-x64', 'macos-arm64'].includes(platform)) throw new Error('不支持的更新平台')
  return `${publicChannelPath(channel)}/releases/${platform}.json`
}

/** @typedef {{ mode: 'server' | 'website', websiteUrl: string }} DistributionGroup */
/** @typedef {{ schemaVersion: 1, updatedAt: string, groups: { android: DistributionGroup, desktop: DistributionGroup } }} DistributionPolicy */

/** @param {unknown} value @returns {DistributionPolicy} */
export function validateDistributionPolicy(value) {
  const policy = /** @type {DistributionPolicy | null} */ (value)
  if (!policy || policy.schemaVersion !== 1 || !isPublicationDate(policy.updatedAt)) throw new Error('分发策略无效')
  for (const group of [policy.groups?.android, policy.groups?.desktop]) {
    if (!group || (group.mode !== 'server' && group.mode !== 'website') ||
        !/^https:\/\/[^/@\\?#]+(?:[/?#]|$)/i.test(typeof group.websiteUrl === 'string' ? group.websiteUrl : '')) {
      throw new Error('分发策略无效')
    }
    const url = new URL(group.websiteUrl)
    if (url.protocol !== 'https:' || url.username || url.password) throw new Error('分发策略无效')
  }
  return policy
}

/** @param {string} platform @param {string} arch @returns {DesktopTarget} */
export function desktopTarget(platform, arch) {
  if (platform === 'win32' && arch === 'x64') return { platform: 'windows', arch, id: 'windows-x64', prefix: 'win-v', primary: 'installer' }
  if (platform === 'darwin' && arch === 'arm64') return { platform: 'macos', arch, id: 'macos-arm64', prefix: 'mac-v', primary: 'dmg' }
  throw new Error(`暂不支持此更新目标：${platform}/${arch}。请使用 Windows x64 或原生 macOS arm64；Rosetta 下请安装原生版本。`)
}

/** @param {unknown} value @returns {{ schemaVersion: number, bridgeVersion: string | null }} */
export function validateMigrationPolicy(value) {
  if (!value || typeof value !== 'object') throw new Error('Invalid release migration policy')
  const policy = /** @type {{ schemaVersion?: unknown, bridgeVersion?: unknown, alphaPublishingEnabled?: unknown, androidAlphaSigningSha256?: unknown }} */ (value)
  if (policy.schemaVersion !== 1 || !Object.hasOwn(policy, 'bridgeVersion')) throw new Error('Invalid release migration policy')
  if (Object.hasOwn(policy, 'independentPublishingEnabled') && typeof policy.independentPublishingEnabled !== 'boolean') throw new Error('Invalid independent publishing flag')
  if (Object.hasOwn(policy, 'stablePublishingEnabled') && typeof policy.stablePublishingEnabled !== 'boolean') throw new Error('Invalid Stable publishing flag')
  if (Object.hasOwn(policy, 'alphaPublishingEnabled') && typeof policy.alphaPublishingEnabled !== 'boolean') throw new Error('Invalid Alpha publishing flag')
  if (Object.hasOwn(policy, 'androidAlphaSigningSha256') && policy.androidAlphaSigningSha256 !== null &&
      (typeof policy.androidAlphaSigningSha256 !== 'string' || !/^[a-f0-9]{64}$/.test(policy.androidAlphaSigningSha256))) throw new Error('Invalid Alpha signing digest')
  return { schemaVersion: 1, bridgeVersion: policy.bridgeVersion === null ? null : assertStableVersion(policy.bridgeVersion) }
}

/** @param {unknown} tag @param {DesktopTarget} target @param {string | null} [bridgeVersion] @param {string} [channel] @returns {string | null} */
export function desktopTagVersion(tag, target, bridgeVersion = null, channel = 'stable') {
  if (typeof tag !== 'string' || !['stable', 'alpha'].includes(channel)) return null
  if (channel === 'stable' && bridgeVersion !== null && tag === `v${assertStableVersion(bridgeVersion)}`) return bridgeVersion
  const prefix = tag.startsWith('v') ? 'v' : channel === 'alpha' ? target.prefix.replace('-v', '-alpha-v') : target.prefix
  if (!tag.startsWith(prefix)) return null
  try { return assertChannelVersion(tag.slice(prefix.length), channel) } catch { return null }
}

/** @param {DesktopTarget} target @param {string} version @param {boolean} [bridge] @param {string} [channel] */
export function artifactFileNames(target, version, bridge = false, channel = 'stable') {
  assertChannelVersion(version, channel)
  if (!['stable', 'alpha'].includes(channel) || (bridge && channel !== 'stable')) throw new Error('Invalid release artifact channel')
  const product = channel === 'alpha' ? 'LumaTile-Alpha' : 'LumaTile'
  return target.platform === 'windows'
    ? { installer: bridge ? `LumaTile_v${version}_x64_Setup.exe` : `${product}-Windows-v${version}-x64-Setup.exe`,
        portable: bridge ? `LumaTile_v${version}.zip` : `${product}-Windows-v${version}-x64.zip` }
    : { dmg: bridge ? `LumaTile_v${version}_arm64.dmg` : `${product}-macOS-v${version}-arm64.dmg` }
}

/** @param {unknown} value */
export function isPublicationDate(value) {
  if (typeof value !== 'string' || !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,3})?Z$/.test(value)) return false
  const date = new Date(value)
  return Number.isFinite(date.getTime()) && date.toISOString().slice(0, 19) === value.slice(0, 19)
}

/** @param {unknown} value @param {string} tag @param {string} file @param {boolean} [githubOnly] */
export function isArtifactUrl(value, tag, file, githubOnly = false) {
  if (!githubOnly && (value === `${API_ORIGIN}/releases/${tag}/${file}` || value === `${UPDATE_ORIGIN}/releases/${tag}/${file}`)) return true
  return UPDATE_REPOSITORIES.some(repository => value === `https://github.com/${repository}/releases/download/${tag}/${file}`)
}

/** @param {unknown} value @param {DesktopTarget} target @param {string | null} [bridgeVersion] @param {string} [channel] @returns {DesktopManifest} */
export function validateDesktopManifest(value, target, bridgeVersion = null, channel = 'stable') {
  if (!value || typeof value !== 'object') throw new Error('更新清单无效')
  const item = /** @type {DesktopManifest} */ (value)
  if (item.schemaVersion !== 2 || item.platform !== target.platform || item.arch !== target.arch || item.channel !== channel ||
      desktopTagVersion(item.tag, target, bridgeVersion, channel) !== assertChannelVersion(item.version, channel) ||
      typeof item.commit !== 'string' || !/^[a-f0-9]{40}$/.test(item.commit) ||
      typeof item.name !== 'string' || !item.name.trim() || typeof item.notes !== 'string' || !item.notes.trim() ||
      !isPublicationDate(item.publishedAt) || !item.artifacts || typeof item.artifacts !== 'object') {
    throw new Error('更新清单身份、版本或发布日期无效')
  }
  const names = artifactFileNames(target, item.version, item.tag === `v${bridgeVersion}`, channel)
  // Old readers/manifests remain readable; new publication requires these fields separately.
  if (Object.hasOwn(item, 'buildNumber') || Object.hasOwn(item, 'nativeBuildVersion')) {
    if (!Number.isSafeInteger(item.buildNumber) || /** @type {number} */ (item.buildNumber) < 1 || /** @type {number} */ (item.buildNumber) > (target.platform === 'windows' ? 65535 : 9999) ||
        item.nativeBuildVersion !== (target.platform === 'windows' ? `${item.version.split('-')[0]}.${item.buildNumber}` : String(item.buildNumber))) throw new Error('更新清单原生构建版本无效')
  }
  if (!Object.hasOwn(item.artifacts, target.primary)) throw new Error('更新清单缺少本架构安装包')
  for (const [role, artifact] of Object.entries(item.artifacts)) {
    const file = /** @type {Record<string, string>} */ (names)[role]
    if (!file || !artifact || !isArtifactUrl(artifact.url, item.tag, file) || !isArtifactUrl(artifact.fallbackUrl, item.tag, file, true) ||
        typeof artifact.sha256 !== 'string' || !/^[a-f0-9]{64}$/.test(artifact.sha256) || !Number.isSafeInteger(artifact.size) || artifact.size <= 0) {
      throw new Error(`更新清单安装包无效：${role}`)
    }
  }
  return item
}
