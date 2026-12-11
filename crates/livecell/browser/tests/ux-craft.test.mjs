import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { bundle, launchBrowser, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../assets/', import.meta.url))
const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function withinLocal(body, run) {
  const entry = await bundle('browser/tests/support/local-first-entry.mjs')
  const styles = css('tokens.css', 'motion.css', 'livecell.css', 'buttons.css', 'components.css', 'choice.css', 'notification.css', 'offline-notice.css')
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
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

test('perceived latency: fast <150ms busy round trip never flashes spinner or progress cursor', async () => {
  const body = '<button id="save" type="button" class="kxed-button">Save</button>'
  await withinLocal(body, async (page) => {
    const read = () =>
      page.evaluate(() => {
        const btn = document.getElementById('save')
        const before = getComputedStyle(btn, '::before')
        const style = getComputedStyle(btn)
        return {
          ariaBusy: btn.getAttribute('aria-busy'),
          busy: btn.dataset.kxedBusy ?? null,
          delayed: btn.dataset.kxedBusyDelayed ?? null,
          title: btn.getAttribute('title'),
          spinnerVisibility: before.visibility,
          spinnerWidth: parseFloat(before.width) || 0,
          cursor: style.cursor,
        }
      })

    await page.evaluate(() => window.kxedLocal.busy.set(document.getElementById('save'), true))
    const immediate = await read()
    assert.equal(immediate.ariaBusy, 'true')
    assert.equal(immediate.busy, 'true')
    assert.equal(immediate.delayed, null)
    assert.equal(immediate.spinnerVisibility, 'hidden')
    assert.equal(immediate.spinnerWidth, 0)
    assert.notEqual(immediate.cursor, 'progress')

    // Finish in 50ms (< 150ms threshold), then wait past 150ms to confirm cancelled timer never fires.
    await page.waitForTimeout(50)
    await page.evaluate(() => window.kxedLocal.busy.set(document.getElementById('save'), false))
    await page.waitForTimeout(180)

    const settled = await read()
    assert.equal(settled.ariaBusy, 'false')
    assert.equal(settled.delayed, null)
    assert.equal(settled.title, null)
    assert.equal(settled.spinnerVisibility, 'hidden')
    assert.equal(settled.spinnerWidth, 0)
  })
})

test('perceived latency: slow >150ms busy round trip reveals spinner, progress cursor and localized title scent', async () => {
  const body = '<button id="save" type="button" class="kxed-button">保存</button>'
  await withinLocal(body, async (page) => {
    await page.evaluate(() => {
      document.documentElement.lang = 'zh-CN'
      window.kxedLocal.busy.set(document.getElementById('save'), true)
    })

    await page.waitForTimeout(60)
    const beforeThreshold = await page.evaluate(() => ({
      delayed: document.getElementById('save').dataset.kxedBusyDelayed ?? null,
      visibility: getComputedStyle(document.getElementById('save'), '::before').visibility,
    }))
    assert.equal(beforeThreshold.delayed, null)
    assert.equal(beforeThreshold.visibility, 'hidden')

    await page.waitForTimeout(140)
    const afterThreshold = await page.evaluate(() => {
      const btn = document.getElementById('save')
      const before = getComputedStyle(btn, '::before')
      return {
        delayed: btn.dataset.kxedBusyDelayed ?? null,
        title: btn.getAttribute('title'),
        visibility: before.visibility,
        width: parseFloat(before.width) || 0,
        cursor: getComputedStyle(btn).cursor,
      }
    })
    assert.equal(afterThreshold.delayed, 'true')
    assert.equal(afterThreshold.title, '正在处理，请稍候…')
    assert.equal(afterThreshold.visibility, 'visible')
    assert.ok(afterThreshold.width > 0)
    assert.equal(afterThreshold.cursor, 'progress')

    await page.evaluate(() => window.kxedLocal.busy.set(document.getElementById('save'), false))
    const done = await page.evaluate(() => {
      const btn = document.getElementById('save')
      return {
        ariaBusy: btn.getAttribute('aria-busy'),
        delayed: btn.dataset.kxedBusyDelayed ?? null,
        title: btn.getAttribute('title'),
        visibility: getComputedStyle(btn, '::before').visibility,
      }
    })
    assert.equal(done.ariaBusy, 'false')
    assert.equal(done.delayed, null)
    assert.equal(done.title, null)
    assert.equal(done.visibility, 'hidden')
  })
})

test('optimistic UI: data-kxed-optimistic switch and kxed-toggle flip instantly and auto-rollback with alert on server error', async () => {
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
      const el = document.getElementById('sw')
      return { checked: el.getAttribute('aria-checked'), state: el.getAttribute('data-state'), pending: el.dataset.kxedOptimisticPending ?? null, calls: window.kxedLocal.calls.length }
    })
    assert.deepEqual(afterClick, { checked: 'true', state: 'checked', pending: 'true', calls: 1 })

    await page.evaluate(() => window.kxedLocal.calls[0].reject(new Error('500')))
    const afterRollback = await page.evaluate(() => {
      const el = document.getElementById('sw')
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
    assert.equal(afterRollback.checked, 'false')
    assert.equal(afterRollback.state, 'unchecked')
    assert.equal(afterRollback.pending, null)
    assert.equal(afterRollback.rollback, 'true')
    assert.equal(afterRollback.toastRole, 'alert')
    assert.equal(afterRollback.toastTitle, '操作未生效，已恢复原状态')

    // 2. Successful switch stays toggled and clears pending without rollback
    await page.click('#sw')
    await page.evaluate(() => window.kxedLocal.calls[1].resolve({}))
    const afterSuccess = await page.evaluate(() => {
      const el = document.getElementById('sw')
      return { checked: el.getAttribute('aria-checked'), state: el.getAttribute('data-state'), pending: el.dataset.kxedOptimisticPending ?? null }
    })
    assert.deepEqual(afterSuccess, { checked: 'true', state: 'checked', pending: null })

    // 3. Checkbox toggle (.kxed-toggle) flips immediately and rolls back on server error
    await page.click('#chk')
    const chkImmediate = await page.evaluate(() => {
      const el = document.getElementById('chk')
      return { checked: el.checked, pending: el.dataset.kxedOptimisticPending ?? null, calls: window.kxedLocal.calls.length }
    })
    assert.deepEqual(chkImmediate, { checked: true, pending: 'true', calls: 3 })

    await page.evaluate(() => window.kxedLocal.calls[2].reject(new Error('503')))
    const chkRollback = await page.evaluate(() => {
      const el = document.getElementById('chk')
      return { checked: el.checked, pending: el.dataset.kxedOptimisticPending ?? null, hasToast: Boolean(document.getElementById('lc-livecell-optimistic-rollback')) }
    })
    assert.deepEqual(chkRollback, { checked: false, pending: null, hasToast: true })
  })
})

test('graceful degradation & information scent: offline notice backs up draft with scent, reconnect shows status toast, disabled reason sets title', async () => {
  const styles = css('tokens.css', 'motion.css', 'livecell.css', 'buttons.css', 'notification.css', 'offline-notice.css')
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

    const disabledTitle = await opened.page.evaluate(() => document.getElementById('locked').getAttribute('title'))
    assert.equal(disabledTitle, '当前无操作权限')

    // Simulate disconnect lasting past OFFLINE_DELAY_MS (1000ms)
    await opened.page.evaluate(() => window.dispatchEvent(new CustomEvent('livecell:disconnected')))
    await opened.page.waitForFunction(() => !document.getElementById('offline').hidden, { timeout: 3000 })

    const offlineState = await opened.page.evaluate(() => ({
      connection: document.documentElement.dataset.kxedConnection,
      scent: document.querySelector('#offline .kxed-offline-scent')?.textContent ?? null,
      draftSaved: Boolean(window.sessionStorage.getItem('kxed:form-draft:/')),
    }))
    assert.equal(offlineState.connection, 'offline')
    assert.equal(offlineState.scent, '实时推送已暂停，页面操作仍可正常使用，编辑草稿已本地暂存')
    assert.equal(offlineState.draftSaved, true)

    // Simulate reconnect -> offline notice hides and smooth reconnected toast appears
    await opened.page.evaluate(() => window.dispatchEvent(new CustomEvent('livecell:connected')))
    await opened.page.waitForFunction(() => document.getElementById('offline').hidden, { timeout: 2000 })

    const reconnectedState = await opened.page.evaluate(() => {
      const toast = document.getElementById('lc-livecell-reconnected')
      return {
        connection: document.documentElement.dataset.kxedConnection,
        role: toast?.getAttribute('role') ?? null,
        level: toast?.getAttribute('data-level') ?? null,
        title: toast?.querySelector('.kxed-command-notice-title')?.textContent ?? null,
      }
    })
    assert.equal(reconnectedState.connection, 'online')
    assert.equal(reconnectedState.role, 'status')
    assert.equal(reconnectedState.level, 'success')
    assert.equal(reconnectedState.title, '连接已恢复，页面已同步')

    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
