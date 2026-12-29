import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser } from 'playwright-core'
import { horizontalOverflow, launch, openFlyPage, signIn, type SeedAccount } from './support'

// fly-tenant 各页面在 320px 宽下只看横向溢出；变量由 `cargo xtask browser-regression` 注入。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const VIEWPORT = { width: 320, height: 800 }
const PAGES: [SeedAccount | null, string][] = [
  [null, '/account/login'],
  [null, '/account/register'],
  ['alice', '/account/profile'],
  ['alice', '/t/acme/orders'],
  ['alice', '/t/acme/orders/create'],
  ['alice', '/t/acme/orders/import'],
  ['alice', '/t/acme/members'],
  ['olivia', '/t/ops/users'],
  ['olivia', '/t/ops/users/create'],
  ['olivia', '/settings/orders'],
  ['olivia', '/queues'],
  ['olivia', '/requests'],
]
let browser: Browser

beforeAll(async () => {
  if (!BASE) throw new Error('KXED_TEST_FLY_BASE_URL is not set; run cargo xtask browser-regression')
  browser = await launch()
})

afterAll(async () => {
  await browser?.close()
})

for (const [account, path] of PAGES) {
  it(`${path} 在 320px 宽下没有横向溢出`, async () => {
    const { page, close } = account ? await signIn(browser, account, { viewport: VIEWPORT }) : await openFlyPage(browser, { viewport: VIEWPORT })
    try {
      const response = await page.goto(`${BASE}${path}`)
      expect(response?.status()).toBe(200)
      expect(await horizontalOverflow(page), path).toBeLessThanOrEqual(0)
    } finally {
      await close()
    }
  })
}
