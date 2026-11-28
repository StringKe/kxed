import assert from 'node:assert/strict'
import { afterAll, beforeAll, describe, test } from 'vite-plus/test'
import { launch } from './support.mjs'

// 订单回收站挂在 examples/fly-tenant 上：`cargo xtask browser-regression` 迁移、写种子并启动它后注入这两个变量；缺变量时失败，不跳过。
// 每个用例新建一张自己的订单，引用号带时间戳，重复运行不撞唯一约束。
const BASE = process.env.KXED_TEST_FLY_BASE_URL?.replace(/\/$/, '')
const PASSWORD = process.env.KXED_TEST_FLY_SEED_PASSWORD
let browser

async function signIn(username, tenant = 'acme') {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: 'en' })
  const page = await context.newPage()
  await page.goto(`${BASE}/account/login`)
  await page.locator('input[name="username"]').fill(username)
  await page.locator('input[name="password"]').fill(PASSWORD)
  await Promise.all([page.waitForURL(`**/t/${tenant}/**`), page.locator('form button[type="submit"]').click()])
  return { page, close: () => context.close() }
}

async function createOrder(page, reference) {
  await page.goto(`${BASE}/t/acme/orders/create`)
  await page.locator('input[name$="reference"]').fill(reference)
  await page.locator('input[name$="title"]').fill(`Trash check ${reference}`)
  await page.locator('input[name$="amount"]').fill('12')
  await page.getByRole('button', { name: 'Create', exact: true }).click()
  await page.waitForURL((url) => !url.pathname.endsWith('/create'))
}

async function deleteFromList(page, reference) {
  await page.goto(`${BASE}/t/acme/orders`)
  const row = page.getByRole('row').filter({ hasText: reference })
  await row.getByRole('button', { name: 'More', exact: true }).click()
  await row.getByRole('menuitem', { name: 'Delete', exact: true }).click()
  const confirm = page.getByRole('alertdialog')
  await confirm.getByText('You can restore it from the trash.').waitFor()
  await confirm.getByRole('button', { name: 'Delete', exact: true }).click()
  await row.waitFor({ state: 'detached' })
}

describe('fly-tenant order trash', () => {
  beforeAll(async () => {
    if (!BASE || !PASSWORD) throw new Error('KXED_TEST_FLY_BASE_URL and KXED_TEST_FLY_SEED_PASSWORD are not set; run cargo xtask browser-regression')
    browser = await launch()
  })

  afterAll(async () => {
    await browser?.close()
  })

  test('a deleted order waits in the trash and goes back to the list when restored', async () => {
    const { page, close } = await signIn('alice')
    try {
      const reference = `TRASH-${Date.now()}`
      await createOrder(page, reference)
      await deleteFromList(page, reference)
      await Promise.all([page.waitForURL('**/t/acme/orders?trashed=1'), page.getByRole('link', { name: 'Trash', exact: true }).click()])
      await page.getByRole('heading', { name: 'Deleted Orders' }).waitFor()
      assert.equal(await page.getByRole('link', { name: 'New Order' }).count(), 0, 'the trash offers no create entry')
      const row = page.getByRole('row').filter({ hasText: reference })
      assert.equal(await row.getByRole('link').count(), 0, 'a deleted order has no details page to open')
      await row.getByRole('button', { name: 'Restore', exact: true }).click()
      await page.getByText('Order restored').waitFor()
      await row.waitFor({ state: 'detached' })
      await Promise.all([page.waitForURL(/\/t\/acme\/orders$/), page.getByRole('link', { name: 'Back to Orders' }).click()])
      await page.getByRole('row').filter({ hasText: reference }).waitFor()
    } finally {
      await close()
    }
  })

  test('a member does not see an order someone else created in the trash', async () => {
    const admin = await signIn('alice')
    const reference = `TRASH-OTHER-${Date.now()}`
    try {
      await createOrder(admin.page, reference)
      await deleteFromList(admin.page, reference)
    } finally {
      await admin.close()
    }
    const { page, close } = await signIn('bob')
    try {
      // 成员的回收站只列自己删除的订单，别人的单既看不到也恢复不了。
      await page.goto(`${BASE}/t/acme/orders?trashed=1`)
      await page.getByRole('heading', { name: 'Deleted Orders' }).waitFor()
      assert.equal(await page.getByRole('row').filter({ hasText: reference }).count(), 0)
    } finally {
      await close()
    }
  })

  test('an empty trash says so in place of the table rows', async () => {
    const { page, close } = await signIn('carol', 'globex')
    try {
      await page.goto(`${BASE}/t/globex/orders?trashed=1`)
      await page.getByRole('heading', { name: 'Deleted Orders' }).waitFor()
      // 种子不建订单，其余用例只删 acme 的订单，globex 的回收站因此是空的。
      await page.getByText('Trash is empty').waitFor()
      assert.equal(await page.getByRole('link', { name: 'New Order' }).count(), 0)
    } finally {
      await close()
    }
  })
})
