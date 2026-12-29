import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { defined } from '#tests/defined'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

// 筛选区搜索框与 Fly 应用切换器搜索框的真实 class；浏览器自带的清除键与加减键应被去掉，只留 kxed 自带的。
const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

it('kxed 输入框不显示浏览器自带的清除键与加减键', async () => {
  const opened = await openPage(browser, '<input id="search" class="kxed-input" type="search" value="abc"><input id="switcher" class="kxed-fly-app-switcher-search-input" type="search" value="abc"><input id="number" class="kxed-input" type="number" value="1">', {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'input.css') } },
  })
  try {
    // 伪元素没有计算样式可读，按像素比：同一个框换成 type=text 后行尾应一模一样。
    const tail = async (id: string, type: string) => {
      await opened.page.evaluate(([i, t]) => (window.element<HTMLInputElement>(`#${i}`).type = t), [id, type])
      await opened.page.focus(`#${id}`)
      await opened.page.hover(`#${id}`)
      const box = defined(await opened.page.locator(`#${id}`).boundingBox(), `${id} 的布局盒`)
      return opened.page.screenshot({ clip: { x: box.x + box.width - 40, y: box.y, width: 40, height: box.height } })
    }
    for (const [id, type] of [
      ['search', 'search'],
      ['switcher', 'search'],
      ['number', 'number'],
    ]) {
      for (let n = 1; n <= 4; n++) {
        await opened.page.locator(`#${id}`).evaluate((input: HTMLInputElement, size) => {
          input.style.width = `${114 + size * 31}px`
          input.value = '7'.repeat(size)
        }, n)
        const native = await tail(id, type)
        const plain = await tail(id, 'text')
        expect(native.equals(plain), `${id} 的 ${n} 位内容行尾出现了浏览器自带的按键`).toBeTruthy()
      }
    }
  } finally {
    await opened.close()
  }
}, 15_000)
