import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { analyzeImpact, formatReport, parseGitStatusPorcelainZ } from './check-impact.mjs'

test('parseGitStatusPorcelainZ handles modified, untracked, and renamed files', () => {
  const sample = ' M apps/desktop/src/App.vue\0?? .agents/skills/lumatile-plan/SKILL.md\0R  packages/new.ts\0packages/old.ts\0'
  assert.deepEqual(parseGitStatusPorcelainZ(sample), [
    'apps/desktop/src/App.vue',
    '.agents/skills/lumatile-plan/SKILL.md',
    'packages/new.ts',
    'packages/old.ts',
  ])
})

test('pure markdown changes mark docsOnly without running heavy test suites', () => {
  const result = analyzeImpact(['AGENTS.md', 'docs/releasing.md'])
  assert.equal(result.docsOnly, true)
  assert.deepEqual(result.areas, ['docs-only'])
  assert.equal(result.highRisk.length, 0)
  assert.equal(result.commands.length, 1)
  assert.match(result.commands[0], /纯文档改动/)
})

test('packages/academic-core triggers package, desktop and mobile checks', () => {
  const result = analyzeImpact(['packages/academic-core/src/credit.ts'])
  assert.equal(result.docsOnly, false)
  assert.ok(result.commands.includes('npm test --workspace @lumatile/academic-core'))
  assert.ok(result.commands.includes('npm run typecheck'))
  assert.ok(result.commands.includes('npm run test:mobile'))
  assert.ok(result.commands.includes('npm run typecheck --workspace @lumatile/mobile'))
  assert.ok(result.reminders.some(item => item.includes('双端语义')))
  assert.ok(result.reminders.some(item => item.includes('npm run mobile:build && npm run mobile:sync')))
})

test('docs/server-api.md is treated as docsOnly', () => {
  const result = analyzeImpact(['docs/server-api.md'])
  assert.equal(result.docsOnly, true)
  assert.deepEqual(result.areas, ['docs-only'])
  assert.equal(result.highRisk.length, 0)
})

test('release workflow changes trigger workflows, release tests, and high-risk review', () => {
  const result = analyzeImpact(['.github/workflows/release-android.yml'])
  assert.ok(result.areas.includes('workflows'))
  assert.ok(result.areas.includes('release'))
  assert.ok(result.commands.includes('node --test .github/scripts/affected-ci.test.mjs'))
  assert.ok(result.commands.includes('npm run test:release'))
  assert.ok(result.highRisk.some(item => item.category === '发布、更新与签名链路'))
})

test('removed server, console, and deploy paths no longer trigger deleted checks or backend high-risk hits', () => {
  const result = analyzeImpact(['backend/openapi.yaml', 'frontend/console/src/App.vue', 'deploy/server/compose.yaml'])
  assert.deepEqual(result.areas, [])
  assert.deepEqual(result.commands, [])
  assert.deepEqual(result.highRisk, [])
})

test('optional mobile browser tests use the standalone tooling environment', () => {
  const result = analyzeImpact(['tests/test_android_schedule_capture.py'])
  assert.deepEqual(result.commands, [
    'uv run --locked --group tooling python -B -m unittest discover -s tests -v',
  ])
})

test('version carrier debug injection and release boundary trigger hygiene warnings', () => {
  const result = analyzeImpact(
    ['package.json', 'config/release-versions.json', 'apps/desktop/src-tauri/capabilities/main.json'],
    { suspectedDebugInjection: ['package.json'] },
  )
  assert.ok(result.hygieneWarnings.some(item => item.includes('疑似版本注入脏改动')))
  assert.ok(result.hygieneWarnings.some(item => item.includes('发布边界提醒')))
  assert.ok(result.highRisk.some(item => item.category === '安全隔离与鉴权边界'))
  assert.ok(result.highRisk.some(item => item.category === '发布、更新与签名链路'))
  assert.ok(result.commands.includes('npm run test:release'))
  assert.ok(result.commands.includes('npm run test:desktop'))
})

test('changelogs are not treated as docsOnly and trigger release tests', () => {
  const result = analyzeImpact(['changelogs/android.md'])
  assert.equal(result.docsOnly, false)
  assert.ok(result.commands.includes('npm run test:release'))
})

test('Tauri changes trigger Rust verification and classify native security, storage and update boundaries', () => {
  const result = analyzeImpact(['tauri.conf.json', 'src/school_window/transfer.rs', 'src/storage.rs', 'src/network.rs']
    .map(file => `apps/desktop/src-tauri/${file}`))
  assert.ok(result.areas.includes('desktop-tauri'))
  assert.ok(result.commands.includes('npm run test:desktop'))
  assert.equal(result.highRisk.length, 3)
})

test('new client modules and existing request paths independently prompt a bandwidth review', () => {
  for (const file of [
    'apps\\mobile\\src\\news.ts',
    'apps/desktop/src/App.vue',
    'apps/desktop/src-tauri/src/network.rs',
    'apps/mobile/android/app/src/main/java/example/AssetDownload.kt',
    'packages/academic-core/src/startupRequests.ts',
    'packages/academic-core/src/remoteConfig.ts',
  ]) {
    const result = analyzeImpact([file])
    assert.ok(result.reminders.some(item => item.includes('NET-001')), file)
  }
  assert.deepEqual(analyzeImpact(['apps/mobile/src/news.ts']).highRisk, [])
})

test('existing local modules skip the new-module prompt, but established request paths still match', () => {
  const local = 'apps/mobile/src/theme.ts'
  const remote = 'apps/mobile/src/remoteConfig.ts'
  const existingModules = new Set([local, remote])
  const needsReview = file => analyzeImpact([file], { existingModules }).reminders.some(item => item.includes('NET-001'))
  assert.equal(needsReview(local), false)
  assert.equal(needsReview(remote), true)
  assert.equal(needsReview('apps/desktop/src/events.ts'), true)
})

test('constraint reminders point to local entries once, including security and storage', () => {
  const result = analyzeImpact([
    'apps/mobile/src/feedback.ts', 'apps/mobile/src/update/updateService.ts',
    'apps/desktop/src-tauri/src/school_window.rs', 'apps/desktop/src-tauri/src/storage.rs',
  ])
  const guide = readFileSync(new URL('../../../../docs/engineering-constraints.md', import.meta.url), 'utf8')
  const report = formatReport(result)
  assert.ok(report.includes('docs/engineering-constraints.md'))
  for (const id of ['NET-001', 'API-001', 'SEC-001', 'DATA-001']) {
    assert.ok(guide.includes(id), id)
    assert.equal(report.split(id).length - 1, 1, id)
  }
})

test('local UI, unrelated shared logic, tests and handoff notes need no constraint reminders', () => {
  for (const file of [
    'apps/mobile/src/WheelPicker.vue', 'packages/academic-core/src/credit.ts',
    'apps/mobile/src/stats.test.ts', 'apps/mobile/android/app/src/test/java/example/AppUpdateSecurityTest.kt',
    'docs/engineering-constraints.md', '.changes/local.md',
  ]) {
    assert.ok(!analyzeImpact([file]).reminders.some(item => item.includes('engineering-constraints.md')), file)
  }
})
