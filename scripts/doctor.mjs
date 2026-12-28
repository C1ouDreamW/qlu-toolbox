#!/usr/bin/env node
import { spawnSync } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs } from 'node:util'

const { values } = parseArgs({ options: { platform: { type: 'string', default: 'desktop' }, json: { type: 'boolean' } } })
if (!['desktop', 'android', 'all'].includes(values.platform)) throw new Error('Usage: node scripts/doctor.mjs --platform desktop|android|all [--json]')
const root = fileURLToPath(new URL('../', import.meta.url))
const checks = []
function result(name, ok, detail, help, warning = false) {
  checks.push({ name, status: ok ? 'ok' : warning ? 'warning' : 'missing', detail, ...(!ok ? { help } : {}) })
}
function command(name, executable, args, matches, help) {
  const value = spawnSync(executable, args, { cwd: root, encoding: 'utf8', timeout: 15_000, shell: process.platform === 'win32' && executable.endsWith('.cmd') })
  const output = `${value.stdout ?? ''}\n${value.stderr ?? ''}`.trim()
  const ok = !value.error && value.status === 0 && matches(output)
  result(name, ok, ok ? output.split('\n')[0] : '未找到可用的兼容版本', help)
  return ok
}
function file(name, path, help) { result(name, existsSync(path), existsSync(path) ? '已找到' : '缺失', help) }
const nodeMajor = Number(process.versions.node.split('.')[0])
result('Node.js', nodeMajor >= 22, process.version, '安装 Node.js 22；CI 使用 22')
if (nodeMajor !== 22 && nodeMajor >= 22) result('与 CI 的 Node 版本一致', false, `本机 ${nodeMajor}，CI 22`, '遇到依赖或打包差异时先使用 Node.js 22 复现', true)
command('Git', 'git', ['--version'], value => value.startsWith('git version '), '安装 Git / Xcode Command Line Tools')
command('npm', process.platform === 'win32' ? 'npm.cmd' : 'npm', ['--version'], value => /^\d+\./.test(value), '安装 Node.js 22 附带的 npm')
file('npm 锁定依赖', join(root, 'node_modules/typescript/package.json'), '在仓库根目录执行 npm ci')

if (values.platform !== 'android') {
  const supported = process.platform === 'darwin' && process.arch === 'arm64' || process.platform === 'win32' && process.arch === 'x64'
  result('桌面原生目标', supported, `${process.platform}/${process.arch}`, '使用 Windows x64 或原生 macOS arm64 工具链')
  command('Cargo', 'cargo', ['--version'], value => value.startsWith('cargo '), '使用 rustup 安装当前平台的原生 Rust stable 工具链')
  const rustTarget = process.platform === 'darwin' ? 'aarch64-apple-darwin' : 'x86_64-pc-windows-msvc'
  command('Rust 原生目标', 'rustc', ['-vV'], value => value.includes(`host: ${rustTarget}`), `使用 ${rustTarget} 的原生 Rust 工具链`)
  const tauri = join(root, 'node_modules/@tauri-apps/cli/tauri.js')
  command('Tauri CLI', process.execPath, [tauri, '--version'], value => /^tauri-cli \d/.test(value), '在仓库根目录执行 npm ci')
  if (process.platform === 'darwin') {
    command('macOS SDK', 'xcrun', ['--sdk', 'macosx', '--show-sdk-path'], value => value.endsWith('.sdk'), '安装 Xcode Command Line Tools')
  } else if (process.platform === 'win32') {
    const vswhere = join(process.env['ProgramFiles(x86)'] ?? 'C:\\Program Files (x86)', 'Microsoft Visual Studio/Installer/vswhere.exe')
    command('MSVC x64 Build Tools', vswhere, ['-latest', '-products', '*', '-requires', 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64', '-property', 'installationVersion'],
      value => /^\d+\./.test(value), '通过 Visual Studio Installer 安装「使用 C++ 的桌面开发」和 Windows SDK')
    const script = [
      "Get-ItemProperty -LiteralPath 'HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C89390A672}','HKCU:\\SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C89390A672}' -Name pv -ErrorAction SilentlyContinue",
      "Where-Object { $_.pv -and $_.pv -ne '0.0.0.0' }",
      'Select-Object -First 1 -ExpandProperty pv',
    ].join(' | ')
    command('WebView2 Runtime', 'powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script],
      value => /^\d+(?:\.\d+){3}$/.test(value), '安装 Microsoft Edge WebView2 Evergreen Runtime')
  }
}

if (values.platform !== 'desktop') {
  command('JDK 21', 'java', ['-version'], value => /(?:openjdk|java) version "21\./.test(value), '安装 JDK 21，设置 JAVA_HOME 并确认 java 使用该版本')
  let sdk = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT
  const properties = join(root, 'apps/mobile/android/local.properties')
  if (!sdk && existsSync(properties)) sdk = readFileSync(properties, 'utf8').match(/^sdk\.dir=(.+)$/m)?.[1]?.replace(/\\([\\:=])/g, '$1').trim()
  if (!sdk) sdk = process.platform === 'darwin' ? join(homedir(), 'Library/Android/sdk') : process.platform === 'win32' ? join(process.env.LOCALAPPDATA || '', 'Android/Sdk') : join(homedir(), 'Android/Sdk')
  result('Android SDK 位置', existsSync(sdk), existsSync(sdk) ? '已找到' : '未找到', '安装 Android Studio SDK，并设置 ANDROID_HOME 或 apps/mobile/android/local.properties 的 sdk.dir')
  file('Android API 36', join(sdk, 'platforms/android-36/android.jar'), 'sdkmanager "platforms;android-36"')
  for (const tool of ['aapt', 'apksigner', 'zipalign']) {
    const extension = process.platform === 'win32' ? tool === 'apksigner' ? '.bat' : '.exe' : ''
    file(`Android build-tools 36.0.0 / ${tool}`, join(sdk, 'build-tools/36.0.0', tool + extension), 'sdkmanager "build-tools;36.0.0"')
  }
  file('adb', join(sdk, 'platform-tools', process.platform === 'win32' ? 'adb.exe' : 'adb'), 'sdkmanager "platform-tools"；安装验收另需设备 / 模拟器')
  file('Gradle Wrapper', join(root, 'apps/mobile/android/gradle/wrapper/gradle-wrapper.jar'), '检查完整源码 checkout；构建时由 wrapper 下载锁定工具链')
}
const missing = checks.filter(check => check.status === 'missing')
if (values.json) console.log(JSON.stringify({ schemaVersion: 1, platform: values.platform, ready: !missing.length, checks }, null, 2))
else {
  for (const check of checks) console.log(`${check.status === 'ok' ? '✓' : check.status === 'warning' ? '△' : '✗'} ${check.name}：${check.detail}${check.help ? `\n  → ${check.help}` : ''}`)
  console.log(`\n${missing.length ? `仍缺 ${missing.length} 项开发依赖` : '所选目标的基础开发依赖齐全'}。此检查不读取签名密钥，不代表设备或发布验收通过。`)
}
if (missing.length) process.exitCode = 1
