import assert from 'node:assert/strict'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body, run, options) {
  const opened = await openPage(browser, body, options)
  try {
    await run(opened.page)
    return await opened.failures()
  } finally {
    await opened.close()
  }
}

const focused = (page) => page.evaluate(() => document.activeElement?.id || '')

test('copy, broken images, indeterminate checkboxes and shortcuts work from data attributes alone', async () => {
  const body = `
    <button id="copy" type="button" data-livecell-copy="token-123">copy</button>
    <img id="early" alt="" src="data:image/png;base64,AAAA" data-livecell-hide-broken>
    <img id="late" alt="" src="/missing.png" data-livecell-hide-broken>
    <img id="plain" alt="" src="/missing-plain.png">
    <input id="mixed" type="checkbox" data-livecell-indeterminate><input id="clear" type="checkbox">
    <button id="save" type="button" data-livecell-shortcut='["mod+s"]' x-data="{n:0}" x-on:click="n = n + 1" x-text="n"></button>`
  const init = () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: (text) => ((window.__copied = text), Promise.resolve()) } })
  const failures = await within(
    body,
    async (page) => {
      await page.click('#copy')
      assert.equal(await page.evaluate(() => window.__copied), 'token-123')
      await page.waitForFunction(() => getComputedStyle(document.getElementById('late')).display === 'none')
      assert.equal(await page.evaluate(() => getComputedStyle(document.getElementById('early')).display), 'none')
      assert.notEqual(await page.evaluate(() => getComputedStyle(document.getElementById('plain')).display), 'none')
      assert.deepEqual(await page.evaluate(() => [document.getElementById('mixed').indeterminate, document.getElementById('clear').indeterminate]), [true, false])
      await page.keyboard.press('Control+s')
      await page.keyboard.press('Meta+s')
      await page.keyboard.press('s')
      assert.equal(await page.textContent('#save'), '2')
    },
    { init },
  )
  assert.deepEqual(
    failures.filter((failure) => !failure.includes('404')),
    [],
  )
})

test('an icon-only copy button without a tooltip panel swaps its title and keeps its icon', async () => {
  const body = '<button id="copy" type="button" title="Copy" data-livecell-copy="$.a" data-kxed-copy-done="Copied"><svg aria-hidden="true"></svg></button>'
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.getElementById('copy')?.getAttribute('data-kxed-copied') === 'true')
      assert.equal(await page.getAttribute('#copy', 'title'), 'Copied')
      assert.equal(await page.evaluate(() => document.querySelectorAll('#copy svg').length), 1)
      await page.waitForFunction(() => !document.getElementById('copy')?.hasAttribute('data-kxed-copied'), undefined, { timeout: 5000 })
      assert.equal(await page.getAttribute('#copy', 'title'), 'Copy')
    },
    { init: () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: () => Promise.resolve() } }) },
  )
})

test('a copy button answers with a toast, brief copied state and polite live announcement', async () => {
  const body = '<button id="copy" type="button" data-livecell-copy="token-123" data-kxed-copy-done="Copied!">copy</button>'
  const granted = () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: () => Promise.resolve() } })
  const denied = () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: () => Promise.reject(new Error('denied')) } })
  const toast = (page) => page.evaluate(() => [...document.querySelectorAll('.kxed-notification')].map((item) => [item.dataset.level, item.textContent.trim()]))
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.querySelector('.kxed-notification[data-level="success"]'))
      assert.deepEqual(await toast(page), [['success', 'Copied']])
      assert.equal(await page.evaluate(() => document.getElementById('copy')?.getAttribute('data-kxed-copied')), 'true')
      assert.equal(await page.textContent('#copy'), 'Copied!')
      assert.equal(await page.evaluate(() => document.querySelector('[data-kxed-copy-live][role="status"][aria-live="polite"]')?.textContent), 'Copied')
      await page.waitForFunction(() => !document.getElementById('copy')?.hasAttribute('data-kxed-copied'), undefined, { timeout: 5000 })
      assert.equal(await page.textContent('#copy'), 'copy')
      await page.waitForFunction(() => !document.querySelector('.kxed-notification'), undefined, { timeout: 8000 })
    },
    { init: granted },
  )
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.querySelector('.kxed-notification[data-level="danger"]'))
      assert.match((await toast(page))[0][1], /Could not copy/)
      assert.equal(await page.evaluate(() => document.getElementById('copy')?.getAttribute('data-kxed-copied')), 'false')
      assert.match(await page.evaluate(() => document.querySelector('[data-kxed-copy-live]')?.textContent || ''), /Could not copy/)
    },
    { init: denied },
  )
}, 20_000)

test('an icon copy button swaps its tooltip text to the done label and restores it', async () => {
  const body = `<button id="copy" type="button" aria-label="Copy" aria-describedby="tip" data-livecell-copy="token-123" data-kxed-copy-done="Copied">i</button>
    <span id="tip" role="tooltip" hidden>Copy</span>`
  const granted = () => Object.defineProperty(navigator, 'clipboard', { value: { writeText: () => Promise.resolve() } })
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.getElementById('copy')?.getAttribute('data-kxed-copied') === 'true')
      assert.equal(await page.textContent('#tip'), 'Copied')
      assert.equal(await page.textContent('#copy'), 'i')
      await page.waitForFunction(() => !document.getElementById('copy')?.hasAttribute('data-kxed-copied'), undefined, { timeout: 5000 })
      assert.equal(await page.textContent('#tip'), 'Copy')
    },
    { init: granted },
  )
}, 20_000)

test('copy falls back to execCommand in non-secure contexts where navigator.clipboard is unavailable', async () => {
  const body = '<button id="copy" type="button" data-livecell-copy="lan-http-token" data-kxed-copy-done="Copied!">copy</button>'
  const insecureOk = () => {
    Object.defineProperty(window, 'isSecureContext', { value: false, configurable: true })
    Object.defineProperty(navigator, 'clipboard', { value: undefined, configurable: true })
    document.execCommand = (command) => {
      window.__execCopied = command === 'copy' ? (document.activeElement?.value ?? '') : ''
      return command === 'copy'
    }
  }
  const insecureFail = () => {
    Object.defineProperty(window, 'isSecureContext', { value: false, configurable: true })
    Object.defineProperty(navigator, 'clipboard', { value: undefined, configurable: true })
    document.execCommand = () => false
  }
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.querySelector('.kxed-notification[data-level="success"]'))
      assert.equal(await page.evaluate(() => window.__execCopied), 'lan-http-token')
      assert.equal(await page.evaluate(() => document.querySelectorAll('textarea').length), 0)
      assert.equal(await focused(page), 'copy')
    },
    { init: insecureOk },
  )
  await within(
    body,
    async (page) => {
      await page.click('#copy')
      await page.waitForFunction(() => document.querySelector('.kxed-notification[data-level="danger"]'))
      assert.equal(await page.evaluate(() => document.getElementById('copy')?.getAttribute('data-kxed-copied')), 'false')
    },
    { init: insecureFail },
  )
}, 20_000)

test('tabs directive roams focus with arrow keys, Home and End and Delete clicks the close control', async () => {
  const body = `
    <div role="tablist" data-livecell-tabs>
      <button id="a" role="tab" type="button">a</button>
      <button id="b" role="tab" type="button" aria-keyshortcuts="Delete">b</button><button id="close-b" type="button" tabindex="-1" x-data="{closed:false}" x-on:click="closed = true" x-text="closed ? 'closed' : 'x'"></button>
      <button id="c" role="tab" type="button" disabled>c</button>
      <button id="d" role="tab" type="button">d</button>
    </div>
    <div role="tablist" aria-orientation="vertical" data-livecell-tabs><button id="v1" role="tab" type="button">1</button><button id="v2" role="tab" type="button">2</button></div>`
  const failures = await within(body, async (page) => {
    await page.focus('#a')
    await page.keyboard.press('ArrowRight')
    assert.equal(await focused(page), 'b')
    await page.keyboard.press('ArrowRight')
    assert.equal(await focused(page), 'd')
    await page.keyboard.press('ArrowRight')
    assert.equal(await focused(page), 'a')
    await page.keyboard.press('End')
    assert.equal(await focused(page), 'd')
    await page.keyboard.press('Home')
    assert.equal(await focused(page), 'a')
    await page.keyboard.press('ArrowLeft')
    assert.equal(await focused(page), 'd')
    await page.focus('#b')
    await page.keyboard.press('Delete')
    assert.equal(await page.textContent('#close-b'), 'closed')
    await page.focus('#v1')
    await page.keyboard.press('ArrowRight')
    assert.equal(await focused(page), 'v1')
    await page.keyboard.press('ArrowDown')
    assert.equal(await focused(page), 'v2')
  })
  assert.deepEqual(failures, [])
})

test('shortcut ignores editable controls without modifiers and scopes to the topmost modal', async () => {
  const body = `
    <input id="field" type="text" />
    <button id="bg-btn" type="button" data-livecell-shortcut='["s"]'>bg</button>
    <div id="modal" role="dialog" aria-modal="true" hidden>
      <button id="modal-btn" type="button" data-livecell-shortcut='["s"]'>modal</button>
    </div>`
  const failures = await within(body, async (page) => {
    await page.evaluate(() => {
      window.__clicks = { bg: 0, modal: 0 }
      document.getElementById('bg-btn')?.addEventListener('click', () => (window.__clicks.bg += 1))
      document.getElementById('modal-btn')?.addEventListener('click', () => (window.__clicks.modal += 1))
    })
    await page.focus('#field')
    await page.keyboard.press('s')
    assert.deepEqual(await page.evaluate(() => window.__clicks), { bg: 0, modal: 0 })
    await page.evaluate(() => (document.activeElement instanceof HTMLElement ? document.activeElement.blur() : undefined))
    await page.keyboard.press('s')
    assert.deepEqual(await page.evaluate(() => window.__clicks), { bg: 1, modal: 0 })
    await page.evaluate(() => document.getElementById('modal')?.removeAttribute('hidden'))
    await page.keyboard.press('s')
    assert.deepEqual(await page.evaluate(() => window.__clicks), { bg: 1, modal: 1 })
  })
  assert.deepEqual(failures, [])
})

test('shortcut strictly checks undeclared modifiers and supports safe symbol keys like / and ?', async () => {
  const body = `
    <input id="search" type="text" />
    <button id="create" type="button" data-livecell-shortcut='["c"]'>create</button>
    <button id="cmdk" type="button" data-livecell-shortcut='["mod+k"]'>cmdk</button>
    <button id="slash" type="button" data-livecell-shortcut='["/"]'>slash</button>
    <button id="help" type="button" data-livecell-shortcut='["?"]'>help</button>`
  const failures = await within(body, async (page) => {
    await page.evaluate(() => {
      window.__hits = { create: 0, cmdk: 0, slash: 0, help: 0 }
      for (const id of Object.keys(window.__hits)) {
        document.getElementById(id)?.addEventListener('click', () => (window.__hits[id] += 1))
      }
    })
    // Cmd/Ctrl+C must NOT trigger plain "c"
    await page.keyboard.press('Meta+c')
    await page.keyboard.press('Control+c')
    await page.keyboard.press('Shift+C')
    assert.equal(await page.evaluate(() => window.__hits.create), 0)
    await page.keyboard.press('c')
    assert.equal(await page.evaluate(() => window.__hits.create), 1)

    // Cmd+Shift+K must NOT trigger "mod+k"
    await page.keyboard.press('Meta+Shift+K')
    await page.keyboard.press('Control+Shift+K')
    assert.equal(await page.evaluate(() => window.__hits.cmdk), 0)
    await page.keyboard.press('Control+k')
    assert.equal(await page.evaluate(() => window.__hits.cmdk), 1)

    // Safe symbol keys "/" and "?" trigger when outside editable inputs
    await page.keyboard.press('/')
    await page.keyboard.press('?')
    assert.deepEqual(await page.evaluate(() => [window.__hits.slash, window.__hits.help]), [1, 1])

    // Inside editable inputs, "/" and "?" are not hijacked
    await page.focus('#search')
    await page.keyboard.press('/')
    await page.keyboard.press('?')
    assert.deepEqual(await page.evaluate(() => [window.__hits.slash, window.__hits.help]), [1, 1])
  })
  assert.deepEqual(failures, [])
})

test('native account form submit guard sets aria-busy on first submit, blocks duplicate submits and resets on bfcache pageshow', async () => {
  const body = `
    <form id="acct" class="kxed-account-form" action="#submitted">
      <input name="email" value="ada@example.test" />
      <button id="acct-btn" type="submit" class="kxed-button">Sign in</button>
    </form>
    <form id="guarded" data-kxed-submit-guard action="#guarded">
      <button id="guarded-btn" type="submit" class="kxed-button">Save</button>
    </form>`
  const failures = await within(body, async (page) => {
    const result = await page.evaluate(() => {
      const acct = document.getElementById('acct')
      const acctBtn = document.getElementById('acct-btn')
      const guarded = document.getElementById('guarded')
      const guardedBtn = document.getElementById('guarded-btn')

      let acctAllowed = 0
      let guardedAllowed = 0
      const fireSubmit = (form, submitter) => {
        const ev = new SubmitEvent('submit', { bubbles: true, cancelable: true, submitter })
        form.dispatchEvent(ev)
        return !ev.defaultPrevented
      }

      if (fireSubmit(acct, acctBtn)) acctAllowed += 1
      const busyAfterFirst = acctBtn.getAttribute('aria-busy')
      if (fireSubmit(acct, acctBtn)) acctAllowed += 1

      if (fireSubmit(guarded, guardedBtn)) guardedAllowed += 1
      if (fireSubmit(guarded, guardedBtn)) guardedAllowed += 1

      const pageshow = new Event('pageshow')
      Object.defineProperty(pageshow, 'persisted', { value: true })
      window.dispatchEvent(pageshow)
      const busyAfterPageshow = acctBtn.getAttribute('aria-busy')
      if (fireSubmit(acct, acctBtn)) acctAllowed += 1

      return { acctAllowed, guardedAllowed, busyAfterFirst, busyAfterPageshow, guardedBusy: guardedBtn.getAttribute('aria-busy') }
    })
    assert.equal(result.acctAllowed, 2)
    assert.equal(result.guardedAllowed, 1)
    assert.equal(result.busyAfterFirst, 'true')
    assert.equal(result.busyAfterPageshow, null)
    assert.equal(result.guardedBusy, null)
  })
  assert.deepEqual(failures, [])
})

test('pat ability group toggle selects and deselects checkboxes within its group and syncs label', async () => {
  const body = `
    <div class="kxed-fly-pat-ability-group" id="g1">
      <button id="toggle-g1" type="button" data-kxed-pat-group-toggle="true" data-label-select-all="全选" data-label-deselect-all="取消全选">全选</button>
      <input id="a1" type="checkbox" name="abilities" value="hub:read" />
      <input id="a2" type="checkbox" name="abilities" value="hub:write" />
    </div>
    <div class="kxed-fly-pat-ability-group" id="g2">
      <button id="toggle-g2" type="button" data-kxed-pat-group-toggle="true" data-label-select-all="全选" data-label-deselect-all="取消全选">全选</button>
      <input id="b1" type="checkbox" name="abilities" value="attr:read" />
    </div>`
  const failures = await within(body, async (page) => {
    await page.click('#toggle-g1')
    const afterSelect = await page.evaluate(() => ({
      a1: document.getElementById('a1').checked,
      a2: document.getElementById('a2').checked,
      b1: document.getElementById('b1').checked,
      label1: document.getElementById('toggle-g1').textContent,
      label2: document.getElementById('toggle-g2').textContent,
    }))
    assert.deepEqual(afterSelect, { a1: true, a2: true, b1: false, label1: '取消全选', label2: '全选' })

    await page.click('#a1')
    assert.equal(await page.evaluate(() => document.getElementById('toggle-g1').textContent), '全选')

    await page.click('#toggle-g1')
    assert.equal(await page.evaluate(() => document.getElementById('toggle-g1').textContent), '取消全选')

    await page.click('#toggle-g1')
    const afterClear = await page.evaluate(() => ({
      a1: document.getElementById('a1').checked,
      a2: document.getElementById('a2').checked,
      label1: document.getElementById('toggle-g1').textContent,
    }))
    assert.deepEqual(afterClear, { a1: false, a2: false, label1: '全选' })
  })
  assert.deepEqual(failures, [])
})

test('dismiss-target removes the closest matching container without inline scripts', async () => {
  const body = `
    <section id="reveal-1" class="kxed-fly-pat-reveal">
      <code>pat_secret_123</code>
      <button id="dismiss-1" type="button" data-kxed-dismiss-target=".kxed-fly-pat-reveal">我已保存</button>
    </section>
    <section id="reveal-2" class="kxed-fly-pat-reveal">
      <button id="dismiss-disabled" type="button" disabled data-kxed-dismiss-target=".kxed-fly-pat-reveal">禁用</button>
    </section>`
  const failures = await within(body, async (page) => {
    await page.click('#dismiss-1')
    assert.equal(await page.evaluate(() => document.getElementById('reveal-1')), null)
    assert.notEqual(await page.evaluate(() => document.getElementById('reveal-2')), null)
    await page.evaluate(() => document.getElementById('dismiss-disabled')?.click())
    assert.notEqual(await page.evaluate(() => document.getElementById('reveal-2')), null)
  })
  assert.deepEqual(failures, [])
})

test('table scroll container syncs data-kxed-scroll-end based on horizontal overflow, scroll position and resize', async () => {
  const body = `
    <div id="fit-scroll" class="kxed-table-scroll" style="width:400px;overflow-x:auto">
      <table style="width:300px"><tbody><tr><td>fit</td></tr></tbody></table>
    </div>
    <div id="wide-scroll" class="kxed-table-scroll" style="width:240px;overflow-x:auto">
      <table style="width:600px"><tbody><tr><td>wide</td></tr></tbody></table>
    </div>`
  const failures = await within(body, async (page) => {
    assert.deepEqual(
      await page.evaluate(() => ({
        fit: document.getElementById('fit-scroll')?.dataset.kxedScrollEnd ?? null,
        wide: document.getElementById('wide-scroll')?.dataset.kxedScrollEnd ?? null,
      })),
      { fit: null, wide: 'true' },
    )

    // Scrolling all the way to the right clears data-kxed-scroll-end
    await page.evaluate(() => {
      const el = document.getElementById('wide-scroll')
      el.scrollLeft = el.scrollWidth
    })
    await page.waitForFunction(() => document.getElementById('wide-scroll')?.dataset.kxedScrollEnd === undefined)

    // Scrolling back left restores data-kxed-scroll-end
    await page.evaluate(() => {
      const el = document.getElementById('wide-scroll')
      el.scrollLeft = 0
    })
    await page.waitForFunction(() => document.getElementById('wide-scroll')?.dataset.kxedScrollEnd === 'true')

    // Resizing container wide enough to fit table clears data-kxed-scroll-end via ResizeObserver
    await page.evaluate(() => {
      document.getElementById('wide-scroll').style.width = '700px'
    })
    await page.waitForFunction(() => document.getElementById('wide-scroll')?.dataset.kxedScrollEnd === undefined)
  })
  assert.deepEqual(failures, [])
})

test('focusing a control under the sticky end column scrolls it clear, and focusing inside the pinned cell does not scroll', async () => {
  const body = `
    <div id="pin-scroll" class="kxed-table-scroll" style="width:300px;overflow-x:auto">
      <table style="width:800px;border-collapse:separate;border-spacing:0"><tbody><tr>
        <td style="width:300px">a</td>
        <td style="width:300px">b</td>
        <td id="covered" style="width:100px"><button id="under" type="button">x</button></td>
        <td data-pin="end" style="position:sticky;inset-inline-end:0;width:100px;background:#fff"><button id="pinned" type="button">p</button></td>
      </tr></tbody></table>
    </div>`
  const failures = await within(body, async (page) => {
    const state = await page.evaluate(() => {
      const scroll = document.getElementById('pin-scroll')
      const overlap = () => {
        const a = document.getElementById('under').getBoundingClientRect()
        const b = document.querySelector('[data-pin]').getBoundingClientRect()
        return a.right > b.left && a.left < b.right
      }
      scroll.scrollLeft = 0
      document.getElementById('under').focus()
      const afterUnder = { overlap: overlap(), scrolled: scroll.scrollLeft }
      scroll.scrollLeft = 0
      document.getElementById('pinned').focus()
      return { afterUnder, afterPinned: scroll.scrollLeft }
    })
    assert.equal(state.afterUnder.overlap, false)
    assert.ok(state.afterUnder.scrolled > 0)
    assert.equal(state.afterPinned, 0)
  })
  assert.deepEqual(failures, [])
})

test('shortcut handler caches parsed bindings and skips visibility/modal queries on non-matching keys', async () => {
  const body = `
    <button id="save" type="button" data-livecell-shortcut='["mod+s"]'>save</button>
    <div id="modal" role="dialog" aria-modal="true" hidden></div>`
  const failures = await within(body, async (page) => {
    const counts = await page.evaluate(() => {
      let parseCalls = 0
      let styleCalls = 0
      const origParse = JSON.parse
      const origStyle = window.getComputedStyle
      JSON.parse = (...args) => {
        parseCalls += 1
        return origParse(...args)
      }
      window.getComputedStyle = (...args) => {
        styleCalls += 1
        return origStyle(...args)
      }
      for (let i = 0; i < 5; i += 1) {
        window.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', bubbles: true, cancelable: true }))
      }
      const afterMisses = { parseCalls, styleCalls }
      document.getElementById('save').dataset.livecellShortcut = '["a"]'
      let clicked = 0
      document.getElementById('save').addEventListener('click', () => (clicked += 1))
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', bubbles: true, cancelable: true }))
      JSON.parse = origParse
      window.getComputedStyle = origStyle
      return { afterMisses, parseCalls, clicked }
    })
    assert.equal(counts.afterMisses.parseCalls, 1, 'bindings should be parsed once and cached in WeakMap')
    assert.equal(counts.afterMisses.styleCalls, 0, 'non-matching keydowns must not trigger getComputedStyle')
    assert.equal(counts.parseCalls, 2, 'mutating data-livecell-shortcut should invalidate cache')
    assert.equal(counts.clicked, 1)
  })
  assert.deepEqual(failures, [])
})
