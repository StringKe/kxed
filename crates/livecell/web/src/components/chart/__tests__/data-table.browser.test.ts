import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import type { WireMessage } from '#runtime/protocol/index'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

// 与 Rust 输出一致：数据表在图片容器外面，下钻按钮走图形点击的同一个动作。
const region = `<main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">
  <div class="kxed-chart" role="img" aria-label="Funnel chart: Visit">图</div>
  <details class="kxed-chart-data"><summary>View data</summary>
    <table><caption>Funnel chart: Visit</caption><thead><tr><th scope="col">Item</th></tr></thead>
      <tbody><tr><th scope="row"><button type="button" class="kxed-chart-drill" aria-label="Visit, 1000" data-livecell-click="drill" data-livecell-params='[{"name":"Visit"}]'>Visit</button></th></tr></tbody>
    </table>
  </details>
</main>`

it('键盘展开数据表，回车下钻，重绘后表格仍展开且焦点留在按钮上', async () => {
  const caps = { protocol: 1, transport: ['post'] }
  const opened = await openPage(browser, region, {
    head: '<link rel="stylesheet" href="/chart.css">',
    files: {
      '/chart.css': { type: 'text/css', body: readFileSync(ASSETS + 'chart.css', 'utf8') },
      '/live': { type: 'application/json', body: JSON.stringify(caps) },
    },
  })
  const sent: WireMessage[] = []
  try {
    const { page } = opened
    await page.route('**/live', (route) => {
      if (route.request().method() === 'GET') return route.fulfill({ json: caps })
      const payload: WireMessage = route.request().postDataJSON()
      sent.push(payload)
      const effects = [{ kind: 'morph', target: 'p', html: region.replace('>图<', '>新图<') }]
      return route.fulfill({ json: { version: 1, page: 'p', revision: 2, event_id: payload.event_id, returns: [], assets: [], effects } })
    })

    await page.getByText('View data').focus()
    await page.keyboard.press('Enter')
    await page.keyboard.press('Tab')
    const drill = page.getByRole('button', { name: 'Visit, 1000' })
    await expect.poll(() => drill.evaluate((element) => element === document.activeElement)).toBe(true)
    await page.keyboard.press('Enter')

    await page.getByText('新图').waitFor()
    expect(sent).toHaveLength(1)
    expect(JSON.stringify(sent[0])).toContain('"drill"')
    expect(await drill.isVisible()).toBe(true)
    expect(await drill.evaluate((element) => element === document.activeElement)).toBe(true)
    expect(await page.getByRole('table', { name: 'Funnel chart: Visit' }).count()).toBe(1)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}, 30_000)
