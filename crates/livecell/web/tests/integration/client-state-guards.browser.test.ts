import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it, vi } from 'vite-plus/test'
import { countdown } from '#components/countdown'
import type { KxedBrowser } from '#runtime/behavior/contract'
import { isClientOwnedAttr, isUrlAttr } from '#runtime/dom/patch-guards'
import type { KxedFieldStore } from '#runtime/session/field-store'
import { fake } from '#tests/fake'
import { bundle, launchBrowser, nextFrame, openPage, type OpenPageOptions } from '#tests/real-browser'

type ProbeWindow = typeof window & { __prevented: boolean[] }

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>, options?: OpenPageOptions) {
  const opened = await openPage(browser, body, options)
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

it('无关内容 morph 时保留浏览器端维护的选择器与单元格属性', async () => {
  const html = (attrs: string) => `<div id="host"><div id="rp" data-livecell-date-range ${attrs}><input id="hidden"></div><p id="text">a</p></div>`
  await within(html('data-kxed-range-month="2026-04"'), async (page) => {
    await page.evaluate(() => {
      const root = window.element('#rp')
      root.setAttribute('data-kxed-range-phase', 'picking')
      root.setAttribute('data-kxed-range-month', '2026-07')
      root.setAttribute('data-kxed-cell-focused', 'true')
      root.setAttribute('data-kxed-pointer-focus', '')
    })
    await page.evaluate((next) => window.defined(window.Kxed?.patchDomTree)(window.element('#host'), next), html('data-kxed-range-month="2026-04"').replace('>a<', '>b<'))
    await nextFrame(page)
    expect(await page.evaluate(() => ['data-kxed-range-phase', 'data-kxed-range-month', 'data-kxed-cell-focused', 'data-kxed-pointer-focus'].map((name) => window.element('#rp').getAttribute(name)))).toStrictEqual(['picking', '2026-07', 'true', ''])
  })
})

it('morph 时不给已初始化的面板重新加 x-cloak，页面高度与滚动位置保持不变', async () => {
  const panel = (id: string, index: number) => `<div id="${id}" x-cloak x-show="active === ${index}" style="height: 3000px">${id}</div>`
  const html = (extra = '') => `<div id="host"><div x-data="{active:0}">${panel('shown', 0)}${panel('hidden', 1)}${extra}</div></div>`
  await within(
    html(),
    async (page) => {
      await page.waitForFunction(() => !window.element('#shown').hasAttribute('x-cloak'))
      await page.evaluate(() => window.scrollTo(0, 2000))
      const seen = await page.evaluate(
        (next) => {
          const before = window.scrollY
          window.defined(window.Kxed?.patchDomTree)(window.element('#host'), next)
          // 页签条等扩展会在 morph 后同步量尺寸；这次强制排版若赶在 Alpine 清掉 x-cloak 之前，文档变矮，滚动位置被收回顶部。
          document.documentElement.getBoundingClientRect()
          return { before, after: window.scrollY, shown: window.element('#shown').hasAttribute('x-cloak'), added: window.element('#added').hasAttribute('x-cloak') }
        },
        html(panel('added', 0)),
      )
      expect(seen.before).toBe(2000)
      expect({ after: seen.after, shown: seen.shown }).toStrictEqual({ after: 2000, shown: false })
      expect(seen.added, '新插入的节点还没初始化，要带着 x-cloak 等 Alpine 接手').toBe(true)
      await page.waitForFunction(() => !window.element('#added').hasAttribute('x-cloak'))
    },
    { head: '<style>[x-cloak]{display:none!important}</style>' },
  )
})

it('暂存的折叠状态在 morph 后保留，对同一路径显式更新后丢弃暂存值', async () => {
  const fold = '<details id="faq" data-kxed-fold="$collapse.faq.billing"><summary>Billing</summary></details>'
  const body = `<main data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none"><div id="host">${fold}</div></main>`
  const capabilities = JSON.stringify({ protocol: 1, transport: ['post'] })
  await within(
    body,
    async (page) => {
      // 发出的更新不回应：这里只看它发出时暂存与重绘的行为。
      await page.route('**/live', (route) => (route.request().method() === 'GET' ? route.fulfill({ contentType: 'application/json', body: capabilities }) : undefined))
      const morph = () => page.evaluate((next) => (window.defined(window.Kxed?.patchDomTree)(window.element('#host'), next), window.element<HTMLDetailsElement>('#faq').open), `<div id="host">${fold}</div>`)
      await page.evaluate(() => {
        window.element<HTMLDetailsElement>('#faq').open = true
        window.$kxed.fields.set('$collapse.faq.billing', true)
      })
      expect(await morph()).toBe(true)
      await page.evaluate(() => void window.$kxed.request.update('field:$collapse.faq.billing', false))
      expect(await page.evaluate(() => (window.$kxed.fields as KxedFieldStore).flushStaged(true))).toStrictEqual([])
      expect(await morph()).toBe(false)
    },
    { files: { '/live': { type: 'application/json', body: capabilities } } },
  )
})

it('补丁守卫把 object 的 data 与 svg 动画目标当作 URL', () => {
  const el = (tagName: string, localName: string, namespaceURI = 'http://www.w3.org/1999/xhtml') => fake<Element>({ tagName, localName, namespaceURI })
  expect(isUrlAttr(el('OBJECT', 'object'), 'data')).toBe(true)
  expect(isUrlAttr(el('DIV', 'div'), 'data')).toBe(false)
  expect(isUrlAttr(el('animate', 'animate', 'http://www.w3.org/2000/svg'), 'values')).toBe(true)
  expect(isUrlAttr(el('set', 'set', 'http://www.w3.org/2000/svg'), 'to')).toBe(true)
  expect(isUrlAttr(el('DIV', 'div'), 'to')).toBe(false)
  expect(isUrlAttr(el('A', 'a'), 'href')).toBe(true)
  expect(isClientOwnedAttr('data-kxed-range-phase')).toBe(true)
  expect(isClientOwnedAttr('class')).toBe(false)
})

it('焦点离开表格后，方向键不再按单元格键处理', async () => {
  const body = `<table class="kxed-table"><tbody><tr><td id="c0">A</td><td id="c1">B</td></tr></tbody></table><button id="out" type="button">out</button>`
  await within(body, async (page) => {
    await page.click('#c0')
    await page.focus('#out')
    await page.evaluate(() => {
      ;(window as ProbeWindow).__prevented = []
      window.addEventListener('keydown', (event) => (window as ProbeWindow).__prevented.push(event.defaultPrevented))
    })
    await page.keyboard.press('ArrowRight')
    expect(await page.evaluate(() => (window as ProbeWindow).__prevented)).toStrictEqual([false])
    expect(await page.evaluate(() => document.querySelector('[data-kxed-cell-focused="true"]')?.id)).toBe('c0')
  })
})

it('选中项统计区域的文字没变时不重写', async () => {
  const body = `<div class="kxed-table-wrap"><table class="kxed-table"><tbody>
    <tr><td><input id="chk" type="checkbox" data-kxed-row-select></td><td class="kxed-table-number">5</td></tr></tbody></table>
    <div id="stats" data-kxed-selection-stats aria-live="polite"></div></div>`
  await within(body, async (page) => {
    await page.click('#chk')
    await page.waitForFunction(() => window.element('#stats').textContent !== '')
    const mutations = await page.evaluate(async () => {
      let count = 0
      const observer = new MutationObserver((records) => (count += records.length))
      observer.observe(window.element('#stats'), { childList: true, subtree: true, characterData: true })
      window.kxedHooks.emit('morph.updated', { element: document.body })
      await new Promise((resolve) => setTimeout(resolve, 50))
      return count
    })
    expect(mutations).toBe(0)
  })
})

it('浮层已关闭时 combobox 不恢复当前选项', async () => {
  const body = `<input id="box" data-livecell-combobox="pop"><div id="pop"><div id="o1" role="option">One</div></div>`
  await within(body, async (page) => {
    await page.focus('#box')
    await page.keyboard.press('ArrowDown')
    expect(await page.getAttribute('#box', 'aria-activedescendant')).toBe('o1')
    await page.evaluate(() => {
      window.element('#pop').style.display = 'none'
      window.element('#box').removeAttribute('aria-activedescendant')
      window.kxedHooks.emit('morph.updated', { element: document.body })
    })
    expect(await page.getAttribute('#box', 'aria-activedescendant')).toBe(null)
  })
})

it('通知到时间后自行关闭', async () => {
  const body = `<div id="n" x-data="kxedNotification({ ms: 600 })"><button id="dismiss" data-kxed-notification-dismiss x-data="{clicks:0}" x-on:click="clicks = clicks + 1" x-text="clicks"></button></div>`
  await within(body, async (page) => {
    await expect(page.waitForFunction(() => window.element('#dismiss').textContent === '1', null, { timeout: 3000 })).resolves.not.toThrow()
  })
})

it('倒计时对每个截止时间只触发一次结束动作，挂载时已过期的不触发', () => {
  vi.useFakeTimers()
  try {
    const sent: string[] = []
    const root = fake<HTMLElement>({ dataset: { kxedDeadline: String(Date.now() - 1000), kxedFinish: 'done' } })
    const component = countdown(fake<KxedBrowser>({ send: (action: string) => (sent.push(action), Promise.resolve()) }))
    Object.assign(component, { $el: root })
    component.init()
    vi.advanceTimersByTime(3000)
    expect(sent).toStrictEqual([])
    for (const expected of [1, 2]) {
      root.dataset.kxedDeadline = String(Date.now() + 1500)
      vi.advanceTimersByTime(4000)
      expect(sent.length).toBe(expected)
    }
    component.destroy()
  } finally {
    vi.useRealTimers()
  }
})

it('morph 后页签没有变化时，标签页栏保留原有列表节点', async () => {
  const body = `<div id="bar" x-data="kxedTabsBar()" data-kxed-tab-path="/a" data-kxed-tab-title="A"><ul x-ref="list"></ul></div>`
  await within(body, async (page) => {
    await page.waitForFunction(() => document.querySelector('#bar li') !== null)
    const kept = await page.evaluate(() => {
      const before = document.querySelector('#bar li')
      window.kxedHooks.emit('morph.updated', { element: document.body })
      return document.querySelector('#bar li') === before
    })
    expect(kept).toBe(true)
  })
})

it('代码编辑器按 Escape 后放行一次 Tab', async () => {
  const body = `<div x-data="kxedCodeEditor({ tab: '  ' })"><textarea id="ed" x-ref="input" x-on:keydown.tab="indent($event)"></textarea><pre><code x-ref="code"></code></pre></div><button id="next">next</button>`
  await within(body, async (page) => {
    await page.focus('#ed')
    await page.keyboard.press('Tab')
    expect(await page.inputValue('#ed')).toBe('  ')
    await page.keyboard.press('Escape')
    await page.keyboard.press('Tab')
    expect(await page.evaluate(() => document.activeElement?.id)).toBe('next')
  })
})

it('热力图透明度滑块在更新后保留用户设的值，rtl 下左右键方向对调', async () => {
  const payload = { mode: 'click', viewportWidth: 1280, viewportHeight: 720, palette: 'thermal', radius: 22, opacity: 0.5, showControls: true, foldY: 540, backdrop: { kind: 'blank' }, points: [], segments: [] }
  const body = `<main id="lc-page-a" data-livecell-page="page-a" data-livecell-endpoint="/_livecell" data-livecell-connection="c1" data-livecell-csrf="t1" data-livecell-revision="0" style="width:960px"><div class="kxed-island" data-livecell-key="island:h" data-livecell-island-id="h" data-livecell-island-kind="kxed.heatmap-overlay" data-livecell-island-hash="h1"><script type="application/json" data-livecell-island-payload="">${JSON.stringify(payload)}</script><div class="kxed-island-mount" data-livecell-key="island-mount:h" data-livecell-ignore=""></div></div></main>`
  await within(
    body,
    async (page) => {
      await page.waitForSelector('.kxed-heatmap-slider', { state: 'attached' })
      await page.evaluate(() => (document.documentElement.dir = 'rtl'))
      const value = () => page.getAttribute('.kxed-heatmap-slider', 'aria-valuenow')
      expect(await value()).toBe('50')
      await page.focus('.kxed-heatmap-slider')
      await page.keyboard.press('ArrowRight')
      expect(await value(), 'RTL 下右键减小').toBe('45')
      // 主题属性变化会触发一次重绘，服务端初始值不能把滑条拉回去。
      await page.evaluate(() => document.documentElement.setAttribute('data-kxed-theme', 'dark'))
      await nextFrame(page)
      expect(await value()).toBe('45')
    },
    {
      init: () => {
        Object.assign(window, { WebSocket: undefined })
      },
      application: '<script defer src="/heatmap-overlay.js"></script>',
      files: {
        '/heatmap-overlay.js': { type: 'text/javascript', body: await bundle('src/entries/heatmap-overlay.ts') },
        '/_livecell': { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['get', 'post'] }) },
      },
    },
  )
}, 30_000)
