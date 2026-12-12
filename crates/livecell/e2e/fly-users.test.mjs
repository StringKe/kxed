import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { launch } from './support.mjs'

// 成员页与用户管理页挂在 examples/fly-tenant 上：`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；
// 单独运行时先 migrate up、db seed 并启动它，再设这两个变量运行本文件。缺变量时失败，不跳过，免得注入失效被计为通过。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
let browser

async function signIn(username, tenant, password = PASSWORD) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: 'en' })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill(username)
  await page.locator('input[name="password"]').fill(password)
  await Promise.all([page.waitForURL(`**/t/${tenant}/**`), page.locator('form button[type="submit"]').click()])
  return { page, close: () => context.close() }
}

// 每行最多平铺 3 个控件，「Act as this user」排在最前，放不下的动作在行内「More」菜单里。
async function rowAction(page, username, action) {
  const row = page.getByRole('row').filter({ hasText: username })
  await row
    .getByRole('button', { name: 'More', exact: true })
    .or(row.getByRole('button', { name: action, exact: true }))
    .first()
    .waitFor()
  const inline = row.getByRole('button', { name: action, exact: true })
  if (await inline.isVisible()) {
    await inline.click()
  } else {
    await row.getByRole('button', { name: 'More', exact: true }).click()
    await row.getByRole('menuitem', { name: action, exact: true }).click()
  }
  const dialog = page.getByRole('dialog')
  await dialog.waitFor()
  return dialog
}

// 弹窗表单在 `$modal:<动作>` 作用域下渲染，控件 name 是「作用域.字段名」。
function field(dialog, tag, name) {
  return dialog.locator(`${tag}[name$=".${name}"]`)
}

async function setUpTenant(page, tenant, username) {
  await page.getByRole('link', { name: 'Tenants', exact: true }).click()
  await page.getByRole('link', { name: 'New Tenant', exact: true }).click()
  await page.waitForURL((url) => url.pathname === '/t/ops/tenants/create')
  assert.equal(await page.getByLabel(/First member/).getAttribute('id'), 'username')
  await page.locator('#id').fill(tenant)
  await page.locator('#name').fill('E2E Tenant')
  await page.locator('#username').fill(username)
  await page.getByRole('button', { name: 'Create', exact: true }).click()
  await page.waitForURL((url) => url.pathname !== '/t/ops/tenants/create')
  await page.goto(`${BASE}/t/ops/tenants/${tenant}`)
  await page.getByText(tenant, { exact: true }).first().waitFor()
}

describe('fly-tenant user and member pages', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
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
      const rolePanel = dialog.locator('[data-livecell-field$=".role"] .kxed-select-panel')
      const options = await rolePanel.locator('[role="option"]').evaluateAll((items) => items.map((item) => item.dataset.kxedValue).filter(Boolean))
      assert.deepEqual(options, ['admin', 'member'])
      const labels = await rolePanel.locator('[role="option"]').evaluateAll((items) => items.filter((item) => item.dataset.kxedValue).map((item) => item.textContent.trim()))
      assert.deepEqual(labels, ['Administrator', 'Member'], 'options show the role labels from the application catalog')
      assert.equal(await field(dialog, 'input', 'role').inputValue(), '', 'no role is preselected, least of all the highest one')
      await rolePanel.locator('.kxed-select-trigger').click()
      await rolePanel.locator('[role="option"][data-kxed-value="member"]').click()
      await dialog.getByRole('button', { name: 'Change role', exact: true }).click()
      await dialog.waitFor({ state: 'hidden' })
      await page.goto(`${BASE}/t/acme/users`)
      await page.getByRole('heading', { name: 'Access denied' }).waitFor()
      assert.equal(await page.getByRole('table').count(), 0, 'a tenant admin sees no user list')
    } finally {
      await close()
    }
  })

  test('the operator confirms their own password before disabling an account and sets up a tenant', async () => {
    const { page, close } = await signIn('olivia', 'ops')
    try {
      await page.goto(`${BASE}/t/ops/orders`)
      await page.getByRole('heading', { name: 'Access denied' }).waitFor()
      await page.goto(`${BASE}/t/ops/users`)
      await page.getByRole('heading', { name: 'Users' }).waitFor()
      await page.getByText('olivia (you)').waitFor()
      const disable = await rowAction(page, 'bob', 'Disable')
      await field(disable, 'input', 'current_password').fill('not the password')
      await disable.getByRole('button', { name: 'Disable', exact: true }).click()
      await disable.getByText('The password is incorrect').waitFor()
      await disable.getByRole('button', { name: 'Cancel', exact: true }).click()
      const row = page.getByRole('row').filter({ hasText: 'bob' })
      assert.equal(await row.getByText('Disabled', { exact: true }).count(), 0)
      await setUpTenant(page, `e2e-${randomUUID()}`, 'dave')
    } finally {
      await close()
    }
  })

  test('deleting a user from the users page signs out the page they have open', async () => {
    const stamp = randomUUID()
    const username = `e2e-user-${stamp}`
    const operator = await signIn('olivia', 'ops')
    let victim
    try {
      await operator.page.goto(`${BASE}/t/ops/users/create`)
      await operator.page.locator('#username').fill(username)
      await operator.page.locator('#password').fill(PASSWORD)
      await operator.page.locator('button[data-livecell-click="$resource.save"]').click()
      await operator.page.waitForURL((url) => url.pathname !== '/t/ops/users/create')
      await operator.page.goto(`${BASE}/t/ops/users`)
      await setUpTenant(operator.page, `e2e-${stamp}`, username)

      victim = await signIn(username, `e2e-${stamp}`)
      await victim.page.setViewportSize({ width: 375, height: 812 })
      await victim.page.goto(`${BASE}/t/e2e-${stamp}/members`)
      const ownName = victim.page.getByText(`${username} (you)`, { exact: true })
      await ownName.waitFor()
      assert.ok(await ownName.evaluate((node) => node.scrollWidth <= node.clientWidth && node.scrollHeight <= node.clientHeight), 'the full username and self marker are visible')
      await operator.page.goto(`${BASE}/t/ops/users`)
      const remove = await rowAction(operator.page, username, 'Delete')
      await field(remove, 'input', 'current_password').fill(PASSWORD)
      await remove.getByRole('button', { name: 'Delete', exact: true }).click()
      await remove.waitFor({ state: 'hidden' })
      await victim.page.waitForURL('**/account/login**')
    } finally {
      await victim?.close()
      await operator.close()
    }
  })
})
