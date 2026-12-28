import assert from 'node:assert/strict'
import { afterAll, beforeAll, test, vi } from 'vite-plus/test'
import { countdown } from '../../src/components/timers.ts'
import { isClientOwnedAttr, isUrlAttr } from '../../src/dom/patch-guards.ts'
import { launchBrowser, nextFrame, openPage } from './support/real-browser.mjs'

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
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

test('browser-owned picker and cell attributes survive an unrelated morph', async () => {
  const html = (attrs) => `<div id="host"><div id="rp" data-livecell-date-range ${attrs}><input id="hidden"></div><p id="text">a</p></div>`
  await within(html('data-kxed-range-month="2026-04"'), async (page) => {
    await page.evaluate(() => {
      const root = document.getElementById('rp')
      root.setAttribute('data-kxed-range-phase', 'picking')
      root.setAttribute('data-kxed-range-month', '2026-07')
      root.setAttribute('data-kxed-cell-focused', 'true')
      root.setAttribute('data-kxed-pointer-focus', '')
    })
    await page.evaluate((next) => window.Kxed.patchDomTree(document.getElementById('host'), next), html('data-kxed-range-month="2026-04"').replace('>a<', '>b<'))
    await nextFrame(page)
    assert.deepEqual(await page.evaluate(() => ['data-kxed-range-phase', 'data-kxed-range-month', 'data-kxed-cell-focused', 'data-kxed-pointer-focus'].map((name) => document.getElementById('rp').getAttribute(name))), ['picking', '2026-07', 'true', ''])
  })
})

test('a morph does not re-cloak an initialized panel, so the page keeps its height and scroll position', async () => {
  const panel = (id, index) => `<div id="${id}" x-cloak x-show="active === ${index}" style="height: 3000px">${id}</div>`
  const html = (extra = '') => `<div id="host"><div x-data="{active:0}">${panel('shown', 0)}${panel('hidden', 1)}${extra}</div></div>`
  await within(
    html(),
    async (page) => {
      await page.waitForFunction(() => !document.getElementById('shown').hasAttribute('x-cloak'))
      await page.evaluate(() => window.scrollTo(0, 2000))
      const seen = await page.evaluate(
        (next) => {
          const before = window.scrollY
          window.Kxed.patchDomTree(document.getElementById('host'), next)
          // 页签条等扩展会在 morph 后同步量尺寸；这次强制排版若赶在 Alpine 清掉 x-cloak 之前，文档变矮，滚动位置被收回顶部。
          document.documentElement.getBoundingClientRect()
          return { before, after: window.scrollY, shown: document.getElementById('shown').hasAttribute('x-cloak'), added: document.getElementById('added').hasAttribute('x-cloak') }
        },
        html(panel('added', 0)),
      )
      assert.equal(seen.before, 2000)
      assert.deepEqual({ after: seen.after, shown: seen.shown }, { after: 2000, shown: false })
      assert.equal(seen.added, true, '新插入的节点还没初始化，要带着 x-cloak 等 Alpine 接手')
      await page.waitForFunction(() => !document.getElementById('added').hasAttribute('x-cloak'))
    },
    { head: '<style>[x-cloak]{display:none!important}</style>' },
  )
})

test('a staged fold survives a morph, and an explicit update of the same path drops the staged value', async () => {
  const fold = '<details id="faq" data-kxed-fold="$collapse.faq.billing"><summary>Billing</summary></details>'
  const body = `<main data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none"><div id="host">${fold}</div></main>`
  const capabilities = JSON.stringify({ protocol: 1, transport: ['post'] })
  await within(
    body,
    async (page) => {
      // 发出的更新不回应：这里只看它发出时暂存与重绘的行为。
      await page.route('**/live', (route) => (route.request().method() === 'GET' ? route.fulfill({ contentType: 'application/json', body: capabilities }) : undefined))
      const morph = () => page.evaluate((next) => (window.Kxed.patchDomTree(document.getElementById('host'), next), document.getElementById('faq').open), `<div id="host">${fold}</div>`)
      await page.evaluate(() => {
        document.getElementById('faq').open = true
        window.$kxed.fields.set('$collapse.faq.billing', true)
      })
      assert.equal(await morph(), true)
      await page.evaluate(() => void window.$kxed.request.update('field:$collapse.faq.billing', false))
      assert.deepEqual(await page.evaluate(() => window.$kxed.fields.flushStaged(true)), [])
      assert.equal(await morph(), false)
    },
    { files: { '/live': { type: 'application/json', body: capabilities } } },
  )
})

test('patch guards treat object data and svg animation targets as urls', () => {
  const el = (tagName, localName, namespaceURI = 'http://www.w3.org/1999/xhtml') => ({ tagName, localName, namespaceURI })
  assert.equal(isUrlAttr(el('OBJECT', 'object'), 'data'), true)
  assert.equal(isUrlAttr(el('DIV', 'div'), 'data'), false)
  assert.equal(isUrlAttr(el('animate', 'animate', 'http://www.w3.org/2000/svg'), 'values'), true)
  assert.equal(isUrlAttr(el('set', 'set', 'http://www.w3.org/2000/svg'), 'to'), true)
  assert.equal(isUrlAttr(el('DIV', 'div'), 'to'), false)
  assert.equal(isUrlAttr(el('A', 'a'), 'href'), true)
  assert.equal(isClientOwnedAttr('data-kxed-range-phase'), true)
  assert.equal(isClientOwnedAttr('class'), false)
})

test('table cell keys ignore focus that left the table', async () => {
  const body = `<table class="kxed-table"><tbody><tr><td id="c0">A</td><td id="c1">B</td></tr></tbody></table><button id="out" type="button">out</button>`
  await within(body, async (page) => {
    await page.click('#c0')
    await page.focus('#out')
    await page.evaluate(() => {
      window.__prevented = []
      window.addEventListener('keydown', (event) => window.__prevented.push(event.defaultPrevented))
    })
    await page.keyboard.press('ArrowRight')
    assert.deepEqual(await page.evaluate(() => window.__prevented), [false])
    assert.equal(await page.evaluate(() => document.querySelector('[data-kxed-cell-focused="true"]')?.id), 'c0')
  })
})

test('selection stats region is not rewritten when its text is unchanged', async () => {
  const body = `<div class="kxed-table-wrap"><table class="kxed-table"><tbody>
    <tr><td><input id="chk" type="checkbox" data-kxed-row-select></td><td class="kxed-table-number">5</td></tr></tbody></table>
    <div id="stats" data-kxed-selection-stats aria-live="polite"></div></div>`
  await within(body, async (page) => {
    await page.click('#chk')
    await page.waitForFunction(() => document.getElementById('stats').textContent !== '')
    const mutations = await page.evaluate(async () => {
      let count = 0
      const observer = new MutationObserver((records) => (count += records.length))
      observer.observe(document.getElementById('stats'), { childList: true, subtree: true, characterData: true })
      window.$kxed.hooks.emit('morph.updated', { element: document.body })
      await new Promise((resolve) => setTimeout(resolve, 50))
      return count
    })
    assert.equal(mutations, 0)
  })
})

test('combobox does not restore the active option into a closed popup', async () => {
  const body = `<input id="box" data-livecell-combobox="pop"><div id="pop"><div id="o1" role="option">One</div></div>`
  await within(body, async (page) => {
    await page.focus('#box')
    await page.keyboard.press('ArrowDown')
    assert.equal(await page.getAttribute('#box', 'aria-activedescendant'), 'o1')
    await page.evaluate(() => {
      document.getElementById('pop').style.display = 'none'
      document.getElementById('box').removeAttribute('aria-activedescendant')
      window.$kxed.hooks.emit('morph.updated', { element: document.body })
    })
    assert.equal(await page.getAttribute('#box', 'aria-activedescendant'), null)
  })
})

test('notification dismisses itself after its time', async () => {
  const body = `<div id="n" x-data="kxedNotification({ ms: 600 })"><button id="dismiss" data-kxed-notification-dismiss x-data="{clicks:0}" x-on:click="clicks = clicks + 1" x-text="clicks"></button></div>`
  await within(body, async (page) => {
    await page.waitForFunction(() => document.getElementById('dismiss').textContent === '1', null, { timeout: 3000 })
  })
})

test('countdown fires its finish action once per deadline and skips one already expired at mount', () => {
  vi.useFakeTimers()
  try {
    const sent = []
    const root = { dataset: { kxedDeadline: String(Date.now() - 1000), kxedFinish: 'done' } }
    const component = countdown({ send: (action) => (sent.push(action), Promise.resolve()) })
    component.$el = root
    component.init()
    vi.advanceTimersByTime(3000)
    assert.deepEqual(sent, [])
    for (const expected of [1, 2]) {
      root.dataset.kxedDeadline = String(Date.now() + 1500)
      vi.advanceTimersByTime(4000)
      assert.equal(sent.length, expected)
    }
    component.destroy()
  } finally {
    vi.useRealTimers()
  }
})

test('tabs bar keeps its list nodes when a morph leaves the tabs unchanged', async () => {
  const body = `<div id="bar" x-data="kxedTabsBar()" data-kxed-tab-path="/a" data-kxed-tab-title="A"><ul x-ref="list"></ul></div>`
  await within(body, async (page) => {
    await page.waitForFunction(() => document.querySelector('#bar li') !== null)
    const kept = await page.evaluate(() => {
      const before = document.querySelector('#bar li')
      window.$kxed.hooks.emit('morph.updated', { element: document.body })
      return document.querySelector('#bar li') === before
    })
    assert.equal(kept, true)
  })
})

test('code editor releases one Tab after Escape', async () => {
  const body = `<div x-data="kxedCodeEditor({ tab: '  ' })"><textarea id="ed" x-ref="input" x-on:keydown.tab="indent($event)"></textarea><pre x-ref="highlight"><code x-ref="code"></code></pre></div><button id="next">next</button>`
  await within(body, async (page) => {
    await page.focus('#ed')
    await page.keyboard.press('Tab')
    assert.equal(await page.inputValue('#ed'), '  ')
    await page.keyboard.press('Escape')
    await page.keyboard.press('Tab')
    assert.equal(await page.evaluate(() => document.activeElement?.id), 'next')
  })
})

test('heatmap opacity slider keeps the user value across updates and flips keys in rtl', async () => {
  const payload = { mode: 'click', viewportWidth: 1280, viewportHeight: 720, palette: 'thermal', radius: 22, opacity: 0.5, showControls: true, foldY: 540, backdrop: { kind: 'blank' }, points: [], segments: [] }
  const body = `<main id="lc-page-a" data-livecell-page="page-a" data-livecell-endpoint="/_livecell" data-livecell-connection="c1" data-livecell-csrf="t1" data-livecell-revision="0" style="width:960px"><div class="kxed-island" data-livecell-key="island:h" data-livecell-island-id="h" data-livecell-island-kind="kxed.heatmap-overlay" data-livecell-island-hash="h1"><script type="application/json" data-livecell-island-payload="">${JSON.stringify(payload)}</script><div class="kxed-island-mount" data-livecell-key="island-mount:h" data-livecell-ignore=""></div></div></main>`
  await within(
    body,
    async (page) => {
      await page.waitForSelector('.kxed-heatmap-slider', { state: 'attached' })
      await page.evaluate(() => (document.documentElement.dir = 'rtl'))
      const value = () => page.getAttribute('.kxed-heatmap-slider', 'aria-valuenow')
      assert.equal(await value(), '50')
      await page.focus('.kxed-heatmap-slider')
      await page.keyboard.press('ArrowRight')
      assert.equal(await value(), '45', 'RTL 下右键减小')
      // 主题属性变化会触发一次重绘，服务端初始值不能把滑条拉回去。
      await page.evaluate(() => document.documentElement.setAttribute('data-theme', 'dark'))
      await nextFrame(page)
      assert.equal(await value(), '45')
    },
    {
      init: () => {
        window.WebSocket = undefined
      },
      application: '<script defer src="/heatmap-overlay.js"></script>',
      files: {
        '/heatmap-overlay.js': { type: 'text/javascript', body: (await import('node:fs')).readFileSync(new URL('../../../assets/heatmap-overlay.js', import.meta.url), 'utf8') },
        '/_livecell': { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['get', 'post'] }) },
      },
    },
  )
}, 30_000)
