import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { bundle, launchBrowser, nextFrame, openPage } from '#tests/real-browser'

let browser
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
const render = async (page, result, count) => {
  await page.evaluate((html) => window.renderResult(html), body(result, count))
  await nextFrame(page)
  await nextFrame(page)
}
const visible = (page) =>
  page.evaluate(() => {
    const rect = document.querySelector('[data-kxed-secret-reveal]').getBoundingClientRect()
    return rect.top >= document.querySelector('header').getBoundingClientRect().bottom && rect.bottom <= innerHeight
  })

for (const viewport of [
  { width: 390, height: 844 },
  { width: 1360, height: 900 },
]) {
  test(`a fresh one-time result is in view and unrelated updates keep the scroll position at ${viewport.width}px`, async () => {
    const entry = await bundle('src/runtime/session/__tests__/secret-reveal-entry.mjs')
    const opened = await openPage(browser, body(), {
      runtime: false,
      viewport,
      application: '<script defer src="/result.js"></script>',
      files: { '/result.js': { type: 'text/javascript', body: entry } },
    })
    try {
      const { page } = opened
      await page.waitForFunction(() => typeof window.renderResult === 'function')
      await page.evaluate(() => scrollTo(0, 900))
      await render(page, 'first')
      assert.equal(await visible(page), true)
      await page.evaluate(() => scrollTo(0, 1050))
      await render(page, 'first', 2)
      assert.equal(await page.evaluate(() => scrollY), 1050)
      await render(page, 'next', 2)
      assert.equal(await visible(page), true)
      const list = page.url()
      await page.evaluate((html) => {
        window.renderResult(html)
        scrollTo(0, 940)
        window.navigateResult('/projects/create', html)
      }, body())
      await nextFrame(page)
      await page.evaluate(
        ([url, html]) => {
          scrollTo(0, 0)
          window.navigateResult(url, html)
        },
        [list, body()],
      )
      await nextFrame(page)
      assert.equal(await page.evaluate(() => scrollY), 940, 'return without a new result restores the list position')
      await page.evaluate((html) => window.navigateResult('/projects/create', html), body())
      await nextFrame(page)
      await page.evaluate(([url, html]) => window.navigateResult(url, html), [list, body('after-create')])
      await nextFrame(page)
      await nextFrame(page)
      assert.equal(await visible(page), true, 'new result takes precedence over the saved list position')
      assert.deepEqual(await opened.failures(), [])
    } finally {
      await opened.close()
    }
  })
}

test('a fresh resource feedback banner scrolls into view and overrides saved list scroll', async () => {
  const entry = await bundle('src/runtime/session/__tests__/secret-reveal-entry.mjs')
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
    await page.waitForFunction(() => typeof window.renderResult === 'function')
    const bannerVisible = () =>
      page.evaluate(() => {
        const rect = document.querySelector('[data-kxed-resource-feedback]').getBoundingClientRect()
        return rect.top >= document.querySelector('header').getBoundingClientRect().bottom && rect.bottom <= innerHeight
      })
    await page.evaluate(() => scrollTo(0, 900))
    await page.evaluate((html) => window.renderResult(html), feedbackBody('1', 1))
    await nextFrame(page)
    await nextFrame(page)
    assert.equal(await bannerVisible(), true)
    await page.evaluate(() => scrollTo(0, 1050))
    await page.evaluate((html) => window.renderResult(html), feedbackBody('1', 2))
    await nextFrame(page)
    await nextFrame(page)
    assert.equal(await page.evaluate(() => scrollY), 1050, 'same feedback id does not jump scroll')
    await page.evaluate((html) => window.renderResult(html), feedbackBody('2', 2))
    await nextFrame(page)
    await nextFrame(page)
    assert.equal(await bannerVisible(), true, 'new feedback id scrolls into view')
    const list = page.url()
    await page.evaluate((html) => {
      window.renderResult(html)
      scrollTo(0, 940)
      window.navigateResult('/channels/create', html)
    }, feedbackBody())
    await nextFrame(page)
    await page.evaluate(([url, html]) => window.navigateResult(url, html), [list, feedbackBody('3', 1)])
    await nextFrame(page)
    await nextFrame(page)
    assert.equal(await bannerVisible(), true, 'new feedback after create overrides saved list scroll')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
