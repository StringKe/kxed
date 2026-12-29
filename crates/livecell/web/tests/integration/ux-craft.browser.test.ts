import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from '#tests/real-browser'
import type { Browser, Page } from 'playwright-core'

const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function withinLocal(body: string, run: (page: Page) => Promise<void>) {
  const entry = await bundle('tests/support/local-first-entry.ts')
  const styles = css('tokens.css', 'tokens-components.css', 'motion.css', 'livecell.css', 'field-shell.css', 'buttons.css', 'button-loading.css', 'components.css', 'choice.css', 'notification.css', 'offline-notice.css')
  const opened = await openPage(browser, body, {
    runtime: false,
    head: '<link rel="stylesheet" href="/ux.css">',
    application: '<script defer src="/local.js"></script>',
    files: {
      '/ux.css': { type: 'text/css', body: styles },
      '/local.js': { type: 'text/javascript', body: entry },
    },
  })
  try {
    await opened.page.waitForFunction(() => window.kxedLocal !== undefined)
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('忙碌往返不到 150ms 时不闪出加载圈与忙碌光标', async () => {
  const body = '<button id="save" type="button" class="kxed-button">Save</button>'
  await withinLocal(body, async (page) => {
    const read = () =>
      page.evaluate(() => {
        const btn = window.element('#save')
        const before = getComputedStyle(btn, '::before')
        const style = getComputedStyle(btn)
        return {
          ariaBusy: btn.getAttribute('aria-busy'),
          busy: btn.dataset.kxedBusy ?? null,
          delayed: btn.dataset.kxedBusyDelayed ?? null,
          title: btn.getAttribute('title'),
          spinnerVisibility: before.visibility,
          cursor: style.cursor,
        }
      })

    await page.evaluate(() => window.kxedLocal.busy.set(window.element('#save'), true))
    const immediate = await read()
    expect(immediate.ariaBusy).toBe('true')
    expect(immediate.busy).toBe('true')
    expect(immediate.delayed).toBe(null)
    expect(immediate.spinnerVisibility).toBe('hidden')
    expect(immediate.cursor).not.toBe('not-allowed')

    // Finish in 50ms (< 150ms threshold), then wait past 150ms to confirm cancelled timer never fires.
    await page.waitForTimeout(50)
    await page.evaluate(() => window.kxedLocal.busy.set(window.element('#save'), false))
    await page.waitForTimeout(180)

    const settled = await read()
    expect(settled.ariaBusy).toBe('false')
    expect(settled.delayed).toBe(null)
    expect(settled.title).toBe(null)
    expect(settled.spinnerVisibility).toBe('hidden')
  })
})

it('忙碌往返超过 150ms 时显示加载圈、忙碌光标与本地化的 title', async () => {
  const body = '<button id="save" type="button" class="kxed-button">保存</button>'
  await withinLocal(body, async (page) => {
    await page.evaluate(() => {
      document.documentElement.lang = 'zh-CN'
      window.kxedLocal.busy.set(window.element('#save'), true)
    })

    await page.waitForTimeout(60)
    const beforeThreshold = await page.evaluate(() => ({
      delayed: window.element('#save').dataset.kxedBusyDelayed ?? null,
      visibility: getComputedStyle(window.element('#save'), '::before').visibility,
    }))
    expect(beforeThreshold.delayed).toBe(null)
    expect(beforeThreshold.visibility).toBe('hidden')

    await page.waitForTimeout(140)
    const afterThreshold = await page.evaluate(() => {
      const btn = window.element('#save')
      const before = getComputedStyle(btn, '::before')
      return {
        delayed: btn.dataset.kxedBusyDelayed ?? null,
        title: btn.getAttribute('title'),
        visibility: before.visibility,
        width: parseFloat(before.width) || 0,
        cursor: getComputedStyle(btn).cursor,
      }
    })
    expect(afterThreshold.delayed).toBe('true')
    expect(afterThreshold.title).toBe('正在处理，请稍候…')
    expect(afterThreshold.visibility).toBe('visible')
    expect(afterThreshold.width > 0).toBeTruthy()
    expect(afterThreshold.cursor).toBe('not-allowed')

    await page.evaluate(() => window.kxedLocal.busy.set(window.element('#save'), false))
    const done = await page.evaluate(() => {
      const btn = window.element('#save')
      return {
        ariaBusy: btn.getAttribute('aria-busy'),
        delayed: btn.dataset.kxedBusyDelayed ?? null,
        title: btn.getAttribute('title'),
      }
    })
    expect(done.ariaBusy).toBe('false')
    expect(done.delayed).toBe(null)
    expect(done.title).toBe(null)
    // 加载圈淡出结束才隐藏。
    await page.waitForFunction(() => getComputedStyle(window.element('#save'), '::before').visibility === 'hidden')
  })
})

it('带 data-kxed-optimistic 的开关与 kxed-toggle 点击后立即翻转，服务端报错时自动回滚并弹出 alert', async () => {
  const body = `
    <div id="lc-livecell-notifications"></div>
    <main data-livecell-page="page-a">
      <button id="sw" type="button" role="switch" aria-checked="false" data-state="unchecked" data-livecell-click="toggle_feature" data-kxed-optimistic>Feature</button>
      <input id="chk" type="checkbox" class="kxed-toggle" data-livecell-model="field:alerts" data-livecell-events="change" data-kxed-optimistic>
    </main>`
  await withinLocal(body, async (page) => {
    await page.evaluate(() => {
      document.documentElement.lang = 'zh-CN'
    })

    // 1. Switch button flips instantaneously on click, rolls back on server error with non-blocking alert
    await page.click('#sw')
    const afterClick = await page.evaluate(() => {
      const el = window.element('#sw')
      return { checked: el.getAttribute('aria-checked'), state: el.getAttribute('data-state'), pending: el.dataset.kxedOptimisticPending ?? null, calls: window.kxedLocal.calls.length }
    })
    expect(afterClick).toStrictEqual({ checked: 'true', state: 'checked', pending: 'true', calls: 1 })

    await page.evaluate(() => window.defined(window.kxedLocal.calls[0]).reject(new Error('500')))
    const afterRollback = await page.evaluate(() => {
      const el = window.element('#sw')
      const toast = document.getElementById('lc-livecell-optimistic-rollback')
      return {
        checked: el.getAttribute('aria-checked'),
        state: el.getAttribute('data-state'),
        pending: el.dataset.kxedOptimisticPending ?? null,
        rollback: el.dataset.kxedOptimisticRollback ?? null,
        toastRole: toast?.getAttribute('role') ?? null,
        toastTitle: toast?.querySelector('.kxed-command-notice-title')?.textContent ?? null,
      }
    })
    expect(afterRollback.checked).toBe('false')
    expect(afterRollback.state).toBe('unchecked')
    expect(afterRollback.pending).toBe(null)
    expect(afterRollback.rollback).toBe('true')
    expect(afterRollback.toastRole).toBe('alert')
    expect(afterRollback.toastTitle).toBe('操作未生效，已恢复原状态')

    // 2. Successful switch stays toggled and clears pending without rollback
    await page.click('#sw')
    await page.evaluate(() => window.defined(window.kxedLocal.calls[1]).resolve({}))
    const afterSuccess = await page.evaluate(() => {
      const el = window.element('#sw')
      return { checked: el.getAttribute('aria-checked'), state: el.getAttribute('data-state'), pending: el.dataset.kxedOptimisticPending ?? null }
    })
    expect(afterSuccess).toStrictEqual({ checked: 'true', state: 'checked', pending: null })

    // 3. Checkbox toggle (.kxed-toggle) flips immediately and rolls back on server error
    await page.click('#chk')
    const chkImmediate = await page.evaluate(() => {
      const el = window.element<HTMLInputElement>('#chk')
      return { checked: el.checked, pending: el.dataset.kxedOptimisticPending ?? null, calls: window.kxedLocal.calls.length }
    })
    expect(chkImmediate).toStrictEqual({ checked: true, pending: 'true', calls: 3 })

    await page.evaluate(() => window.defined(window.kxedLocal.calls[2]).reject(new Error('503')))
    const chkRollback = await page.evaluate(() => {
      const el = window.element<HTMLInputElement>('#chk')
      return { checked: el.checked, pending: el.dataset.kxedOptimisticPending ?? null, hasToast: Boolean(document.getElementById('lc-livecell-optimistic-rollback')) }
    })
    expect(chkRollback).toStrictEqual({ checked: false, pending: null, hasToast: true })

    // 4. 回滚错误不自动消失，只由关闭键收起
    await page.clock.install()
    await page.click('#sw')
    await page.evaluate(() => window.defined(window.kxedLocal.calls[3]).reject(new Error('500')))
    await page.clock.runFor(60_000)
    // 连续回滚后也只留一条：被换掉的那条还在播离场动画时不能让下一次替换认错对象。
    expect(await page.locator('.kxed-optimistic-rollback:not([data-state="leaving"])').count()).toBe(1)
    await page.click('#lc-livecell-optimistic-rollback .kxed-notification-close')
    await expect(page.waitForSelector('#lc-livecell-optimistic-rollback', { state: 'detached' })).resolves.not.toThrow()
  })
})

it('断线时离线提示说明草稿已本地暂存，重连后显示状态通知，停用原因写进 title', async () => {
  const styles = css('tokens.css', 'tokens-components.css', 'motion.css', 'livecell.css', 'buttons.css', 'notification.css', 'offline-notice.css')
  const body = `
    <div id="lc-livecell-notifications"></div>
    <div id="offline" class="kxed-offline-notice" data-livecell-offline hidden aria-hidden="true">
      <div class="kxed-alert"><p class="kxed-alert-title">连接已断开</p></div>
    </div>
    <main data-livecell-page="page-a">
      <form><input id="draft-input" name="title" value=""></form>
      <button id="locked" type="button" class="kxed-button" disabled data-kxed-disabled-reason="当前无操作权限">删除</button>
    </main>`
  const opened = await openPage(browser, body, {
    runtime: true,
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: styles } },
  })
  try {
    await opened.page.evaluate(() => {
      document.documentElement.lang = 'zh-CN'
    })
    await opened.page.fill('#draft-input', '未保存的草稿内容')

    const disabledTitle = await opened.page.evaluate(() => window.element('#locked').getAttribute('title'))
    expect(disabledTitle).toBe('当前无操作权限')

    // Simulate disconnect lasting past OFFLINE_DELAY_MS (1000ms)
    await opened.page.evaluate(() => window.dispatchEvent(new CustomEvent('livecell:disconnected')))
    await opened.page.waitForFunction(() => !window.element('#offline').hidden, { timeout: 3000 })

    const offlineState = await opened.page.evaluate(() => ({
      connection: document.documentElement.dataset.kxedConnection,
      scent: document.querySelector('#offline .kxed-offline-scent')?.textContent ?? null,
      draftSaved: Boolean(window.sessionStorage.getItem('kxed:form-draft:/')),
    }))
    expect(offlineState.connection).toBe('offline')
    expect(offlineState.scent).toBe('实时推送已暂停，页面操作仍可正常使用，编辑草稿已本地暂存')
    expect(offlineState.draftSaved).toBe(true)

    // Simulate reconnect -> offline notice hides and smooth reconnected toast appears
    await opened.page.clock.install()
    await opened.page.evaluate(() => window.dispatchEvent(new CustomEvent('livecell:connected')))
    await opened.page.clock.runFor(100)
    await opened.page.waitForFunction(() => window.element('#offline').hidden, { timeout: 2000 })

    const reconnectedState = await opened.page.evaluate(() => {
      const toast = document.getElementById('lc-livecell-reconnected')
      return {
        connection: document.documentElement.dataset.kxedConnection,
        role: toast?.getAttribute('role') ?? null,
        level: toast?.getAttribute('data-level') ?? null,
        title: toast?.querySelector('.kxed-command-notice-title')?.textContent ?? null,
      }
    })
    expect(reconnectedState.connection).toBe('online')
    expect(reconnectedState.role).toBe('status')
    expect(reconnectedState.level).toBe('success')
    expect(reconnectedState.title).toBe('连接已恢复，页面已同步')

    // 停留至少 5 秒后自动收起。
    await opened.page.clock.runFor(4_500)
    expect(await opened.page.evaluate(() => document.getElementById('lc-livecell-reconnected')?.dataset.state ?? null)).toBe(null)
    expect(await opened.page.locator('#lc-livecell-reconnected').count()).toBe(1)
    await opened.page.clock.runFor(1_000)
    await expect(opened.page.waitForSelector('#lc-livecell-reconnected', { state: 'detached' })).resolves.not.toThrow()

    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
