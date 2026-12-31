import { readFileSync } from 'node:fs'
import type { Page } from 'playwright-core'
import { expect, it } from 'vite-plus/test'
import { ASSETS } from '#tests/paths'
import { bundle } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

const within = useBrowser()
const asset = (name: string) => readFileSync(ASSETS + name, 'utf8')
const STYLES = ['tokens.css', 'tokens-components.css', 'island.css', 'chart.css']
const HEIGHT = 240

// 与服务端 build_cartesian 的输出同形。
const cartesian = (type: 'bar' | 'line', labels: string[], series: string[]) => ({
  animation: false,
  legend: { type: 'plain', bottom: 0 },
  grid: { left: 48, right: 20, top: 24, bottom: 42, containLabel: true },
  xAxis: { type: 'category', data: labels, name: '', axisLabel: { hideOverlap: true } },
  yAxis: { type: 'value', name: '' },
  series: series.map((name, index) => ({ type, name, data: labels.map((_, at) => 10 + at + index) })),
})

async function withChart(width: number, option: object, run: (page: Page) => Promise<void>, theme = 'light') {
  const data = JSON.stringify({ option, meta: {}, renderer: 'svg', theme, ariaLabel: 'Chart', events: {} })
  await within(
    `<main style="width:${width}px"><div class="kxed-chart"><div class="kxed-island" style="--kxed-island-height:${HEIGHT}px" data-livecell-key="island:c" data-livecell-island-id="c" data-livecell-island-kind="kxed.echarts" data-livecell-island-hash="h" data-livecell-island-events="[]"><script type="application/json" data-livecell-island-payload="">${data}</script><div class="kxed-island-mount" data-livecell-key="island-mount:c" data-livecell-ignore=""></div></div></div><p id="after">after</p></main>`,
    async (page) => {
      await page.locator('.kxed-chart-canvas svg text').first().waitFor({ state: 'attached' })
      await run(page)
    },
    {
      head: STYLES.map((file) => `<link rel="stylesheet" href="/${file}">`).join(''),
      application: '<script defer src="/vendor/echarts.min.js"></script><script defer src="/echarts-driver.js"></script>',
      files: {
        ...Object.fromEntries(STYLES.map((file) => ['/' + file, { type: 'text/css', body: asset(file) }])),
        '/vendor/echarts.min.js': { type: 'text/javascript', body: asset('vendor/echarts.min.js') },
        '/echarts-driver.js': { type: 'text/javascript', body: await bundle('src/entries/echarts-driver.ts') },
      },
    },
  )
}

const read = (page: Page) =>
  page.evaluate(() => {
    const svg = window.element('.kxed-chart-canvas svg')
    const frame = svg.getBoundingClientRect()
    const texts = Array.from(svg.querySelectorAll('text'), (text) => {
      const box = text.getBoundingClientRect()
      return { text: text.textContent ?? '', left: box.left - frame.left, right: frame.right - box.right, top: box.top - frame.top, bottom: box.bottom - frame.top }
    })
    return { height: Math.round(frame.height), below: window.element('#after').getBoundingClientRect().top >= frame.bottom, texts, all: texts.map((text) => text.text).join('') }
  })

const PEOPLE = ['访问人数', '站内注册人数', '外跳人数', '下游注册人数', '首充人数']
const DAYS = Array.from({ length: 7 }, (_, day) => `2026-12-${25 + day}`)
const CHANNELS = ['test-1227-channel', '印度 自然流量兜底', '未归属流量']

it('图例放不下时换行显示全部系列，图表按多出的行数加高；宽度够了收回原高', async () => {
  await withChart(300, cartesian('line', DAYS, PEOPLE), async (page) => {
    await expect.poll(async () => (await read(page)).height).toBeGreaterThan(HEIGHT)
    const narrow = await read(page)
    const legend = narrow.texts.filter((text) => PEOPLE.includes(text.text))
    expect(legend.map((text) => text.text).toSorted()).toStrictEqual(PEOPLE.toSorted())
    for (const text of legend) {
      expect(text.left, text.text).toBeGreaterThanOrEqual(0)
      expect(text.right, text.text).toBeGreaterThanOrEqual(0)
      expect(text.bottom, text.text).toBeLessThanOrEqual(narrow.height)
    }
    const axis = narrow.texts.filter((text) => text.text.startsWith('2026-'))
    expect(axis.length).toBeGreaterThan(0)
    expect(Math.min(...legend.map((text) => text.top)), '图例不压日期').toBeGreaterThanOrEqual(Math.max(...axis.map((text) => text.bottom)))
    expect(narrow.below, '图表下方的内容跟着下移').toBe(true)

    await page.locator('main').evaluate((main) => {
      main.style.width = '900px'
    })
    await expect.poll(async () => (await read(page)).height).toBe(HEIGHT)
    expect((await read(page)).all).toContain(PEOPLE[4])
  })
})

it('条形图的类目名折行后全部显示，很窄时斜排截断，都不略过', async () => {
  const squash = (text: string) => text.replace(/\s/g, '')
  await withChart(330, cartesian('bar', CHANNELS, ['首充人数']), async (page) => {
    await expect.poll(async () => (await read(page)).height).toBeGreaterThan(HEIGHT)
    const all = squash((await read(page)).all)
    for (const name of CHANNELS) expect(all).toContain(squash(name))
  })
  const many = Array.from({ length: 10 }, (_, index) => `渠道${'甲乙丙丁戊己庚辛壬癸'[index]}的投放名称很长很长`)
  await withChart(330, cartesian('bar', many, ['首充人数']), async (page) => {
    await expect.poll(async () => (await read(page)).texts.filter((text) => text.text.startsWith('渠道')).length).toBe(10)
    expect((await read(page)).below).toBe(true)
  })
})

// 与服务端 build_pie 的环图输出同形。
const doughnut = (legend: boolean) => ({
  animation: false,
  legend: legend ? { type: 'plain', bottom: 0 } : { show: false },
  series: [
    {
      type: 'pie',
      radius: ['38%', '56%'],
      center: ['50%', legend ? '46%' : '50%'],
      label: { show: true, formatter: '{b}: {d}%', overflow: 'none' },
      labelLine: { length: 10, length2: 8 },
      data: ['已完成订单数量', '待付款订单数量'].map((name) => ({ name, value: 1 })),
    },
  ],
})

it.each([true, false])('环图外侧放不下标签时改写进图例，宽度够了换回外侧标签（图例 %s）', async (legend) => {
  await withChart(280, doughnut(legend), async (page) => {
    await expect.poll(async () => (await read(page)).texts.map((text) => text.text)).toContain('已完成订单数量: 50%')
    const narrow = await read(page)
    for (const text of narrow.texts) {
      expect(text.left, text.text).toBeGreaterThanOrEqual(0)
      expect(text.right, text.text).toBeGreaterThanOrEqual(0)
      expect(text.bottom, text.text).toBeLessThanOrEqual(narrow.height)
    }
    expect(narrow.texts.filter((text) => text.text.endsWith('50%'))).toHaveLength(2)

    await page.locator('main').evaluate((main) => {
      main.style.width = '900px'
    })
    // 图例里只剩名称（或不显示），数值回到外侧标签。
    await expect.poll(async () => (await read(page)).texts.filter((text) => text.text === '已完成订单数量').length).toBe(legend ? 1 : 0)
    expect((await read(page)).texts.filter((text) => text.text.endsWith('50%'))).toHaveLength(2)
  })
})

it('暗色主题的网格线用比卡片底色亮一档的颜色', async () => {
  await withChart(
    600,
    cartesian('line', DAYS, ['首充人数']),
    async (page) => {
      expect(await page.locator('.kxed-chart-canvas svg [stroke="#424242"]').count()).toBeGreaterThan(0)
    },
    'dark',
  )
})

it('放得下的图表与日期轴保持原样', async () => {
  await withChart(900, cartesian('bar', CHANNELS, ['首充人数']), async (page) => {
    await page.waitForTimeout(200)
    expect((await read(page)).height).toBe(HEIGHT)
  })
  await withChart(260, cartesian('bar', DAYS, ['首充人数']), async (page) => {
    await page.waitForTimeout(200)
    const { height, texts } = await read(page)
    expect(height).toBe(HEIGHT)
    expect(texts.filter((text) => text.text.startsWith('2026-')).length).toBeLessThan(DAYS.length)
  })
})
