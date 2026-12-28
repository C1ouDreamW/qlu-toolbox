import { execFileSync, spawnSync } from 'node:child_process'
import { mkdtemp, readFile, rm, rmdir, stat, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { createHash } from 'node:crypto'
import { homedir, tmpdir } from 'node:os'
import { parseArgs } from 'node:util'
import { assertWindowsFileVersion, assertWindowsX64, desktopPackageNames, repositoryRoot, sha256, taggedRelease } from './release-artifacts.mjs'
import { rehearsalIdentity } from './rehearse-release.mjs'
import { assertAndroidApkIdentity } from './android-apk-verification.mjs'
import { validateBuildInformation } from '../packages/release-contract/channel-contract.mjs'
import { detachDmg } from './detach-dmg.mjs'

const { values, positionals } = parseArgs({ options: { rehearsal: { type: 'boolean' } }, allowPositionals: true })
const [platform, ...args] = positionals
const untagged = values.rehearsal
const [tag, input, output] = untagged ? [null, ...args] : args
if (!platform || !input || !output || args.length !== (untagged ? 2 : 3)) throw new Error('Usage: node scripts/verify-release-build.mjs [--rehearsal] <platform> [tag] <desktop-artifact-dir-or-apk> <output.json>')
const identity = values.rehearsal ? rehearsalIdentity(repositoryRoot, platform) : taggedRelease(repositoryRoot, platform, tag)
const location = resolve(input)
const checks = {}
function verifyBuildInfo(raw) {
  const information = validateBuildInformation(raw)
  for (const [key, expected] of Object.entries(identity.information)) {
    if (information[key] !== expected) throw new Error(`Tauri embedded build identity mismatch: ${key}`)
  }
  if (raw.bridgeVersion !== identity.bridgeVersion) throw new Error('Packaged bridge policy mismatch')
  return information
}

function verifyMacApp(app) {
  const plist = join(app, 'Contents', 'Info.plist')
  const plistValue = key => execFileSync('plutil', ['-extract', key, 'raw', '-o', '-', plist], { encoding: 'utf8' }).trim()
  const executable = identity.information.productName.replace(' ', '-')
  if (plistValue('CFBundleExecutable') !== executable) throw new Error('Tauri macOS executable name mismatch')
  const binary = join(app, 'Contents', 'MacOS', executable)
  if (execFileSync('lipo', ['-archs', binary], { encoding: 'utf8' }).trim() !== 'arm64') throw new Error('Expected a native arm64 macOS executable')
  execFileSync('codesign', ['--verify', '--deep', '--strict', app])
  const signature = spawnSync('codesign', ['--display', '--verbose=2', app], { encoding: 'utf8' })
  if (signature.status !== 0 || !/^Signature=adhoc$/m.test(signature.stderr)) throw new Error('Expected an ad-hoc macOS signature')
  const information = verifyBuildInfo(JSON.parse(execFileSync(binary, ['--build-info'], { encoding: 'utf8', timeout: 10_000 })))
  if (plistValue('CFBundleShortVersionString') !== information.baseVersion ||
      plistValue('CFBundleVersion') !== information.nativeBuildVersion ||
      plistValue('CFBundleIdentifier') !== information.applicationId) throw new Error('Tauri macOS bundle identity mismatch')
  return information
}

async function verifyMacDmg(dmg) {
  const file = await stat(dmg)
  if (!file.isFile() || file.size <= 0 || file.size > 15 * 1024 * 1024) throw new Error('macOS DMG exceeds the 15 MiB package budget or is invalid')
  const mountpoint = await mkdtemp(join(tmpdir(), 'lumatile-verify-dmg-'))
  try {
    execFileSync('hdiutil', ['verify', dmg], { timeout: 60_000 })
    execFileSync('hdiutil', ['attach', dmg, '-readonly', '-nobrowse', '-mountpoint', mountpoint], { timeout: 60_000 })
    const information = verifyMacApp(join(mountpoint, `${identity.information.productName}.app`))
    return { information, signing: 'ad-hoc', dmgSize: file.size }
  } finally {
    await detachDmg({ mountpoint })
    await rmdir(mountpoint).catch(error => { if (error.code !== 'ENOENT') throw error })
  }
}

const windowsAssetMetadata = `
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [IO.Compression.ZipFile]::OpenRead($env:LUMATILE_VERIFY_ZIP)
try {
  if ($archive.Entries.Count -ne 1) { throw 'Expected one executable in the Windows portable ZIP' }
  $entry = $archive.Entries[0]
  if ($entry.FullName -cne [IO.Path]::GetFileName($env:LUMATILE_VERIFY_EXE) -or $entry.Length -lt 64 -or $entry.Length -gt 64MB) {
    throw 'Unexpected Windows portable ZIP entry'
  }
  [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $env:LUMATILE_VERIFY_EXE)
} finally {
  $archive.Dispose()
}
function Read-Version([string] $path) {
  $version = (Get-Item -LiteralPath $path).VersionInfo
  if ((Get-AuthenticodeSignature -LiteralPath $path).Status -ne 'NotSigned') { throw 'Expected an unsigned Windows package' }
  return @{
    parts = @($version.FileMajorPart, $version.FileMinorPart, $version.FileBuildPart, $version.FilePrivatePart)
    productVersion = $version.ProductVersion
    productName = $version.ProductName
  }
}
@{ portable = Read-Version $env:LUMATILE_VERIFY_EXE; installer = Read-Version $env:LUMATILE_VERIFY_SETUP } | ConvertTo-Json -Compress
`

async function verifyWindowsPackages(directory, names) {
  const temp = await mkdtemp(join(tmpdir(), 'lumatile-verify-zip-'))
  try {
    const info = identity.information
    const binary = join(temp, `${info.productName.replace(' ', '-')}.exe`)
    // Windows PowerShell must resolve its own modules when Node is launched from PowerShell 7.
    const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => key.toUpperCase() !== 'PSMODULEPATH'))
    const versions = JSON.parse(execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', windowsAssetMetadata], {
      encoding: 'utf8', timeout: 60_000, windowsHide: true,
      env: { ...env, LUMATILE_VERIFY_ZIP: join(directory, names.portable), LUMATILE_VERIFY_SETUP: join(directory, names.installer), LUMATILE_VERIFY_EXE: binary },
    }))
    assertWindowsX64(await readFile(binary))
    for (const role of ['portable', 'installer']) {
      const entry = versions[role]
      assertWindowsFileVersion(entry.parts, info.nativeBuildVersion)
      if (entry.productName !== info.productName || entry.productVersion !== `${info.version}+${info.buildNumber}`) {
        throw new Error(`Windows ${role} product identity mismatch: ${entry.productName} ${entry.productVersion}`)
      }
    }
    const metadata = join(temp, 'build-info.json')
    // The Windows GUI executable reports to a file even without an attached console.
    execFileSync(binary, ['--build-info', metadata], { timeout: 10_000, windowsHide: true })
    const information = verifyBuildInfo(JSON.parse(await readFile(metadata, 'utf8')))
    return { information, signing: 'unsigned' }
  } finally {
    await rm(temp, { recursive: true, force: true })
  }
}

if (platform !== 'android') {
  const names = desktopPackageNames(identity.information)
  const { information, ...native } = platform === 'macos'
    ? await verifyMacDmg(join(location, names.dmg))
    : await verifyWindowsPackages(location, names)
  Object.assign(checks, {
    ...native, runtime: 'tauri', channel: information.channel,
    applicationId: information.applicationId, nativeBuildVersion: information.nativeBuildVersion,
  })
} else {
  const tools = join(process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT || '', 'build-tools', '36.0.0')
  const badging = execFileSync(join(tools, 'aapt'), ['dump', 'badging', location], { encoding: 'utf8' })
  const signature = execFileSync(join(tools, 'apksigner'), ['verify', '--verbose', '--print-certs', location], { encoding: 'utf8' })
  const metadata = JSON.parse(execFileSync('unzip', ['-p', location, 'assets/public/lumatile-version.json'], { encoding: 'utf8' }))
  // This is the SDK's public, disposable Debug certificate; no long-term key is read.
  const debugSigningSha256 = values.rehearsal ? createHash('sha256').update(execFileSync('keytool', [
    '-exportcert', '-alias', 'androiddebugkey', '-storepass', 'android', '-keystore', process.env.LUMATILE_DEBUG_KEYSTORE_FILE || join(homedir(), '.android', 'debug.keystore'),
  ])).digest('hex') : undefined
  Object.assign(checks, assertAndroidApkIdentity({ identity, badging, signature, metadata, debugSigningSha256 }))
  const finalBytes = await readFile(location)
  Object.assign(checks, { signedSha256: sha256(finalBytes), signedSize: finalBytes.length })
}
await writeFile(resolve(output), `${JSON.stringify({ platform, channel: identity.channel, version: identity.version, commit: identity.commit, target: identity.target,
  purpose: values.rehearsal ? 'rehearsal' : 'release', deployable: !untagged, verified: true, checks }, null, 2)}\n`)
