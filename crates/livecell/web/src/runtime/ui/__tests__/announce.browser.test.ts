import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 标记照 src/page/document.rs 的输出。
const region = (level: string) => `<div aria-live="${level}" aria-relevant="additions" class="kxed-sr-only" id="kxed-announce-${level}" role="log"></div>`

async function within(body: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, body, {
    application: '<script defer src="/announce.js"></script>',
    files: { '/announce.js': { type: 'text/javascript', body: await bundle('src/runtime/ui/__tests__/announce-entry.ts') } },
  })
  try {
    await opened.page.waitForFunction(() => typeof window.announce === 'function')
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const lines = (page: Page, level: string) => page.locator(`#kxed-announce-${level}[role="log"][aria-live="${level}"] > *`).allTextContents()

it('announce 按紧急程度写进服务端渲染的播报区，同一段脚本里的重复只写一次，之后相同文本再写一条', async () => {
  await within(region('polite') + region('assertive'), async (page) => {
    await page.evaluate(() => {
      window.announce('3 results')
      window.announce('3 results')
      window.announce('  ')
      window.announce('Upload failed', { assertive: true })
    })
    expect(await lines(page, 'polite')).toStrictEqual(['3 results'])
    expect(await lines(page, 'assertive')).toStrictEqual(['Upload failed'])
    await page.evaluate(() => window.announce('3 results'))
    expect(await lines(page, 'polite')).toStrictEqual(['3 results', '3 results'])
    expect(await page.getByRole('log').count()).toBe(2)
  })
})

it('念过的文字到时移除，没有外壳的页面第一次播报时补上播报区', async () => {
  await within('<p>bare</p>', async (page) => {
    await page.clock.install()
    await page.evaluate(() => window.announce('Saved'))
    expect(await lines(page, 'polite')).toStrictEqual(['Saved'])
    await page.clock.runFor(7_000)
    expect(await lines(page, 'polite')).toStrictEqual([])
  })
})
