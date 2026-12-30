import { readFileSync } from 'node:fs'
import { expect, it } from 'vite-plus/test'
import { ASSETS } from '#tests/paths'
import { bundle } from '#tests/real-browser'
import { useBrowser } from '#tests/within'
import { FUNNEL_CASES, funnelPayload, type FunnelCase } from './funnel-payload'

const within = useBrowser()
const asset = (name: string) => readFileSync(ASSETS + name, 'utf8')
const STYLES = ['tokens.css', 'tokens-components.css', 'island.css', 'chart.css']

for (const name of Object.keys(FUNNEL_CASES) as FunnelCase[]) {
  for (const container of [640, 300, 240]) {
    it(`${name}：${container}px 宽时五个阶段的标签完整、互不重叠、不压图形、不出图表`, async () => {
      const payload = funnelPayload(name)
      // 开场动画没走完时图形还没张开，量不到最终位置。
      const data = JSON.stringify({ ...payload, option: { ...payload.option, animation: false } })
      await within(
        `<main style="width:${container}px"><div class="kxed-chart"><div class="kxed-island" style="--kxed-island-height:200px" data-livecell-key="island:c" data-livecell-island-id="c" data-livecell-island-kind="kxed.echarts" data-livecell-island-hash="h" data-livecell-island-events="[]"><script type="application/json" data-livecell-island-payload="">${data}</script><div class="kxed-island-mount" data-livecell-key="island-mount:c" data-livecell-ignore=""></div></div></div></main>`,
        async (page) => {
          await page.locator('.kxed-chart-canvas svg text').first().waitFor({ state: 'attached' })
          const drawn = await page.evaluate(() => {
            const box = (element: Element) => {
              const { left, right, top, bottom } = element.getBoundingClientRect()
              return { left, right, top, bottom }
            }
            const svg = window.element('.kxed-chart-canvas svg')
            return {
              frame: box(svg),
              texts: Array.from(svg.querySelectorAll('text'), (text) => ({ ...box(text), text: text.textContent })),
              shapes: Array.from(svg.querySelectorAll('path'), (path) => ({ ...box(path), fill: path.getAttribute('fill') ?? 'none' })).filter((shape) => !['none', 'transparent'].includes(shape.fill)),
            }
          })
          const squash = (text: string) => text.replace(/\s/g, '')
          expect(squash(drawn.texts.map((text) => text.text).join(''))).toBe(squash(FUNNEL_CASES[name].labels.join('')))
          expect(drawn.shapes.length).toBeGreaterThan(0)
          const sorted = drawn.texts.toSorted((a, b) => a.top - b.top)
          sorted.forEach((text, index) => {
            expect(text.left, text.text).toBeGreaterThanOrEqual(drawn.frame.left)
            expect(text.right, text.text).toBeLessThanOrEqual(drawn.frame.right)
            expect(text.top, text.text).toBeGreaterThanOrEqual(drawn.frame.top)
            expect(text.bottom, text.text).toBeLessThanOrEqual(drawn.frame.bottom)
            // 相邻两行的行框会贴住，留 2px 给字体的上下留白。
            const next = sorted[index + 1]
            if (next) expect(next.top, `${text.text} / ${next.text}`).toBeGreaterThanOrEqual(text.bottom - 2)
          })
          const edge = Math.min(...drawn.shapes.map((shape) => shape.left))
          for (const text of drawn.texts) expect(text.right, text.text).toBeLessThanOrEqual(edge)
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
    })
  }
}
