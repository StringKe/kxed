import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, test } from 'vite-plus/test'
import { bundle, launchBrowser, nextFrame, openPage } from '#tests/real-browser'

const asset = (name) => readFileSync(ASSETS + name, 'utf8')

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

function chartIsland(id, hash, payload, events = '[]') {
  return `<div class="kxed-chart" role="img" aria-label="${payload.ariaLabel || 'Chart'}"><div class="kxed-island" style="--kxed-island-height:280px" data-livecell-key="island:${id}" data-livecell-island-id="${id}" data-livecell-island-kind="kxed.echarts" data-livecell-island-hash="${hash}" data-livecell-island-events="${events}"><script type="application/json" data-livecell-island-payload="">${JSON.stringify(payload)}</script><div class="kxed-island-mount" data-livecell-key="island-mount:${id}" data-livecell-ignore=""></div></div></div>`
}

function overlayIsland(id, hash, payload) {
  return `<div class="kxed-island" data-livecell-key="island:${id}" data-livecell-island-id="${id}" data-livecell-island-kind="kxed.heatmap-overlay" data-livecell-island-hash="${hash}"><script type="application/json" data-livecell-island-payload="">${JSON.stringify(payload)}</script><div class="kxed-island-mount" data-livecell-key="island-mount:${id}" data-livecell-ignore=""></div></div>`
}

test('real Chromium renders ECharts 6.1 and HeatmapOverlay under strict CSP with dark theme switch', async () => {
  const barPayload = {
    option: {
      tooltip: { trigger: 'axis' },
      xAxis: { type: 'category', data: ['Jan', 'Feb', 'Mar'] },
      yAxis: { type: 'value' },
      series: [{ type: 'bar', name: 'Revenue', data: [120, 200, 150], itemStyle: { color: 'var(--kxed-primary)' } }],
    },
    meta: {},
    renderer: 'canvas',
    theme: 'auto',
    ariaLabel: 'Bar chart: Revenue',
    events: {},
  }
  const gaugePayload = {
    option: {
      series: [{ type: 'gauge', min: 0, max: 100, startAngle: 180, endAngle: 0, progress: { show: true }, data: [{ value: 68, name: 'SLA' }] }],
    },
    meta: { gaugeUnit: '%' },
    renderer: 'canvas',
    theme: 'auto',
    ariaLabel: 'SLA: 68%',
    events: {},
  }
  const overlayPayload = {
    mode: 'click',
    viewportWidth: 1280,
    viewportHeight: 720,
    palette: 'thermal',
    radius: 22,
    opacity: 0.85,
    showControls: true,
    foldY: 540,
    backdrop: { kind: 'blank' },
    points: [
      { x: 320, y: 180, count: 48, label: 'Hero CTA' },
      { x: 640, y: 360, count: 22, label: 'Pricing' },
    ],
    segments: [],
  }

  const body = `<main id="lc-page-a" data-livecell-page="page-a" data-livecell-endpoint="/_livecell" data-livecell-connection="c1" data-livecell-csrf="t1" data-livecell-revision="0" style="width:960px">${chartIsland('bar-1', 'h-bar-1', barPayload)}${chartIsland('gauge-1', 'h-gauge-1', gaugePayload)}${overlayIsland('heat-1', 'h-heat-1', overlayPayload)}</main>`

  const opened = await openPage(browser, body, {
    init: () => {
      window.WebSocket = undefined
    },
    head: '<link rel="stylesheet" href="/tokens.css"><link rel="stylesheet" href="/tokens-components.css"><link rel="stylesheet" href="/color.css"><link rel="stylesheet" href="/island.css"><link rel="stylesheet" href="/chart.css"><link rel="stylesheet" href="/heatmap-overlay.css">',
    application: '<script defer src="/vendor/echarts.min.js"></script><script defer src="/echarts-driver.js"></script><script defer src="/heatmap-overlay.js"></script>',
    files: {
      '/tokens.css': { type: 'text/css', body: asset('tokens.css') },
      '/tokens-components.css': { type: 'text/css', body: asset('tokens-components.css') },
      '/color.css': { type: 'text/css', body: asset('color.css') },
      '/island.css': { type: 'text/css', body: asset('island.css') },
      '/chart.css': { type: 'text/css', body: asset('chart.css') },
      '/heatmap-overlay.css': { type: 'text/css', body: asset('heatmap-overlay.css') },
      '/vendor/echarts.min.js': { type: 'text/javascript', body: asset('vendor/echarts.min.js') },
      '/echarts-driver.js': { type: 'text/javascript', body: await bundle('src/entries/echarts-driver.ts') },
      '/heatmap-overlay.js': { type: 'text/javascript', body: await bundle('src/entries/heatmap-overlay.ts') },
      '/_livecell': { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['get', 'post'] }) },
    },
  })

  try {
    const { page } = opened
    await page.waitForFunction(() => document.querySelectorAll('.kxed-chart-canvas canvas').length === 2)
    await page.waitForFunction(() => document.querySelector('.kxed-heatmap-canvas') !== null)
    await nextFrame(page)

    const initial = await page.evaluate(() => {
      const canvases = Array.from(document.querySelectorAll('.kxed-chart-canvas canvas'))
      const heatCanvas = document.querySelector('.kxed-heatmap-canvas')
      const heatCtx = heatCanvas.getContext('2d')
      const pixels = heatCtx.getImageData(0, 0, heatCanvas.width, heatCanvas.height).data
      let nonTransparent = 0
      for (let i = 3; i < pixels.length; i += 4) if (pixels[i] > 0) nonTransparent += 1
      return {
        echartsVersion: window.echarts?.version || '',
        chartCanvasCount: canvases.length,
        chartWidths: canvases.map((c) => Math.round(c.getBoundingClientRect().width)),
        chartHeights: canvases.map((c) => Math.round(c.getBoundingClientRect().height)),
        heatWidth: heatCanvas.width,
        heatHeight: heatCanvas.height,
        heatPaintedPixels: nonTransparent,
        heatMeta: document.querySelector('.kxed-heatmap-meta')?.textContent || '',
        hosts: Array.from(document.querySelectorAll('.kxed-chart-canvas'), (host) => [host.getAttribute('aria-hidden'), host.getAttribute('role'), host.getAttribute('aria-label')]),
      }
    })

    assert.deepEqual(initial.hosts, [
      ['true', null, null],
      ['true', null, null],
    ])

    assert.equal(initial.echartsVersion, '6.1.0')
    assert.equal(initial.chartCanvasCount, 2)
    assert.ok(
      initial.chartWidths.every((w) => w >= 300),
      `unexpected widths: ${initial.chartWidths}`,
    )
    assert.ok(
      initial.chartHeights.every((h) => h >= 200),
      `unexpected heights: ${initial.chartHeights}`,
    )
    assert.equal(initial.heatWidth, 1280)
    assert.equal(initial.heatHeight, 720)
    assert.ok(initial.heatPaintedPixels > 100, 'heatmap canvas should paint visible hotspot pixels')
    assert.equal(initial.heatMeta, '1280x720 · click (2)')

    await page.evaluate(() => document.documentElement.setAttribute('data-kxed-theme', 'dark'))
    await nextFrame(page)
    await nextFrame(page)
    const afterDark = await page.evaluate(() => document.querySelectorAll('.kxed-chart-canvas canvas').length)
    assert.equal(afterDark, 2)

    await page.click('.kxed-heatmap-controls input[type="checkbox"]')
    const hiddenAfterToggle = await page.evaluate(() => document.querySelector('.kxed-heatmap-canvas').style.opacity)
    assert.equal(hiddenAfterToggle, '0')

    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('heatmap slider pointer capture/cancel cleanup, Home/End keys, tooltip edge clamping, reach theme redraw, and echarts system theme + cached color probe', async () => {
  const barPayload = {
    option: {
      xAxis: { type: 'category', data: ['A', 'B'] },
      yAxis: { type: 'value' },
      series: [
        {
          type: 'bar',
          name: 'Direct',
          data: [10, 20],
          itemStyle: { color: 'var(--kxed-violet-6)' },
        },
        {
          type: 'bar',
          name: 'Complex',
          data: [5, 15],
          itemStyle: { color: 'var(--kxed-primary)' },
        },
      ],
    },
    meta: {},
    renderer: 'canvas',
    theme: 'auto',
    ariaLabel: 'System theme chart',
    events: {},
  }
  const clickPayload = {
    mode: 'click',
    viewportWidth: 320,
    viewportHeight: 200,
    palette: 'thermal',
    radius: 24,
    opacity: 0.85,
    showControls: true,
    backdrop: { kind: 'blank' },
    points: [{ x: 310, y: 190, count: 99, label: 'Corner hotspot edge' }],
    segments: [],
  }
  const reachPayload = {
    mode: 'reach',
    viewportWidth: 320,
    viewportHeight: 200,
    opacity: 1,
    showControls: false,
    foldY: 120,
    backdrop: { kind: 'blank' },
    points: [],
    segments: [{ fromY: 0, toY: 120, rate: 82.5, label: 'Above fold' }],
  }

  const body = `<main id="lc-page-b" data-livecell-page="page-b" data-livecell-endpoint="/_livecell" data-livecell-connection="c2" data-livecell-csrf="t2" data-livecell-revision="0" style="width:320px">${chartIsland('bar-sys', 'h-bar-sys', barPayload)}${overlayIsland('heat-click', 'h-heat-click', clickPayload)}${overlayIsland('heat-reach', 'h-heat-reach', reachPayload)}</main>`

  const opened = await openPage(browser, body, {
    init: () => {
      window.WebSocket = undefined
      window.__schemeListeners = []
      window.__darkMatches = false
      const origMatchMedia = window.matchMedia.bind(window)
      window.matchMedia = (query) => {
        if (query === '(prefers-color-scheme: dark)') {
          return {
            media: query,
            get matches() {
              return window.__darkMatches
            },
            addEventListener(type, fn) {
              if (type === 'change') window.__schemeListeners.push(fn)
            },
            removeEventListener(type, fn) {
              if (type === 'change') window.__schemeListeners = window.__schemeListeners.filter((item) => item !== fn)
            },
          }
        }
        return origMatchMedia(query)
      }
      window.__triggerSchemeChange = (dark) => {
        window.__darkMatches = dark
        for (const fn of window.__schemeListeners.slice()) fn({ matches: dark })
      }
    },
    head: '<link rel="stylesheet" href="/tokens.css"><link rel="stylesheet" href="/tokens-components.css"><link rel="stylesheet" href="/color.css"><link rel="stylesheet" href="/island.css"><link rel="stylesheet" href="/chart.css"><link rel="stylesheet" href="/heatmap-overlay.css">',
    application: '<script defer src="/vendor/echarts.min.js"></script><script defer src="/echarts-driver.js"></script><script defer src="/heatmap-overlay.js"></script>',
    files: {
      '/tokens.css': { type: 'text/css', body: asset('tokens.css') },
      '/tokens-components.css': { type: 'text/css', body: asset('tokens-components.css') },
      '/color.css': { type: 'text/css', body: asset('color.css') },
      '/island.css': { type: 'text/css', body: asset('island.css') },
      '/chart.css': { type: 'text/css', body: asset('chart.css') },
      '/heatmap-overlay.css': { type: 'text/css', body: asset('heatmap-overlay.css') },
      '/vendor/echarts.min.js': { type: 'text/javascript', body: asset('vendor/echarts.min.js') },
      '/echarts-driver.js': { type: 'text/javascript', body: await bundle('src/entries/echarts-driver.ts') },
      '/heatmap-overlay.js': { type: 'text/javascript', body: await bundle('src/entries/heatmap-overlay.ts') },
      '/_livecell': { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['get', 'post'] }) },
    },
  })

  try {
    const { page } = opened
    await page.waitForFunction(() => document.querySelectorAll('.kxed-chart-canvas canvas').length === 1)
    await page.waitForFunction(() => document.querySelectorAll('.kxed-heatmap-canvas').length === 2)
    await nextFrame(page)

    // 1) Heatmap Home/End keys + aria-valuetext + pointercancel cleanup
    const sliderCheck = await page.evaluate(() => {
      const track = document.querySelector('[data-livecell-island-id="heat-click"] .kxed-heatmap-slider')
      const initialText = track.getAttribute('aria-valuetext')
      track.dispatchEvent(new KeyboardEvent('keydown', { key: 'Home', bubbles: true, cancelable: true }))
      const afterHome = [track.getAttribute('aria-valuenow'), track.getAttribute('aria-valuetext')]
      track.dispatchEvent(new KeyboardEvent('keydown', { key: 'End', bubbles: true, cancelable: true }))
      const afterEnd = [track.getAttribute('aria-valuenow'), track.getAttribute('aria-valuetext')]

      let capturedId = null
      track.setPointerCapture = (id) => {
        capturedId = id
      }
      const rect = track.getBoundingClientRect()
      track.dispatchEvent(new PointerEvent('pointerdown', { button: 0, pointerId: 7, clientX: rect.left + rect.width * 0.5, bubbles: true, cancelable: true }))
      const midVal = track.getAttribute('aria-valuenow')
      window.dispatchEvent(new PointerEvent('pointercancel', { pointerId: 7 }))
      window.dispatchEvent(new PointerEvent('pointermove', { pointerId: 7, clientX: rect.left }))
      const afterCancelMove = track.getAttribute('aria-valuenow')
      return { initialText, afterHome, afterEnd, capturedId, midVal, afterCancelMove }
    })
    assert.equal(sliderCheck.initialText, '85%')
    assert.deepEqual(sliderCheck.afterHome, ['10', '10%'])
    assert.deepEqual(sliderCheck.afterEnd, ['100', '100%'])
    assert.equal(sliderCheck.capturedId, 7)
    assert.equal(sliderCheck.afterCancelMove, sliderCheck.midVal, 'pointermove after pointercancel must not change opacity')

    // 2) Heatmap tooltip clamps inside 320x200 container on corner hotspot
    const tooltipBounds = await page.evaluate(() => {
      const viewport = document.querySelector('[data-livecell-island-id="heat-click"] .kxed-heatmap-viewport')
      const tooltip = viewport.querySelector('.kxed-heatmap-tooltip')
      const rect = viewport.getBoundingClientRect()
      viewport.dispatchEvent(new MouseEvent('mousemove', { clientX: rect.left + 310, clientY: rect.top + 190, bubbles: true }))
      const left = parseFloat(tooltip.style.left)
      const top = parseFloat(tooltip.style.top)
      return {
        hidden: tooltip.hidden,
        left,
        top,
        rightEdge: left + tooltip.offsetWidth,
        bottomEdge: top + tooltip.offsetHeight,
        viewportWidth: viewport.clientWidth,
        viewportHeight: viewport.clientHeight,
      }
    })
    assert.equal(tooltipBounds.hidden, false)
    assert.ok(tooltipBounds.left >= 8 && tooltipBounds.rightEdge <= tooltipBounds.viewportWidth, `tooltip overflowed X: ${JSON.stringify(tooltipBounds)}`)
    assert.ok(tooltipBounds.top >= 8 && tooltipBounds.bottomEdge <= tooltipBounds.viewportHeight, `tooltip overflowed Y: ${JSON.stringify(tooltipBounds)}`)

    // 3) Reach mode redraws with theme colors when data-kxed-theme switches to dark
    const reachDiff = await page.evaluate(async () => {
      const canvas = document.querySelector('[data-livecell-island-id="heat-reach"] .kxed-heatmap-canvas')
      const before = canvas.toDataURL()
      document.documentElement.setAttribute('data-kxed-theme', 'dark')
      await new Promise((r) => setTimeout(r, 30))
      const after = canvas.toDataURL()
      document.documentElement.setAttribute('data-kxed-theme', 'system')
      await new Promise((r) => setTimeout(r, 30))
      return { changed: before !== after }
    })
    assert.equal(reachDiff.changed, true, 'reach canvas should redraw when theme changes')

    // 4) ECharts responds to matchMedia('(prefers-color-scheme: dark)') change and avoids repeated probe DOM churn
    const echartsCheck = await page.evaluate(async () => {
      const mount = document.querySelector('[data-livecell-island-id="bar-sys"] .kxed-island-mount')
      let spanMutations = 0
      const mo = new MutationObserver((records) => {
        for (const rec of records) {
          for (const node of [...rec.addedNodes, ...rec.removedNodes]) {
            if (node instanceof HTMLSpanElement) spanMutations += 1
          }
        }
      })
      mo.observe(mount, { childList: true, subtree: true })

      const origInit = window.echarts.init
      const themes = []
      window.echarts.init = function (el, theme, opts) {
        themes.push(theme || 'light')
        return origInit.call(this, el, theme, opts)
      }
      window.__triggerSchemeChange(true)
      await new Promise((r) => setTimeout(r, 30))
      const afterDark = themes.slice()
      window.__triggerSchemeChange(false)
      await new Promise((r) => setTimeout(r, 30))
      const afterLight = themes.slice(afterDark.length)
      mo.disconnect()
      window.echarts.init = origInit
      return { afterDark, afterLight, spanMutations, activeSchemeListeners: window.__schemeListeners.length }
    })
    assert.ok(echartsCheck.afterDark.length >= 1 && echartsCheck.afterDark.every((t) => t === 'dark'), `expected dark redraws: ${JSON.stringify(echartsCheck.afterDark)}`)
    assert.ok(echartsCheck.afterLight.length >= 1 && echartsCheck.afterLight.every((t) => t === 'light'), `expected light redraws: ${JSON.stringify(echartsCheck.afterLight)}`)
    assert.equal(echartsCheck.spanMutations, 0, 'repeated renders should reuse cached probe without DOM span churn')
    assert.ok(echartsCheck.activeSchemeListeners >= 2, 'both echarts and heatmap subscribe to prefers-color-scheme')

    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})

test('heatmap reach labels and fold line follow light, dark and system color schemes', async () => {
  const reach = {
    mode: 'reach',
    viewportWidth: 320,
    viewportHeight: 200,
    showControls: false,
    foldY: 120,
    backdrop: { kind: 'blank' },
    segments: [{ fromY: 0, toY: 20, rate: 82.5 }],
  }
  const styles = ['tokens.css', 'tokens-components.css', 'color.css', 'island.css', 'heatmap-overlay.css']
  const opened = await openPage(browser, `<main>${overlayIsland('heat', 'h-heat', reach)}</main>`, {
    head: styles.map((name) => `<link rel="stylesheet" href="/${name}">`).join(''),
    application: '<script defer src="/heatmap-overlay.js"></script>',
    files: {
      ...Object.fromEntries(styles.map((name) => [`/${name}`, { type: 'text/css', body: asset(name) }])),
      '/heatmap-overlay.js': { type: 'text/javascript', body: await bundle('src/entries/heatmap-overlay.ts') },
    },
  })

  try {
    const { page } = opened
    // 折线取虚线实段上的一个像素；文字取 "Fold 120px" 区域里任一不透明像素。
    const colors = () =>
      page.evaluate(() => {
        const copy = Object.assign(document.createElement('canvas'), { width: 320, height: 200 })
        const ctx = copy.getContext('2d', { willReadFrequently: true })
        ctx.drawImage(document.querySelector('.kxed-heatmap-canvas'), 0, 0)
        const label = ctx.getImageData(210, 100, 110, 16).data
        let text = null
        for (let i = 0; i < label.length && !text; i += 4) if (label[i + 3] === 255) text = Array.from(label.slice(i, i + 3))
        return { text, line: Array.from(ctx.getImageData(4, 120, 1, 1).data.slice(0, 3)) }
      })
    const light = { text: [0, 0, 0], line: [206, 212, 218] }
    const dark = { text: [201, 201, 201], line: [66, 66, 66] }
    const theme = (name) => page.evaluate((value) => document.documentElement.setAttribute('data-kxed-theme', value), name)
    const painted = (scheme) => expect.poll(colors).toEqual(scheme)

    await page.emulateMedia({ colorScheme: 'light' })
    await page.waitForSelector('.kxed-heatmap-canvas', { state: 'attached' })
    await painted(light)
    await theme('dark')
    await painted(dark)
    await theme('light')
    await painted(light)
    await theme('system')
    await painted(light)
    await page.emulateMedia({ colorScheme: 'dark' })
    await painted(dark)

    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
