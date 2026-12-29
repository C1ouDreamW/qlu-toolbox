(() => {
  if (window.__LUMATILE_SCHEDULE_IMPORT__ && window.__LUMATILE_SCHEDULE_IMPORT__.installed) return true;
  const state = window.__LUMATILE_SCHEDULE_IMPORT__ = {
    installed: true,
    started: false,
    result: null,
    base64: null,
    message: '正在读取学业情况页面…',
  };
  const root = '/jwglxt/';
  const warnings = [];
  // 学校脚本把 trim 改写成移除全部空白（与 filter/some/every 同一批覆盖），这里手工只去 BOM 与首尾空白。
  const edgeTrim = value => {
    const text = value == null ? '' : String(value);
    const length = text.length;
    let start = length && text.charCodeAt(0) === 0xFEFF ? 1 : 0;
    let end = length;
    while (start < end && text.charCodeAt(start) < 33) start++;
    while (end > start && text.charCodeAt(end - 1) < 33) end--;
    return start === 0 && end === length ? text : text.slice(start, end);
  };
  const textOf = value => edgeTrim(value);
  const parseNum = value => {
    const text = textOf(value);
    if (!/^\d+(?:\.\d+)?$/.test(text)) return 0;
    const num = Number(text);
    return Number.isFinite(num) && num >= 0 ? Math.round(num * 100) / 100 : 0;
  };
  const parseOptNum = value => {
    const text = textOf(value);
    if (!text || !/^\d+(?:\.\d+)?$/.test(text)) return null;
    const num = Number(text);
    return Number.isFinite(num) && num >= 0 ? Math.round(num * 100) / 100 : null;
  };
  const hasValue = (list, target) => {
    for (let i = 0; i < list.length; i++) if (list[i] === target) return true;
    return false;
  };
  const encodeForm = pairs => {
    const parts = [];
    for (let i = 0; i < pairs.length; i++) {
      parts.push(encodeURIComponent(pairs[i][0]).replace(/%20/g, '+') + '=' + encodeURIComponent(pairs[i][1]).replace(/%20/g, '+'));
    }
    return parts.join('&');
  };
  const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

  async function request(path, body) {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 30000);
    try {
      const headers = { 'X-Requested-With': 'XMLHttpRequest' };
      if (body !== null && body !== undefined) {
        headers['Content-Type'] = 'application/x-www-form-urlencoded;charset=UTF-8';
      }
      const response = await fetch(root + path, {
        method: body !== null && body !== undefined ? 'POST' : 'GET',
        credentials: 'same-origin',
        redirect: 'error',
        signal: controller.signal,
        headers,
        body,
      });
      if (!response.ok) throw Error('教务接口返回 HTTP ' + response.status);
      const text = await response.text();
      if (text.length > 8 * 1024 * 1024) throw Error('教务响应超过安全限制');
      return edgeTrim(text);
    } finally {
      clearTimeout(timer);
    }
  }

  function readHidden(name) {
    let el = null;
    if (document.getElementById) el = document.getElementById(name);
    if (!el && document.querySelector) el = document.querySelector('input[name="' + name + '"]');
    return el && el.value != null ? edgeTrim(el.value) : '';
  }

  function getAttr(el, name) {
    if (!el || typeof el.getAttribute !== 'function') return '';
    const value = el.getAttribute(name);
    return value == null ? '' : edgeTrim(value);
  }

  function firstAttr(els, name) {
    for (let i = 0; i < els.length; i++) {
      const value = getAttr(els[i], name);
      if (value) return value;
    }
    return '';
  }

  function extractSummary() {
    let generatedAt = '';
    const summaryCounts = {};
    let hasCounts = false;
    const alertBox = document.getElementById ? document.getElementById('alertBox') : null;
    const raw = alertBox ? String(alertBox.textContent || alertBox.innerText || '') : '';
    if (!raw) return { generatedAt, summaryCounts: undefined };
    const timeMatch = raw.match(/统计时间\s*([^<）)\r\n]+?)\s*之前有效/);
    if (timeMatch && timeMatch[1]) generatedAt = edgeTrim(timeMatch[1]);

    const splitIndex = raw.indexOf('计划外');
    const planText = splitIndex >= 0 ? raw.slice(0, splitIndex) : raw;
    const outsideText = splitIndex >= 0 ? raw.slice(splitIndex) : '';

    const grab = (text, regex) => {
      const match = text.match(regex);
      if (!match || !match[1]) return undefined;
      const n = Number(match[1]);
      if (!Number.isFinite(n) || n < 0) return undefined;
      hasCounts = true;
      return Math.round(n);
    };

    const planTotal = grab(planText, /(?:计划内)?(?:总课程|课程总数|共|总计)\s*[:：]?\s*(\d+)\s*门?/);
    const planPassed = grab(planText, /通过\s*[:：]?\s*(\d+)/);
    const planFailed = grab(planText, /未通过\s*[:：]?\s*(\d+)/);
    const planUntaken = grab(planText, /未修\s*[:：]?\s*(\d+)/);
    const planInProgress = grab(planText, /(?:在读|在修)\s*[:：]?\s*(\d+)/);
    if (planTotal !== undefined) summaryCounts.planTotal = planTotal;
    if (planPassed !== undefined) summaryCounts.planPassed = planPassed;
    if (planFailed !== undefined) summaryCounts.planFailed = planFailed;
    if (planUntaken !== undefined) summaryCounts.planUntaken = planUntaken;
    if (planInProgress !== undefined) summaryCounts.planInProgress = planInProgress;

    if (outsideText) {
      const outsidePassed = grab(outsideText, /通过\s*[:：]?\s*(\d+)/);
      const outsideFailed = grab(outsideText, /未通过\s*[:：]?\s*(\d+)/);
      if (outsidePassed !== undefined) summaryCounts.outsidePassed = outsidePassed;
      if (outsideFailed !== undefined) summaryCounts.outsideFailed = outsideFailed;
    }

    return { generatedAt, summaryCounts: hasCounts ? summaryCounts : undefined };
  }

  function extractLabel(el, titleEl, pEl) {
    let text = '';
    if (pEl) {
      if (pEl.childNodes && pEl.childNodes.length) {
        for (let i = 0; i < pEl.childNodes.length; i++) {
          const node = pEl.childNodes[i];
          if (node && node.nodeType === 3) {
            const candidate = edgeTrim(node.nodeValue || '');
            if (candidate) { text = candidate; break; }
          }
        }
      }
      if (!text) text = edgeTrim(pEl.textContent || '');
    }
    if (!text && titleEl) text = edgeTrim(titleEl.textContent || '');
    if (!text && el) text = edgeTrim(el.textContent || '');
    text = text.replace(/\u00a0/g, ' ').split('"')[0];
    const cut = text.match(/^(.*?)(?:\s*(?:最低要求|要求学分|要求最低学分|课程总学分|已修学分|获得学分|还差|未修|通过|未通过|[:：])\s*)/);
    if (cut && edgeTrim(cut[1])) text = edgeTrim(cut[1]);
    return edgeTrim(text) || '未命名模块';
  }

  function collectNonTableText(node, chunks) {
    if (!node) return;
    if (node.nodeType === 3) {
      const val = edgeTrim(node.nodeValue || '');
      if (val) chunks.push(val);
      return;
    }
    if (node.nodeType === 1) {
      const tag = node.tagName ? String(node.tagName).toUpperCase() : '';
      if (tag === 'TABLE') return;
      if (node.childNodes && node.childNodes.length) {
        for (let i = 0; i < node.childNodes.length; i++) {
          collectNonTableText(node.childNodes[i], chunks);
        }
        return;
      }
      const hasTable = node.querySelector ? Boolean(node.querySelector('table')) : false;
      if (!hasTable) {
        const val = edgeTrim(node.textContent || node.innerText || '');
        if (val) chunks.push(val);
      }
    }
  }

  function extractCourseGroups(id) {
    const groups = [];
    const el = document.getElementById ? document.getElementById('kcxx' + id) : null;
    if (!el) return groups;
    const chunks = [];
    if (el.childNodes && el.childNodes.length) {
      for (let i = 0; i < el.childNodes.length; i++) {
        collectNonTableText(el.childNodes[i], chunks);
      }
    }
    let text = chunks.join('\n');
    if (!/课程组\s*[:：]/.test(text) && el.querySelectorAll) {
      const trs = el.querySelectorAll('tr');
      const bareRows = [];
      for (let i = 0; i < trs.length; i++) {
        const tr = trs[i];
        if (!tr) continue;
        const hasCell = tr.querySelector ? Boolean(tr.querySelector('th, td')) : false;
        if (!hasCell) {
          const rowText = edgeTrim(tr.textContent || tr.innerText || '');
          if (rowText) bareRows.push(rowText);
        }
      }
      if (bareRows.length) text = bareRows.join('\n');
    }
    if (!text && !(el.childNodes && el.childNodes.length)) {
      text = String(el.textContent || el.innerText || '');
    }
    const match = text.match(/课程组\s*[:：]\s*([^;\r\n]+)/);
    if (!match || !match[1]) return groups;
    const cleaned = match[1].split(/修读状态|成绩学年|课程号|课程名称/)[0];
    const parts = cleaned.split(/[,，、]/);
    for (let i = 0; i < parts.length; i++) {
      const value = edgeTrim(parts[i]);
      if (value && !hasValue(groups, value)) groups.push(value);
    }
    return groups;
  }

  function findParentIdFromAncestors(el, selfId) {
    let cursor = el ? el.parentElement : null;
    while (cursor) {
      const direct = getAttr(cursor, 'xfyqjd_id');
      if (direct && direct !== selfId && direct !== 'jxdyq' && direct !== 'qtkcxfyq' && direct !== 'cxcyqkxfyq' && !/start$/i.test(direct)) return direct;
      const domId = getAttr(cursor, 'id');
      if (domId && domId.indexOf('li') === 0 && domId.length > 2) {
        const candidate = domId.slice(2);
        if (candidate && candidate !== selfId && candidate !== 'jxdyq' && candidate !== 'qtkcxfyq' && candidate !== 'cxcyqkxfyq' && !/start$/i.test(candidate)) return candidate;
      }
      if (domId && domId.indexOf('ul') === 0 && domId.length > 2) {
        const candidate = domId.slice(2);
        if (candidate && candidate !== selfId && candidate !== 'jxdyq' && candidate !== 'qtkcxfyq' && candidate !== 'cxcyqkxfyq' && !/start$/i.test(candidate)) return candidate;
      }
      cursor = cursor.parentElement;
    }
    return null;
  }

  function hasInnovationEntry(el, titleEl) {
    if (document.getElementById && document.getElementById('tbodycxcyqkxfyq')) return true;
    const showKc = document.getElementById ? document.getElementById('showKccxcyqkxfyq') : null;
    if (showKc && showKc.querySelector && showKc.querySelector('a.more')) return true;
    if (titleEl && titleEl.querySelector && titleEl.querySelector('a.more')) return true;
    if (el && el.querySelector && el.querySelector('a.more')) return true;
    if (document.querySelector && document.querySelector('#licxcyqkxfyq a.more, [xfyqjd_id="cxcyqkxfyq"] a.more, #showKccxcyqkxfyq a.more')) return true;
    return false;
  }

  function extractTree() {
    const elements = document.querySelectorAll ? document.querySelectorAll('li[fxfyqjd_id], li[xfyqjd_id], div.title[xfyqjd_id]') : [];
    const nodes = [];
    const seen = {};
    let hasOutside = false;
    let hasInnovation = false;

    for (let i = 0; i < elements.length; i++) {
      const el = elements[i];
      const tag = el && el.tagName ? String(el.tagName).toLowerCase() : '';
      let titleEl = tag === 'div' ? el : null;
      if (!titleEl && el && el.querySelector) titleEl = el.querySelector(':scope > div.title') || el.querySelector('div.title');
      let id = getAttr(el, 'xfyqjd_id') || getAttr(titleEl, 'xfyqjd_id');
      if (!id) {
        const domId = getAttr(el, 'id');
        if (domId && domId.indexOf('li') === 0) id = domId.slice(2);
      }
      id = edgeTrim(id);
      if (!id) continue;
      if (id === 'qtkcxfyq') { hasOutside = true; continue; }
      if (id === 'cxcyqkxfyq') {
        if (hasInnovationEntry(el, titleEl)) hasInnovation = true;
        continue;
      }
      if (Object.prototype.hasOwnProperty.call(seen, id)) continue;
      seen[id] = true;

      const pEl = (document.getElementById && document.getElementById('p' + id))
        || (titleEl && titleEl.querySelector ? titleEl.querySelector('p') : null);
      const moreEl = titleEl && titleEl.querySelector ? titleEl.querySelector('.more[jdkcsx], a[jdkcsx]') : null;

      let parentId = firstAttr([el, titleEl], 'fxfyqjd_id');
      if (!parentId || parentId === id || parentId === 'qtkcxfyq' || parentId === 'cxcyqkxfyq') {
        parentId = findParentIdFromAncestors(el, id);
      }

      const relationCode = firstAttr([titleEl, el, pEl], 'xfyqzjdgx');
      const courseAttr = firstAttr([titleEl, el, moreEl], 'jdkcsx');
      const sfmjd = firstAttr([titleEl, el, pEl], 'sfmjd');
      const leafAttr = firstAttr([titleEl, el, pEl], 'leaf');
      const isLeaf = sfmjd ? sfmjd === '1' : leafAttr === 'true';
      const requiredCredits = parseOptNum(firstAttr([pEl, titleEl, el], 'yqzdxf'));
      const earnedCredits = parseOptNum(firstAttr([pEl, titleEl, el], 'yxxf') || getAttr(el, 'kcxf'));
      const sftg = firstAttr([pEl, titleEl, el], 'sftg');
      const passedFlag = sftg === '1' ? true : sftg === '0' ? false : null;

      nodes.push({
        id,
        parentId: parentId || null,
        label: extractLabel(el, titleEl, pEl),
        relationCode,
        courseAttr,
        isLeaf,
        requiredCredits,
        earnedCredits,
        passedFlag,
        courseGroups: extractCourseGroups(id),
        courses: [],
      });
    }

    for (let i = 0; i < nodes.length; i++) {
      const parentId = nodes[i].parentId;
      if (parentId && !Object.prototype.hasOwnProperty.call(seen, parentId)) {
        nodes[i].parentId = null;
      }
    }

    if (document.getElementById) {
      if (document.getElementById('qtkcxfyq') || document.getElementById('liqtkcxfyq') || document.getElementById('ulqtkcxfyq') || document.getElementById('kcxxqtkcxfyq') || document.getElementById('tab_qtkcxfyq')) hasOutside = true;
      if (document.getElementById('tbodycxcyqkxfyq')) hasInnovation = true;
    }
    if (document.querySelector) {
      if (!hasOutside && document.querySelector('[xfyqjd_id="qtkcxfyq"]')) hasOutside = true;
      if (!hasInnovation && document.querySelector('#licxcyqkxfyq a.more, [xfyqjd_id="cxcyqkxfyq"] a.more, #showKccxcyqkxfyq a.more')) hasInnovation = true;
    }

    return { nodes, hasOutside, hasInnovation };
  }

  function sanitizeCourse(item) {
    if (!item || typeof item !== 'object' || Array.isArray(item)) return null;
    const code = textOf(item.KCH);
    const name = textOf(item.KCMC);
    if (!code && !name) return null;
    return {
      code,
      name: name || code,
      credit: parseNum(item.XF != null && textOf(item.XF) !== '' ? item.XF : item.JHXF),
      hours: textOf(item.XSXXXX),
      statusCode: textOf(item.XDZT),
      score: textOf(item.CJ),
      maxScore: textOf(item.MAXCJ),
      makeupScore: textOf(item.MBKCJ),
      retakeScore: textOf(item.MCXCJ),
      gradePoint: textOf(item.JD),
      termYear: textOf(item.CJXNMC) || textOf(item.XNMC) || textOf(item.XNM),
      termSemester: textOf(item.CJXQMC) || textOf(item.XQMMC) || textOf(item.XQM),
      nature: textOf(item.KCXZMC),
      category: textOf(item.KCLBMC),
      groupName: textOf(item.KCGSMC),
      inPlan: textOf(item.SFJHKC),
      suggestedYear: textOf(item.JYXDXNMC) || textOf(item.JYXDXNM),
      suggestedSemester: textOf(item.JYXDXQMC) || textOf(item.JYXDXQM),
    };
  }

  function sanitizeInnovation(item) {
    if (!item || typeof item !== 'object' || Array.isArray(item)) return null;
    const code = textOf(item.KCH) || textOf(item.XMBH) || textOf(item.DM);
    const name = textOf(item.KCMC) || textOf(item.XMMC) || textOf(item.MC);
    if (!code && !name) return null;
    return {
      code,
      name: name || code,
      credit: parseNum(
        item.XF != null && textOf(item.XF) !== '' ? item.XF
          : item.JHXF != null && textOf(item.JHXF) !== '' ? item.JHXF
            : item.HDXF,
      ),
      statusCode: textOf(item.XDZT),
      score: textOf(item.CJ) || textOf(item.MAXCJ),
      termYear: textOf(item.CJXNMC) || textOf(item.XNMC) || textOf(item.XNM),
      termSemester: textOf(item.CJXQMC) || textOf(item.XQMMC) || textOf(item.XQM),
      category: textOf(item.KCLBMC) || textOf(item.XMLBMC) || textOf(item.LB),
      note: textOf(item.BZ) || textOf(item.SM),
    };
  }

  function parseArrayResponse(rawText) {
    const data = JSON.parse(rawText);
    if (!Array.isArray(data)) throw Error('教务课程列表响应格式异常');
    return data;
  }

  async function run() {
    if (location.origin !== 'https://jw.qlu.edu.cn' || !location.pathname.endsWith('/xsxyqk_cxXsxyqkIndex.html')) {
      throw Error('请在学校学业情况查询页面执行采集');
    }

    let tree = { nodes: [], hasOutside: false, hasInnovation: false };
    for (let attempt = 0; attempt < 60; attempt++) {
      tree = extractTree();
      if (tree.nodes.length > 0) break;
      await sleep(500);
    }
    if (tree.nodes.length === 0) throw Error('未读取到培养方案节点，请确认页面加载完成后重试');

    const summary = extractSummary();
    // 以下隐藏参数仅在内存中用于同会话 POST，严禁输出到结果、日志或报错信息。
    const hidden = {
      xh_id: readHidden('xh_id'),
      cjlrxn: readHidden('cjlrxn'),
      cjlrxq: readHidden('cjlrxq'),
      bkcjlrxn: readHidden('bkcjlrxn'),
      bkcjlrxq: readHidden('bkcjlrxq'),
      xscjcxkz: readHidden('xscjcxkz'),
      cjcxkzzt: readHidden('cjcxkzzt'),
      cjztkz: readHidden('cjztkz'),
      cjzt: readHidden('cjzt'),
    };

    const hasChild = {};
    for (let i = 0; i < tree.nodes.length; i++) {
      const parent = tree.nodes[i].parentId;
      if (parent) hasChild[parent] = true;
    }
    const leafNodes = [];
    for (let i = 0; i < tree.nodes.length; i++) {
      const node = tree.nodes[i];
      if (node.isLeaf || (!Object.prototype.hasOwnProperty.call(hasChild, node.id) && node.courseAttr !== '')) {
        leafNodes.push(node);
      }
    }

    let leafSucceeded = 0;
    let leafFailed = 0;
    for (let i = 0; i < leafNodes.length; i++) {
      const node = leafNodes[i];
      state.message = '正在读取培养方案课程（' + (i + 1) + '/' + leafNodes.length + '）：' + node.label;
      const endpoint = node.courseAttr === '1'
        ? 'xsxy/xsxyqk_cxJxzxjhxfyqKcxx.html?gnmkdm=N105515'
        : 'xsxy/xsxyqk_cxJxzxjhxfyqFKcxx.html?gnmkdm=N105515';
      const body = encodeForm([
        ['fromXh_id', ''],
        ['xfyqjd_id', node.id],
        ['xh_id', hidden.xh_id],
      ]);
      try {
        const list = parseArrayResponse(await request(endpoint, body));
        for (let j = 0; j < list.length; j++) {
          const clean = sanitizeCourse(list[j]);
          if (clean) node.courses.push(clean);
        }
        leafSucceeded++;
      } catch {
        leafFailed++;
      }
    }

    if (leafNodes.length > 0 && leafSucceeded === 0) {
      throw Error('所有培养方案课程节点均读取失败，请检查网络或重新登录后重试');
    }
    if (leafFailed > 0) {
      warnings.push('部分培养方案节点的课程明细读取失败（共 ' + leafFailed + ' 个），结果可能不完整。');
    }

    const extraPairs = [
      ['cjlrxn', hidden.cjlrxn],
      ['cjlrxq', hidden.cjlrxq],
      ['bkcjlrxn', hidden.bkcjlrxn],
      ['bkcjlrxq', hidden.bkcjlrxq],
      ['xscjcxkz', hidden.xscjcxkz],
      ['cjcxkzzt', hidden.cjcxkzzt],
      ['cjztkz', hidden.cjztkz],
      ['cjzt', hidden.cjzt],
    ];

    const outsideCourses = [];
    if (tree.hasOutside) {
      state.message = '正在读取计划外课程…';
      try {
        const body = encodeForm([['fromXh_id', ''], ['xfyqjd_id', 'qtkcxfyq'], ['xh_id', hidden.xh_id]].concat(extraPairs));
        const list = parseArrayResponse(await request('xsxy/xsxyqk_cxJxzxjhxfyqKcxx.html?gnmkdm=N105515', body));
        for (let i = 0; i < list.length; i++) {
          const clean = sanitizeCourse(list[i]);
          if (clean) outsideCourses.push(clean);
        }
      } catch {
        warnings.push('计划外「其他课程」读取失败，结果可能不完整。');
      }
    }

    const innovationItems = [];
    if (tree.hasInnovation) {
      state.message = '正在读取创新创业情况…';
      try {
        const body = encodeForm([['fromXh_id', ''], ['xfyqjd_id', 'cxcyqkxfyq'], ['xh_id', hidden.xh_id]].concat(extraPairs));
        const list = parseArrayResponse(await request('xsxy/xsxyqk_cxJxzxjhxfyqKcxx.html?gnmkdm=N105515', body));
        for (let i = 0; i < list.length; i++) {
          const clean = sanitizeInnovation(list[i]);
          if (clean) innovationItems.push(clean);
        }
      } catch {
        warnings.push('「创新创业情况」读取失败，结果可能不完整。');
      }
    }

    const dedupWarnings = [];
    for (let i = 0; i < warnings.length; i++) {
      if (!hasValue(dedupWarnings, warnings[i])) dedupWarnings.push(warnings[i]);
    }

    const payload = {
      schemaVersion: 2,
      generatedAt: summary.generatedAt,
      capturedAt: new Date().toISOString(),
      nodes: tree.nodes,
      outsideCourses,
      innovationItems,
      warnings: dedupWarnings,
    };
    if (summary.summaryCounts) payload.summaryCounts = summary.summaryCounts;

    state.message = '正在校验并回传学业数据…';
    await transfer(payload);
  }

  async function transfer(data) {
    const bytes = new TextEncoder().encode(JSON.stringify(data));
    if (bytes.length > 20 * 1024 * 1024) throw Error('统计数据超过安全限制');
    const digest = await crypto.subtle.digest('SHA-256', bytes);
    let binary = '';
    for (let offset = 0; offset < bytes.length; offset += 0x8000) {
      binary += String.fromCharCode.apply(null, bytes.subarray(offset, offset + 0x8000));
    }
    const hex = [];
    const view = new Uint8Array(digest);
    for (let i = 0; i < view.length; i++) hex.push(view[i].toString(16).padStart(2, '0'));
    state.base64 = btoa(binary);
    state.started = true;
    state.result = JSON.stringify({
      ok: true,
      total: bytes.length,
      base64Length: state.base64.length,
      sha256: hex.join(''),
    });
  }

  run().catch(error => {
    state.result = JSON.stringify({ ok: false, message: state.message + '失败：' + String(error && error.message ? error.message : error) });
  });
  return true;
})();
