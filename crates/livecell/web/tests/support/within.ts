import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect } from 'vite-plus/test'
import { launchBrowser, openPage, type OpenPageOptions } from './real-browser'

// 在当前测试文件里启动一个浏览器；返回的 within 打开页面跑用例，结束时断言页面没有报错与 CSP 违规。
export function useBrowser() {
  let browser: Browser

  beforeAll(async () => {
    browser = await launchBrowser()
  }, 60_000)

  afterAll(async () => {
    await browser?.close()
  }, 30_000)

  return async function within(body: string, run: (page: Page) => Promise<unknown>, options?: OpenPageOptions) {
    const opened = await openPage(browser, body, options)
    try {
      await run(opened.page)
      expect(await opened.failures()).toStrictEqual([])
    } finally {
      await opened.close()
    }
  }
}

export const value = (page: Page, selector: string) => page.locator(selector).inputValue()
