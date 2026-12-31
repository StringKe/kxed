// Livecell ECharts 图表驱动：解析 CSS 设计令牌、跟随暗色主题、morph 保活增量更新并回传交互事件。
import type * as Echarts from 'echarts'
import type { KxedChartPayload, KxedIslandContext, KxedPlugin } from '#runtime/behavior/contract'
import { FORBIDDEN_KEYS } from '#runtime/protocol/json'
import { NO_FIT, axisTicks, fitPatch, measureFit, type ChartFit } from './chart-fit'
import { createColorResolver, detectDarkTheme } from './echarts-colors'
import { applyNumberFormats, type AxisTicks } from './number-format'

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
    if (FORBIDDEN_KEYS.has(key)) continue
    out[key] = resolveOptionColors(resolver, child)
  }
  return out
}

// JSON 里带不了函数，格式化函数按 meta 在这里补上。
function applyFormatters(option: Record<string, unknown>, meta: KxedChartPayload['meta'] | undefined, ticks: AxisTicks) {
  if (!meta || typeof meta !== 'object') return option
  if (meta.numberFormats) applyNumberFormats(option, meta.numberFormats, ticks)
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

// ECharts 内置暗色主题的网格线和卡片底色几乎同亮度；选项里自己写了颜色的照旧。
function brightenGrid(option: Record<string, unknown>, color: string) {
  for (const key of ['xAxis', 'yAxis']) {
    for (const axis of [option[key]].flat()) {
      if (!axis || typeof axis !== 'object') continue
      const target = axis as Series
      const splitLine = (target.splitLine ?? {}) as Series
      target.splitLine = { ...splitLine, lineStyle: { color, ...(splitLine.lineStyle as Series | undefined) } }
    }
  }
}

function prepareOption(resolver: ColorResolver, payload: KxedChartPayload, ticks: AxisTicks) {
  resolver.syncTheme(payload.theme)
  const option = resolveOptionColors(resolver, payload.option ?? {}) as Record<string, unknown>
  if (detectDarkTheme(payload.theme)) brightenGrid(option, resolver.resolve('var(--kxed-dark-4)'))
  option.backgroundColor ||= 'transparent'
  option.color ||= DEFAULT_COLORS.map(([token, fallback]) => {
    const resolved = resolver.resolve(token)
    return resolved && !resolved.includes('var(') ? resolved : fallback
  })
  return applyFormatters(option, payload.meta, ticks)
}

function mountChart(el: HTMLElement, initialPayload: KxedChartPayload, context: KxedIslandContext) {
  const host = document.createElement('div')
  host.className = 'kxed-chart-canvas'
  // 图表的角色与名称由外层 `.kxed-chart` 输出，画布再写一份会让读屏念两遍。
  host.setAttribute('aria-hidden', 'true')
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
  let option: Record<string, unknown> = {}
  let fit = NO_FIT
  let fitted = false

  const bindEvents = (target: Echarts.ECharts) => {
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

  const render = (forceRecreate: boolean) => {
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
    const wantDark = detectDarkTheme(payload.theme)
    const wantRenderer = payload.renderer || 'canvas'
    if (!chart || forceRecreate || wantDark !== dark || wantRenderer !== renderer) {
      chart?.dispose()
      dark = wantDark
      renderer = wantRenderer
      chart = library.init(host, wantDark ? 'dark' : undefined, { renderer: wantRenderer })
    }
    option = prepareOption(colorResolver, payload, (axis, index) => (chart ? axisTicks(chart, axis, index) : []))
    chart.setOption(option, { notMerge: true, lazyUpdate: true })
    // 沿用上一次量出的高度，数据刷新时图表不先缩回去再撑开。
    if (fit !== NO_FIT) chart.setOption(fitPatch(option, fit), { lazyUpdate: true })
    fitted = false
    chart.off('rendered')
    // 事件在 ECharts 自己的更新过程里发出，这时合并选项会被它丢弃，等过程结束再量；微任务仍在浏览器绘制之前。
    chart.on('rendered', () => {
      if (!fitted) queueMicrotask(refit)
    })
    bindEvents(chart)
  }

  // 图例折成几行、类目名放不放得下，画出来才知道：每次重画或改宽度后量一次，结果变了才合并选项。
  const refit = () => {
    if (disposed || !chart || fitted || host.clientWidth === 0) return
    fitted = true
    const next = measureFit(chart, option, fit)
    if (Object.entries(next).every(([key, size]) => fit[key as keyof ChartFit] === size)) return
    // 扇区标签换成图例之后，图例有几行要再画一次才量得到。
    if (next.slices !== fit.slices) fitted = false
    fit = next
    const extra = fit.legend + fit.labels
    // 多出来的高度加在图表外面，绘图区不被图例和标签挤小。
    host.toggleAttribute('data-kxed-chart-grown', extra > 0)
    host.style.setProperty('--kxed-chart-extra', `${extra}px`)
    chart.setOption(fitPatch(option, fit))
    chart.resize()
  }

  render(true)

  const resizeObserver = new ResizeObserver(() => {
    clearTimeout(resizeTimer)
    resizeTimer = setTimeout(() => {
      if (disposed) return
      fitted = false
      chart?.resize()
    }, 40)
  })
  resizeObserver.observe(host)

  // 主题写死 light 或 dark 的图表不跟随页面与系统配色。
  const followTheme = () => {
    if (!disposed && chart && (!payload.theme || payload.theme === 'auto')) render(true)
  }
  const themeObserver = new MutationObserver(followTheme)
  themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ['data-kxed-theme'] })
  const lifetime = new AbortController()
  window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', followTheme, { signal: lifetime.signal })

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
      lifetime.abort()
      colorResolver.dispose()
      chart?.dispose()
      chart = null
    },
  }
}

export const echartsPlugin: KxedPlugin = {
  name: 'kxed:echarts',
  setup: (kxed) =>
    kxed.registerIsland<ReturnType<typeof mountChart>, KxedChartPayload>('kxed.echarts', {
      mount: mountChart,
      update: (instance, payload, ctx) => instance.update(payload, ctx),
      unmount: (instance) => instance.dispose(),
    }),
}
