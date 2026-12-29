import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { expectReached, launchBrowser, openPage, type OpenPageOptions } from '#tests/real-browser'
import type { Browser, Page } from 'playwright-core'

type ProbeWindow = typeof window & { onTop: (id: string) => boolean }

// 锚点浮层与通知显示期间在浏览器顶层：祖先裁不掉、页面里 z-index 再大也盖不住，morph 移动节点后仍在原来的叠放顺序上。
const SHEETS = ['tokens', 'tokens-components', 'motion', 'livecell', 'buttons', 'overlay', 'menu', 'datetime', 'actions', 'notification', 'notification-theme']
const HEAD = `<style>[x-cloak]{display:none!important}body{margin:0}${SHEETS.map((name) => readFileSync(ASSETS + name + '.css', 'utf8')).join('\n')}</style>
<style>:root{--kxed-duration-fast:1ms;--kxed-duration-mid:1ms;--kxed-duration-popover:1ms;--kxed-duration-notification:1ms}</style>`

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body: string, run: (page: Page) => Promise<void>, options: OpenPageOptions = {}) {
  const opened = await openPage(browser, body, { head: HEAD, viewport: { width: 1000, height: 700 }, ...options })
  try {
    await opened.page.evaluate(() => {
      // 元素四角与中心命中的都是它自己，才算没被裁切、没被盖住。
      ;(window as ProbeWindow).onTop = (id) => {
        const element = window.element(`#${id}`)
        const box = element.getBoundingClientRect()
        if (!box.width || !box.height) return false
        const points = [
          [box.left + 6, box.top + 6],
          [box.right - 6, box.top + 6],
          [box.left + 6, box.bottom - 6],
          [box.right - 6, box.bottom - 6],
          [box.left + box.width / 2, box.top + box.height / 2],
        ]
        return points.every(([x, y]) => element.contains(document.elementFromPoint(x, y)))
      }
    })
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const onTop = (page: Page, id: string) => page.evaluate((target) => (window as ProbeWindow).onTop(target), id)
const placed = (page: Page, id: string) => page.waitForFunction((target) => window.element(`#${target}`).hasAttribute('data-kxed-placement'), id)
const morph = (page: Page, html: string) => page.evaluate((next) => window.kxedHooks.morph('demo', window.element('#lc-demo'), next), html)
const notify = (page: Page, html: string) => page.evaluate((next) => window.kxedHooks.morph('livecell-notifications', window.element('#lc-livecell-notifications'), next), html)
const openedOverTop = (page: Page, id: string) => page.waitForFunction((target) => window.element(`#${target}`).hasAttribute('data-kxed-placement') && (window as ProbeWindow).onTop(target), id)

// 盖住整页的一层：没进顶层的浮层在它下面。
const COVER = '<div id="cover" style="position: fixed; inset: 0; z-index: 2147483647; background: rgb(0 0 0 / 0.2); pointer-events: none"></div>'
const covering = (page: Page) => page.evaluate(() => (window.element('#cover').style.pointerEvents = 'auto'))

const item = (id: string, text: string) => `<div class="kxed-menu-row" role="none"><button id="${id}" type="button" class="kxed-menu-item" role="menuitem">${text}</button></div>`
const menu = (id: string, items: string) => `
  <div id="${id}" class="kxed-menu" data-livecell-menu data-livecell-key="${id}" x-data="kxedMenu({trigger:'t', panel:'p'})" x-on:click.outside="close()" x-on:click="select($event)" x-on:keydown.escape="escape($event)">
    <button id="${id}-trigger" type="button" class="kxed-menu-trigger" x-ref="t" x-on:click="toggle()">${id}</button>
    <div id="${id}-panel" class="kxed-menu-panel" data-placement="bottom-start" role="menu" tabindex="-1" x-ref="p" x-show="open" x-cloak>${items}</div>
  </div>`
const calendar = `
  <div id="date" class="kxed-picker-root" data-livecell-key="date" x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="close()">
    <button id="date-trigger" type="button" class="kxed-date-input" x-on:click="toggle()">date</button>
    <div id="date-panel" class="kxed-calendar" x-show="open" x-cloak>
      <button id="d1" type="button" class="kxed-calendar-day" tabindex="-1">1</button><button id="d2" type="button" class="kxed-calendar-day" tabindex="0">2</button>
    </div>
  </div>`

it('祖先带 transform 与 overflow: hidden 时，浮层不被裁切且仍贴着触发键', async () => {
  const items = Array.from({ length: 5 }, (_, index) => item(`m${index}`, `Long menu entry ${index}`)).join('')
  const body = `<div style="padding: 120px 200px"><div style="transform: translateX(10px); overflow: hidden; width: 90px; height: 40px">${menu('clip', items)}</div></div>`
  await within(body, async (page) => {
    await page.click('#clip-trigger')
    await expectReached(page, '#clip-panel', true)
    await openedOverTop(page, 'clip-panel')
    const { trigger, panel, border } = await page.evaluate(() => {
      const box = (id: string) => window.element(`#${id}`).getBoundingClientRect().toJSON() as DOMRect
      return { trigger: box('clip-trigger'), panel: box('clip-panel'), border: getComputedStyle(window.element('#clip-panel')).borderTopWidth }
    })
    expect(border, '不显示浏览器默认的 popover 边框').toBe('1px')
    expect(panel.height > 100 && panel.width > 90, JSON.stringify(panel)).toBeTruthy()
    expect(Math.abs(panel.top - trigger.bottom - 8) <= 1 && Math.abs(panel.left - trigger.left) <= 1, JSON.stringify({ trigger, panel })).toBeTruthy()
    await page.click('#m4')
    await expectReached(page, '#clip-panel', false)
    await page.waitForFunction(() => !window.element('#clip-panel').hasAttribute('popover'))
  })
})

// 没有 moveBefore 的浏览器（Safari、Firefox、旧版 Chrome）移动节点时会关掉 popover，两条路都要走到。
const MOVES = {
  '有 moveBefore': undefined,
  '没有 moveBefore': () => {
    for (const { prototype } of [Element, Document, DocumentFragment]) Reflect.deleteProperty(prototype, 'moveBefore')
  },
}
for (const [name, init] of Object.entries(MOVES)) {
  const list = (...rows: string[]) => `<div id="lc-demo" data-livecell-id="demo" style="padding: 40px">${rows.join('')}</div>`
  const plain = '<p id="plain" data-livecell-key="plain">row</p>'

  it(`morph 移动节点后父子菜单仍在最上面，子菜单盖着父菜单（${name}）`, async () => {
    const sub = `
      <div class="kxed-menu-row" role="none" x-data="kxedSubmenu()">
        <button id="more" type="button" class="kxed-menu-item" role="menuitem" aria-haspopup="menu" x-on:click="expand($event)">More</button>
        <div id="sub-panel" class="kxed-menu-panel" role="menu" tabindex="-1" x-show="sub" x-cloak x-on:keydown.escape="escape($event)">${item('leaf', 'Leaf')}</div>
      </div>`
    const root = menu('root', sub + item('other', 'Other'))
    await within(
      list(plain, root) + COVER,
      async (page) => {
        await page.click('#root-trigger')
        await openedOverTop(page, 'root-panel')
        await page.click('#more')
        await openedOverTop(page, 'sub-panel')
        await expectReached(page, '', 'leaf')
        await covering(page)
        // 子菜单挪到父菜单身上，叠放顺序反了就会被父菜单盖住。
        await page.evaluate(() => {
          const parent = window.element('#root-panel').getBoundingClientRect()
          Object.assign(window.element('#sub-panel').style, { left: `${parent.left + 10}px`, top: `${parent.top + 5}px` })
        })
        const layers = () =>
          page.evaluate(() => {
            const parent = window.element('#root-panel')
            const box = parent.getBoundingClientRect()
            return {
              first: window.defined(window.element('#lc-demo').firstElementChild).id,
              sub: (window as ProbeWindow).onTop('sub-panel'),
              root: parent.contains(document.elementFromPoint(box.left + box.width / 2, box.bottom - 6)),
              focus: window.defined(document.activeElement).id,
            }
          })
        await morph(page, list(root, plain))
        expect(await layers()).toStrictEqual({ first: 'root', sub: true, root: true, focus: 'leaf' })
        await morph(page, list(plain, root))
        expect(await layers()).toStrictEqual({ first: 'plain', sub: true, root: true, focus: 'leaf' })
        // 焦点不在菜单里时没有补焦点那一步，叠放顺序同样要恢复。
        await page.evaluate(() => window.defined(document.activeElement as HTMLElement | null).blur())
        await morph(page, list(root, plain))
        expect(await layers()).toStrictEqual({ first: 'root', sub: true, root: true, focus: '' })
      },
      { init },
    )
  })

  it(`没写 display 的面板被 morph 移动后仍显示，焦点留在里面（${name}）`, async () => {
    await within(
      list(plain, calendar) + COVER,
      async (page) => {
        await page.click('#date-trigger')
        await openedOverTop(page, 'date-panel')
        await expectReached(page, '', 'd2')
        await covering(page)
        for (const rows of [
          [calendar, plain],
          [plain, calendar],
        ]) {
          await morph(page, list(...rows))
          expect([await onTop(page, 'date-panel'), await page.evaluate(() => document.activeElement?.id)]).toStrictEqual([true, 'd2'])
        }
        await page.keyboard.press('Escape')
        await expectReached(page, '#date-panel', false)
      },
      { init },
    )
  })
}

it('服务端不再写 popover 的普通元素，morph 后不留这个属性', async () => {
  const region = (attrs: string) => `<div id="lc-demo" data-livecell-id="demo"><p id="hint"${attrs}>hint</p></div>`
  await within(region(' popover="manual"'), async (page) => {
    await expectReached(page, '#hint', false)
    await morph(page, region(''))
    await expectReached(page, '#hint', true)
  })
})

const notice = (key: string) => `<div id="${key}" class="kxed-notification" data-livecell-key="notification:${key}"><p>${key}</p><button id="${key}-act" type="button">act</button></div>`
const notices = (...keys: string[]) => `<div id="lc-livecell-notifications" data-livecell-id="livecell-notifications" aria-live="polite">
  <div id="stack" class="kxed-notifications kxed-notification-stack" data-livecell-key="notifications"><section id="live" class="kxed-notification-region" role="status">${keys.map(notice).join('')}</section></div></div>`
// 复制结果由 runtime 自建提示，不经服务端 morph，直接挂进通知栈。
const COPY = '<button id="copy" type="button" data-kxed-copy="text" data-kxed-copy-done="copied">copy</button>'

it('弹窗里打开的下拉可以操作，通知盖在弹窗之上且点得到', async () => {
  const body = `<main data-livecell-page="p"><button id="behind" type="button">behind</button>
      <div x-data="kxedDisclosure()"><button id="open" type="button" x-ref="trigger" x-on:click="show('first')">open</button>
        <div id="modal" class="kxed-modal" x-show="open" x-cloak x-bind:data-kxed-open="open" x-on:keydown.escape.window="escape($event)">
          <div class="kxed-modal-backdrop" x-on:click="dismiss()"></div>
          <div class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="panel" style="display: flex; align-items: flex-end; padding: 0; height: 36px; overflow: hidden; transform: translateX(0)">${menu('inside', item('pick', 'Pick'))}${calendar}${COPY}</div>
        </div>
      </div></main>${notices()}`
  await within(body, async (page) => {
    await page.click('#open')
    await expectReached(page, '#modal', true)
    expect(await page.evaluate(() => window.element('main').inert)).toBe(true)

    await page.click('#inside-trigger')
    await openedOverTop(page, 'inside-panel')
    await page.click('#pick')
    await expectReached(page, '#inside-panel', false)
    await expectReached(page, '', 'inside-trigger')

    await page.click('#date-trigger')
    await openedOverTop(page, 'date-panel')
    await expectReached(page, '', 'd2')
    await page.keyboard.press('Escape')
    await expectReached(page, '#date-panel', false)
    await expectReached(page, '#modal', true)

    // 通知靠顶层盖住弹窗，不靠比弹窗大的 z-index。
    await page.addStyleTag({ content: '#modal { z-index: 2147483647 !important }' })
    await notify(page, notices('saved'))
    await page.waitForFunction(() => window.element('#saved').getAnimations().length === 0 && (window as ProbeWindow).onTop('saved'))
    // 点击前会核对命中的就是按钮自己，被遮住或在 inert 里时等到超时。
    await page.click('#saved-act', { timeout: 5_000 })

    await notify(page, notices())
    await page.waitForFunction(() => !document.querySelector('.kxed-notification'))
    await page.click('#copy')
    await page.click('.kxed-notification .kxed-notification-close', { timeout: 5_000 })
    await page.waitForFunction(() => !document.querySelector('.kxed-notification') && !window.element('.kxed-notifications').hasAttribute('popover'))
    await expectReached(page, '#modal', true)
  })
})

const bubble = (id: string, content: string) => `
  <div data-livecell-key="${id}" class="kxed-overlay-anchor" x-data="kxedDisclosure()"><button id="${id}-trigger" type="button" x-ref="trigger" x-on:click="toggle('first')">${id}</button>
    <div id="${id}-panel" class="kxed-overlay-panel" data-placement="bottom" role="dialog" tabindex="-1" x-ref="panel" x-show="open" x-cloak x-transition:leave="kxed-motion-pop-leave">${content}</div></div>`

// 没有 moveBefore 时，每次更新都要把弹窗搬出再搬回，里面的浮层随之关掉再补开。
it('没有 moveBefore 时更新弹窗里开着的气泡，焦点不被 autofocus 字段抢走，新通知盖在气泡之上', async () => {
  const region = (count: number) => `<div id="lc-demo" data-livecell-id="demo"><p id="count" data-livecell-key="count">${count}</p>
      <div data-livecell-key="dialog" x-data="kxedDisclosure()"><button id="open" type="button" x-ref="trigger" x-on:click="show('first')">open</button>
        <div id="modal" class="kxed-modal" x-show="open" x-cloak x-bind:data-kxed-open="open"><div class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="panel" style="position: fixed; top: 0; right: 0; width: 420px; height: 90px">
          ${bubble('form', '<div style="width: 360px; height: 160px"><input id="first" autofocus><input id="second" data-livecell-key="second"></div>')}</div></div></div></div>`
  await within(
    `<main data-livecell-page="p">${region(0)}</main>${notices()}`,
    async (page) => {
      await page.click('#open')
      await expectReached(page, '#modal', true)
      await page.click('#form-trigger')
      await openedOverTop(page, 'form-panel')
      await page.click('#second')
      await morph(page, region(1))
      expect(await page.textContent('#count')).toBe('1')
      await expectReached(page, '', 'second')
      expect(await onTop(page, 'form-panel')).toBe(true)

      await notify(page, notices('arrived'))
      await page.waitForFunction(() => window.element('#arrived').getAnimations().length === 0)
      expect(await onTop(page, 'arrived')).toBe(true)
      expect(await onTop(page, 'form-panel'), '通知确实压在气泡上').toBe(false)
    },
    { init: MOVES['没有 moveBefore'] },
  )
})

it('收起动画没播完就重开的浮层，盖住这期间打开的另一个', async () => {
  const content = '<p style="margin: 0; width: 200px; height: 60px">text</p>'
  await within(
    `<div style="display: flex; gap: 4px; padding: 40px">${bubble('one', content)}${bubble('two', content)}</div>`,
    async (page) => {
      const press = (id: string) => page.evaluate((target) => window.element(`#${target}`).click(), `${id}-trigger`)
      // 后写的那个面板本来就画在上面，所以重开先写的那个才看得出顺序。
      await press('one')
      await openedOverTop(page, 'one-panel')
      await press('one')
      await press('two')
      await placed(page, 'two-panel')
      await press('one')
      await openedOverTop(page, 'one-panel')
      expect(await onTop(page, 'two-panel'), '两个气泡有重叠').toBe(false)
    },
    { head: `${HEAD}<style>:root{--kxed-duration-fast:300ms;--kxed-duration-mid:300ms;--kxed-duration-popover:300ms}</style>` },
  )
})

it('原生模态对话框里打开的浮层盖在对话框之上且可操作', async () => {
  await within(`<dialog id="native" style="padding: 0; width: 200px; height: 36px; overflow: hidden; transform: translateX(10px)">${menu('inside', item('pick', 'Pick'))}</dialog>`, async (page) => {
    await page.evaluate(() => window.element<HTMLDialogElement>('#native').showModal())
    await page.click('#inside-trigger')
    await openedOverTop(page, 'inside-panel')
    await page.click('#pick')
    await expectReached(page, '#inside-panel', false)
  })
})

it('通知栈空了就退出顶层并保留播报区，下一条通知盖在已打开的浮层之上', async () => {
  // 菜单放在通知弹出的位置，叠放顺序直接体现为谁被点中。
  const body = `<div style="position: fixed; top: 0; right: 10px">${menu('corner', Array.from({ length: 6 }, (_, index) => item(`c${index}`, `Entry with a long label ${index}`)).join(''))}</div>${COPY}${notices('first')}`
  const inTopLayer = (page: Page) => page.evaluate(() => window.element('#stack').matches(':popover-open'))
  const displayed = (page: Page) => page.evaluate(() => getComputedStyle(window.element('#stack')).display)
  await within(body, async (page) => {
    await notify(page, notices('first'))
    expect(await inTopLayer(page)).toBe(true)
    await notify(page, notices())
    await page.waitForFunction(() => !document.getElementById('first'))
    await page.waitForFunction(() => !window.element('#stack').matches(':popover-open'))
    expect(await displayed(page), '空的通知栈仍然渲染，供读屏软件播报').toBe('flex')

    await page.click('#corner-trigger')
    await placed(page, 'corner-panel')
    await notify(page, notices('second'))
    await page.waitForFunction(() => window.element('#second').getAnimations().length === 0)
    expect(await onTop(page, 'second'), '新通知在已打开的菜单之上').toBe(true)

    await page.keyboard.press('Escape')
    await page.waitForFunction(() => !window.element('#corner-panel').hasAttribute('data-kxed-placement'))
    await page.evaluate(() => window.element('#corner-trigger').click())
    await placed(page, 'corner-panel')
    expect(await onTop(page, 'second'), '后打开的菜单盖住它').toBe(false)
    await page.evaluate(() => window.element('#copy').click())
    await page.waitForSelector('[data-livecell-runtime]')
    expect(await onTop(page, 'second'), '向可见的通知栈新增通知时整栈重新置顶').toBe(true)
  })
})
