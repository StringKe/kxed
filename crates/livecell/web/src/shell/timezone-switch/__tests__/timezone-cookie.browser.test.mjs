import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { launchBrowser } from '#tests/real-browser'
import { afterAll, beforeAll, test } from 'vite-plus/test'

const script = readFileSync(ASSETS + 'timezone-cookie.js', 'utf8')
const BODY = '<div data-kxed-tz-cookie="app_tz"><button data-kxed-timezone-option="Asia/Dubai">Dubai</button></div><span hidden data-kxed-tz-set-cookie="kxed_tz=UTC; Path=/"></span><script src="/timezone-cookie.js"></script>'
let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

for (const [protocol, secure] of [
  ['http:', false],
  ['https:', true],
]) {
  test(`the timezone cookie script writes the picked and the server cookie over ${protocol}`, async () => {
    const context = await browser.newContext()
    try {
      const page = await context.newPage()
      await page.route('**/*', (route) => (route.request().url().endsWith('.js') ? route.fulfill({ contentType: 'text/javascript', body: script }) : route.fulfill({ contentType: 'text/html', body: BODY })))
      await page.goto(`${protocol}//kxed.test/`)
      await page.click('button')
      await page.evaluate(() => document.querySelector('[data-kxed-tz-set-cookie]').setAttribute('data-kxed-tz-set-cookie', 'kxed_tz=Asia%2FTokyo; Path=/'))
      const cookies = async () => (await context.cookies()).map(({ name, value, secure }) => `${name}=${value} ${secure}`).sort()
      const expected = [`app_tz=Asia%2FDubai ${secure}`, `kxed_tz=Asia%2FTokyo ${secure}`]
      await page.waitForFunction(() => document.cookie.includes('kxed_tz=Asia%2FTokyo'))
      assert.deepEqual(await cookies(), expected)
    } finally {
      await context.close()
    }
  })
}
