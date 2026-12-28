import { execFileSync } from 'node:child_process'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs } from 'node:util'

const repositoryRoot = fileURLToPath(new URL('../../../../', import.meta.url))

export const VERSION_CARRIER_FILES = new Set([
  'package.json',
  'package-lock.json',
  'apps/mobile/package.json',
])

const RELEASE_BOUNDARY_FILES = new Set([
  'config/release-versions.json',
  'config/release-migration.json',
  'updates/android.json',
])

const DEBUG_INJECTION_PATTERNS = [
  /-debug\.\d+/,
  /LumaTile Debug/,
  /LumaTile-Debug-/,
  /student\.qlu\.toolbox\.debug/,
]

export function normalizePath(file) {
  return String(file).replaceAll('\\', '/').replace(/^\.\//, '').trim()
}

export function parseGitStatusPorcelainZ(output) {
  if (!output) return []
  const tokens = output.split('\0')
  const files = []
  for (let i = 0; i < tokens.length; i += 1) {
    const entry = tokens[i]
    if (!entry) continue
    const status = entry.slice(0, 2)
    const path = normalizePath(entry.slice(3))
    if (path) files.push(path)
    if ((status[0] === 'R' || status[0] === 'C' || status[1] === 'R' || status[1] === 'C') && i + 1 < tokens.length) {
      i += 1
      const oldPath = normalizePath(tokens[i])
      if (oldPath) files.push(oldPath)
    }
  }
  return files
}

function runGit(args, cwd = repositoryRoot) {
  return execFileSync('git', args, {
    cwd,
    encoding: 'utf8',
    maxBuffer: 16 * 1024 * 1024,
    stdio: ['ignore', 'pipe', 'pipe'],
  })
}

export function collectChangedFiles({ cwd = repositoryRoot, base } = {}) {
  const collected = new Set()
  const statusOutput = runGit(['status', '--porcelain=v1', '-z', '-uall'], cwd)
  for (const file of parseGitStatusPorcelainZ(statusOutput)) {
    collected.add(file)
  }
  if (base) {
    const diffOutput = runGit(['diff', '--name-only', '--no-renames', '-z', `${base}...HEAD`, '--'], cwd)
    for (const raw of diffOutput.split('\0')) {
      const file = normalizePath(raw)
      if (file) collected.add(file)
    }
  }
  return [...collected].filter(file => !file.startsWith('.changes/')).sort()
}

export function detectDebugInjectionMarkers(files, { cwd = repositoryRoot, base } = {}) {
  const touchedCarriers = files.filter(file => VERSION_CARRIER_FILES.has(file))
  const suspected = []
  for (const file of touchedCarriers) {
    let diffText = ''
    try {
      diffText += runGit(['diff', '--', file], cwd)
      diffText += runGit(['diff', '--cached', '--', file], cwd)
      if (base) diffText += runGit(['diff', `${base}...HEAD`, '--', file], cwd)
    } catch {
      continue
    }
    const addedLines = diffText.split('\n').filter(line => line.startsWith('+') && !line.startsWith('+++'))
    if (DEBUG_INJECTION_PATTERNS.some(pattern => addedLines.some(line => pattern.test(line)))) {
      suspected.push(file)
    }
  }
  return { touchedCarriers, suspectedDebugInjection: suspected }
}

function addUnique(list, item) {
  if (item && !list.includes(item)) list.push(item)
}

export function analyzeImpact(rawFiles, { suspectedDebugInjection = [] } = {}) {
  const files = [...new Set(rawFiles.map(normalizePath).filter(Boolean))]
    .filter(file => !file.startsWith('.changes/'))
    .sort()

  if (files.length === 0) {
    return {
      files: [],
      areas: [],
      docsOnly: false,
      commands: [],
      reminders: [],
      highRisk: [],
      hygieneWarnings: [],
    }
  }

  const areas = []
  const commands = []
  const reminders = []
  const highRisk = []
  const hygieneWarnings = []

  const has = predicate => files.some(predicate)
  const starts = (...prefixes) => has(file => prefixes.some(prefix => file.startsWith(prefix)))
  const matches = (...patterns) => has(file => patterns.some(pattern => pattern.test(file)))

  const isDocFile = file => file.endsWith('.md') && !file.startsWith('changelogs/')
  const docsOnly = files.every(isDocFile)

  if (docsOnly) {
    addUnique(areas, 'docs-only')
    addUnique(commands, '纯文档改动：检查 git diff、内部相对路径链接与文中命令即可，无需运行测试套件')
    return { files, areas, docsOnly, commands, reminders, highRisk, hygieneWarnings }
  }

  // 1. 共享包
  const touchedAcademicCore = starts('packages/academic-core/')
  const touchedScheduleUi = starts('packages/schedule-ui/')
  const touchedUpdateNotes = starts('packages/update-notes/')
  const touchedContracts = starts('packages/contracts/')
  const touchedSchoolWeb = starts('packages/school-web/')
  const touchedReleaseContract = starts('packages/release-contract/')
  const touchedBranding = starts('packages/branding/')

  if (touchedAcademicCore) {
    addUnique(areas, 'packages/academic-core')
    addUnique(commands, 'npm test --workspace @lumatile/academic-core')
    addUnique(reminders, '双端语义核对：确认桌面与 Android 消费方使用一致的字段和合成测试样本')
  }
  if (touchedScheduleUi) {
    addUnique(areas, 'packages/schedule-ui')
    addUnique(commands, 'npm test --workspace @lumatile/schedule-ui')
  }
  if (touchedUpdateNotes) {
    addUnique(areas, 'packages/update-notes')
    addUnique(commands, 'npm test --workspace @lumatile/update-notes')
  }
  if (touchedContracts) {
    addUnique(areas, 'packages/contracts')
  }
  if (touchedSchoolWeb) {
    addUnique(areas, 'packages/school-web')
    addUnique(reminders, '双端教务脚本核对：确认 Tauri school_window 与 Android WebView 资源构建的调用兼容')
  }
  if (touchedReleaseContract) {
    addUnique(areas, 'packages/release-contract')
  }
  if (touchedBranding) {
    addUnique(areas, 'packages/branding')
    addUnique(reminders, '品牌素材核对：改了 packages/branding，请确认各端衍生图标/展示资源是否需要同步生成（scripts/generate-branding.py）')
  }

  // 2. 桌面端（Vue / Tauri）
  const touchedDesktopVue = starts('apps/desktop/src/') || files.includes('apps/desktop/index.html') || files.includes('apps/desktop/vite.config.ts')
  const touchedDesktopTauri = starts('apps/desktop/src-tauri/') || files.includes('scripts/desktop-tauri.mjs')
  const touchedDesktopNodeTests = files.includes('tests/desktop.test.mjs')
  const touchedDesktopShared = touchedAcademicCore || touchedScheduleUi || touchedUpdateNotes || touchedContracts

  if (touchedDesktopVue || touchedDesktopShared) {
    if (touchedDesktopVue) addUnique(areas, 'desktop-vue')
    addUnique(commands, 'npm run typecheck')
  }
  if (touchedDesktopTauri || touchedSchoolWeb || touchedDesktopNodeTests || touchedContracts || touchedReleaseContract) {
    if (touchedDesktopTauri) addUnique(areas, 'desktop-tauri')
    addUnique(commands, 'npm run test:desktop')
  }
  if (starts('apps/desktop/src-tauri/src/commands.rs', 'apps/desktop/src-tauri/capabilities/', 'apps/desktop/src/bridge.ts')) {
    addUnique(reminders, 'IPC 链路核对：同步检查 bridge.ts、types.ts、Rust 命令与 main capability')
  }

  // 3. 移动端（Vue / WebView / Android Kotlin）
  const touchedMobileWeb = starts('apps/mobile/src/', 'apps/mobile/webview-scripts/', 'apps/mobile/scripts/')
    || files.includes('apps/mobile/index.html')
    || files.includes('apps/mobile/vite.config.ts')
    || files.includes('apps/mobile/capacitor.config.ts')
    || files.includes('apps/mobile/webview-compatibility.json')
  const touchedMobileAndroid = starts('apps/mobile/android/')
  const touchedMobileShared = touchedAcademicCore || touchedScheduleUi || touchedUpdateNotes || touchedContracts || touchedSchoolWeb || touchedReleaseContract

  if (touchedMobileWeb || touchedMobileShared) {
    if (touchedMobileWeb) addUnique(areas, 'mobile-web')
    addUnique(commands, 'npm run test:mobile')
    addUnique(commands, 'npm run typecheck --workspace @lumatile/mobile')
  }
  if (touchedMobileWeb || touchedMobileShared) {
    addUnique(reminders, 'Android 构建顺序：若本次需要测原生 Android，必须先执行 npm run mobile:build && npm run mobile:sync，再执行 Gradle；注意 mobile:build 会触发 Debug 版本注入')
  }
  if (matches(/^tests\/test_(android_schedule_capture|mobile_update_dialog_ui)\.py$/)) {
    addUnique(commands, "uv run --locked --group tooling python -B -m unittest discover -s tests -v")
  }
  if (touchedMobileAndroid || touchedSchoolWeb) {
    addUnique(areas, 'mobile-android')
    if (touchedSchoolWeb) addUnique(commands, 'npm run mobile:build && npm run mobile:sync')
    addUnique(commands, 'cd apps/mobile/android && ./gradlew lintDebug testDebugUnitTest assembleDebug')
    addUnique(reminders, 'Android 渠道边界：Windows 使用 ./gradlew.bat；遇 Debug 签名冲突只处理 Debug 应用，严禁卸载 Stable')
  }

  // 4. 服务端（Django / jobs / feedback / stats）
  const touchedBackendPortal = starts('backend/portal/', 'backend/config/') || files.includes('backend/manage.py')
  const touchedBackendJobs = files.includes('backend/jobs.py') || files.includes('backend/test_jobs.py')
  const touchedBackendOther = starts('backend/stats/', 'backend/feedback/', 'backend/tests/') || files.includes('scripts/publish_announcement.py')
  const touchedOpenApi = files.includes('backend/openapi.yaml')

  if (touchedBackendPortal) {
    addUnique(areas, 'backend-portal')
    addUnique(commands, 'LUMATILE_SECRET_KEY=local-tests uv run --python 3.12 --directory backend --locked python manage.py test portal')
    addUnique(commands, 'LUMATILE_SECRET_KEY=local-tests uv run --python 3.12 --directory backend --locked python manage.py makemigrations --check --dry-run')
  }
  if (touchedBackendJobs) {
    addUnique(areas, 'backend-jobs')
    addUnique(commands, 'uv run --python 3.12 --directory backend --locked python -m unittest test_jobs')
  }
  if (touchedBackendOther) {
    addUnique(areas, 'backend-tests')
    addUnique(commands, 'uv run --python 3.12 --directory backend --locked python -B -m unittest discover -s tests -v')
  }

  // 5. Console & Website
  const touchedConsole = starts('frontend/console/')
  const touchedWebsite = starts('frontend/website/')

  if (touchedConsole || touchedOpenApi) {
    addUnique(areas, 'frontend-console')
    addUnique(commands, 'npm run build --workspace @lumatile/console')
    addUnique(commands, 'npm test --workspace @lumatile/console')
    if (touchedOpenApi) {
      addUnique(reminders, 'OpenAPI 契约同步：改了 backend/openapi.yaml，执行 Console build 会通过 pretypecheck 自动重新生成 src/api/schema.d.ts 并校验类型')
    }
    if (starts('frontend/console/src/views/', 'frontend/console/src/router.ts', 'frontend/console/src/useSession.ts')) {
      addUnique(reminders, 'Console 交互验证：涉及核心视图或会话路由，按需补充运行 npm run test:e2e --workspace @lumatile/console')
    }
  }
  if (touchedWebsite) {
    addUnique(areas, 'frontend-website')
    addUnique(commands, 'node --test frontend/website/tests/downloads.test.mjs')
  }

  // 6. Deploy / Server / Update source
  const touchedDeployServerSh = files.filter(file => /^deploy\/server\/.+\.sh$/.test(file))
  for (const script of touchedDeployServerSh) {
    addUnique(areas, 'deploy-server')
    addUnique(commands, `bash -n ${script}`)
  }
  if (starts('deploy/server/') && has(file => file.startsWith('deploy/server/') && !file.endsWith('.md') && !['deploy/server/deploy-web.sh', 'deploy/server/deploy-console.sh', 'deploy/server/promote-android.sh'].includes(file))) {
    addUnique(areas, 'deploy-server')
    addUnique(reminders, '生产 Compose 验证：如在 Linux Docker 环境，运行 bash deploy/server/check-compose.sh 验证路由、会话与备份')
  }
  if (starts('deploy/update-source/') || files.includes('scripts/check-update-source.sh')) {
    addUnique(areas, 'legacy-update-source')
    addUnique(commands, 'bash scripts/check-update-source.sh')
  }

  // 7. Release / Workflows / Tooling
  const touchedReleaseTools = touchedReleaseContract
    || starts('config/release-', 'changelogs/', 'updates/')
    || matches(/^scripts\/.+\.mjs$/, /^tests\/.+\.test\.mjs$/)
      && files.some(file =>
        (/^scripts\/.+\.mjs$/.test(file) && !['scripts/doctor.mjs', 'scripts/workflow-powershell.mjs'].includes(file))
        || (/^tests\/.+\.test\.mjs$/.test(file) && file !== 'tests/desktop.test.mjs'))
  if (touchedReleaseTools) {
    addUnique(areas, 'release')
    addUnique(commands, 'npm run test:release')
  }
  if (starts('.github/workflows/', '.github/scripts/')) {
    addUnique(areas, 'workflows')
    addUnique(commands, 'node --test .github/scripts/affected-ci.test.mjs')
  }
  if (starts('.agents/skills/lumatile-dev/scripts/')) {
    addUnique(areas, 'agent-tooling')
    addUnique(commands, 'node --test .agents/skills/lumatile-dev/scripts/check-impact.test.mjs')
  }

  // 8. Lockfiles
  if (files.includes('pyproject.toml') || files.includes('uv.lock')) {
    addUnique(commands, 'uv lock --check')
  }
  if (files.includes('backend/pyproject.toml') || files.includes('backend/uv.lock')) {
    addUnique(commands, 'uv lock --check --directory backend')
  }

  // 9. 高危区判定（用于决定是否在提交前调用只读 research 子代理做第二双眼睛复核）
  const securityMatches = files.filter(file =>
    /^apps\/desktop\/src-tauri\/(build\.rs|tauri\.conf\.json|capabilities\/|src\/(commands|main|school_window)\.rs|src\/school_window\/)/.test(file)
    || /^apps\/mobile\/android\/.*(Security|Activity|Plugin)\.kt$/.test(file)
    || /^apps\/mobile\/android\/.*\/AndroidManifest\.xml$/.test(file)
    || /^backend\/portal\/(auth_api|console_api|middleware)\.py$/.test(file)
    || file === 'backend/config/settings.py')
  if (securityMatches.length > 0) {
    highRisk.push({ category: '安全隔离与鉴权边界', files: securityMatches })
  }

  const storageMatches = files.filter(file =>
    /^apps\/desktop\/src-tauri\/src\/(identity|storage|workbook)\.rs$/.test(file)
    || /^apps\/mobile\/android\/.*(Database|Repository)\.kt$/.test(file)
    || file === 'backend/portal/models.py'
    || file.startsWith('backend/portal/migrations/'))
  if (storageMatches.length > 0) {
    highRisk.push({ category: '持久化存储与数据迁移', files: storageMatches })
  }

  const releaseRiskMatches = files.filter(file =>
    /^config\/release-.*\.json$/.test(file)
    || file.startsWith('packages/release-contract/')
    || file.startsWith('updates/')
    || /^\.github\/workflows\/release-.*\.yml$/.test(file)
    || /^scripts\/.*(release|signing|manifest).*\.mjs$/.test(file)
    || file === 'scripts/desktop-tauri.mjs'
    || /^apps\/desktop\/src-tauri\/(tauri\.conf\.json|src\/(identity|network)\.rs)$/.test(file)
    || file.startsWith('apps/mobile/src/update/')
    || /^apps\/mobile\/android\/.*AppUpdatePlugin\.kt$/.test(file))
  if (releaseRiskMatches.length > 0) {
    highRisk.push({ category: '发布、更新与签名链路', files: releaseRiskMatches })
  }

  // 10. 提交卫生警告
  const touchedCarriers = files.filter(file => VERSION_CARRIER_FILES.has(file))
  if (touchedCarriers.length > 0) {
    if (suspectedDebugInjection.length > 0) {
      hygieneWarnings.push(
        `疑似版本注入脏改动：${suspectedDebugInjection.join(', ')} 包含 Debug 渠道注入标记（由 scripts/prepare-release.mjs 生成），提交前请逐项检查 diff 并只清理注入噪声，严禁 git reset --hard 或误删真实依赖改动。`,
      )
    } else {
      hygieneWarnings.push(
        `版本载体已改动：${touchedCarriers.join(', ')}，提交前请检查 diff，确认不包含本地启动/构建时 scripts/prepare-release.mjs 顺带注入的版本号改动。`,
      )
    }
  }

  const touchedReleaseBoundary = files.filter(file => RELEASE_BOUNDARY_FILES.has(file))
  if (touchedReleaseBoundary.length > 0) {
    hygieneWarnings.push(
      `发布边界提醒：改动涉及 ${touchedReleaseBoundary.join(', ')}，除明确授权的发布任务外不得修改版本、发布开关或线上清单；发布流程请加载 lumatile-release 技能。`,
    )
  }

  const forbiddenArtifacts = files.filter(file =>
    /(^|\/)build-info\.json$/.test(file)
    || /\.(keystore|jks|pfx|p12|key|sqlite3|xlsx|xls)$/.test(file)
    || /(^|\/)keystore\.properties$/.test(file))
  if (forbiddenArtifacts.length > 0) {
    hygieneWarnings.push(
      `敏感/生成物拦截：检测到不应入库的文件 ${forbiddenArtifacts.join(', ')}，请立即移出待提交范围。`,
    )
  }

  return {
    files,
    areas,
    docsOnly,
    commands,
    reminders,
    highRisk,
    hygieneWarnings,
  }
}

export function formatReport(result) {
  if (result.files.length === 0) {
    return '未检测到工作区变更文件（如需检查已提交范围，可传入 --base <ref>）。'
  }

  const lines = []
  lines.push(`=== 变更影响面自检（共 ${result.files.length} 个文件）===`)
  lines.push(`受影响模块：${result.areas.length ? result.areas.join(', ') : '未命中特定模块（按实际改动核对 diff）'}`)

  lines.push('')
  lines.push('【建议执行的验证命令】')
  if (result.commands.length > 0) {
    for (const command of result.commands) {
      lines.push(`  - ${command}`)
    }
  } else {
    lines.push('  - 暂无自动匹配命令，请核对 git diff 并参考 .agents/skills/lumatile-dev/references/check-matrix.md')
  }

  if (result.reminders.length > 0) {
    lines.push('')
    lines.push('【多端联动与顺序提醒】')
    for (const reminder of result.reminders) {
      lines.push(`  - ${reminder}`)
    }
  }

  if (result.highRisk.length > 0) {
    lines.push('')
    lines.push('【高危复核提醒（建议提交前调用只读 research 子代理复核 diff）】')
    for (const item of result.highRisk) {
      lines.push(`  - ${item.category}：${item.files.join(', ')}`)
    }
  }

  if (result.hygieneWarnings.length > 0) {
    lines.push('')
    lines.push('【提交前排雷警告】')
    for (const warning of result.hygieneWarnings) {
      lines.push(`  - ${warning}`)
    }
  }

  return lines.join('\n')
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      base: { type: 'string' },
      files: { type: 'boolean', default: false },
      json: { type: 'boolean', default: false },
    },
  })

  let files
  let suspectedDebugInjection = []
  if (values.files) {
    files = positionals
  } else {
    files = collectChangedFiles({ cwd: repositoryRoot, base: values.base })
    ;({ suspectedDebugInjection } = detectDebugInjectionMarkers(files, { cwd: repositoryRoot, base: values.base }))
  }

  const result = analyzeImpact(files, { suspectedDebugInjection })
  if (values.json) {
    console.log(JSON.stringify(result, null, 2))
  } else {
    console.log(formatReport(result))
  }
}
