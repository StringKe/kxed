import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'
import type { Browser } from 'playwright-core'

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

it('存进 Alpine 状态的 $kxed.fields 能读写，并刷新依赖它的表达式', async () => {
  const opened = await openPage(browser, `<div x-data="{ fields: $kxed.fields }"><button id="write" x-on:click="fields.set('kind', 'b')"></button><span id="shown" x-text="fields.get('kind')"></span></div>`)
  try {
    await opened.page.click('#write')
    await opened.page.waitForFunction(() => window.element('#shown').textContent === 'b')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
