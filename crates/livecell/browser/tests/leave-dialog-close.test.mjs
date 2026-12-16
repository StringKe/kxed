import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

const body = `<form id="f" action="/save" data-livecell-confirm-leave><input id="name" data-livecell-model="field:name" value=""></form><a id="out" href="/elsewhere">Out</a>`
const dialog = '#lc-livecell-leave'

test('未保存确认弹窗右上角有关闭键，点它关闭弹窗并留在原页', async () => {
  const opened = await openPage(browser, body)
  const { page } = opened
  try {
    await page.locator('#name').fill('draft')
    await page.locator('#out').click()
    await page.locator(dialog).waitFor()
    const close = page.locator(`${dialog} .kxed-modal-header > .kxed-close-button`)
    assert.equal(await close.count(), 1)
    assert.ok((await close.getAttribute('aria-label'))?.length > 0)
    await close.click()
    await page.locator(dialog).waitFor({ state: 'detached' })
    assert.equal(new URL(page.url()).pathname, '/')
    assert.equal(await page.locator('#name').inputValue(), 'draft')
  } finally {
    await opened.close()
  }
})
