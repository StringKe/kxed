import assert from 'node:assert/strict'
import { afterAll, beforeAll } from 'vite-plus/test'
import { launchBrowser, openPage } from './real-browser.mjs'

// 在当前测试文件里启动一个浏览器；返回的 within 打开页面跑用例，结束时断言页面没有报错与 CSP 违规。
export function useBrowser() {
  let browser

  beforeAll(async () => {
    browser = await launchBrowser()
  }, 60_000)

  afterAll(async () => {
    await browser?.close()
  }, 30_000)

  return async function within(body, run, options) {
    const opened = await openPage(browser, body, options)
    try {
      await run(opened.page)
      assert.deepEqual(await opened.failures(), [])
    } finally {
      await opened.close()
    }
  }
}

export const value = (page, selector) => page.locator(selector).inputValue()
