import test from 'node:test'
import assert from 'node:assert/strict'
import { analyzeImpact, parseGitStatusPorcelainZ } from './check-impact.mjs'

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

test('packages/academic-core triggers package, desktop, mobile checks and python sync reminder', () => {
  const result = analyzeImpact(['packages/academic-core/src/credit.ts'])
  assert.equal(result.docsOnly, false)
  assert.ok(result.commands.includes('npm test --workspace @lumatile/academic-core'))
  assert.ok(result.commands.includes('npm run typecheck'))
  assert.ok(result.commands.includes('npm run test:mobile'))
  assert.ok(result.commands.includes('npm run typecheck --workspace @lumatile/mobile'))
  assert.ok(result.reminders.some(item => item.includes('apps/desktop/python/lumatile/modules/')))
  assert.ok(result.reminders.some(item => item.includes('npm run mobile:build && npm run mobile:sync')))
})

test('backend openapi change triggers console build and test', () => {
  const result = analyzeImpact(['backend/openapi.yaml', 'backend/portal/console_api.py'])
  assert.ok(result.commands.includes('LUMATILE_SECRET_KEY=local-tests uv run --python 3.12 --directory backend --locked python manage.py test portal'))
  assert.ok(result.commands.includes('npm run build --workspace @lumatile/console'))
  assert.ok(result.commands.includes('npm test --workspace @lumatile/console'))
  assert.ok(result.highRisk.some(item => item.category === '安全隔离与鉴权边界'))
})

test('single python test narrows unittest scope with -p', () => {
  const result = analyzeImpact(['tests/test_credit_report.py'])
  assert.deepEqual(result.commands, [
    "uv run --locked --directory apps/desktop/python python -B -m unittest discover -s ../../../tests -p 'test_credit_report.py' -v",
  ])
})

test('version carrier debug injection and release boundary trigger hygiene warnings', () => {
  const result = analyzeImpact(
    ['package.json', 'config/release-versions.json', 'apps/desktop/electron/preload.cts'],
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
  assert.ok(result.commands.includes('cargo test --locked --manifest-path apps/desktop/src-tauri/Cargo.toml'))
  assert.equal(result.highRisk.length, 3)
})
