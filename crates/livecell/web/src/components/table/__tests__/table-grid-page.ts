import { readFileSync } from 'node:fs'
import type { Browser, Page } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll } from 'vite-plus/test'
import { launchBrowser, openPage, type OpenPageOptions } from '#tests/real-browser'

const STYLE = ['tokens.css', 'tokens-components.css', 'motion.css', 'surface.css', 'tables.css', 'table-view.css', 'table-column.css', 'fly-table-ux.css'].map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

// 在当前测试文件里启动一个浏览器；返回的 within 打开带表格样式的页面跑用例，返回页面报错。
export function useTablePage() {
  let browser: Browser

  beforeAll(async () => {
    browser = await launchBrowser()
  }, 60_000)

  afterAll(async () => {
    await browser?.close()
  }, 30_000)

  return async function within(body: string, run: (page: Page) => Promise<void>, options: OpenPageOptions = {}) {
    const head = `<style>${STYLE}</style>${options.head ?? ''}`
    const opened = await openPage(browser, body, { ...options, head })
    try {
      await run(opened.page)
      return await opened.failures()
    } finally {
      await opened.close()
    }
  }
}
