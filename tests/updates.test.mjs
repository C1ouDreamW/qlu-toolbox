import assert from 'node:assert/strict'
import test from 'node:test'
import {
  artifactFileNames, compareVersions, desktopTarget, isArtifactUrl, publicChannelAnnouncementUrl,
  publicChannelConfigUrl, publicDistributionUrl, publicPlatformReleaseUrl, validateDesktopManifest,
  validateDistributionPolicy, validateMigrationPolicy, WEBSITE_ORIGIN,
} from '../packages/release-contract/update-contract.mjs'
import { androidBackupManifestSources, androidUpdateSources, validatePublicAndroidManifest } from '../packages/release-contract/android-update-contract.mjs'

const windows = desktopTarget('win32', 'x64')
const macos = desktopTarget('darwin', 'arm64')

function manifest(target = windows, channel = 'stable', legacy = false) {
  const version = channel === 'stable' ? '2.0.6' : '2.1.0-alpha.2'
  const tag = `v${version}`
  const file = artifactFileNames(target, version, legacy, channel)[target.primary]
  return {
    schemaVersion: 2, platform: target.platform, arch: target.arch, channel,
    version, tag, commit: 'a'.repeat(40), name: `LumaTile ${version}`, notes: '- Fix',
    publishedAt: '2026-11-06T00:00:00Z',
    artifacts: { [target.primary]: {
      url: `https://lumatile.ishua.cloud/releases/${tag}/${file}`,
      fallbackUrl: `https://github.com/C1ouDreamW/qlu-toolbox/releases/download/${tag}/${file}`,
      sha256: 'b'.repeat(64), size: 123,
    } },
  }
}

test('strict version comparison rejects decorated versions and orders numeric segments', () => {
  assert.equal(compareVersions('2.0.10', '2.0.9'), 1)
  assert.equal(compareVersions('2.1.0', '2.0.999'), 1)
  assert.equal(compareVersions('1.99.0', '2.0.0'), -1)
  assert.equal(compareVersions('2.0.6', '2.0.6'), 0)
  for (const value of ['v2.0.6', 'android-v2.0.6', '2.0.6-beta', '2.0.6+build', '2.00.6']) {
    assert.throws(() => compareVersions(value, '2.0.4'))
  }
})

test('manifest trust binds target, date, version, tag, artifact paths and checksums', () => {
  const valid = manifest()
  assert.equal(validateDesktopManifest(valid, windows), valid)
  for (const mutate of [
    item => { item.arch = 'arm64' }, item => { item.platform = 'macos' }, item => { item.channel = 'beta' },
    item => { item.version = '2.0.6-beta' }, item => { item.tag = 'mac-v2.0.6' }, item => { item.commit = 'abc' },
    item => { item.publishedAt = '2026-02-30T00:00:00Z' }, item => { item.publishedAt = 'yesterday' },
    item => { item.artifacts.installer.sha256 = 'bad' }, item => { item.artifacts.installer.size = 0 },
    item => { item.artifacts.installer.url += '?redirect=bad' }, item => { item.artifacts.installer.fallbackUrl = item.artifacts.installer.url },
    item => { item.artifacts.installer.url = item.artifacts.installer.url.replace('lumatile.ishua.cloud', 'lumatile.ishua.cloud.evil.test') },
    item => { item.artifacts.installer.url = item.artifacts.installer.url.replace('https://', 'http://') },
    item => { item.artifacts.installer.url = item.artifacts.installer.url.replace('x64-Setup', 'arm64-Setup') },
    item => { item.artifacts.installer.fallbackUrl = item.artifacts.installer.fallbackUrl.replace('C1ouDreamW', 'other') },
    item => { delete item.artifacts.installer },
  ]) {
    const item = structuredClone(valid)
    mutate(item)
    assert.throws(() => validateDesktopManifest(item, windows), JSON.stringify(item))
  }
})

test('only the configured Stable bridge uses legacy package names', () => {
  const bridge = manifest(windows, 'stable', true)
  assert.deepEqual(validateMigrationPolicy({ schemaVersion: 1, bridgeVersion: null }), { schemaVersion: 1, bridgeVersion: null })
  assert.throws(() => validateMigrationPolicy({ schemaVersion: 1, bridgeVersion: 'v2.0.6' }))
  assert.throws(() => validateMigrationPolicy({ schemaVersion: 1 }))
  assert.throws(() => validateDesktopManifest(bridge, windows))
  validateDesktopManifest(bridge, windows, '2.0.6')
  assert.throws(() => validateDesktopManifest(bridge, windows, '2.0.5'))
  assert.throws(() => validateDesktopManifest(bridge, windows, '2.0.6', 'alpha'))
})

test('Alpha and Stable manifests use separate artifact names for each platform', () => {
  for (const target of [windows, macos]) {
    const alpha = manifest(target, 'alpha')
    assert.equal(validateDesktopManifest(alpha, target, null, 'alpha'), alpha)
    assert.throws(() => validateDesktopManifest(alpha, target))
    assert.throws(() => validateDesktopManifest(manifest(target), target, null, 'alpha'))
  }
})

test('public endpoints preserve the legacy Android feeds and reject Debug or invalid targets', () => {
  assert.equal(WEBSITE_ORIGIN, 'https://lumatile.cn')
  assert.equal(publicDistributionUrl(), 'https://api.lumatile.cn/public/distribution.json')
  assert.equal(publicChannelAnnouncementUrl('stable'), 'https://api.lumatile.cn/public/channels/stable/announcement.json')
  assert.equal(publicChannelConfigUrl('alpha'), 'https://api.lumatile.cn/public/channels/alpha/config.json')
  assert.equal(publicPlatformReleaseUrl('stable', 'macos-arm64'), 'https://api.lumatile.cn/public/channels/stable/releases/macos-arm64.json')
  assert.throws(() => publicPlatformReleaseUrl('stable', '..'))
  assert.throws(() => publicChannelConfigUrl('debug'))
  for (const channel of ['stable', 'alpha']) {
    const sources = androidBackupManifestSources(channel)
    const file = channel === 'alpha' ? 'android-alpha.json' : 'android.json'
    assert.deepEqual(sources, ['qlu-toolbox', 'lumatile'].map(repo => `https://raw.githubusercontent.com/C1ouDreamW/${repo}/main/updates/${file}`))
    assert.deepEqual(androidUpdateSources(channel), [`https://api.lumatile.cn/${channel}/android.json`, ...sources])
  }
  assert.throws(() => androidBackupManifestSources('debug'))
  const update = manifest()
  const file = artifactFileNames(windows, update.version).installer
  const newAddress = `https://api.lumatile.cn/releases/${update.tag}/${file}`
  assert.ok(isArtifactUrl(newAddress, update.tag, file))
  assert.ok(!isArtifactUrl(newAddress, update.tag, file, true))
  update.artifacts.installer.url = newAddress
  assert.equal(validateDesktopManifest(update, windows), update)
})

test('distribution policy validates both independent groups without conflating modes', () => {
  const valid = {
    schemaVersion: 1, updatedAt: '2026-12-30T00:00:00Z',
    groups: {
      android: { mode: 'website', websiteUrl: 'https://lumatile.cn/download/#download-android' },
      desktop: { mode: 'server', websiteUrl: 'https://lumatile.cn/download/#download-windows' },
    },
  }
  assert.equal(validateDistributionPolicy(valid).groups.android.mode, 'website')
  assert.equal(validateDistributionPolicy(valid).groups.desktop.mode, 'server')
  for (const mutate of [
    item => { item.schemaVersion = 2 }, item => { delete item.groups.desktop },
    item => { item.groups.android.mode = 'enabled' }, item => { item.updatedAt = '2026-02-30T00:00:00Z' },
    item => { item.groups.android.websiteUrl = 'https://user@lumatile.cn' },
    item => { item.groups.android.websiteUrl = 'http://lumatile.cn' },
  ]) {
    const item = structuredClone(valid)
    mutate(item)
    assert.throws(() => validateDistributionPolicy(item))
  }
})

test('public Android manifest binds application identity, tag and the two separate download addresses', () => {
  const file = 'LumaTile-Alpha-Android-v2.1.0-alpha.2.apk'
  const tag = 'v2.1.0-alpha.2'
  const apk = {
    filename: file, sha256: 'b'.repeat(64), size: 123, hosted: true,
    directUrl: `https://api.lumatile.cn/releases/${tag}/${file}`,
    githubUrl: `https://github.com/C1ouDreamW/qlu-toolbox/releases/download/${tag}/${file}`,
  }
  const valid = {
    schemaVersion: 1, channel: 'alpha', applicationId: 'io.github.c1oudreamw.lumatile.alpha',
    version: '2.1.0-alpha.2', versionCode: 25, tag, platform: 'android', commit: 'a'.repeat(40),
    publishedAt: '2026-12-30T00:00:00Z', notes: 'Synthetic release', artifacts: { apk },
  }
  const normalized = validatePublicAndroidManifest(valid, 'alpha')
  assert.equal(normalized.directApkUrl, apk.directUrl)
  assert.equal(normalized.githubApkUrl, apk.githubUrl)
  assert.equal(normalized.versionName, valid.version)
  assert.equal(normalized.versionCode, 25)
  assert.equal(normalized.sha256, apk.sha256)
  assert.throws(() => validatePublicAndroidManifest(valid, 'stable'))
  assert.equal(validatePublicAndroidManifest({ ...valid, artifacts: { apk: { ...apk, hosted: false, directUrl: null } } }, 'alpha').directApkUrl, null)
  for (const mutate of [
    item => { item.applicationId = 'io.github.c1oudreamw.lumatile' }, item => { item.platform = 'macos-arm64' },
    item => { item.tag = 'v2.1.0-alpha.1' }, item => { item.commit = 'abc' }, item => { item.versionCode = 0 },
    item => { item.notes = ' ' }, item => { item.publishedAt = 'tomorrow' }, item => { delete item.artifacts.apk },
    item => { item.artifacts.apk.filename = 'foo.apk' }, item => { item.artifacts.apk.sha256 = 'abc' },
    item => { item.artifacts.apk.size = 1.5 }, item => { item.artifacts.apk.directUrl = apk.githubUrl },
    item => { item.artifacts.apk.githubUrl = apk.directUrl }, item => { item.artifacts.apk.hosted = false },
    item => { item.artifacts.apk.directUrl = apk.directUrl.replace('https://', 'http://') },
    item => { item.artifacts.apk.githubUrl = apk.githubUrl.replace('C1ouDreamW', 'other') },
  ]) {
    const item = structuredClone(valid)
    mutate(item)
    assert.throws(() => validatePublicAndroidManifest(item, 'alpha'))
  }
})
