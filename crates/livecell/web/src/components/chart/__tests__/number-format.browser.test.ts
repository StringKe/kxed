import { readFileSync } from 'node:fs'
import type { Page } from 'playwright-core'
import { expect, it } from 'vite-plus/test'
import type { KxedChartNumberFormat, KxedChartPayload } from '#runtime/behavior/contract'
import { ASSETS } from '#tests/paths'
import { bundle } from '#tests/real-browser'
import { useBrowser } from '#tests/within'
import { formatChartNumber } from '../number-format'
import shared from './number-format-cases.json'

const within = useBrowser()
const asset = (name: string) => readFileSync(ASSETS + name, 'utf8')

const usd: KxedChartNumberFormat = shared.usd.format
const count: KxedChartNumberFormat = shared.count.format

// 样例与服务端共用，提示里的文本和图下数据表因此一致。
for (const [name, { format, cases }] of Object.entries(shared)) {
  it(`${name}：与服务端写出同样的文本`, () => {
    for (const [value, text] of cases) expect(formatChartNumber(format, value), String(value)).toBe(text)
  })
}

it('缺值写成「-」，文字原样保留', () => {
  for (const value of [null, undefined, Number.NaN]) expect(formatChartNumber(usd, value)).toBe('-')
  expect(formatChartNumber(usd, 'n/a')).toBe('n/a')
})

// 用 SVG 渲染，轴刻度与数据标签才是能读到的文字。
async function chart(option: Record<string, unknown>, numberFormats: KxedChartPayload['meta']['numberFormats'], run: (page: Page) => Promise<unknown>) {
  const payload: KxedChartPayload = { option: { animation: false, ...option }, meta: numberFormats ? { numberFormats } : {}, renderer: 'svg', theme: 'light', ariaLabel: 'Chart', events: {} }
  const island = `<main style="width:640px"><div class="kxed-chart" role="img" aria-label="Chart"><div class="kxed-island" style="--kxed-island-height:280px" data-livecell-key="island:c" data-livecell-island-id="c" data-livecell-island-kind="kxed.echarts" data-livecell-island-hash="h" data-livecell-island-events="[]"><script type="application/json" data-livecell-island-payload="">${JSON.stringify(payload)}</script><div class="kxed-island-mount" data-livecell-key="island-mount:c" data-livecell-ignore=""></div></div></div></main>`
  await within(
    island,
    async (page) => {
      await page.locator('.kxed-chart-canvas svg text').first().waitFor({ state: 'attached' })
      await run(page)
    },
    {
      head: ['tokens.css', 'tokens-components.css', 'island.css', 'chart.css'].map((name) => `<link rel="stylesheet" href="/${name}">`).join(''),
      application: '<script defer src="/vendor/echarts.min.js"></script><script defer src="/echarts-driver.js"></script>',
      files: {
        ...Object.fromEntries(['tokens.css', 'tokens-components.css', 'island.css', 'chart.css'].map((name) => ['/' + name, { type: 'text/css', body: asset(name) }])),
        '/vendor/echarts.min.js': { type: 'text/javascript', body: asset('vendor/echarts.min.js') },
        '/echarts-driver.js': { type: 'text/javascript', body: await bundle('src/entries/echarts-driver.ts') },
      },
    },
  )
}

const drawn = (page: Page) => page.locator('.kxed-chart-canvas svg text').allTextContents()

// 鼠标停在画布的相对位置上，读悬停提示的文字。
async function tip(page: Page, x: number, y: number) {
  const box = await page.locator('.kxed-chart-canvas svg').boundingBox()
  if (!box) throw new Error('图表没有画出来')
  await page.mouse.move(box.x + box.width * x, box.y + box.height * y, { steps: 4 })
  const tooltip = page.locator('.kxed-chart-canvas > div').last()
  await expect.poll(() => tooltip.innerText()).not.toBe('')
  return (await tooltip.innerText()).replace(/\s+/g, ' ')
}

const axisFormat = (format: KxedChartNumberFormat, index = 0) => ({ axis: 'yAxis' as const, index, format })

it('柱状图的金额写进刻度、提示与标签，负数、零与缺值各有写法', () =>
  chart(
    {
      tooltip: { trigger: 'axis' },
      xAxis: { type: 'category', data: ['A', 'B', 'C', 'D'] },
      yAxis: { type: 'value' },
      series: [{ type: 'bar', name: 'Deposits', data: [123456, -34500, 0, null], label: { show: true } }],
    },
    { series: [{ format: usd, at: 1 }], axes: [axisFormat(usd)] },
    async (page) => {
      const texts = await drawn(page)
      // 刻度全是整数，不写小数位；数据标签照旧写全。
      expect(texts).toStrictEqual(expect.arrayContaining(['$1,500', '-$300', '$0', '$0.00', '$1,234.56', '-$345.00']))
      expect(texts).not.toContain('$1,500.00')
      expect(texts.filter((text) => /^-?\d/.test(text))).toStrictEqual([])
      expect(await tip(page, 0.2, 0.5)).toBe('A Deposits $1,234.56')
      await expect.poll(() => tip(page, 0.45, 0.5)).toBe('B Deposits -$345.00')
      await expect.poll(() => tip(page, 0.65, 0.5)).toBe('C Deposits $0.00')
      await expect.poll(() => tip(page, 0.9, 0.5)).toBe('D Deposits -')
    },
  ))

it('有一个刻度带小数时整条轴都写小数位', () =>
  chart({ tooltip: { trigger: 'axis' }, xAxis: { type: 'category', data: ['A'] }, yAxis: { type: 'value' }, series: [{ type: 'bar', name: 'Deposits', data: [230] }] }, { series: [{ format: usd, at: 1 }], axes: [axisFormat(usd)] }, async (page) => {
    const texts = await drawn(page)
    expect(texts).toStrictEqual(expect.arrayContaining(['$0.00', '$0.50', '$1.00', '$2.50']))
    expect(texts).not.toContain('$1')
  }))

it('双轴各用各的格式，人数的刻度不出现重复的整数', () =>
  chart(
    {
      tooltip: { trigger: 'axis' },
      xAxis: { type: 'category', data: ['A'] },
      yAxis: [{ type: 'value' }, { type: 'value' }],
      series: [
        { type: 'bar', name: 'Deposits', data: [123456] },
        { type: 'line', name: 'Players', yAxisIndex: 1, data: [2] },
      ],
    },
    {
      series: [
        { format: usd, at: 1 },
        { format: count, at: 1 },
      ],
      axes: [axisFormat(usd), axisFormat(count, 1)],
    },
    async (page) => {
      const texts = await drawn(page)
      expect(texts.filter((text) => /^\d+$/.test(text))).toStrictEqual(['0', '1', '2'])
      expect(texts).toContain('$1,000')
      expect(await tip(page, 0.5, 0.5)).toBe('A Deposits $1,234.56 Players 2')
    },
  ))

it('没有声明格式时刻度与提示都是 ECharts 原来的写法', () =>
  chart({ tooltip: { trigger: 'axis' }, xAxis: { type: 'category', data: ['A'] }, yAxis: { type: 'value' }, series: [{ type: 'bar', name: 'Deposits', data: [1234.5] }] }, undefined, async (page) => {
    expect(await drawn(page)).toContain('1,400')
    expect(await tip(page, 0.5, 0.5)).toBe('A Deposits 1,234.5')
  }))

it('饼图扇区标签、散点与热力图的提示只格式化数值，刻度模板保留', async () => {
  const pie = { tooltip: { trigger: 'item' }, series: [{ type: 'pie', radius: '60%', data: [{ name: 'Card', value: 123456 }], label: { show: true, formatter: '{b}: {c} ({d}%)' } }] }
  await chart(pie, { series: [{ format: usd, at: 1 }], axes: [] }, async (page) => {
    expect((await drawn(page)).join('')).toContain('Card: $1,234.56 (100%)')
    expect(await tip(page, 0.5, 0.6)).toContain('$1,234.56')
  })
  const scatter = {
    tooltip: { trigger: 'item' },
    xAxis: { type: 'value', min: 0, max: 3000 },
    yAxis: { type: 'value', min: 0, max: 500000, axisLabel: { formatter: '约 {value}' } },
    grid: { left: 0, right: 0, top: 0, bottom: 0 },
    series: [{ type: 'scatter', name: 'Ads', symbolSize: 40, data: [{ value: [1500, 250000, 1] }] }],
  }
  await chart(scatter, { series: [{ format: usd, at: 1 }], axes: [axisFormat(usd)] }, async (page) => {
    expect(await drawn(page)).toContain('约 $5,000')
    expect(await tip(page, 0.55, 0.48)).toBe('Ads $2,500.00')
  })
  const heatmap = {
    tooltip: { position: 'top' },
    xAxis: { type: 'category', data: ['00h'] },
    yAxis: { type: 'category', data: ['Mon'] },
    visualMap: { min: 0, max: 123456, calculable: true, orient: 'horizontal', bottom: 0 },
    series: [{ type: 'heatmap', name: 'Visits', data: [[0, 0, 123456]], label: { show: true } }],
  }
  await chart(heatmap, { series: [{ format: usd, at: 2 }], axes: [] }, async (page) => {
    const texts = await drawn(page)
    expect(texts.filter((text) => text === '$1,234.56')).toHaveLength(2)
    expect(await tip(page, 0.5, 0.4)).toContain('$1,234.56')
  })
}, 30_000)
