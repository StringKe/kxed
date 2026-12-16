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

const body = `<form id="f" action="/save" data-livecell-confirm-leave><input id="name" data-livecell-model="field:name" value=""></form>`
const dialog = '#lc-livecell-leave'

async function openDirty() {
  const opened = await openPage(browser, body)
  const { page } = opened
  // 表单页是历史里的第二条记录，后退的目标是首页。
  await page.evaluate(() => history.pushState(null, '', '/form'))
  await page.locator('#name').fill('draft')
  return opened
}

test('有未保存修改时浏览器后退先弹确认，取消后停在表单页且历史恢复', async () => {
  const opened = await openDirty()
  const { page } = opened
  try {
    await page.evaluate(() => history.back())
    await page.locator(dialog).waitFor()
    assert.equal(new URL(page.url()).pathname, '/form')
    await page.locator(`${dialog} button.kxed-color-primary`).click()
    await page.locator(dialog).waitFor({ state: 'detached' })
    assert.equal(new URL(page.url()).pathname, '/form')
    assert.equal(await page.locator('#name').inputValue(), 'draft')
    // 取消后再后退仍然拦截，说明历史没有错位。
    await page.evaluate(() => history.back())
    await page.locator(dialog).waitFor()
    assert.equal(new URL(page.url()).pathname, '/form')
  } finally {
    await opened.close()
  }
})

test('有未保存修改时选择离开，后退照常到达上一条记录', async () => {
  const opened = await openDirty()
  const { page } = opened
  try {
    await page.evaluate(() => history.back())
    await page.locator(dialog).waitFor()
    await page.locator(`${dialog} button.kxed-button-default`).click()
    await page.waitForURL((url) => url.pathname === '/')
  } finally {
    await opened.close()
  }
})

test('没有未保存修改时后退不弹确认', async () => {
  const opened = await openPage(browser, body)
  const { page } = opened
  try {
    await page.evaluate(() => history.pushState(null, '', '/form'))
    await page.evaluate(() => history.back())
    await page.waitForURL((url) => url.pathname === '/')
    assert.equal(await page.locator(dialog).count(), 0)
  } finally {
    await opened.close()
  }
})
