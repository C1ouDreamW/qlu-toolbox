/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { webcrypto } from 'node:crypto'
import { runInNewContext } from 'node:vm'
import { expect, it } from 'vitest'

const script = readFileSync(new URL('../../../packages/school-web/credit-capture.js', import.meta.url), 'utf8')
// 学校公共脚本覆盖标准数组方法（回调参数顺序是 (index, value)，与原生相反），还把 trim 改写成移除全部空白。
const schoolArrays = `
  Array.prototype.filter = function(callback) {
    const out = [];
    for (let index = 0; index < this.length; index++) if (callback(index, this[index], this)) out.push(this[index]);
    return out;
  };
  Array.prototype.some = function(callback) {
    for (let index = 0; index < this.length; index++) if (callback(index, this[index], this)) return true;
    return false;
  };
  Array.prototype.every = function() { return true; };
  String.prototype.trim = function() { return this.replace(/\\s+/ig, ""); };
`

interface FakeChildNode {
  nodeType: number
  nodeValue?: string
  tagName?: string
  textContent?: string
  innerText?: string
  childNodes?: FakeChildNode[]
  querySelector?: (selector: string) => FakeElement | null
}

interface FakeElement {
  tagName?: string
  id?: string
  value?: string
  textContent?: string
  innerText?: string
  attrs?: Record<string, string>
  childNodes?: FakeChildNode[]
  parentElement?: FakeElement | null
  childrenMap?: Record<string, FakeElement | null>
  getAttribute: (name: string) => string | null
  querySelector: (selector: string) => FakeElement | null
  querySelectorAll?: (selector: string) => FakeElement[]
}

function makeEl(init: Omit<FakeElement, 'getAttribute' | 'querySelector'>): FakeElement {
  return {
    ...init,
    getAttribute: (name: string) => (init.attrs && Object.prototype.hasOwnProperty.call(init.attrs, name) ? init.attrs[name] : null),
    querySelector: (selector: string) => (init.childrenMap && Object.prototype.hasOwnProperty.call(init.childrenMap, selector) ? init.childrenMap[selector] : null),
  }
}

function buildFakeDom(mode = '') {
  const emptyTree = mode === 'empty-tree'
  const noInnovationTable = mode === 'no-innovation-table'
  const byId: Record<string, FakeElement> = {
    alertBox: makeEl({
      textContent: '测试学生 张三（2024000001） 统计时间2026-12-29 10:00之前有效，计划内总课程10门，通过6，未通过1，未修2，在读1；计划外通过1，未通过1',
    }),
    xh_id: makeEl({ value: 'SECRET_XH_ID_999' }),
    cjlrxn: makeEl({ value: '2026' }),
    cjlrxq: makeEl({ value: '3' }),
    bkcjlrxn: makeEl({ value: '2025' }),
    bkcjlrxq: makeEl({ value: '12' }),
    xscjcxkz: makeEl({ value: '1' }),
    cjcxkzzt: makeEl({ value: '0' }),
    cjztkz: makeEl({ value: '1' }),
    cjzt: makeEl({ value: '3' }),
    pROOT: makeEl({ childNodes: [{ nodeType: 3, nodeValue: '主修' }], textContent: '主修', attrs: { yqzdxf: '10', yxxf: '8', sftg: '0' } }),
    pNODE1: makeEl({ childNodes: [{ nodeType: 3, nodeValue: '公共必修课' }], textContent: '公共必修课 最低要求学分:6', attrs: { yqzdxf: '6', yxxf: '6', sftg: '1' } }),
    pNODE2: makeEl({ childNodes: [{ nodeType: 3, nodeValue: '其他模块' }], textContent: '其他模块 最低要求学分:4', attrs: { yqzdxf: '4', yxxf: '2', sftg: '0' } }),
    kcxxNODE2: makeEl({
      childNodes: [
        { nodeType: 3, nodeValue: '课程组: 体育类，自然科学类, 人文社科类' },
        {
          nodeType: 1,
          tagName: 'TABLE',
          textContent: '修读状态成绩学年学期课程号课程名称学时课程性质学分2024-2025B001合成课程1.0公共选修课90',
        },
      ],
      textContent: '课程组: 体育类，自然科学类, 人文社科类 修读状态成绩学年学期课程号课程名称学时课程性质学分2024-2025B001合成课程1.0公共选修课90',
    }),
    qtkcxfyq: makeEl({ id: 'qtkcxfyq' }),
    cxcyqkxfyq: makeEl({ id: 'cxcyqkxfyq' }),
    licxcyqkxfyq: makeEl({ id: 'licxcyqkxfyq', textContent: '创新创业情况 (尚无数据信息)', attrs: { xfyqjd_id: 'cxcyqkxfyq' } }),
  }
  if (!noInnovationTable) {
    byId.tbodycxcyqkxfyq = makeEl({ id: 'tbodycxcyqkxfyq' })
  }

  const rootUlWrapper = makeEl({ tagName: 'UL', id: 'ul2024000001start', attrs: { id: 'ul2024000001start' } })
  const rootTitle = makeEl({ tagName: 'DIV', attrs: { xfyqjd_id: 'ROOT', sfmjd: '0', xfyqzjdgx: '1' }, childrenMap: { p: byId.pROOT } })
  const rootLi = makeEl({ tagName: 'LI', id: 'liROOT', attrs: { fxfyqjd_id: '', xfyqjd_id: 'ROOT', sfmjd: '0' }, parentElement: rootUlWrapper, childrenMap: { ':scope > div.title': rootTitle, 'div.title': rootTitle } })

  const leaf1Title = makeEl({ tagName: 'DIV', attrs: { xfyqjd_id: 'NODE1', sfmjd: '1', jdkcsx: '1' }, childrenMap: { p: byId.pNODE1 } })
  const leaf1Li = makeEl({ tagName: 'LI', id: 'liNODE1', attrs: { fxfyqjd_id: 'ROOT', xfyqjd_id: 'NODE1', sfmjd: '1', jdkcsx: '1' }, parentElement: rootLi, childrenMap: { ':scope > div.title': leaf1Title, 'div.title': leaf1Title } })

  const leaf2Title = makeEl({ tagName: 'DIV', attrs: { xfyqjd_id: 'NODE2', sfmjd: '1', jdkcsx: '4' }, childrenMap: { p: byId.pNODE2 } })
  const leaf2Li = makeEl({ tagName: 'LI', id: 'liNODE2', attrs: { fxfyqjd_id: 'ROOT', xfyqjd_id: 'NODE2', sfmjd: '1', jdkcsx: '4' }, parentElement: rootLi, childrenMap: { ':scope > div.title': leaf2Title, 'div.title': leaf2Title } })

  const nodes = emptyTree ? [] : noInnovationTable ? [rootLi, leaf1Li, leaf2Li, byId.licxcyqkxfyq] : [rootLi, leaf1Li, leaf2Li]

  return {
    getElementById: (id: string) => byId[id] || null,
    querySelector: (selector: string) => {
      if (selector === '[xfyqjd_id="qtkcxfyq"]') return byId.qtkcxfyq
      if (selector.includes('cxcyqkxfyq') && selector.includes('a.more')) return null
      if (selector === '[xfyqjd_id="cxcyqkxfyq"]') return byId.cxcyqkxfyq
      return null
    },
    querySelectorAll: (selector: string) => (selector.includes('xfyqjd_id') ? nodes : []),
  }
}

async function runCapture(mode = '', legacyArrays = false) {
  const calls: Array<{ path: string; body: string }> = []
  const window: { __LUMATILE_SCHEDULE_IMPORT__?: { result: string | null; base64: string | null; message: string } } = {}
  const pathname = mode === 'wrong-path'
    ? '/jwglxt/cjcx/cjcx_cxDgXscj.html'
    : '/jwglxt/xsxy/xsxyqk_cxXsxyqkIndex.html'

  const context = {
    window,
    location: {
      origin: mode === 'origin' ? 'https://sso.qlu.edu.cn' : 'https://jw.qlu.edu.cn',
      pathname,
      href: 'https://jw.qlu.edu.cn' + pathname,
    },
    document: buildFakeDom(mode),
    AbortController,
    setTimeout: (callback: () => void, delay: number) => setTimeout(callback, delay === 500 ? 1 : delay),
    clearTimeout,
    TextEncoder,
    crypto: webcrypto,
    btoa,
    fetch: async (path: string, options: RequestInit) => {
      const body = String(options.body || '')
      calls.push({ path, body })
      expect(options.redirect).toBe('error')
      expect(options.credentials).toBe('same-origin')
      const params = new URLSearchParams(body)
      const nodeId = params.get('xfyqjd_id')

      if (mode === 'all-leaf-fail' && (nodeId === 'NODE1' || nodeId === 'NODE2')) {
        throw Error('network down')
      }
      if (mode === 'partial-fail' && nodeId === 'NODE2') {
        throw Error('timeout')
      }
      if (mode === 'extra-fail' && (nodeId === 'qtkcxfyq' || nodeId === 'cxcyqkxfyq')) {
        throw Error('unavailable')
      }

      if (nodeId === 'NODE1') {
        return {
          ok: true,
          text: async () => JSON.stringify([{
            KCH: 'MATH101', KCMC: '高等数学 A', XF: '6', XSXXXX: '96', XDZT: '4', CJ: '90', MAXCJ: '90',
            JD: '4.5', CJXNMC: '2025-2026', CJXQMC: '1', KCXZMC: '必修', KCLBMC: '公共必修课', SFJHKC: '是',
            XH: '2024000001', XM: '张三', BJMC: '计科2401', JG_ID: 'JG1', ZYH_ID: 'ZY1',
          }]),
        }
      }
      if (nodeId === 'NODE2') {
        return {
          ok: true,
          text: async () => JSON.stringify([{
            KCH: 'GE006', KCMC: '现代科学导论', JHXF: '2', XDZT: '4', CJ: '88', MAXCJ: '88',
            KCGSMC: '自然科学类', SFJHKC: '是', XH_ID: 'SECRET_XH_ID_999', XM: '张三',
          }]),
        }
      }
      if (nodeId === 'qtkcxfyq') {
        return {
          ok: true,
          text: async () => JSON.stringify([{
            KCH: 'OUT01', KCMC: '计划外课程', XF: '1', XDZT: '2', CJ: '50', SFJHKC: '否', XM: '张三',
          }]),
        }
      }
      if (nodeId === 'cxcyqkxfyq') {
        return {
          ok: true,
          text: async () => JSON.stringify([{
            XMBH: 'CX01', XMMC: '学科竞赛', HDXF: '2', XDZT: '4', CJ: '通过', XMLBMC: '创新创业', BZ: '合成',
          }]),
        }
      }
      return { ok: true, text: async () => '[]' }
    },
  }

  runInNewContext((legacyArrays ? schoolArrays : '') + script, context)
  await expect.poll(() => window.__LUMATILE_SCHEDULE_IMPORT__?.result).toBeTruthy()
  const state = window.__LUMATILE_SCHEDULE_IMPORT__!
  const result = JSON.parse(state.result!)
  const bytes = state.base64 ? Buffer.from(state.base64, 'base64') : null
  return { result, bytes, calls }
}

it('captures full N105515 tree, splits Kcxx/FKcxx, posts extra params, verifies digest, and strips all PII', async () => {
  const { result, bytes, calls } = await runCapture()
  expect(result.ok).toBe(true)
  expect(result.sha256).toBe(Buffer.from(await webcrypto.subtle.digest('SHA-256', bytes!)).toString('hex'))

  const text = bytes!.toString('utf8')
  for (const forbidden of ['SECRET_XH_ID_999', '2024000001', '2024000001start', '张三', '计科2401', 'JG1', 'ZY1', 'BJMC']) {
    expect(text).not.toContain(forbidden)
  }

  const data = JSON.parse(text)
  expect(data.schemaVersion).toBe(2)
  expect(data.generatedAt).toBe('2026-12-29 10:00')
  expect(data.summaryCounts).toEqual({
    planTotal: 10, planPassed: 6, planFailed: 1, planUntaken: 2, planInProgress: 1, outsidePassed: 1, outsideFailed: 1,
  })
  expect(data.nodes.map((node: { id: string }) => node.id)).toEqual(['ROOT', 'NODE1', 'NODE2'])
  expect(data.nodes[0].parentId).toBeNull()
  expect(data.nodes[2].courseGroups).toEqual(['体育类', '自然科学类', '人文社科类'])
  expect(data.nodes[1].courses[0].code).toBe('MATH101')
  expect(data.nodes[2].courses[0].credit).toBe(2)
  expect(data.outsideCourses).toHaveLength(1)
  expect(data.innovationItems).toHaveLength(1)
  expect(data.warnings).toEqual([])

  const byNode = new Map(calls.map(call => [new URLSearchParams(call.body).get('xfyqjd_id'), call]))
  expect(byNode.get('NODE1')!.path).toContain('xsxyqk_cxJxzxjhxfyqKcxx.html?gnmkdm=N105515')
  expect(byNode.get('NODE2')!.path).toContain('xsxyqk_cxJxzxjhxfyqFKcxx.html?gnmkdm=N105515')
  const outsideParams = new URLSearchParams(byNode.get('qtkcxfyq')!.body)
  expect(outsideParams.get('xh_id')).toBe('SECRET_XH_ID_999')
  expect(outsideParams.get('cjlrxn')).toBe('2026')
  expect(outsideParams.get('bkcjlrxq')).toBe('12')
  expect(outsideParams.get('cjzt')).toBe('3')
  expect(byNode.get('cxcyqkxfyq')!.path).toContain('xsxyqk_cxJxzxjhxfyqKcxx.html?gnmkdm=N105515')
})

it('produces identical output when school scripts pollute Array methods and String.trim', async () => {
  const clean = await runCapture()
  const legacy = await runCapture('', true)
  expect(legacy.result.ok).toBe(true)
  const cleanData = JSON.parse(clean.bytes!.toString('utf8'))
  const legacyData = JSON.parse(legacy.bytes!.toString('utf8'))
  legacyData.capturedAt = cleanData.capturedAt
  expect(legacyData).toEqual(cleanData)
})

it.each(['origin', 'wrong-path', 'empty-tree', 'all-leaf-fail'])('fails cleanly on %s without returning partial data', async mode => {
  const { result, bytes } = await runCapture(mode)
  expect(result.ok).toBe(false)
  expect(result.message).not.toContain('SECRET_XH_ID_999')
  expect(bytes).toBeNull()
})

it('records explicit warnings when some leaf or extra sections fail', async () => {
  const partial = await runCapture('partial-fail')
  expect(partial.result.ok).toBe(true)
  expect(JSON.parse(partial.bytes!.toString('utf8')).warnings.join('')).toContain('部分培养方案节点的课程明细读取失败')

  const extra = await runCapture('extra-fail')
  expect(extra.result.ok).toBe(true)
  const warnings = JSON.parse(extra.bytes!.toString('utf8')).warnings.join('')
  expect(warnings).toContain('其他课程')
  expect(warnings).toContain('创新创业情况')
})

it('extracts course groups nested inside a wrapper element alongside a table', async () => {
  const window: { __LUMATILE_SCHEDULE_IMPORT__?: { result: string | null; base64: string | null } } = {}
  const baseDoc = buildFakeDom('no-innovation-table')
  const wrapped = makeEl({
    childNodes: [{
      nodeType: 1,
      tagName: 'DIV',
      childNodes: [
        { nodeType: 1, tagName: 'P', textContent: '课程组: 艺术类、自然科学类' },
        { nodeType: 1, tagName: 'TABLE', textContent: '修读状态成绩学年课程号课程名称2024-2025B001干扰' },
      ],
    }],
    textContent: '课程组: 艺术类、自然科学类 修读状态成绩学年课程号课程名称2024-2025B001干扰',
  })
  const doc = {
    ...baseDoc,
    getElementById: (id: string) => (id === 'kcxxNODE2' ? wrapped : baseDoc.getElementById(id)),
  }
  runInNewContext(script, {
    window,
    location: {
      origin: 'https://jw.qlu.edu.cn',
      pathname: '/jwglxt/xsxy/xsxyqk_cxXsxyqkIndex.html',
      href: 'https://jw.qlu.edu.cn/jwglxt/xsxy/xsxyqk_cxXsxyqkIndex.html',
    },
    document: doc,
    AbortController,
    setTimeout: (cb: () => void, ms: number) => setTimeout(cb, ms === 500 ? 1 : ms),
    clearTimeout,
    TextEncoder,
    crypto: webcrypto,
    btoa,
    fetch: async () => ({ ok: true, text: async () => '[]' }),
  })
  await expect.poll(() => window.__LUMATILE_SCHEDULE_IMPORT__?.result).toBeTruthy()
  const payload = JSON.parse(Buffer.from(window.__LUMATILE_SCHEDULE_IMPORT__!.base64!, 'base64').toString('utf8'))
  expect(payload.nodes[2].courseGroups).toEqual(['艺术类', '自然科学类'])
})

it('skips cxcyqkxfyq when no table or expand button exists and avoids leaking start container id', async () => {
  const { result, bytes, calls } = await runCapture('no-innovation-table')
  expect(result.ok).toBe(true)
  const text = bytes!.toString('utf8')
  expect(text).not.toContain('2024000001start')
  const data = JSON.parse(text)
  expect(data.nodes[0].parentId).toBeNull()
  expect(data.nodes[2].courseGroups).toEqual(['体育类', '自然科学类', '人文社科类'])
  expect(data.warnings).toEqual([])
  expect(calls.some(call => new URLSearchParams(call.body).get('xfyqjd_id') === 'cxcyqkxfyq')).toBe(false)
})
