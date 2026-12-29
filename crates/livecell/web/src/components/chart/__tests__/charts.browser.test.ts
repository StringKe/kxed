import { readFileSync } from 'node:fs'
import type * as Echarts from 'echarts'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { bundle, launchBrowser, nextFrame, openPage } from '#tests/real-browser'

type ChartWindow = typeof window & { echarts?: { version: string; init: typeof Echarts.init } }
type SchemeListener = (event: { matches: boolean }) => void
type SchemeWindow = typeof window & { __schemeListeners: SchemeListener[]; __darkMatches: boolean; __triggerSchemeChange: (dark: boolean) => void }

const asset = (name: string) => readFileSync(ASSETS + name, 'utf8')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

function chartIsland(id: string, hash: string, payload: { ariaLabel?: string }, events = '[]') {
  return `<div class="kxed-chart" role="img" aria-label="${payload.ariaLabel ?? 'Chart'}"><div class="kxed-island" style="--kxed-island-height:280px" data-livecell-key="island:${id}" data-livecell-island-id="${id}" data-livecell-island-kind="kxed.echarts" data-livecell-island-hash="${hash}" data-livecell-island-events="${events}"><script type="application/json" data-livecell-island-payload="">${JSON.stringify(payload)}</script><div class="kxed-island-mount" data-livecell-key="island-mount:${id}" data-livecell-ignore=""></div></div></div>`
}

function overlayIsland(id: string, hash: string, payload: object) {
  return `<div class="kxed-island" data-livecell-key="island:${id}" data-livecell-island-id="${id}" data-livecell-island-kind="kxed.heatmap-overlay" data-livecell-island-hash="${hash}"><script type="application/json" data-livecell-island-payload="">${JSON.stringify(payload)}</script><div class="kxed-island-mount" data-livecell-key="island-mount:${id}" data-livecell-ignore=""></div></div>`
}

it('严格 CSP 下真实 Chromium 能渲染 ECharts 6.1 与 HeatmapOverlay，切换深色主题后仍在', async () => {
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
      Reflect.set(window, 'WebSocket', undefined)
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
      const canvases = Array.from(document.querySelectorAll<HTMLElement>('.kxed-chart-canvas canvas'))
      const heatCanvas = window.element<HTMLCanvasElement>('.kxed-heatmap-canvas')
      const heatCtx = window.defined(heatCanvas.getContext('2d'))
      const pixels = heatCtx.getImageData(0, 0, heatCanvas.width, heatCanvas.height).data
      let nonTransparent = 0
      for (let i = 3; i < pixels.length; i += 4) if (pixels[i] > 0) nonTransparent += 1
      return {
        echartsVersion: (window as ChartWindow).echarts?.version ?? '',
        chartCanvasCount: canvases.length,
        chartWidths: canvases.map((c) => Math.round(c.getBoundingClientRect().width)),
        chartHeights: canvases.map((c) => Math.round(c.getBoundingClientRect().height)),
        heatWidth: heatCanvas.width,
        heatHeight: heatCanvas.height,
        heatPaintedPixels: nonTransparent,
        heatMeta: document.querySelector('.kxed-heatmap-meta')?.textContent ?? '',
        hosts: Array.from(document.querySelectorAll('.kxed-chart-canvas'), (host) => [host.getAttribute('aria-hidden'), host.getAttribute('role'), host.getAttribute('aria-label')]),
      }
    })

    expect(initial.hosts).toStrictEqual([
      ['true', null, null],
      ['true', null, null],
    ])

    expect(initial.echartsVersion).toBe('6.1.0')
    expect(initial.chartCanvasCount).toBe(2)
    expect(
      initial.chartWidths.every((w) => w >= 300),
      `宽度不符：${initial.chartWidths.join()}`,
    ).toBeTruthy()
    expect(
      initial.chartHeights.every((h) => h >= 200),
      `高度不符：${initial.chartHeights.join()}`,
    ).toBeTruthy()
    expect(initial.heatWidth).toBe(1280)
    expect(initial.heatHeight).toBe(720)
    expect(initial.heatPaintedPixels > 100, '热力图画布应画出可见的热点像素').toBeTruthy()
    expect(initial.heatMeta).toBe('1280x720 · click (2)')

    await page.evaluate(() => document.documentElement.setAttribute('data-kxed-theme', 'dark'))
    await nextFrame(page)
    await nextFrame(page)
    const afterDark = await page.evaluate(() => document.querySelectorAll('.kxed-chart-canvas canvas').length)
    expect(afterDark).toBe(2)

    await page.click('.kxed-heatmap-controls input[type="checkbox"]')
    const hiddenAfterToggle = await page.evaluate(() => window.element('.kxed-heatmap-canvas').style.opacity)
    expect(hiddenAfterToggle).toBe('0')

    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('热力图滑杆释放指针捕获、响应 Home 与 End，提示框不越界，触达模式与 ECharts 随主题重画并复用取色探针', async () => {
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
      Reflect.set(window, 'WebSocket', undefined)
      const scheme = window as SchemeWindow
      scheme.__schemeListeners = []
      scheme.__darkMatches = false
      const origMatchMedia = window.matchMedia.bind(window)
      // 假的 MediaQueryList 只实现图表与热力图订阅配色用到的成员。
      Reflect.set(window, 'matchMedia', (query: string) => {
        if (query === '(prefers-color-scheme: dark)') {
          return {
            media: query,
            get matches() {
              return scheme.__darkMatches
            },
            addEventListener(type: string, fn: SchemeListener) {
              if (type === 'change') scheme.__schemeListeners.push(fn)
            },
            removeEventListener(type: string, fn: SchemeListener) {
              if (type === 'change') scheme.__schemeListeners = scheme.__schemeListeners.filter((item) => item !== fn)
            },
          }
        }
        return origMatchMedia(query)
      })
      scheme.__triggerSchemeChange = (dark) => {
        scheme.__darkMatches = dark
        for (const fn of scheme.__schemeListeners.slice()) fn({ matches: dark })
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
      const track = window.element('[data-livecell-island-id="heat-click"] .kxed-heatmap-slider')
      const initialText = track.getAttribute('aria-valuetext')
      track.dispatchEvent(new KeyboardEvent('keydown', { key: 'Home', bubbles: true, cancelable: true }))
      const afterHome = [track.getAttribute('aria-valuenow'), track.getAttribute('aria-valuetext')]
      track.dispatchEvent(new KeyboardEvent('keydown', { key: 'End', bubbles: true, cancelable: true }))
      const afterEnd = [track.getAttribute('aria-valuenow'), track.getAttribute('aria-valuetext')]

      let capturedId: number | null = null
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
    expect(sliderCheck.initialText).toBe('85%')
    expect(sliderCheck.afterHome).toStrictEqual(['10', '10%'])
    expect(sliderCheck.afterEnd).toStrictEqual(['100', '100%'])
    expect(sliderCheck.capturedId).toBe(7)
    expect(sliderCheck.afterCancelMove, 'pointercancel 之后的 pointermove 不能改透明度').toBe(sliderCheck.midVal)

    // 2) Heatmap tooltip clamps inside 320x200 container on corner hotspot
    const tooltipBounds = await page.evaluate(() => {
      const viewport = window.element('[data-livecell-island-id="heat-click"] .kxed-heatmap-viewport')
      const tooltip = window.element('.kxed-heatmap-tooltip', viewport)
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
    expect(tooltipBounds.hidden).toBe(false)
    expect(tooltipBounds.left >= 8 && tooltipBounds.rightEdge <= tooltipBounds.viewportWidth, `提示框横向越界：${JSON.stringify(tooltipBounds)}`).toBeTruthy()
    expect(tooltipBounds.top >= 8 && tooltipBounds.bottomEdge <= tooltipBounds.viewportHeight, `提示框纵向越界：${JSON.stringify(tooltipBounds)}`).toBeTruthy()

    // 3) Reach mode redraws with theme colors when data-kxed-theme switches to dark
    const reachDiff = await page.evaluate(async () => {
      const canvas = window.element<HTMLCanvasElement>('[data-livecell-island-id="heat-reach"] .kxed-heatmap-canvas')
      const before = canvas.toDataURL()
      document.documentElement.setAttribute('data-kxed-theme', 'dark')
      await new Promise((r) => setTimeout(r, 30))
      const after = canvas.toDataURL()
      document.documentElement.setAttribute('data-kxed-theme', 'system')
      await new Promise((r) => setTimeout(r, 30))
      return { changed: before !== after }
    })
    expect(reachDiff.changed, '主题变化时触达画布应重画').toBe(true)

    // 4) ECharts responds to matchMedia('(prefers-color-scheme: dark)') change and avoids repeated probe DOM churn
    const echartsCheck = await page.evaluate(async () => {
      const mount = window.element('[data-livecell-island-id="bar-sys"] .kxed-island-mount')
      let spanMutations = 0
      const mo = new MutationObserver((records) => {
        for (const rec of records) {
          for (const node of [...rec.addedNodes, ...rec.removedNodes]) {
            if (node instanceof HTMLSpanElement) spanMutations += 1
          }
        }
      })
      mo.observe(mount, { childList: true, subtree: true })

      const library = window.defined((window as ChartWindow).echarts)
      const origInit = library.init
      const themes: (string | object)[] = []
      library.init = function (this: unknown, el, theme, opts) {
        themes.push(theme ?? 'light')
        return origInit.call(this, el, theme, opts)
      }
      const scheme = window as SchemeWindow
      scheme.__triggerSchemeChange(true)
      await new Promise((r) => setTimeout(r, 30))
      const afterDark = themes.slice()
      scheme.__triggerSchemeChange(false)
      await new Promise((r) => setTimeout(r, 30))
      const afterLight = themes.slice(afterDark.length)
      mo.disconnect()
      library.init = origInit
      return { afterDark, afterLight, spanMutations, activeSchemeListeners: scheme.__schemeListeners.length }
    })
    expect(echartsCheck.afterDark.length >= 1 && echartsCheck.afterDark.every((t) => t === 'dark'), `应按深色重画：${JSON.stringify(echartsCheck.afterDark)}`).toBeTruthy()
    expect(echartsCheck.afterLight.length >= 1 && echartsCheck.afterLight.every((t) => t === 'light'), `应按浅色重画：${JSON.stringify(echartsCheck.afterLight)}`).toBeTruthy()
    expect(echartsCheck.spanMutations, '重复渲染应复用缓存的取色探针，不反复增删 span').toBe(0)
    expect(echartsCheck.activeSchemeListeners >= 2, 'ECharts 与热力图都订阅 prefers-color-scheme').toBeTruthy()

    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})

it('热力图触达模式的文字与首屏线跟随浅色、深色与系统配色', async () => {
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
        const ctx = window.defined(copy.getContext('2d', { willReadFrequently: true }))
        ctx.drawImage(window.element<HTMLCanvasElement>('.kxed-heatmap-canvas'), 0, 0)
        const label = ctx.getImageData(210, 100, 110, 16).data
        let text: number[] | null = null
        for (let i = 0; i < label.length && !text; i += 4) if (label[i + 3] === 255) text = Array.from(label.slice(i, i + 3))
        return { text, line: Array.from(ctx.getImageData(4, 120, 1, 1).data.slice(0, 3)) }
      })
    const light = { text: [0, 0, 0], line: [206, 212, 218] }
    const dark = { text: [201, 201, 201], line: [66, 66, 66] }
    const theme = (name: string) => page.evaluate((value) => document.documentElement.setAttribute('data-kxed-theme', value), name)
    const expectPainted = async (scheme: typeof light) => {
      await expect.poll(colors).toEqual(scheme)
    }

    await page.emulateMedia({ colorScheme: 'light' })
    await page.waitForSelector('.kxed-heatmap-canvas', { state: 'attached' })
    await expectPainted(light)
    await theme('dark')
    await expectPainted(dark)
    await theme('light')
    await expectPainted(light)
    await theme('system')
    await expectPainted(light)
    await page.emulateMedia({ colorScheme: 'dark' })
    await expectPainted(dark)

    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
