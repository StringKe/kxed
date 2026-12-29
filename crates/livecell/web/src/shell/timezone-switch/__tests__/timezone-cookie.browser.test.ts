import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { installPageHelpers } from '#tests/page-helpers'
import { ASSETS } from '#tests/paths'
import { launchBrowser } from '#tests/real-browser'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'

const script = readFileSync(ASSETS + 'timezone-cookie.js', 'utf8')
const BODY = '<div data-kxed-tz-cookie="app_tz"><button data-kxed-timezone-option="Asia/Dubai">Dubai</button></div><span hidden data-kxed-tz-set-cookie="kxed_tz=UTC; Path=/"></span><script src="/timezone-cookie.js"></script>'
let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

const PROTOCOLS: [string, boolean][] = [
  ['http:', false],
  ['https:', true],
]
for (const [protocol, secure] of PROTOCOLS) {
  it(`${protocol} 下时区 cookie 脚本写入所选时区与服务端下发的 cookie`, async () => {
    const context = await browser.newContext()
    try {
      await installPageHelpers(context)
      const page = await context.newPage()
      await page.route('**/*', (route) => (route.request().url().endsWith('.js') ? route.fulfill({ contentType: 'text/javascript', body: script }) : route.fulfill({ contentType: 'text/html', body: BODY })))
      await page.goto(`${protocol}//kxed.test/`)
      await page.click('button')
      await page.evaluate(() => window.element('[data-kxed-tz-set-cookie]').setAttribute('data-kxed-tz-set-cookie', 'kxed_tz=Asia%2FTokyo; Path=/'))
      const cookies = async () => (await context.cookies()).map(({ name, value, secure }) => `${name}=${value} ${secure}`).sort()
      const expected = [`app_tz=Asia%2FDubai ${secure}`, `kxed_tz=Asia%2FTokyo ${secure}`]
      await page.waitForFunction(() => document.cookie.includes('kxed_tz=Asia%2FTokyo'))
      expect(await cookies()).toStrictEqual(expected)
    } finally {
      await context.close()
    }
  })
}
