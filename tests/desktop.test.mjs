import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import { runInNewContext } from 'node:vm'
import ts from 'typescript'

function loadBridge(mocks, window) {
  const file = new URL('../apps/desktop/src/bridge.ts', import.meta.url)
  const source = readFileSync(file, 'utf8')
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true },
  })
  const exports = {}
  runInNewContext(outputText, {
    exports,
    require(name) {
      if (!(name in mocks)) throw new Error(`Unexpected dependency: ${name}`)
      return mocks[name]
    },
    window,
    localStorage: window.localStorage,
    navigator: { platform: 'MacIntel' },
  }, { filename: file.pathname })
  return exports
}

test('the Tauri bridge routes commands and forwards events and native file drops', async () => {
  const window = {}
  const listeners = new Map()
  let dropListener
  const calls = []
  const { installDesktopBridge } = loadBridge({
    '@tauri-apps/api/core': { invoke: async (...args) => { calls.push(structuredClone(args)); return null } },
    '@tauri-apps/api/event': {
      listen: async (name, callback) => {
        listeners.set(name, callback)
        return () => listeners.delete(name)
      },
    },
    '@tauri-apps/api/webview': {
      getCurrentWebview: () => ({
        async onDragDropEvent(callback) {
          dropListener = callback
          return () => { dropListener = undefined }
        },
      }),
    },
    '@lumatile/academic-core': { defaultAcademicYear: () => '2026' },
  }, window)
  await installDesktopBridge()
  const api = window.lumatile
  assert.equal(api.platform, 'darwin')
  await api.invoke('listTasks', { limit: 2 })
  await api.checkUpdate()
  await api.sendStatsBeacon()
  await api.fetchAnnouncement()
  await api.fetchRemoteConfig()
  await api.fetchRemoteConfig(true)
  await api.fetchRemoteConfig(false, true)
  await api.invoke('clearProfiles')
  await api.invoke('freezeDiagnostics', { rangeHours: 24 })
  await api.saveDiagnosticSnapshot('synthetic-diagnostic-snapshot')
  await api.invoke('submitFeedbackWithDiagnostics', { snapshotId: 'synthetic-diagnostic-snapshot' })
  assert.deepEqual(calls, [
    ['desktop_invoke', { method: 'readUiState', params: {} }],
    ['desktop_invoke', { method: 'listTasks', params: { limit: 2 } }],
    ['desktop_network', { method: 'checkUpdate', params: {} }],
    ['desktop_network', { method: 'sendStatsBeacon', params: {} }],
    ['desktop_network', { method: 'fetchAnnouncement', params: {} }],
    ['desktop_network', { method: 'fetchRemoteConfig', params: { force: false, cacheOnly: false } }],
    ['desktop_network', { method: 'fetchRemoteConfig', params: { force: true, cacheOnly: false } }],
    ['desktop_network', { method: 'fetchRemoteConfig', params: { force: false, cacheOnly: true } }],
    ['clear_school_login'],
    ['desktop_diagnostics', { method: 'freezeDiagnostics', params: { rangeHours: 24 } }],
    ['desktop_invoke', { method: 'saveTextFile', params: {
      diagnosticSnapshotId: 'synthetic-diagnostic-snapshot', defaultName: 'lumatile-diagnostics.json', title: '保存诊断日志',
    } }],
    ['desktop_network', { method: 'submitFeedbackWithDiagnostics', params: { snapshotId: 'synthetic-diagnostic-snapshot' } }],
  ])

  const events = []
  const unsubscribe = await api.onEvent((name, payload) => events.push([name, payload]))
  listeners.get('scheduleImport')({ payload: { taskId: 'test-task' } })
  assert.deepEqual(events, [['scheduleImport', { taskId: 'test-task' }]])
  unsubscribe()
  assert.equal(listeners.size, 0)

  const drops = []
  const endDrop = await api.onFileDrop(payload => drops.push(payload))
  dropListener({ payload: { type: 'drop', paths: ['/tmp/synthetic.xlsx'] } })
  assert.deepEqual(drops, [{ type: 'drop', paths: ['/tmp/synthetic.xlsx'] }])
  endDrop()
  assert.equal(dropListener, undefined)
})

test('nonpersistent macOS WebViews restore only scoped request records and serialize snapshots', async () => {
  let snapshot = {}
  let writes = 0
  let overlapping = false
  async function launch() {
    const window = { localStorage: {
      getItem(key) { return this[key] ?? null },
      setItem(key, value) { this[key] = value },
    } }
    const { installDesktopBridge } = loadBridge({
      '@tauri-apps/api/core': { async invoke(_, { method, params }) {
        if (method === 'readUiState') return snapshot
        assert.equal(method, 'writeUiState')
        if (writes++) overlapping = true
        await Promise.resolve()
        snapshot = structuredClone(params)
        writes--
      } },
      '@tauri-apps/api/event': {},
      '@tauri-apps/api/webview': {},
      '@lumatile/academic-core': {},
    }, window)
    await installDesktopBridge()
    return window
  }
  const first = await launch()
  const update = 'lumatile:request:alpha:update'
  const notice = 'lumatile:request:alpha:announcement'
  first.localStorage.setItem('lumatile:request:alpha:other', 'ignored')
  first.localStorage.setItem(update, '{"manualAt":1}')
  const saving = first.lumatile.saveUiState()
  first.localStorage.setItem(notice, '{"successAt":2,"announcement":null}')
  await Promise.all([saving, first.lumatile.saveUiState()])
  assert.equal(overlapping, false)
  assert.deepEqual(Object.keys(snapshot), [update, notice])
  const second = await launch()
  assert.equal(second.localStorage.getItem(update), first.localStorage.getItem(update))
  assert.equal(second.localStorage.getItem(notice), first.localStorage.getItem(notice))
})

function restoreStartupTheme(initial, { readError = false, writeError = false } = {}) {
  const html = readFileSync(new URL('../apps/desktop/index.html', import.meta.url), 'utf8')
  const script = html.match(/<script>([\s\S]*?)<\/script>/)?.[1]
  assert.ok(script, 'The startup theme script must run before the renderer mounts')
  const values = new Map(Object.entries(initial))
  const dataset = {}
  runInNewContext(script, {
    document: { documentElement: { dataset } },
    localStorage: {
      getItem(key) {
        if (readError) throw new Error('Storage unavailable')
        return values.get(key) ?? null
      },
      setItem(key, value) {
        if (writeError) throw new Error('Storage is read-only')
        values.set(key, value)
      },
    },
  })
  return { theme: dataset.theme, values }
}

for (const theme of ['dark', 'light']) {
  test(`startup migrates the legacy ${theme} cache while preserving it for older versions`, () => {
    const result = restoreStartupTheme({ 'qlu:theme': theme })
    assert.equal(result.theme, theme)
    assert.equal(result.values.get('lumatile:theme'), theme)
    assert.equal(result.values.get('qlu:theme'), theme)
  })
}

test('the branded theme cache takes priority over a stale legacy cache', () => {
  const result = restoreStartupTheme({ 'lumatile:theme': 'light', 'qlu:theme': 'dark' })
  assert.equal(result.theme, 'light')
  assert.equal(result.values.get('qlu:theme'), 'dark')
})

test('an invalid branded cache falls back to a valid legacy theme', () => {
  const result = restoreStartupTheme({ 'lumatile:theme': 'invalid', 'qlu:theme': 'dark' })
  assert.equal(result.theme, 'dark')
  assert.equal(result.values.get('lumatile:theme'), 'dark')
})

test('missing or invalid theme caches preserve the default appearance', () => {
  assert.equal(restoreStartupTheme({}).theme, undefined)
  const result = restoreStartupTheme({ 'qlu:theme': 'invalid' })
  assert.equal(result.theme, undefined)
  assert.equal(result.values.has('lumatile:theme'), false)
})

test('a failed cache write still restores the startup theme', () => {
  const result = restoreStartupTheme({ 'qlu:theme': 'dark' }, { writeError: true })
  assert.equal(result.theme, 'dark')
  assert.equal(result.values.has('lumatile:theme'), false)
})

test('unavailable localStorage does not prevent startup', () => {
  assert.equal(restoreStartupTheme({}, { readError: true }).theme, undefined)
})
