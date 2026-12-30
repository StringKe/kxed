import { readFileSync } from 'node:fs'
import type { Page } from 'playwright-core'
import { expect, it } from 'vite-plus/test'
import type { KxedChartPayload } from '#runtime/behavior/contract'
import { ASSETS } from '#tests/paths'
import { bundle } from '#tests/real-browser'
import { useBrowser } from '#tests/within'
import { FUNNEL_CASES, funnelPayload } from './funnel-payload'
import numberFormats from './number-format-cases.json'

interface Chart {
  dispose(): void
  on(event: string, run: () => void): void
  off(event: string): void
  getZr(): { refresh(): void }
}
type ProbeWindow = typeof window & { __live: Set<unknown>; __seq: number; echarts: { init(...args: unknown[]): Chart; getInstanceByDom(element: Element): Chart } }

const within = useBrowser()
const asset = (name: string) => readFileSync(ASSETS + name, 'utf8')
const STYLES = ['tokens.css', 'tokens-components.css', 'livecell.css', 'island.css', 'chart.css', 'widget-chrome.css', 'widget.css']

const cartesian = (type: string) => (values: number[]) => ({ xAxis: { type: 'category', data: values.map((_, index) => `D${index}`) }, yAxis: { type: 'value' }, series: [{ type, data: values, label: { show: true } }] })
const KINDS = {
  bar: cartesian('bar'),
  line: cartesian('line'),
  funnel: (values: number[]) => ({ series: [{ type: 'funnel', sort: 'none', label: { show: true, formatter: '{c}' }, data: values.map((value, index) => ({ name: `S${index}`, value })) }] }),
}
type Kind = keyof typeof KINDS

function islandOf(id: string, hash: string, payload: KxedChartPayload, height = 200) {
  return `<div class="kxed-island" style="--kxed-island-height:${height}px" data-livecell-key="island:${id}" data-livecell-island-id="${id}" data-livecell-island-kind="kxed.echarts" data-livecell-island-hash="${hash}" data-livecell-island-events="[]"><script type="application/json" data-livecell-island-payload="">${JSON.stringify(payload)}</script><div class="kxed-island-mount" data-livecell-key="island-mount:${id}" data-livecell-ignore=""></div></div>`
}

function island(kind: Kind, values: number[]) {
  return islandOf('c', `${kind}-${values.join('-')}`, { option: { animation: false, ...KINDS[kind](values) }, meta: {}, renderer: 'svg', theme: 'auto', ariaLabel: 'Chart', events: {} })
}

const widget = (kind: Kind, values: number[]) =>
  `<section class="kxed-widget" id="card"><div class="kxed-widget-body"><div class="kxed-chart" role="img" aria-label="Chart">${island(kind, values)}</div><details class="kxed-chart-data"><summary>View data</summary><div class="kxed-chart-data-scroll" role="region" aria-label="Chart" tabindex="0"><table class="kxed-chart-data-table"><tbody>${values.map((value) => `<tr><th scope="row">Row</th><td>${value}</td></tr>`).join('')}</tbody></table></div></details></div></section>`
// 第二张卡，与上一张同宽，用来放首次加载的图表。
const fresh = (chart: string) => `<section class="kxed-widget" id="fresh"><div class="kxed-widget-body"><div class="kxed-chart">${chart}</div></div></section>`
const body = (kind: Kind, values: number[]) => `<main id="lc-p" data-livecell-page="p" data-livecell-push="none" style="width:640px">${widget(kind, values)}<button id="after" type="button">After</button>${fresh('')}</main>`

async function opened(kind: Kind, values: number[], run: (page: Page) => Promise<unknown>) {
  await within(
    body(kind, values),
    async (page) => {
      await page.locator('.kxed-chart-canvas svg text').first().waitFor({ state: 'attached' })
      await run(page)
    },
    {
      viewport: { width: 900, height: 800 },
      head: STYLES.map((name) => `<link rel="stylesheet" href="/${name}">`).join(''),
      application: '<script defer src="/vendor/echarts.min.js"></script><script defer src="/probe.js"></script><script defer src="/echarts-driver.js"></script>',
      files: {
        ...Object.fromEntries(STYLES.map((name) => ['/' + name, { type: 'text/css', body: asset(name) }])),
        '/vendor/echarts.min.js': { type: 'text/javascript', body: asset('vendor/echarts.min.js') },
        // 记下还没释放的图表实例。
        '/probe.js': {
          type: 'text/javascript',
          body: 'window.__live = new Set(); const init = echarts.init; echarts.init = (...args) => { const chart = init(...args); __live.add(chart); const dispose = chart.dispose.bind(chart); chart.dispose = () => { __live.delete(chart); dispose() }; return chart }',
        },
        '/echarts-driver.js': { type: 'text/javascript', body: await bundle('src/entries/echarts-driver.ts') },
      },
    },
  )
}

// 与服务端的区域补丁同一条路径；返回应用后当场的状态，图形不能先清空再重画。
const patch = (page: Page, target: string, html: string) =>
  page.evaluate(
    ([ref, next]) => {
      const probe = window as ProbeWindow
      const seq = (probe.__seq ??= 0)
      const applied = window.kxedHooks.patchFrame('p', window.element('#lc-p'), { base_seq: seq, next_seq: seq + 1, templates: [], ops: [{ RegionPatch: { target: ref, html: next } }] })
      probe.__seq += 1
      const mount = document.querySelector('.kxed-island-mount')
      return { applied, drawn: mount?.querySelectorAll('svg').length, height: mount?.getBoundingClientRect().height, live: probe.__live.size }
    },
    [target, html] as const,
  )

const texts = (page: Page) => page.locator('.kxed-chart-canvas svg text').allTextContents()
const INTACT = { applied: true, drawn: 1, height: 200, live: 1 }

for (const kind of ['bar', 'line', 'funnel'] as const) {
  it(`${kind}：局部更新后按新数据重画，不闪占位、高度不变，更新 20 次仍是一个实例`, () =>
    opened(kind, [11, 22, 33], async (page) => {
      expect(await patch(page, 'key:island:c', island(kind, [44, 55, 77]))).toStrictEqual(INTACT)
      await expect.poll(() => texts(page)).toStrictEqual(expect.arrayContaining(['44', '55', '77']))
      expect(await texts(page)).not.toContain('11')

      // 同样的数据随外层卡片一起重渲染。
      expect(await patch(page, 'id:card', widget(kind, [44, 55, 77]))).toStrictEqual(INTACT)
      expect(await texts(page)).toContain('77')

      for (let round = 1; round <= 20; round += 1) {
        const values = [round, round * 2, round * 3 + 100]
        expect(await (round % 2 ? patch(page, 'key:island:c', island(kind, values)) : patch(page, 'id:card', widget(kind, values))), `第 ${round} 次`).toStrictEqual(INTACT)
      }
      await expect.poll(() => texts(page)).toContain('160')
    }))
}

// 一张图里全部文字与图形的位置、文字和颜色，坐标相对画布。
const drawing = (page: Page, id: string) =>
  page.evaluate((key) => {
    const svg = window.element(`[data-livecell-island-id="${key}"] svg`)
    const frame = svg.getBoundingClientRect()
    return Array.from(svg.querySelectorAll('text, path:not(defs *)'), (mark) => {
      const { left, top, width, height } = mark.getBoundingClientRect()
      const at = [left - frame.left, top - frame.top, width, height].map(Math.round).join(' ')
      return `${mark.tagName} ${at} ${mark.getAttribute('fill') ?? ''} ${mark.tagName === 'text' ? mark.textContent : ''}`
    }).toSorted()
  }, id)

// ECharts 画完并停下动画时发 finished。
const settled = (page: Page, id: string) =>
  page.evaluate(
    (key) =>
      new Promise<void>((resolve) => {
        const chart = (window as ProbeWindow).echarts.getInstanceByDom(window.element(`[data-livecell-island-id="${key}"] .kxed-chart-canvas`))
        chart.on('finished', () => {
          chart.off('finished')
          resolve()
        })
        chart.getZr().refresh()
      }),
    id,
  )

const styled = (type: 'bar' | 'line' | 'pie', values: number[], changed: boolean): KxedChartPayload => {
  const names = values.map((_, index) => `D${index}`)
  const data = type === 'pie' ? values.map((value, index) => ({ name: names[index], value })) : values
  const axes = type === 'pie' ? {} : { xAxis: { type: 'category', data: names }, yAxis: { type: 'value' } }
  const format = numberFormats.usd.format
  return {
    option: { ...axes, legend: changed ? { type: 'scroll', bottom: 0 } : { show: false }, series: [{ type, name: 'Total', data, label: { show: true, formatter: '{c}' }, itemStyle: changed ? { color: 'var(--kxed-danger)' } : {} }] },
    meta: changed ? { numberFormats: { series: [{ format, at: 1 }], axes: type === 'pie' ? [] : [{ axis: 'yAxis', index: 0, format }] } } : {},
    renderer: 'svg',
    theme: changed ? 'dark' : 'light',
    ariaLabel: 'Chart',
    events: {},
  }
}

const funnelRounds = [funnelPayload('raw'), funnelPayload('wrapped'), funnelPayload('formatted'), funnelPayload('raw'), funnelPayload('formatted')]
const PARITY: Record<string, KxedChartPayload[]> = {
  漏斗图: funnelRounds,
  漏斗图各阶段数值变化: [2, 3, 5, 7, 9].map((scale) => {
    const payload = funnelPayload('formatted')
    const data = FUNNEL_CASES.formatted.stages.map((name, index) => ({ name, value: 900 - index * scale * 20 }))
    return { ...payload, option: { ...payload.option, series: (payload.option.series as object[]).map((series) => ({ ...series, data })) } }
  }),
  柱状图: [false, true, false, false, true].map((changed, round) => styled('bar', [11 + round * 900, 22, 33], changed)),
  折线图: [false, true, false, false, true].map((changed, round) => styled('line', [11 + round * 900, 22, 33], changed)),
  饼图: [false, true, false, false, true].map((changed, round) => styled('pie', [11 + round * 900, 220, 330], changed)),
}

for (const [name, rounds] of Object.entries(PARITY)) {
  // 高度一变 ECharts 会再排一次版，把更新时排错的位置盖掉，所以两种都要查。
  for (const grow of [0, 20]) {
    it(
      `${name}：更新 5 次（${grow ? '动画途中连续更新，高度也变' : '每次等动画走完，高度不变'}）后，与用同一份数据首次加载画得一样`,
      () =>
        opened('bar', [11, 22, 33], async (page) => {
          for (const [round, payload] of rounds.entries()) {
            await patch(page, 'key:island:c', islandOf('c', `round-${round}`, payload, 200 + round * grow))
            if (!grow) await settled(page, 'c')
          }
          const last = rounds.length - 1
          await patch(page, 'id:fresh', fresh(islandOf('d', 'fresh', rounds[last], 200 + last * grow)))
          await page.locator('#fresh svg text').first().waitFor({ state: 'attached' })
          await settled(page, 'd')
          await expect.poll(() => drawing(page, 'c'), { timeout: 4000 }).toStrictEqual(await drawing(page, 'd'))
        }),
      20_000,
    )
  }
}

it('局部更新后切换深色主题、改变窗口宽度，图表照常重画', () =>
  opened('bar', [11, 22, 33], async (page) => {
    await patch(page, 'key:island:c', island('bar', [44, 55, 77]))
    const axis = page.locator('.kxed-chart-canvas svg text').first()
    await expect.poll(() => texts(page)).toContain('77')
    const light = await axis.getAttribute('fill')
    await page.evaluate(() => document.documentElement.setAttribute('data-kxed-theme', 'dark'))
    await expect.poll(() => axis.getAttribute('fill')).not.toBe(light)
    expect(await texts(page)).toContain('77')
    await page.evaluate(() => window.element('#lc-p').style.setProperty('width', '400px'))
    await expect.poll(() => page.locator('.kxed-chart-canvas svg').evaluate((svg) => svg.getBoundingClientRect().right <= window.element('#lc-p').getBoundingClientRect().right)).toBe(true)
    expect(await page.evaluate(() => (window as ProbeWindow).__live.size)).toBe(1)
  }))

it('图表随卡片撤掉时释放实例，再出现时重新画出来', () =>
  opened('bar', [11, 22, 33], async (page) => {
    await patch(page, 'id:card', '<section class="kxed-widget" id="card"><p class="kxed-chart-empty">No data</p></section>')
    await expect.poll(() => page.evaluate(() => (window as ProbeWindow).__live.size)).toBe(0)
    expect(await patch(page, 'id:card', widget('bar', [44, 55, 77]))).toStrictEqual(INTACT)
    await expect.poll(() => texts(page)).toContain('77')
  }))

it('展开数据表时把下面的内容往下推，不浮在上面；点别处或局部更新后仍展开', () =>
  opened('bar', [11, 22, 33], async (page) => {
    const layout = () =>
      page.evaluate(() => {
        const table = window.element('.kxed-chart-data-table').getBoundingClientRect()
        const card = window.element('#card').getBoundingClientRect()
        return { shown: table.height > 0, inside: table.bottom <= card.bottom && table.left >= card.left, below: window.element('#after').getBoundingClientRect().top >= card.bottom, position: getComputedStyle(window.element('.kxed-chart-data-scroll')).position }
      })
    const flow = { shown: true, inside: true, below: true, position: 'static' }
    await page.getByText('View data').click()
    await expect.poll(layout).toStrictEqual(flow)
    await page.click('#after')
    expect(await layout()).toStrictEqual(flow)
    await patch(page, 'id:card', widget('bar', [44, 55, 77]))
    expect(await layout()).toStrictEqual(flow)
    expect(await page.locator('.kxed-chart-data-table td').allTextContents()).toStrictEqual(['44', '55', '77'])
  }))
