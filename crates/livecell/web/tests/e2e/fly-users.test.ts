import { randomUUID } from 'node:crypto'
import { afterAll, beforeAll, describe, expect, it } from 'vite-plus/test'
import type { Browser, Locator, Page } from 'playwright-core'
import { defined } from '#tests/defined'
import { launch } from './support'

// 成员页与用户管理页挂在 examples/fly-tenant 上：`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；
// 单独运行时先 migrate up、db seed 并启动它，再设这两个变量运行本文件。缺变量时失败，不跳过，免得注入失效被计为通过。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
let browser: Browser

async function signIn(username: string, tenant: string, password = PASSWORD) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: 'en' })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill(username)
  await page.locator('input[name="password"]').fill(defined(password, '登录密码'))
  await Promise.all([page.waitForURL(`**/t/${tenant}/**`), page.locator('form button[type="submit"]').click()])
  return { page, close: () => context.close() }
}

// 每行最多平铺 3 个控件，「Act as this user」排在最前，放不下的动作在行内「More」菜单里。
async function rowAction(page: Page, username: string, action: string) {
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
function field(dialog: Locator, tag: string, name: string) {
  return dialog.locator(`${tag}[name$=".${name}"]`)
}

async function setUpTenant(page: Page, tenant: string, username: string) {
  await page.getByRole('link', { name: 'Tenants', exact: true }).click()
  await page.getByRole('link', { name: 'New Tenant', exact: true }).click()
  await page.waitForURL((url) => url.pathname === '/t/ops/tenants/create')
  expect(await page.getByLabel(/First member/).getAttribute('id')).toBe('username')
  await page.locator('#id').fill(tenant)
  await page.locator('#name').fill('E2E Tenant')
  await page.locator('#username').fill(username)
  await page.getByRole('button', { name: 'Create', exact: true }).click()
  await page.waitForURL((url) => url.pathname !== '/t/ops/tenants/create')
  await page.goto(`${BASE}/t/ops/tenants/${tenant}`)
  await page.getByText(tenant, { exact: true }).first().waitFor()
}

describe('fly-tenant 用户页与成员页', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  it('租户管理员从行内菜单改角色再改回，自己那一行带标记', async () => {
    const { page, close } = await signIn('alice', 'acme')
    try {
      await page.goto(`${BASE}/t/acme/members`)
      await page.getByRole('heading', { name: 'Members' }).waitFor()
      await page.getByText('alice (you)').waitFor()
      const row = page.getByRole('row').filter({ hasText: 'bob' })
      await row.getByLabel('Role: Member').click()
      const promote = page.getByRole('menuitem', { name: 'Administrator', exact: true })
      await promote.waitFor()
      expect(await page.getByRole('menuitem', { name: 'Member', exact: true }).count(), '菜单不列当前角色').toBe(0)
      await promote.click()
      await row.getByLabel('Role: Administrator').click()
      await page.getByRole('menuitem', { name: 'Member', exact: true }).click()
      await row.getByLabel('Role: Member').waitFor()
      await page.goto(`${BASE}/t/acme/users`)
      await page.getByRole('heading', { name: 'Access denied' }).waitFor()
      expect(await page.getByRole('table').count(), '租户管理员看不到用户列表').toBe(0)
    } finally {
      await close()
    }
  })

  it('operator 停用账户前要确认自己的密码，并能开通租户', async () => {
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
      expect(await row.getByText('Disabled', { exact: true }).count()).toBe(0)
      await setUpTenant(page, `e2e-${randomUUID()}`, 'dave')
    } finally {
      await close()
    }
  })

  it('在用户页删除用户后，该用户打开着的页面被登出', async () => {
    const stamp = randomUUID()
    const username = `e2e-user-${stamp}`
    const operator = await signIn('olivia', 'ops')
    let victim: Awaited<ReturnType<typeof signIn>> | undefined
    try {
      await operator.page.goto(`${BASE}/t/ops/users/create`)
      await operator.page.locator('#username').fill(username)
      await operator.page.locator('#password').fill(defined(PASSWORD, 'KXED_TEST_FLY_SEED_PASSWORD'))
      await operator.page.locator('button[data-livecell-click="$resource.save"]').click()
      await operator.page.waitForURL((url) => url.pathname !== '/t/ops/users/create')
      await operator.page.goto(`${BASE}/t/ops/users`)
      await setUpTenant(operator.page, `e2e-${stamp}`, username)

      victim = await signIn(username, `e2e-${stamp}`)
      await victim.page.setViewportSize({ width: 375, height: 812 })
      await victim.page.goto(`${BASE}/t/e2e-${stamp}/members`)
      const ownName = victim.page.getByText(`${username} (you)`, { exact: true })
      await ownName.waitFor()
      expect(await ownName.evaluate((node: HTMLElement) => node.scrollWidth <= node.clientWidth && node.scrollHeight <= node.clientHeight), '完整用户名与本人标记都可见').toBeTruthy()
      await operator.page.goto(`${BASE}/t/ops/users`)
      const remove = await rowAction(operator.page, username, 'Delete')
      await field(remove, 'input', 'current_password').fill(defined(PASSWORD, 'KXED_TEST_FLY_SEED_PASSWORD'))
      await remove.getByRole('button', { name: 'Delete', exact: true }).click()
      await remove.waitFor({ state: 'hidden' })
      await victim.page.waitForURL('**/account/login**')
    } finally {
      await victim?.close()
      await operator.close()
    }
  })
})
