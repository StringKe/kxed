import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { bundle, launchBrowser, nextFrame, openPage } from '#tests/real-browser'
import type { ResultWindow } from './secret-reveal-entry'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const body = (result = '', count = 1) => `<main id="page">
  <header class="kxed-panel-topbar" style="position:sticky;top:0;height:56px">Panel</header>
  <div style="height:140px">Projects</div>
  ${result ? `<section data-kxed-secret-reveal="once" style="height:250px"><button data-livecell-copy="${result}">Copy</button></section>` : ''}
  <div style="height:3000px">Rows ${count}</div>
</main>`
const render = async (page: Page, result?: string, count?: number) => {
  await page.evaluate((html) => (window as ResultWindow).renderResult(html), body(result, count))
  await nextFrame(page)
  await nextFrame(page)
}
const visible = (page: Page) =>
  page.evaluate(() => {
    const rect = window.element('[data-kxed-secret-reveal]').getBoundingClientRect()
    return rect.top >= window.element('header').getBoundingClientRect().bottom && rect.bottom <= innerHeight
  })

for (const viewport of [
  { width: 390, height: 844 },
  { width: 1360, height: 900 },
]) {
  it(`宽 ${viewport.width}px 时新的一次性结果滚进视口，无关更新保持滚动位置`, async () => {
    const entry = await bundle('src/runtime/session/__tests__/secret-reveal-entry.ts')
    const opened = await openPage(browser, body(), {
      runtime: false,
      viewport,
      application: '<script defer src="/result.js"></script>',
      files: { '/result.js': { type: 'text/javascript', body: entry } },
    })
    try {
      const { page } = opened
      await page.waitForFunction(() => typeof (window as ResultWindow).renderResult === 'function')
      await page.evaluate(() => scrollTo(0, 900))
      await render(page, 'first')
      expect(await visible(page)).toBe(true)
      await page.evaluate(() => scrollTo(0, 1050))
      await render(page, 'first', 2)
      expect(await page.evaluate(() => scrollY)).toBe(1050)
      await render(page, 'next', 2)
      expect(await visible(page)).toBe(true)
      const list = page.url()
      await page.evaluate((html) => {
        ;(window as ResultWindow).renderResult(html)
        scrollTo(0, 940)
        ;(window as ResultWindow).navigateResult('/projects/create', html)
      }, body())
      await nextFrame(page)
      await page.evaluate(
        ([url, html]) => {
          scrollTo(0, 0)
          ;(window as ResultWindow).navigateResult(url, html)
        },
        [list, body()] as const,
      )
      await nextFrame(page)
      expect(await page.evaluate(() => scrollY), '返回时没有新结果就恢复列表位置').toBe(940)
      await page.evaluate((html) => (window as ResultWindow).navigateResult('/projects/create', html), body())
      await nextFrame(page)
      await page.evaluate(([url, html]) => (window as ResultWindow).navigateResult(url, html), [list, body('after-create')] as const)
      await nextFrame(page)
      await nextFrame(page)
      expect(await visible(page), '新结果优先于保存的列表位置').toBe(true)
      expect(await opened.failures()).toStrictEqual([])
    } finally {
      await opened.close()
    }
  })
}

it('新的资源反馈横幅滚进视口，并覆盖保存的列表滚动位置', async () => {
  const entry = await bundle('src/runtime/session/__tests__/secret-reveal-entry.ts')
  const feedbackBody = (id = '', count = 1) => `<main id="page">
  <header class="kxed-panel-topbar" style="position:sticky;top:0;height:56px">Panel</header>
  <div style="height:140px">Channels</div>
  ${id ? `<div class="kxed-resource-feedback" data-kxed-resource-feedback="true" data-kxed-feedback-id="${id}" style="height:120px"><div>Notice ${id}</div></div>` : ''}
  <div style="height:3000px">Rows ${count}</div>
</main>`
  const opened = await openPage(browser, feedbackBody(), {
    runtime: false,
    viewport: { width: 1360, height: 900 },
    application: '<script defer src="/result.js"></script>',
    files: { '/result.js': { type: 'text/javascript', body: entry } },
  })
  try {
    const { page } = opened
    await page.waitForFunction(() => typeof (window as ResultWindow).renderResult === 'function')
    const bannerVisible = () =>
      page.evaluate(() => {
        const rect = window.element('[data-kxed-resource-feedback]').getBoundingClientRect()
        return rect.top >= window.element('header').getBoundingClientRect().bottom && rect.bottom <= innerHeight
      })
    await page.evaluate(() => scrollTo(0, 900))
    await page.evaluate((html) => (window as ResultWindow).renderResult(html), feedbackBody('1', 1))
    await nextFrame(page)
    await nextFrame(page)
    expect(await bannerVisible()).toBe(true)
    await page.evaluate(() => scrollTo(0, 1050))
    await page.evaluate((html) => (window as ResultWindow).renderResult(html), feedbackBody('1', 2))
    await nextFrame(page)
    await nextFrame(page)
    expect(await page.evaluate(() => scrollY), '反馈 id 没变时滚动位置不跳').toBe(1050)
    await page.evaluate((html) => (window as ResultWindow).renderResult(html), feedbackBody('2', 2))
    await nextFrame(page)
    await nextFrame(page)
    expect(await bannerVisible(), '新的反馈 id 滚进视口').toBe(true)
    const list = page.url()
    await page.evaluate((html) => {
      ;(window as ResultWindow).renderResult(html)
      scrollTo(0, 940)
      ;(window as ResultWindow).navigateResult('/channels/create', html)
    }, feedbackBody())
    await nextFrame(page)
    await page.evaluate(([url, html]) => (window as ResultWindow).navigateResult(url, html), [list, feedbackBody('3', 1)] as const)
    await nextFrame(page)
    await nextFrame(page)
    expect(await bannerVisible(), '新建后的新反馈覆盖保存的列表滚动位置').toBe(true)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
