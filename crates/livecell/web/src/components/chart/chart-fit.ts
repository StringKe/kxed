import type * as Echarts from 'echarts'

type Fields = Record<string, unknown>

/** 图例换行与类目名排不下时要补的高度和标签写法；全是 0 表示照原选项画。 */
export interface ChartFit {
  /** 图例第二行起占的高度。 */
  legend: number
  /** 类目名折行的宽度。 */
  wrap: number
  /** 类目名斜排时的最大长度。 */
  tilt: number
  /** 类目名比一行多占的高度。 */
  labels: number
  /** 为 1 时扇区外侧放不下标签，名称与数值改写进图例。 */
  slices: number
}

export const NO_FIT: ChartFit = { legend: 0, wrap: 0, tilt: 0, labels: 0, slices: 0 }

// 引导线两段长度，与服务端 build_pie 的 labelLine 一致。
const LEADER = 18

const LINE = 14
const LABEL_GAP = 8
const MIN_WRAP = 44
const MAX_LINES = 3
const MIN_TILT = 16
const MAX_TILT = 96

interface Rect {
  height: number
}
interface Group {
  getBoundingRect(): Rect
  eachChild(visit: (child: { getBoundingRect(): Rect }) => void): void
}
// 图例的行高与类目带宽没有公开接口，按随包固定的 ECharts 版本读内部模型。
interface ChartInternals {
  getModel(): { getComponent(name: string): { coordinateSystem?: { getAxis(dim: string): { getBandWidth(): number } | undefined } } | undefined }
  getViewOfComponentModel(model: unknown): { getContentGroup(): Group }
}

const single = (value: unknown): Fields | undefined => (value && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : undefined)

// 只接管贴在底边的横排图例；自定义选项里另放位置或仍要翻页的保持原样。
function wrapsLegend(option: Fields) {
  const legend = single(option.legend)
  return legend?.type === 'plain' && legend.show !== false && legend.bottom === 0 && legend.top === undefined && legend.orient !== 'vertical'
}

/** 要逐个写出的类目名。日期与序数轴略过几个仍读得懂，继续由 ECharts 隔着显示；声明了刻度写法的轴不接管。 */
function barNames(option: Fields): string[] {
  const axis = single(option.xAxis)
  const label = single(axis?.axisLabel)
  const series = Array.isArray(option.series) ? (option.series as Fields[]) : []
  if (axis?.type !== 'category' || !Array.isArray(axis.data) || label?.hideOverlap !== true) return []
  if (label.interval !== undefined || label.rotate !== undefined || label.width !== undefined || !series.every((item) => item.type === 'bar')) return []
  const names = axis.data.map(String)
  return names.every((name) => /^\d/.test(name)) ? [] : names
}

// 12px 字号下的估算宽度：中日韩等宽字符 12，其余 7。
const textWidth = (text: string) => Array.from(text).reduce((sum, char) => sum + (char >= '\u2E80' ? 12 : 7), 0)

/** 单个饼图或环图在外侧写标签时，每个扇区标签的全文与外半径写法；自定义了图例位置或标签位置的不接管。 */
function sliceLabels(option: Fields) {
  const series = Array.isArray(option.series) ? (option.series as Fields[]) : []
  const legend = single(option.legend)
  const pie = series.length === 1 && series[0].type === 'pie' ? series[0] : undefined
  const label = single(pie?.label)
  if (!pie || label?.show !== true || label.position !== undefined || !legend || (legend.show !== false && !wrapsLegend(option))) return undefined
  const data = (Array.isArray(pie.data) ? pie.data : []) as { name: string; value: number }[]
  const total = data.reduce((sum, item) => sum + item.value, 0)
  const texts = new Map(
    data.map((item) => {
      const params = { name: item.name, value: item.value, percent: Number(((item.value / total) * 100).toFixed(2)) }
      const template = label.formatter
      const text = typeof template === 'function' ? String(template(params)) : String(template).replace(/\{([bcd])\}/g, (_, key: string) => String(key === 'b' ? params.name : key === 'c' ? params.value : params.percent))
      return [item.name, text]
    }),
  )
  return { legend, texts, radius: [pie.radius].flat().at(-1) }
}

/** 画布宽度减去圆环后，两侧是否还容得下最长的扇区标签。 */
function cramped(option: Fields, width: number, height: number) {
  const slices = sliceLabels(option)
  if (!slices) return false
  const { radius, texts } = slices
  const outer = typeof radius === 'string' ? (parseFloat(radius) / 100) * (Math.min(width, height) / 2) : Number(radius)
  return Math.max(0, ...Array.from(texts.values(), textWidth)) > width / 2 - outer - LEADER
}

export function fitNames(names: string[], band: number): Pick<ChartFit, 'wrap' | 'tilt' | 'labels'> {
  const longest = Math.max(0, ...names.map(textWidth))
  const width = Math.floor(band - LABEL_GAP)
  if (longest <= width) return { wrap: 0, tilt: 0, labels: 0 }
  const lines = Math.ceil(longest / width)
  if (width >= MIN_WRAP && lines <= MAX_LINES) return { wrap: width, tilt: 0, labels: (lines - 1) * LINE }
  if (band < MIN_TILT) return { wrap: 0, tilt: 0, labels: 0 }
  const tilt = Math.min(longest, MAX_TILT)
  return { wrap: 0, tilt, labels: Math.round(tilt * Math.SQRT1_2) }
}

/** 按画出来的图例行数与类目带宽算出要补多少。 */
export function measureFit(chart: Echarts.ECharts, option: Fields, current: ChartFit): ChartFit {
  const internals = chart as unknown as ChartInternals
  const model = internals.getModel()
  let legend = 0
  // 半径按加高之前的高度算。
  const slices = cramped(option, chart.getWidth(), chart.getHeight() - current.legend - current.labels) ? 1 : 0
  const legendModel = slices || wrapsLegend(option) ? model.getComponent('legend') : undefined
  if (legendModel) {
    const group = internals.getViewOfComponentModel(legendModel).getContentGroup()
    let row = 0
    group.eachChild((child) => {
      row = Math.max(row, child.getBoundingRect().height)
    })
    legend = Math.max(0, Math.round(group.getBoundingRect().height - row))
  }
  const names = barNames(option)
  const band = names.length > 0 ? model.getComponent('grid')?.coordinateSystem?.getAxis('x')?.getBandWidth() : undefined
  return { legend, slices, ...(band === undefined ? { wrap: 0, tilt: 0, labels: 0 } : fitNames(names, band)) }
}

/** 一条轴当前的全部刻度值。同样没有公开接口，格式化函数每次只拿到一个刻度。 */
export function axisTicks(chart: Echarts.ECharts, axis: string, index: number): number[] {
  const model = (chart as unknown as { getModel(): { getComponent(name: string, index: number): { axis?: { scale: { getTicks(): { value: number }[] } } } | undefined } }).getModel()
  return (
    model
      .getComponent(axis, index)
      ?.axis?.scale.getTicks()
      .map((tick) => tick.value) ?? []
  )
}

/** 把补的高度与标签写法写成可以合并进图表的选项；同一份选项从有到无也能合并回原样。 */
export function fitPatch(option: Fields, fit: ChartFit): Fields {
  const patch: Fields = {}
  const raise = (bottom: unknown) => (typeof bottom === 'number' ? bottom : 0) + fit.legend
  if (wrapsLegend(option) || fit.slices > 0) {
    const grid = single(option.grid)
    if (grid) patch.grid = { bottom: raise(grid.bottom) }
    // 饼图与漏斗不在坐标系里，自己让出底边。
    if (Array.isArray(option.series)) patch.series = (option.series as Fields[]).map((item) => (item.type === 'pie' || item.type === 'funnel' ? { bottom: raise(item.bottom) } : {}))
  }
  const slices = sliceLabels(option)
  if (slices) {
    const { legend, texts } = slices
    const listed = fit.slices > 0
    patch.legend = listed ? { show: true, type: 'plain', bottom: 0, formatter: (name: string) => texts.get(name) ?? name } : { show: legend.show ?? true, formatter: legend.formatter ?? null }
    patch.series = [{ ...(patch.series as Fields[] | undefined)?.[0], label: { show: !listed }, labelLine: { show: !listed } }]
  }
  if (barNames(option).length > 0) {
    const all = fit.wrap > 0 || fit.tilt > 0
    patch.xAxis = {
      axisLabel: {
        interval: all ? 0 : 'auto',
        hideOverlap: !all,
        rotate: fit.tilt > 0 ? 45 : 0,
        width: fit.wrap || fit.tilt || null,
        overflow: fit.wrap > 0 ? 'break' : fit.tilt > 0 ? 'truncate' : 'none',
      },
    }
  }
  return patch
}
