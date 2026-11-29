import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../assets/', import.meta.url))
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
    head: '<link rel="stylesheet" href="/tokens.css"><link rel="stylesheet" href="/island.css"><link rel="stylesheet" href="/chart.css"><link rel="stylesheet" href="/heatmap-overlay.css">',
    application: '<script defer src="/vendor/echarts.min.js"></script><script defer src="/echarts-driver.js"></script><script defer src="/heatmap-overlay.js"></script>',
    files: {
      '/tokens.css': { type: 'text/css', body: asset('tokens.css') },
      '/island.css': { type: 'text/css', body: asset('island.css') },
      '/chart.css': { type: 'text/css', body: asset('chart.css') },
      '/heatmap-overlay.css': { type: 'text/css', body: asset('heatmap-overlay.css') },
      '/vendor/echarts.min.js': { type: 'text/javascript', body: asset('vendor/echarts.min.js') },
      '/echarts-driver.js': { type: 'text/javascript', body: asset('echarts-driver.js') },
      '/heatmap-overlay.js': { type: 'text/javascript', body: asset('heatmap-overlay.js') },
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
      }
    })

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
