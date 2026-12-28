import { spawn } from 'node:child_process'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { prepareRelease } from './prepare-release.mjs'
import { hostReleasePlatform } from './release-config.mjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const native = resolve(root, 'apps/desktop/src-tauri')
const [action, ...args] = process.argv.slice(2)
if (action !== 'dev' && (action !== 'build' || args.length)) {
  throw Error('用法：node scripts/desktop-tauri.mjs dev [应用参数…] | build')
}
const platform = hostReleasePlatform()
await prepareRelease({ root, platform, channel: 'debug', tauri: true })
const tauri = resolve(root, 'node_modules/@tauri-apps/cli/tauri.js')
const cliArgs = [tauri, action, '--config', resolve(native, 'tauri.generated.conf.json')]
if (action === 'build') cliArgs.push('--bundles', platform === 'macos' ? 'dmg' : 'nsis')
if (action === 'dev' && args.length) cliArgs.push('--', '--', ...args)
const child = spawn(process.execPath, cliArgs, {
  cwd: root, stdio: 'inherit', env: { ...process.env, TAURI_APP_PATH: native, TAURI_FRONTEND_PATH: root },
})
child.on('exit', (code, signal) => { process.exitCode = code ?? (signal ? 1 : 0) })
