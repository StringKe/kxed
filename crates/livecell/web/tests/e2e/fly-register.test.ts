import { afterAll, beforeAll, describe, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import { expectAccessible, launch } from './support'

// 自助注册页挂在 examples/fly-tenant 上（`with_registration()`）：`cargo xtask browser-regression` 迁移、写种子并启动它后注入 KXED_TEST_FLY_BASE_URL；
// 缺变量时失败，不跳过。每个用例注册一个新用户名，注册占的来源额度与登录共用，用例只注册必要的次数。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = 'e2e-register-password'
let browser: Browser

async function openContext() {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: 'en' })
  const page = await context.newPage()
  return { page, close: () => context.close() }
}

const input = (page: Page, name: string) => page.locator(`input[name="${name}"]`)

async function fill(page: Page, username: string, password: string, confirmation = password) {
  await input(page, 'username').fill(username)
  await input(page, 'password').fill(password)
  await input(page, 'password_confirmation').fill(confirmation)
}

describe('fly-tenant 自助注册', () => {
  beforeAll(async () => {
    if (!BASE) throw new Error('KXED_TEST_FLY_BASE_URL is not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  it('访客从登录页进入注册，完成后以登录状态落到账户页', async () => {
    const { page, close } = await openContext()
    try {
      const username = `e2e-register-${Date.now()}`
      await page.goto(`${BASE}/account/login`)
      await expectAccessible(page)
      await Promise.all([page.waitForURL('**/account/register'), page.getByRole('link', { name: 'Create an account' }).click()])
      await page.getByRole('heading', { name: 'Create account' }).waitFor()
      await expectAccessible(page)
      await fill(page, username, PASSWORD)
      // 新账户不属于任何租户，home 带 `{tenant}` 时落到账户页，在那里等租户管理员邀请。
      await Promise.all([page.waitForURL('**/account/profile'), page.getByRole('button', { name: 'Create account' }).click()])
      expect(await input(page, 'display_name').inputValue()).toBe(username)
      await expectAccessible(page)
      await page.goto(`${BASE}/account/login`)
      await page.waitForURL('**/account/profile')
    } finally {
      await close()
    }
  })

  it('两次密码不一致或用户名被占用时停在表单并保留用户名', async () => {
    const { page, close } = await openContext()
    try {
      await page.goto(`${BASE}/account/register`)
      await fill(page, 'mismatch-check', PASSWORD, 'a different password')
      await page.getByRole('button', { name: 'Create account' }).click()
      await page.getByText('The passwords do not match').waitFor()
      await expectAccessible(page)
      expect(await input(page, 'username').inputValue()).toBe('mismatch-check')
      expect(await input(page, 'password').inputValue(), '密码要重新输入').toBe('')

      await fill(page, 'alice', PASSWORD)
      await page.getByRole('button', { name: 'Create account' }).click()
      await page.getByText('Username is already taken').waitFor()
      expect(await input(page, 'username').inputValue()).toBe('alice')
      expect(new URL(page.url()).pathname).toBe('/account/register')
    } finally {
      await close()
    }
  })
})
