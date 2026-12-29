import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

it('已生效的轻筛选键用键盘聚焦时有焦点环', async () => {
  const opened = await openPage(browser, '<button type="button" class="kxed-light-filter-trigger" data-kxed-active="true" aria-expanded="false">状态</button>', {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css('tokens.css', 'tokens-components.css', 'livecell.css', 'filter-light.css') } },
  })
  try {
    const trigger = opened.page.getByRole('button', { name: '状态' })
    const outline = () => trigger.evaluate((element) => getComputedStyle(element).outlineStyle)
    expect(await outline()).toBe('none')
    await opened.page.keyboard.press('Tab')
    expect(await outline()).toBe('solid')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}, 30_000)
