// Livecell ECharts 图表驱动：解析 CSS 设计令牌、跟随暗色主题、morph 保活增量更新并回传交互事件。
import type * as Echarts from 'echarts'
import type { KxedChartPayload, KxedIslandContext } from '#runtime/behavior/contract'
import { createColorResolver, detectDarkTheme } from './echarts-colors'
import { installIslandDriver } from './island-driver'

declare global {
  interface Window {
    echarts?: Pick<typeof Echarts, 'init'>
  }
}

type ColorResolver = ReturnType<typeof createColorResolver>
type Series = Record<string, unknown>

const DEFAULT_COLORS = [
  ['var(--kxed-primary)', '#1971c2'],
  ['var(--kxed-success)', '#15803d'],
  ['var(--kxed-warning)', '#b45309'],
  ['var(--kxed-info)', '#0b7285'],
  ['var(--kxed-danger)', '#e03131'],
  ['var(--kxed-violet-6)', '#7950f2'],
  ['var(--kxed-teal-6)', '#12b886'],
  ['var(--kxed-orange-6)', '#e8590c'],
]

function resolveOptionColors(resolver: ColorResolver, value: unknown): unknown {
  if (typeof value === 'string') return resolver.resolve(value)
  if (Array.isArray(value)) return value.map((item) => resolveOptionColors(resolver, item))
  if (!value || typeof value !== 'object') return value
  const out: Record<string, unknown> = {}
  for (const [key, child] of Object.entries(value)) {
    if (key === '__proto__' || key === 'constructor' || key === 'prototype') continue
    out[key] = resolveOptionColors(resolver, child)
  }
  return out
}

// JSON 里带不了函数，格式化函数按 meta 在这里补上。
function applyFormatters(option: Record<string, unknown>, meta: KxedChartPayload['meta'] | undefined) {
  if (!meta || typeof meta !== 'object') return option
  const series = Array.isArray(option.series) ? (option.series as Series[]) : null
  const { sankeyLabels, gaugeUnit, scatterBubbleMax } = meta
  if (sankeyLabels && series?.[0]) {
    series[0].label = Object.assign({}, series[0].label, {
      formatter: (p: { name: unknown }) => sankeyLabels[String(p.name)] || String(p.name),
    })
  }
  if (typeof gaugeUnit === 'string' && series?.[0]) {
    series[0].detail = Object.assign({}, series[0].detail, {
      formatter: (v: number) => Math.round(v * 100) / 100 + gaugeUnit,
    })
  }
  if (scatterBubbleMax && series) {
    const maxWeight = Math.max(1, Number(scatterBubbleMax) || 1)
    for (const item of series) {
      if (item?.type !== 'scatter') continue
      item.symbolSize = (v: unknown) => {
        const weight = Array.isArray(v) ? Number(v[2]) || 0 : 0
        return 6 + 14 * Math.min(1, Math.max(0, weight / maxWeight))
      }
    }
  }
  return option
}

function prepareOption(resolver: ColorResolver, payload: KxedChartPayload) {
  resolver.syncTheme(payload.theme)
  const option = resolveOptionColors(resolver, payload.option ?? {}) as Record<string, unknown>
  option.backgroundColor ||= 'transparent'
  option.color ||= DEFAULT_COLORS.map(([token, fallback]) => {
    const resolved = resolver.resolve(token)
    return resolved && !resolved.includes('var(') ? resolved : fallback
  })
  return applyFormatters(option, payload.meta)
}

function mountChart(el: HTMLElement, initialPayload: KxedChartPayload, context: KxedIslandContext) {
  const host = document.createElement('div')
  host.className = 'kxed-chart-canvas'
  if (initialPayload?.ariaLabel) {
    host.setAttribute('role', 'img')
    host.setAttribute('aria-label', String(initialPayload.ariaLabel))
  }
  el.replaceChildren(host)

  const colorResolver = createColorResolver(host, el)
  let payload = initialPayload ?? ({} as KxedChartPayload)
  let ctx = context
  let chart: Echarts.ECharts | null = null
  let dark = detectDarkTheme(payload.theme)
  let renderer = payload.renderer || 'canvas'
  let disposed = false
  let resizeTimer: ReturnType<typeof setTimeout> | undefined
  let retryTimer: ReturnType<typeof setTimeout> | undefined
  let retries = 0

  function bindEvents(target: Echarts.ECharts) {
    const events = payload.events ?? {}
    const { click, legendChange } = events
    target.off('click')
    if (click) {
      target.on('click', (p) => {
        void ctx.emit(click, {
          seriesName: p.seriesName || '',
          name: p.name || '',
          dataIndex: typeof p.dataIndex === 'number' ? p.dataIndex : -1,
          dataType: p.dataType || '',
          value: p.value !== undefined ? p.value : null,
        })
      })
    }
    target.off('legendselectchanged')
    if (legendChange) {
      target.on('legendselectchanged', (event) => {
        const p = event as { name?: string; selected?: Record<string, boolean> }
        void ctx.emit(legendChange, { name: p.name || '', selected: p.selected ?? {} })
      })
    }
  }

  function render(forceRecreate: boolean) {
    if (disposed) return
    const library = window.echarts
    if (typeof library?.init !== 'function') {
      if (retries >= 200) {
        ctx.fail(new Error('ECharts library is not available'))
        return
      }
      retries += 1
      clearTimeout(retryTimer)
      retryTimer = setTimeout(() => {
        // 定时器里抛出的错误到不了岛屿运行时，要经 ctx.fail 交回去。
        try {
          render(true)
        } catch (error) {
          ctx.fail(error)
        }
      }, 50)
      return
    }
    clearTimeout(retryTimer)
    if (payload.ariaLabel) host.setAttribute('aria-label', String(payload.ariaLabel))
    const wantDark = detectDarkTheme(payload.theme)
    const wantRenderer = payload.renderer || 'canvas'
    if (!chart || forceRecreate || wantDark !== dark || wantRenderer !== renderer) {
      chart?.dispose()
      dark = wantDark
      renderer = wantRenderer
      chart = library.init(host, wantDark ? 'dark' : undefined, { renderer: wantRenderer })
    }
    chart.setOption(prepareOption(colorResolver, payload), { notMerge: true, lazyUpdate: true })
    bindEvents(chart)
  }

  render(true)

  const resizeObserver = new ResizeObserver(() => {
    clearTimeout(resizeTimer)
    resizeTimer = setTimeout(() => {
      if (!disposed) chart?.resize()
    }, 40)
  })
  resizeObserver.observe(host)

  // 主题写死 light 或 dark 的图表不跟随页面与系统配色。
  const followTheme = () => {
    if (!disposed && chart && (!payload.theme || payload.theme === 'auto')) render(true)
  }
  const themeObserver = new MutationObserver(followTheme)
  themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ['class', 'data-kxed-theme'] })
  const mediaQuery = window.matchMedia('(prefers-color-scheme: dark)')
  mediaQuery.addEventListener('change', followTheme)

  return {
    update(nextPayload: KxedChartPayload, nextCtx: KxedIslandContext) {
      payload = nextPayload ?? ({} as KxedChartPayload)
      ctx = nextCtx
      render(false)
    },
    dispose() {
      disposed = true
      clearTimeout(retryTimer)
      clearTimeout(resizeTimer)
      resizeObserver.disconnect()
      themeObserver.disconnect()
      mediaQuery.removeEventListener('change', followTheme)
      colorResolver.dispose()
      chart?.dispose()
      chart = null
    },
  }
}

export function installEchartsDriver() {
  installIslandDriver<ReturnType<typeof mountChart>, KxedChartPayload>('__kxedEchartsDriverRegistered', 'kxed.echarts', {
    mount: mountChart,
    update: (instance, payload, ctx) => instance.update(payload, ctx),
    unmount: (instance) => instance.dispose(),
  })
}
