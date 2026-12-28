import { execFileSync, spawn } from 'node:child_process'
import { copyFile, mkdir, readFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs } from 'node:util'
import { desktopBuildInfoPath, prepareRelease } from './prepare-release.mjs'
import { hostReleasePlatform } from './release-config.mjs'
import { desktopPackageNames, taggedRelease } from './release-artifacts.mjs'
import { validateBuildInformation } from '../packages/release-contract/channel-contract.mjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const native = resolve(root, 'apps/desktop/src-tauri')
const [action, ...args] = process.argv.slice(2)
if (!['dev', 'build'].includes(action)) {
  throw Error('用法：node scripts/desktop-tauri.mjs dev [应用参数…] | build [--platform windows|macos] [--tag 标签] [--portable-only]')
}
const platform = hostReleasePlatform()
const options = action === 'build' ? parseArgs({ args, options: {
  platform: { type: 'string' }, tag: { type: 'string' }, 'portable-only': { type: 'boolean' },
} }).values : {}
const portableOnly = options['portable-only']
if (options.platform && options.platform !== platform) throw Error('桌面打包需要目标平台的原生主机')
if (portableOnly && platform !== 'windows') throw Error('便携 ZIP 仅适用于 Windows')
const release = options.tag ? taggedRelease(root, platform, options.tag) : null
await prepareRelease({ root, platform, tag: release?.tag, channel: release?.channel ?? 'debug' })
const info = validateBuildInformation(JSON.parse(await readFile(resolve(root, desktopBuildInfoPath), 'utf8')))
if (release && Object.entries(release.information).some(([key, value]) => info[key] !== value)) {
  throw Error('打包元数据与发布标签不一致')
}

const target = platform === 'macos' ? 'aarch64-apple-darwin' : 'x86_64-pc-windows-msvc'
const tauri = resolve(root, 'node_modules/@tauri-apps/cli/tauri.js')
const targetDir = resolve(native, 'target')
const cliArgs = [tauri, action, '--config', resolve(native, 'tauri.generated.conf.json')]
if (action === 'build') {
  cliArgs.push('--target', target)
  if (platform === 'windows') cliArgs.push('--no-sign')
  cliArgs.push(...(portableOnly ? ['--no-bundle'] : ['--bundles', platform === 'macos' ? 'dmg' : 'nsis']))
  cliArgs.push('--', '--locked')
}
if (action === 'dev' && args.length) cliArgs.push('--', '--', ...args)
const success = await new Promise((done, fail) => {
  const child = spawn(process.execPath, cliArgs, {
    cwd: root, stdio: 'inherit',
    env: { ...process.env, CARGO_TARGET_DIR: targetDir, TAURI_APP_PATH: native, TAURI_FRONTEND_PATH: root },
  })
  child.once('error', fail)
  child.once('exit', (code, signal) => { process.exitCode = code ?? (signal ? 1 : 0); done(code === 0) })
})

if (success && action === 'build') {
  const built = join(targetDir, target, 'release')
  const output = join(root, 'release')
  const names = desktopPackageNames(info)
  const executable = info.productName.replace(' ', '-')
  await mkdir(output, { recursive: true })
  if (platform === 'macos') {
    const dmg = join(built, 'bundle', 'dmg', `${info.productName}_${info.version}_aarch64.dmg`)
    await copyFile(dmg, join(output, names.dmg))
  } else {
    if (!portableOnly) {
      const installer = join(built, 'bundle', 'nsis', `${info.productName}_${info.version}+${info.buildNumber}_x64-setup.exe`)
      await copyFile(installer, join(output, names.installer))
    }
    execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command',
      'Compress-Archive -LiteralPath $env:LUMATILE_ZIP_EXE -DestinationPath $env:LUMATILE_ZIP_OUTPUT -Force -ErrorAction Stop'
    ], {
      stdio: 'inherit', env: { ...process.env, LUMATILE_ZIP_EXE: join(built, `${executable}.exe`), LUMATILE_ZIP_OUTPUT: join(output, names.portable) },
    })
  }
}
