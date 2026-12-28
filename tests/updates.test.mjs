import assert from 'node:assert/strict'
import test from 'node:test'
import { artifactFileNames, compareVersions, desktopTarget, validateDesktopManifest, validateMigrationPolicy } from '../packages/release-contract/update-contract.mjs'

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
