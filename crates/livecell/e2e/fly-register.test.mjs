import assert from 'node:assert/strict'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { launch } from './support.mjs'

// 自助注册页挂在 examples/fly-tenant 上（`with_registration()`）：`cargo xtask browser-regression` 迁移、写种子并启动它后注入 KXED_TEST_FLY_BASE_URL；
// 缺变量时失败，不跳过。每个用例注册一个新用户名，注册占的来源额度与登录共用，用例只注册必要的次数。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = 'e2e-register-password'
let browser

async function openContext() {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: 'en' })
  const page = await context.newPage()
  return { page, close: () => context.close() }
}

const input = (page, name) => page.locator(`input[name="${name}"]`)

async function fill(page, username, password, confirmation = password) {
  await input(page, 'username').fill(username)
  await input(page, 'password').fill(password)
  await input(page, 'password_confirmation').fill(confirmation)
}

describe('fly-tenant self-registration', () => {
  beforeAll(async () => {
    if (!BASE) throw new Error('KXED_TEST_FLY_BASE_URL is not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  test('a visitor goes from the sign-in page through registration to their account page, signed in', async () => {
    const { page, close } = await openContext()
    try {
      const username = `e2e-register-${Date.now()}`
      await page.goto(`${BASE}/account/login`)
      await Promise.all([page.waitForURL('**/account/register'), page.getByRole('link', { name: 'Create an account' }).click()])
      await page.getByRole('heading', { name: 'Create account' }).waitFor()
      await fill(page, username, PASSWORD)
      // 新账户不属于任何租户，home 带 `{tenant}` 时落到账户页，在那里等租户管理员邀请。
      await Promise.all([page.waitForURL('**/account/profile'), page.getByRole('button', { name: 'Create account' }).click()])
      assert.equal(await input(page, 'display_name').inputValue(), username)
      await page.goto(`${BASE}/account/login`)
      await page.waitForURL('**/account/profile')
    } finally {
      await close()
    }
  })

  test('mismatched passwords and a taken username keep the form and the username', async () => {
    const { page, close } = await openContext()
    try {
      await page.goto(`${BASE}/account/register`)
      await fill(page, 'mismatch-check', PASSWORD, 'a different password')
      await page.getByRole('button', { name: 'Create account' }).click()
      await page.getByText('The passwords do not match').waitFor()
      assert.equal(await input(page, 'username').inputValue(), 'mismatch-check')
      assert.equal(await input(page, 'password').inputValue(), '', 'passwords are typed again')

      await fill(page, 'alice', PASSWORD)
      await page.getByRole('button', { name: 'Create account' }).click()
      await page.getByText('Username is already taken').waitFor()
      assert.equal(await input(page, 'username').inputValue(), 'alice')
      assert.equal(new URL(page.url()).pathname, '/account/register')
    } finally {
      await close()
    }
  })
})
