import assert from 'node:assert/strict'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { launch } from './support.mjs'

// 成员页与用户管理页挂在 examples/fly-tenant 上：`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；
// 单独运行时先 migrate up、db seed 并启动它，再设这两个变量运行本文件。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
let browser

async function signIn(username, tenant) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: 'en' })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill(username)
  await page.locator('input[name="password"]').fill(PASSWORD)
  await Promise.all([page.waitForURL(`**/t/${tenant}/**`), page.locator('form button[type="submit"]').click()])
  return { page, close: () => context.close() }
}

async function rowAction(page, username, action) {
  const row = page.getByRole('row').filter({ hasText: username })
  await row.getByRole('button', { name: action, exact: true }).click()
  const dialog = page.getByRole('dialog')
  await dialog.waitFor()
  return dialog
}

// 弹窗表单在 `$modal:<动作>` 作用域下渲染，控件 name 是「作用域.字段名」。
function field(dialog, tag, name) {
  return dialog.locator(`${tag}[name$=".${name}"]`)
}

describe.skipIf(!BASE || !PASSWORD)('fly-tenant account and member pages', () => {
  beforeAll(async () => {
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  test('a tenant admin picks roles from the declared list and sees their own row marked', async () => {
    const { page, close } = await signIn('alice', 'acme')
    try {
      await page.goto(`${BASE}/t/acme/members`)
      await page.getByRole('heading', { name: 'Members' }).waitFor()
      await page.getByText('alice (you)').waitFor()
      const dialog = await rowAction(page, 'bob', 'Change role')
      const options = await field(dialog, 'select', 'role')
        .locator('option')
        .evaluateAll((items) => items.map((item) => item.value).filter(Boolean))
      assert.deepEqual(options, ['admin', 'member'])
      assert.equal(await field(dialog, 'select', 'role').inputValue(), '', 'no role is preselected, least of all the highest one')
      await field(dialog, 'select', 'role').selectOption('member')
      await dialog.getByRole('button', { name: 'Change role', exact: true }).click()
      await dialog.waitFor({ state: 'hidden' })
      await page.goto(`${BASE}/t/acme/accounts`)
      await page.getByRole('heading', { name: 'Access denied' }).waitFor()
      assert.equal(await page.getByRole('table').count(), 0, 'a tenant admin sees no account list')
    } finally {
      await close()
    }
  })

  test('the operator confirms their own password before disabling an account and sets up a tenant', async () => {
    const { page, close } = await signIn('olivia', 'ops')
    try {
      await page.goto(`${BASE}/t/ops/accounts`)
      await page.getByRole('heading', { name: 'Users' }).waitFor()
      await page.getByText('olivia (you)').waitFor()
      const disable = await rowAction(page, 'bob', 'Disable')
      await field(disable, 'input', 'current_password').fill('not the password')
      await disable.getByRole('button', { name: 'Disable', exact: true }).click()
      await disable.getByText('The password is incorrect').waitFor()
      await disable.getByRole('button', { name: 'Cancel', exact: true }).click()
      const row = page.getByRole('row').filter({ hasText: 'bob' })
      assert.equal(await row.getByText('Disabled', { exact: true }).count(), 0)

      const tenant = `e2e-${Date.now()}`
      await page.getByRole('button', { name: 'Set up tenant', exact: true }).click()
      const setup = page.getByRole('dialog')
      await field(setup, 'input', 'tenant_id').fill(tenant)
      await field(setup, 'input', 'tenant_name').fill('E2E Tenant')
      await field(setup, 'input', 'username').fill('dave')
      await setup.getByRole('button', { name: 'Set up tenant', exact: true }).click()
      await setup.waitFor({ state: 'hidden' })
    } finally {
      await close()
    }
  })
})
