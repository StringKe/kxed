import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

let browser: Browser
const extras = readFileSync(ASSETS + 'kxed-ui-extras.js', 'utf8')

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

it('没有核心 runtime 的静态页面上 ui-extras 也会换算 TimeDisplay', async () => {
  const body = `<time datetime="2026-10-19T03:28:05Z" data-livecell-local-time="datetime" data-livecell-tz="Asia/Shanghai">2026-10-19 03:28:05</time>`
  const opened = await openPage(browser, body, {
    runtime: false,
    head: '<script defer src="/kxed-ui-extras.js"></script>',
    files: { '/kxed-ui-extras.js': { type: 'text/javascript', body: extras } },
  })
  try {
    await opened.page.waitForFunction(() => document.querySelector('time')?.textContent === '2026-10-19 11:28:05')
    expect(await opened.page.evaluate(() => window.element('time').textContent)).toBe('2026-10-19 11:28:05')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
