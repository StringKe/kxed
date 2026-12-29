import { readdirSync, readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { auditJsonFrame, LivecellResponseError } from '#runtime/protocol/json'
import { MAX_RESPONSE_BYTES } from '#runtime/protocol/limits'
import { launchBrowser, nextFrame, openPage } from '#tests/real-browser'
import { defined } from '#tests/defined'
import type { Browser } from 'playwright-core'

type ProbeWindow = typeof window & {
  __perf: { slowReads: { prop: string; dt: number }[]; morphMs: number; updatedHookMs: number }
  __slowGcr: { tag: string; dt: number }[]
}

const combinedCss = readdirSync(ASSETS)
  .filter((name) => name.endsWith('.css'))
  .sort()
  .map((name) => readFileSync(ASSETS + name, 'utf8'))
  .join('\n')

function buildSidebar(activePath: string) {
  const links = [
    ['/admin', '中台概览'],
    ['/admin/users', '用户管理'],
    ['/admin/groups', '组织架构'],
    ['/admin/employees', '员工权限'],
    ['/admin/iam-apps', '已注册应用'],
    ['/admin/telegram-auth', 'Telegram 审批'],
    ['/admin/features', '功能开关'],
    ['/admin/audit-logs', '审计日志'],
  ]
  return `<aside id="kxed-panel-sidebar" class="kxed-panel-sidebar" data-livecell-key="panel:sidebar">
    <nav class="kxed-panel-nav">${links.map(([href, label]) => `<a href="${href}" data-livecell-navigate data-livecell-key="nav:${href}" class="kxed-nav-link${href === activePath ? ' is-active' : ''}">${label}</a>`).join('')}</nav></aside>`
}

function buildFeaturesPage(pageId: string) {
  const rows = Array.from({ length: 10 }, (_, i) => `<tr data-livecell-key="feature:${i}"><td>flag_${i}</td><td><span class="kxed-badge">已启用</span></td></tr>`).join('')
  return `<div id="lc-main" data-livecell-page="${pageId}" data-livecell-connection="c1" data-livecell-csrf="t1" data-livecell-revision="1" data-livecell-endpoint="/_livecell">
    <div class="kxed-panel" data-kxed-title="功能开关">${buildSidebar('/admin/features')}<main class="kxed-panel-content"><div class="kxed-table-scroll"><table class="kxed-table"><tbody>${rows}</tbody></table></div></main></div>
    <script type="application/json" data-livecell-store data-livecell-key="lc-store">{}</script></div>`
}

function buildAuditPage(pageId: string, rowCount: number) {
  const rows = Array.from({ length: rowCount }, (_, i) => {
    const id = 7662 - i
    const sec = String(i % 60).padStart(2, '0')
    const ts = `2026-12-11T20:10:${sec}.123Z`
    return `<tr data-livecell-key="row:${id}" class="kxed-table-row">
      <td data-pin="start" class="kxed-table-cell" style="width:44px;min-width:44px"><input type="checkbox" name="sel" value="${id}"></td>
      <td data-pin="start" class="kxed-table-cell" style="width:120px;min-width:120px"><span class="kxed-mono" data-livecell-copy="evt_${id}">evt_${id}</span></td>
      <td class="kxed-table-cell"><time data-livecell-local-time="datetime" data-livecell-tz="Asia/Dubai" datetime="${ts}">2026-12-11 20:10:${sec} UTC</time><time data-livecell-local-time="relative" datetime="${ts}">刚刚</time></td>
      <td class="kxed-table-cell"><span class="kxed-badge">Employee</span><span>emp_${i % 10}@gw-hub</span></td>
      <td class="kxed-table-cell"><span class="kxed-badge">authz_decision</span></td>
      <td class="kxed-table-cell"><span class="kxed-badge">允许</span></td>
      <td class="kxed-table-cell" style="min-width:260px"><code>gw::Admin::AuditLog::${id}</code></td>
      <td data-pin="end" class="kxed-table-cell" style="width:120px;min-width:120px"><div class="kxed-menu" x-data="kxedMenu" data-livecell-key="menu:row-${id}"><button type="button" x-on:click="toggle">更多</button><div class="kxed-menu-panel" x-show="open" x-cloak><button type="button">详情</button></div></div></td>
    </tr>`
  }).join('')
  return `<div id="lc-main" data-livecell-page="${pageId}" data-livecell-connection="c2" data-livecell-csrf="t2" data-livecell-revision="2" data-livecell-endpoint="/_livecell">
    <div class="kxed-panel" data-kxed-title="审计日志">${buildSidebar('/admin/audit-logs')}
      <main class="kxed-panel-content"><div class="kxed-panel-content-inner">
        <header class="kxed-panel-header"><h1 class="kxed-panel-heading">审计日志</h1></header>
        <section class="kxed-card"><div id="audit-scroll" class="kxed-table-scroll" style="width:680px;overflow-x:auto" x-data="kxedScrollShadow()" x-on:scroll.passive="sync($el)" x-on:resize.window="sync($el)" x-bind:data-shadow-start="start" x-bind:data-shadow-end="end">
          <table id="audit-table" class="kxed-table" data-livecell-key="table:audit-logs">
            <thead><tr>
              <th id="h-s1" data-pin="start" style="width:44px;min-width:44px"><input type="checkbox" class="kxed-table-select-all"></th>
              <th id="h-s2" data-pin="start" style="width:120px;min-width:120px">事件 ID</th>
              <th>时间</th><th>操作者</th><th>动作</th><th>结果</th><th style="min-width:260px">资源</th>
              <th id="h-e1" data-pin="end" style="width:120px;min-width:120px">操作</th>
            </tr></thead>
            <tbody>${rows}</tbody>
          </table>
        </div></section>
      </div></main>
    </div>
    <script type="application/json" data-livecell-store data-livecell-key="lc-store">{}</script></div>`
}

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 30_000)

afterAll(async () => {
  await browser?.close()
})

it('切到 audit-logs 页时不触发强制同步回流、morph 钩子保持快速，固定列偏移与本地时间正确', async () => {
  const auditHtml = buildAuditPage('audit-25', 25)
  const response = {
    version: 1,
    page: 'audit-25',
    connection: 'c2',
    csrf: 't2',
    revision: 2,
    event_id: '',
    assets: [],
    dispatches: [],
    effects: [
      { kind: 'morph', target: 'main', html: auditHtml },
      { kind: 'navigate', url: '/admin/audit-logs' },
    ],
  }
  const { page, failures, close } = await openPage(browser, buildFeaturesPage('feat-1'), {
    head: '<link rel="stylesheet" href="/all.css">',
    files: {
      '/all.css': { type: 'text/css', body: combinedCss },
      '/_livecell': { type: 'text/event-stream', body: '' },
    },
    viewport: { width: 1440, height: 900 },
    init: () => {
      Object.assign(window, { WebSocket: undefined })
      ;(window as ProbeWindow).__perf = { slowReads: [], morphMs: 0, updatedHookMs: 0 }
    },
  })
  try {
    await page.route('http://kxed.test/_livecell', (route) => {
      const parsed = JSON.parse(route.request().postData() ?? '{}') as { event_id?: string }
      return route.fulfill({
        contentType: 'application/json',
        body: JSON.stringify({ ...response, event_id: parsed.event_id ?? 'e1' }),
      })
    })
    await page.evaluate(() => {
      const hooks = window.kxedHooks
      const origMorph = hooks.morph.bind(hooks)
      hooks.morph = function (...args) {
        const t0 = performance.now()
        const out = origMorph(...args)
        ;(window as ProbeWindow).__perf.morphMs = performance.now() - t0
        return out
      }
      const origEmit = hooks.emit.bind(hooks)
      hooks.emit = function (name, detail) {
        const t0 = performance.now()
        const out = origEmit(name, detail)
        if (name === 'morph.updated') (window as ProbeWindow).__perf.updatedHookMs += performance.now() - t0
        return out
      }
      const descriptor = window.defined(Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'offsetWidth'))
      const origOffsetWidth = window.defined(Reflect.get(descriptor, 'get'))
      Object.defineProperty(HTMLElement.prototype, 'offsetWidth', {
        configurable: true,
        get() {
          const t0 = performance.now()
          const v = Reflect.apply(origOffsetWidth, this, []) as number
          const dt = performance.now() - t0
          if (dt >= 2) (window as ProbeWindow).__perf.slowReads.push({ prop: 'offsetWidth', dt })
          return v
        },
      })
    })

    await page.evaluate(() => window.$kxed.navigate('/admin/audit-logs'))
    await nextFrame(page)
    await nextFrame(page)

    const metrics = await page.evaluate(() => {
      const h1 = document.getElementById('h-s1')
      const h2 = document.getElementById('h-s2')
      const he = document.getElementById('h-e1')
      const firstTime = document.querySelector('time[data-livecell-local-time="datetime"]')
      return {
        perf: (window as ProbeWindow).__perf,
        rows: document.querySelectorAll('#audit-table tbody tr').length,
        hs1Offset: h1?.style.getPropertyValue('--kxed-pin-offset').trim(),
        hs2Offset: h2?.style.getPropertyValue('--kxed-pin-offset').trim(),
        hs2Edge: h2?.getAttribute('data-pin-edge'),
        he1Offset: he?.style.getPropertyValue('--kxed-pin-offset').trim(),
        he1Edge: he?.getAttribute('data-pin-edge'),
        shadowEnd: document.getElementById('audit-scroll')?.getAttribute('data-shadow-end') ?? null,
        localizedTime: firstTime?.textContent ?? '',
      }
    })

    expect(metrics.rows).toBe(25)
    expect(metrics.perf.slowReads, '导航 morph 不触发慢的同步 offsetWidth 回流').toStrictEqual([])
    expect(metrics.perf.updatedHookMs < 25, `morph.updated 钩子耗时 ${metrics.perf.updatedHookMs.toFixed(2)}ms`).toBeTruthy()
    expect(metrics.hs1Offset).toBe('')
    expect(Number.parseInt(defined(metrics.hs2Offset, '第二个固定列偏移'), 10) >= 40, `第二个固定列偏移应 >= 40px，实际 ${metrics.hs2Offset}`).toBeTruthy()
    expect(metrics.hs2Edge).toBe('start')
    expect(metrics.he1Offset).toBe('')
    expect(metrics.he1Edge).toBe('end')
    expect(metrics.shadowEnd).toBe('true')
    expect(metrics.localizedTime).toBe('2026-12-12 00:10:00')
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

it('切到 100 行、带 500 个零包装 tooltip 与 kxedScrollShadow 的 audit-logs 页时不触发强制回流，也不写用不到的操作列宽自定义属性', async () => {
  const tip = (raw: string, inner: string) => `<span class="kxed-tooltip-target" data-kxed-tooltip-text="${raw}">${inner}</span>`
  const rows = Array.from({ length: 100 }, (_, i) => {
    const id = 9000 - i
    const sec = String(i % 60).padStart(2, '0')
    const ts = `2026-12-11T20:10:${sec}.123Z`
    return `<tr data-livecell-key="row:${id}" class="kxed-table-row">
      <td class="kxed-table-cell"><time data-livecell-local-time="datetime-ms" data-livecell-tz="Asia/Dubai" datetime="${ts}">2026-12-11 20:10:${sec}.123</time></td>
      <td class="kxed-table-cell"><span class="kxed-badge" data-kxed-tooltip-text="entity">实体变更</span></td>
      <td class="kxed-table-cell">${tip('Employee', '员工')}</td>
      <td class="kxed-table-cell"><span class="kxed-badge" data-kxed-tooltip-text="update">更新</span></td>
      <td class="kxed-table-cell">${tip(`Employee::${id}`, `员工 #${id}`)}</td>
      <td class="kxed-table-cell">${tip(`emp:${i % 10}`, `管理员 ${i % 10}`)}</td>
      <td data-pin="end" class="kxed-table-cell kxed-table-fixed-end kxed-table-fixed-end-edge" style="width:96px;min-width:96px"><div class="kxed-table-row-actions"><a href="/admin/audit-logs/${id}" data-livecell-navigate>查看</a></div></td>
    </tr>`
  }).join('')
  const audit100 = `<div id="lc-main" data-livecell-page="audit-100" data-livecell-connection="c3" data-livecell-csrf="t3" data-livecell-revision="2" data-livecell-endpoint="/_livecell">
    <div class="kxed-panel" data-kxed-title="审计日志">${buildSidebar('/admin/audit-logs')}
      <main class="kxed-panel-content"><div id="audit-scroll-100" class="kxed-table-scroll" style="width:680px;overflow-x:auto" x-data="kxedScrollShadow()" x-on:scroll.passive="sync($el)" x-on:resize.window="sync($el)" x-bind:data-shadow-start="start" x-bind:data-shadow-end="end" x-bind:style="actions">
        <table id="audit-table-100" class="kxed-table" data-livecell-key="table:audit-logs-100">
          <thead><tr><th>时间</th><th>类型</th><th>对象</th><th>动作</th><th>记录</th><th>操作者</th><th data-pin="end" data-kxed-table-actions style="width:96px;min-width:96px">操作</th></tr></thead>
          <tbody>${rows}</tbody>
        </table>
      </div></main>
    </div>
    <script type="application/json" data-livecell-store data-livecell-key="lc-store">{}</script></div>`
  const response = {
    version: 1,
    page: 'audit-100',
    connection: 'c3',
    csrf: 't3',
    revision: 2,
    event_id: '',
    assets: [],
    dispatches: [],
    effects: [
      { kind: 'morph', target: 'main', html: audit100 },
      { kind: 'navigate', url: '/admin/audit-logs?per_page=100' },
    ],
  }
  const { page, failures, close } = await openPage(browser, buildFeaturesPage('feat-100'), {
    head: '<link rel="stylesheet" href="/all.css">',
    files: { '/all.css': { type: 'text/css', body: combinedCss }, '/_livecell': { type: 'text/event-stream', body: '' } },
    viewport: { width: 1440, height: 900 },
    init: () => {
      Object.assign(window, { WebSocket: undefined })
      ;(window as ProbeWindow).__slowGcr = []
    },
  })
  try {
    await page.route('http://kxed.test/_livecell', (route) => {
      const parsed = JSON.parse(route.request().postData() ?? '{}') as { event_id?: string }
      return route.fulfill({ contentType: 'application/json', body: JSON.stringify({ ...response, event_id: parsed.event_id ?? 'e2' }) })
    })
    await page.evaluate(() => {
      const origGcr = Reflect.get(Element.prototype, 'getBoundingClientRect')
      Element.prototype.getBoundingClientRect = function () {
        const t0 = performance.now()
        const rect = origGcr.call(this)
        const dt = performance.now() - t0
        if (dt >= 2) (window as ProbeWindow).__slowGcr.push({ tag: this.tagName, dt })
        return rect
      }
    })
    await page.evaluate(() => window.$kxed.navigate('/admin/audit-logs?per_page=100'))
    await nextFrame(page)
    await nextFrame(page)
    const info = await page.evaluate(() => ({
      rows: document.querySelectorAll('#audit-table-100 tbody tr').length,
      slowGcr: (window as ProbeWindow).__slowGcr,
      actionsWidth: document.getElementById('audit-scroll-100')?.style.getPropertyValue('--kxed-table-actions-width').trim(),
      shadowEnd: document.getElementById('audit-scroll-100')?.getAttribute('data-shadow-end'),
    }))
    expect(info.rows).toBe(100)
    expect(info.slowGcr, '切到 100 行时不触发慢的同步 getBoundingClientRect 回流').toStrictEqual([])
    expect(info.actionsWidth, '没有别的尾部固定列时，不在 .kxed-table-scroll 上写可继承的 --kxed-table-actions-width').toBe('')
    expect(info.shadowEnd).toBe('true')
    expect(await failures()).toStrictEqual([])
  } finally {
    await close()
  }
})

it('auditJsonFrame 惰性计算字符串字节数时，超过 MAX_RESPONSE_BYTES 的载荷仍被拒绝', () => {
  const safeHtml = '<div>' + 'a'.repeat(200_000) + '</div>'
  expect(() => auditJsonFrame({ html: safeHtml, count: 1 })).not.toThrow()
  const oversized = 'x'.repeat(MAX_RESPONSE_BYTES + 1)
  expect(() => auditJsonFrame({ html: oversized })).toThrow(LivecellResponseError)
})
