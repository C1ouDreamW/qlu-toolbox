(({ taskToken, page, workflow, config }, runCapture) => {
  if (window !== window.top || location.origin !== 'https://jw.qlu.edu.cn' || location.pathname !== page) return
  if (window.__TAURI__ || window.__TAURI_INTERNALS__) return
  const native = window.webkit?.messageHandlers?.lumatileCapture ?? window.ipc
  if (!native || typeof native.postMessage !== 'function') return
  const post = native.postMessage.bind(native)
  const send = (type, fields = {}) => post(JSON.stringify({ taskToken, type, ...fields }))
  const sleep = (ms) => new Promise(resolve => setTimeout(resolve, ms))
  let transferred = false

  function transfer(kind, size, sha256, base64) {
    const maximum = (kind === 'scheduleDom' ? 2 : 20) * 1024 * 1024
    if (transferred || !Number.isInteger(size) || size <= 0 || size > maximum ||
        typeof base64 !== 'string' || base64.length !== Math.ceil(size / 3) * 4) throw Error()
    transferred = true
    send('begin', { kind, size, sha256 })
    for (let cursor = 0; cursor < base64.length; cursor += 65536) {
      send('chunk', { offset: cursor / 4 * 3, data: base64.slice(cursor, cursor + 65536) })
    }
    send('end')
  }

  async function readCapture(kind, state) {
    for (let attempt = 0; attempt < 1800 && !transferred; attempt++) {
      const capture = state()
      if (capture?.result) {
        const data = JSON.parse(capture.result)
        if (!data.ok) throw Error()
        transfer(kind, data.total, data.sha256, capture.base64)
        return
      }
      await sleep(500)
    }
  }

  if (workflow === 'login') {
    if (document.querySelector('#sessionUser, #sessionUserKey, a[href*="logout"]') ||
        location.pathname === '/jwglxt/xtgl/index_initMenu.html' ||
        (location.pathname.startsWith('/jwglxt/') && new URLSearchParams(location.search).get('jsdm') === 'xs')) {
      send('loggedIn')
    }
    return
  }
  if (window.__LUMATILE_CAPTURE_TASK__ === taskToken) return
  window.__LUMATILE_CAPTURE_TASK__ = taskToken
  ;(async () => {
    if (workflow === 'schedule') {
      runCapture()
      send('ready')
      for (let attempt = 0; attempt < 1800 && !transferred; attempt++) {
        const state = window.__LUMATILE_QLU_SCHEDULE_DOM__
        if (state?.requested) {
          state.requested = false
          if (state.result) {
            const bytes = new TextEncoder().encode(JSON.stringify(state.result))
            if (bytes.length <= 2 * 1024 * 1024) {
              const digest = await crypto.subtle.digest('SHA-256', bytes)
              const sha256 = Array.from(new Uint8Array(digest), b => b.toString(16).padStart(2, '0')).join('')
              let binary = ''
              for (let offset = 0; offset < bytes.length; offset += 32768) binary += String.fromCharCode(...bytes.subarray(offset, offset + 32768))
              transfer('scheduleDom', bytes.length, sha256, btoa(binary))
              return
            }
          }
          send('directUnavailable')
        }
        const result = window.__LUMATILE_SCHEDULE_IMPORT__
        if (result?.result) {
          const data = JSON.parse(result.result)
          if (data.ok) {
            transfer('scheduleFile', data.total, data.sha256, result.base64)
            return
          }
          result.result = null
          result.started = false
          send('directUnavailable')
        }
        await sleep(500)
      }
    } else if (workflow === 'gradeFile') {
      window.__LUMATILE_GRADE_EXPORT_CONFIG__ = config
      runCapture()
      await readCapture('gradeFile', () => window.__LUMATILE_GRADE_EXPORT__?.[config.taskId])
    } else {
      if (workflow === 'creditGrades') {
        for (let attempt = 0; attempt < 60; attempt++) {
          const year = document.querySelector('#xnm')
          const term = document.querySelector('#xqm')
          if (year?.options.length > 1 && term?.options.length > 1) break
          await sleep(500)
        }
        window.__LUMATILE_CREDIT_PLAN_READY__ = true
      }
      runCapture()
      await readCapture(workflow, () => window.__LUMATILE_SCHEDULE_IMPORT__)
    }
  })().catch(() => send('captureFailed'))
})
