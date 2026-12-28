import { execFileSync } from 'node:child_process'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs } from 'node:util'
import { extractReleaseNotes, hostReleasePlatform, readReleaseConfig, resolveRelease } from './release-config.mjs'
import { buildInformation } from '../packages/release-contract/channel-contract.mjs'

const repositoryRoot = fileURLToPath(new URL('../', import.meta.url))
export const desktopBuildInfoPath = 'apps/desktop/src-tauri/build-info.json'
const androidBuildInfoPath = 'apps/mobile/build-info.json'

// Read and validate every input before writing any version carrier. Never reset a checkout.
export async function prepareRelease({ root = repositoryRoot, platform, tag, channel, target, check = false, verify = false }) {
  if (check && verify) throw new Error('--check and --verify are mutually exclusive')
  if (platform === 'host') platform = hostReleasePlatform()
  const release = resolveRelease(await readReleaseConfig(root), { platform, tag, channel, target })
  let commit = null
  try { commit = execFileSync('git', ['rev-parse', 'HEAD'], { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim() } catch { /* Source archive / isolated fixture. */ }
  const information = buildInformation(release, commit)
  if (tag !== undefined) {
    extractReleaseNotes(await readFile(resolve(root, `changelogs/${platform}.md`), 'utf8'), release.version)
  }
  const changes = []
  async function jsonVersion(file, transform) {
    const before = await readFile(resolve(root, file), 'utf8')
    const value = JSON.parse(before)
    const original = JSON.stringify(value)
    transform(value)
    if (JSON.stringify(value) !== original) changes.push({ file, before, after: `${JSON.stringify(value, null, 2)}\n` })
  }
  async function generatedFile(file, after) {
    const before = await readFile(resolve(root, file), 'utf8').catch(error => { if (error.code === 'ENOENT') return null; throw error })
    if (before !== after) changes.push({ file, before, after })
  }
  const generatedJson = (file, value) => generatedFile(file, `${JSON.stringify(value, null, 2)}\n`)
  if (platform === 'android') {
    await jsonVersion('apps/mobile/package.json', value => { value.version = release.version })
    await jsonVersion('package-lock.json', value => {
      if (value.lockfileVersion !== 3 || !value.packages?.[''] || !value.packages?.['apps/mobile']) {
        throw new Error('Expected npm lockfile v3 with root and mobile workspace records')
      }
      value.packages['apps/mobile'].version = release.version
    })
    await generatedJson(androidBuildInfoPath, information)
  } else {
    const suffix = information.channel === 'alpha' ? '-alpha' : ''
    const icon = `../assets/lumatile${suffix}`
    await generatedJson(desktopBuildInfoPath, information)
    await generatedJson('apps/desktop/src-tauri/tauri.generated.conf.json', {
      identifier: information.applicationId,
      productName: information.productName,
      mainBinaryName: information.productName.replace(' ', '-'),
      version: platform === 'windows' ? `${information.version}+${information.buildNumber}` : information.version,
      bundle: {
        icon: [`../../../packages/branding/lumatile${suffix}.png`, `${icon}.icns`, `${icon}.ico`],
        macOS: { bundleVersion: String(information.buildNumber), infoPlist: 'Info.generated.plist' },
        windows: {
          nsis: {
            installerIcon: `${icon}.ico`,
            headerImage: `../installer-assets/installerHeader${suffix}.bmp`,
            sidebarImage: `../installer-assets/installerSidebar${suffix}.bmp`,
          },
        },
      },
    })
    await generatedFile('apps/desktop/src-tauri/Info.generated.plist', `<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
  <dict>
    <key>CFBundleShortVersionString</key>
    <string>${information.baseVersion}</string>
  </dict>
</plist>
`)
  }
  if (verify && changes.length) throw new Error(`Version carriers are stale for ${platform}: ${changes.map(change => change.file).join(', ')}`)
  if (!check && !verify) {
    // Detect changes made while the plan was being prepared, without overwriting them.
    for (const change of changes) {
      const current = await readFile(resolve(root, change.file), 'utf8').catch(error => { if (error.code === 'ENOENT') return null; throw error })
      if (current !== change.before) throw new Error(`File changed during preparation: ${change.file}`)
    }
    for (const change of changes) {
      await mkdir(dirname(resolve(root, change.file)), { recursive: true })
      await writeFile(resolve(root, change.file), change.after, 'utf8')
    }
  }
  return { ...release, mode: check ? 'check' : verify ? 'verify' : 'prepare', files: changes.map(change => change.file) }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { values } = parseArgs({ options: {
    platform: { type: 'string' }, tag: { type: 'string' }, channel: { type: 'string' }, target: { type: 'string' },
    check: { type: 'boolean' }, verify: { type: 'boolean' },
  } })
  if (!values.channel) {
    values.channel = process.env.LUMATILE_BUILD_CHANNEL
    if (!values.channel && values.verify) {
      const metadataFile = values.platform === 'android' ? androidBuildInfoPath : desktopBuildInfoPath
      try { values.channel = JSON.parse(await readFile(resolve(repositoryRoot, metadataFile), 'utf8')).channel } catch { /* Require preparation below. */ }
    }
    values.channel ||= 'debug'
  }
  console.log(JSON.stringify(await prepareRelease(values), null, 2))
}
