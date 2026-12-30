// Shared by the Android client and release tooling; no filesystem or native APIs.
import { assertChannelVersion } from './version-contract.mjs'
import { channelIdentity } from './channel-contract.mjs'
import { API_ORIGIN, UPDATE_REPOSITORIES, isArtifactUrl, isPublicationDate } from './update-contract.mjs'

export function androidReleaseTag(version, channel = 'stable') {
  assertChannelVersion(version, channel)
  if (!['stable', 'alpha'].includes(channel)) throw new Error('Debug builds cannot be released')
  return `android-${channel === 'alpha' ? 'alpha-' : ''}v${version}`
}

export function androidArtifactName(version, channel = 'stable') {
  androidReleaseTag(version, channel)
  return `LumaTile-${channel === 'alpha' ? 'Alpha-' : ''}Android-v${version}.apk`
}

/** @param {unknown} tag @param {string} channel */
export function androidTagVersion(tag, channel) {
  if (typeof tag !== 'string' || !['stable', 'alpha'].includes(channel)) return null
  const prefix = tag.startsWith('v') ? 'v' : channel === 'alpha' ? 'android-alpha-v' : 'android-v'
  if (!tag.startsWith(prefix)) return null
  try { return assertChannelVersion(tag.slice(prefix.length), channel) } catch { return null }
}

export function androidUpdateSources(channel) {
  return [`${API_ORIGIN}/${channel}/android.json`, ...androidBackupManifestSources(channel)]
}

/** @param {string} channel */
export function androidBackupManifestSources(channel) {
  if (!['stable', 'alpha'].includes(channel)) throw new Error('Debug 版本不提供在线更新')
  const file = channel === 'alpha' ? 'android-alpha.json' : 'android.json'
  return UPDATE_REPOSITORIES.map(repo => `https://raw.githubusercontent.com/${repo}/main/updates/${file}`)
}

export function validateAndroidManifest(item, channel = 'stable') {
  if (!['stable', 'alpha'].includes(channel) || !item || item.schemaVersion !== 1 ||
      item.applicationId !== channelIdentity(channel, 'android').applicationId || item.channel !== channel ||
      !Number.isSafeInteger(item.versionCode) || item.versionCode <= 0 || item.versionCode > 2100000000 ||
      typeof item.sha256 !== 'string' || !/^[a-f0-9]{64}$/.test(item.sha256) || !Number.isSafeInteger(item.size) || item.size <= 0 ||
      typeof item.title !== 'string' || !item.title.trim() || typeof item.notes !== 'string' || !item.notes.trim() ||
      typeof item.mandatory !== 'boolean' || !isPublicationDate(item.publishedAt)) throw new Error('Android 更新清单的身份或元数据无效')
  const tag = androidReleaseTag(item.versionName, channel)
  const file = androidArtifactName(item.versionName, channel)
  if ((item.tag !== undefined || item.commit !== undefined) &&
      (androidTagVersion(item.tag, channel) !== item.versionName || typeof item.commit !== 'string' || !/^[a-f0-9]{40}$/.test(item.commit))) throw new Error('Android 清单源码身份无效')
  const tags = item.tag !== undefined ? [item.tag] : channel === 'stable' ? [tag, `v${item.versionName}`] : [tag]
  if (!tags.some(value => isArtifactUrl(item.apkUrl, value, file))) throw new Error('Android APK 地址与渠道或版本不匹配')
  return item
}

/** @typedef {{ filename: string, size: number, sha256: string, hosted: boolean, directUrl: string | null, githubUrl: string }} PublicApk */
/** @typedef {{ schemaVersion: 1, channel: 'stable' | 'alpha', platform: 'android', applicationId: string, versionCode: number, version: string, tag: string, commit: string, publishedAt: string, notes: string, artifacts: { apk: PublicApk } }} PublicAndroidManifest */

/** @param {unknown} value @param {string} channel */
export function validatePublicAndroidManifest(value, channel) {
  const item = /** @type {PublicAndroidManifest | null} */ (value)
  if (!item || (channel !== 'stable' && channel !== 'alpha') || item.schemaVersion !== 1 ||
      item.channel !== channel || item.platform !== 'android' ||
      item.applicationId !== channelIdentity(channel, 'android').applicationId ||
      !Number.isSafeInteger(item.versionCode) || item.versionCode < 1 || item.versionCode > 2100000000 ||
      typeof item.commit !== 'string' || !/^[a-f0-9]{40}$/.test(item.commit) ||
      typeof item.notes !== 'string' || !item.notes.trim() || !isPublicationDate(item.publishedAt)) {
    throw new Error('Android 公开清单的身份或元数据无效')
  }
  const file = androidArtifactName(item.version, channel)
  if (androidTagVersion(item.tag, channel) !== item.version) throw new Error('Android 公开清单的渠道或标签无效')
  const apk = item.artifacts?.apk
  if (!apk || apk.filename !== file || !Number.isSafeInteger(apk.size) || apk.size <= 0 ||
      typeof apk.sha256 !== 'string' || !/^[a-f0-9]{64}$/.test(apk.sha256) ||
      !isArtifactUrl(apk.githubUrl, item.tag, file, true) ||
      (apk.hosted === true ? apk.directUrl !== `${API_ORIGIN}/releases/${item.tag}/${file}`
        : apk.hosted !== false || apk.directUrl !== null)) {
    throw new Error('Android 公开清单的 APK 安装包无效')
  }
  return {
    schemaVersion: item.schemaVersion, channel: item.channel, applicationId: item.applicationId,
    versionCode: item.versionCode, versionName: item.version, tag: item.tag, commit: item.commit,
    title: '一格有光版本更新', notes: item.notes, publishedAt: item.publishedAt, mandatory: false,
    sha256: apk.sha256, size: apk.size, directApkUrl: apk.directUrl, githubApkUrl: apk.githubUrl,
  }
}
