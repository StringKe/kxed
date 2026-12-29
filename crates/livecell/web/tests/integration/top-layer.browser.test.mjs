import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage, reaches } from '#tests/real-browser'

// 锚点浮层与通知显示期间在浏览器顶层：祖先裁不掉、页面里 z-index 再大也盖不住，morph 移动节点后仍在原来的叠放顺序上。
const SHEETS = ['tokens', 'tokens-components', 'motion', 'livecell', 'buttons', 'overlay', 'menu', 'datetime', 'actions', 'notification', 'notification-theme']
const HEAD = `<style>[x-cloak]{display:none!important}body{margin:0}${SHEETS.map((name) => readFileSync(ASSETS + name + '.css', 'utf8')).join('\n')}</style>
<style>:root{--kxed-duration-fast:1ms;--kxed-duration-mid:1ms;--kxed-duration-popover:1ms;--kxed-duration-notification:1ms}</style>`

let browser
beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

async function within(body, run, options = {}) {
  const opened = await openPage(browser, body, { head: HEAD, viewport: { width: 1000, height: 700 }, ...options })
  try {
    await opened.page.evaluate(() => {
      // 元素四角与中心命中的都是它自己，才算没被裁切、没被盖住。
      window.onTop = (id) => {
        const element = document.getElementById(id)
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
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
}

const onTop = (page, id) => page.evaluate((target) => window.onTop(target), id)
const placed = (page, id) => page.waitForFunction((target) => document.getElementById(target).hasAttribute('data-kxed-placement'), id)
const morph = (page, html) => page.evaluate((next) => window.kxedHooks.morph('demo', document.getElementById('lc-demo'), next), html)
const notify = (page, html) => page.evaluate((next) => window.kxedHooks.morph('livecell-notifications', document.getElementById('lc-livecell-notifications'), next), html)
const openedOverTop = (page, id) => page.waitForFunction((target) => document.getElementById(target).hasAttribute('data-kxed-placement') && window.onTop(target), id)

// 盖住整页的一层：没进顶层的浮层在它下面。
const COVER = '<div id="cover" style="position: fixed; inset: 0; z-index: 2147483647; background: rgb(0 0 0 / 0.2); pointer-events: none"></div>'
const covering = (page) => page.evaluate(() => (document.getElementById('cover').style.pointerEvents = 'auto'))

const item = (id, text) => `<div class="kxed-menu-row" role="none"><button id="${id}" type="button" class="kxed-menu-item" role="menuitem">${text}</button></div>`
const menu = (id, items) => `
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

test('祖先带 transform 与 overflow: hidden 时，浮层不被裁切且仍贴着触发键', async () => {
  const items = Array.from({ length: 5 }, (_, index) => item(`m${index}`, `Long menu entry ${index}`)).join('')
  const body = `<div style="padding: 120px 200px"><div style="transform: translateX(10px); overflow: hidden; width: 90px; height: 40px">${menu('clip', items)}</div></div>`
  await within(body, async (page) => {
    await page.click('#clip-trigger')
    await reaches(page, '#clip-panel', true)
    await openedOverTop(page, 'clip-panel')
    const { trigger, panel, border } = await page.evaluate(() => {
      const box = (id) => document.getElementById(id).getBoundingClientRect().toJSON()
      return { trigger: box('clip-trigger'), panel: box('clip-panel'), border: getComputedStyle(document.getElementById('clip-panel')).borderTopWidth }
    })
    assert.equal(border, '1px', 'the browser default popover frame does not show')
    assert.ok(panel.height > 100 && panel.width > 90, JSON.stringify(panel))
    assert.ok(Math.abs(panel.top - trigger.bottom - 8) <= 1 && Math.abs(panel.left - trigger.left) <= 1, JSON.stringify({ trigger, panel }))
    await page.click('#m4')
    await reaches(page, '#clip-panel', false)
    await page.waitForFunction(() => !document.getElementById('clip-panel').hasAttribute('popover'))
  })
})

// 没有 moveBefore 的浏览器（Safari、Firefox、旧版 Chrome）移动节点时会关掉 popover，两条路都要走到。
const MOVES = {
  'atomic move': undefined,
  'plain insert': () => {
    for (const { prototype } of [Element, Document, DocumentFragment]) delete prototype.moveBefore
  },
}
for (const [name, init] of Object.entries(MOVES)) {
  const list = (...rows) => `<div id="lc-demo" data-livecell-id="demo" style="padding: 40px">${rows.join('')}</div>`
  const plain = '<p id="plain" data-livecell-key="plain">row</p>'

  test(`morph 移动节点后父子菜单仍在最上面，子菜单盖着父菜单（${name}）`, async () => {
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
        await reaches(page, '', 'leaf')
        await covering(page)
        // 子菜单挪到父菜单身上，叠放顺序反了就会被父菜单盖住。
        await page.evaluate(() => {
          const parent = document.getElementById('root-panel').getBoundingClientRect()
          Object.assign(document.getElementById('sub-panel').style, { left: `${parent.left + 10}px`, top: `${parent.top + 5}px` })
        })
        const layers = () =>
          page.evaluate(() => {
            const parent = document.getElementById('root-panel')
            const box = parent.getBoundingClientRect()
            return { first: document.getElementById('lc-demo').firstElementChild.id, sub: window.onTop('sub-panel'), root: parent.contains(document.elementFromPoint(box.left + box.width / 2, box.bottom - 6)), focus: document.activeElement.id }
          })
        await morph(page, list(root, plain))
        assert.deepEqual(await layers(), { first: 'root', sub: true, root: true, focus: 'leaf' })
        await morph(page, list(plain, root))
        assert.deepEqual(await layers(), { first: 'plain', sub: true, root: true, focus: 'leaf' })
        // 焦点不在菜单里时没有补焦点那一步，叠放顺序同样要恢复。
        await page.evaluate(() => document.activeElement.blur())
        await morph(page, list(root, plain))
        assert.deepEqual(await layers(), { first: 'root', sub: true, root: true, focus: '' })
      },
      { init },
    )
  })

  test(`没写 display 的面板被 morph 移动后仍显示，焦点留在里面（${name}）`, async () => {
    await within(
      list(plain, calendar) + COVER,
      async (page) => {
        await page.click('#date-trigger')
        await openedOverTop(page, 'date-panel')
        await reaches(page, '', 'd2')
        await covering(page)
        for (const rows of [
          [calendar, plain],
          [plain, calendar],
        ]) {
          await morph(page, list(...rows))
          assert.deepEqual([await onTop(page, 'date-panel'), await page.evaluate(() => document.activeElement?.id)], [true, 'd2'])
        }
        await page.keyboard.press('Escape')
        await reaches(page, '#date-panel', false)
      },
      { init },
    )
  })
}

test('服务端不再写 popover 的普通元素，morph 后不留这个属性', async () => {
  const region = (attrs) => `<div id="lc-demo" data-livecell-id="demo"><p id="hint"${attrs}>hint</p></div>`
  await within(region(' popover="manual"'), async (page) => {
    await reaches(page, '#hint', false)
    await morph(page, region(''))
    await reaches(page, '#hint', true)
  })
})

const notice = (key) => `<div id="${key}" class="kxed-notification" data-livecell-key="notification:${key}"><p>${key}</p><button id="${key}-act" type="button">act</button></div>`
const notices = (...keys) => `<div id="lc-livecell-notifications" data-livecell-id="livecell-notifications" aria-live="polite">
  <div id="stack" class="kxed-notifications kxed-notification-stack" data-livecell-key="notifications"><section id="live" class="kxed-notification-region" role="status">${keys.map(notice).join('')}</section></div></div>`
// 复制结果由 runtime 自建提示，不经服务端 morph，直接挂进通知栈。
const COPY = '<button id="copy" type="button" data-kxed-copy="text" data-kxed-copy-done="copied">copy</button>'

test('弹窗里打开的下拉可以操作，通知盖在弹窗之上且点得到', async () => {
  const body = `<main data-livecell-page="p"><button id="behind" type="button">behind</button>
      <div x-data="kxedDisclosure()"><button id="open" type="button" x-ref="trigger" x-on:click="show('first')">open</button>
        <div id="modal" class="kxed-modal" x-show="open" x-cloak x-bind:data-kxed-open="open" x-on:keydown.escape.window="escape($event)">
          <div class="kxed-modal-backdrop" x-on:click="dismiss()"></div>
          <div class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="panel" style="display: flex; align-items: flex-end; padding: 0; height: 36px; overflow: hidden; transform: translateX(0)">${menu('inside', item('pick', 'Pick'))}${calendar}${COPY}</div>
        </div>
      </div></main>${notices()}`
  await within(body, async (page) => {
    await page.click('#open')
    await reaches(page, '#modal', true)
    assert.equal(await page.evaluate(() => document.querySelector('main').inert), true)

    await page.click('#inside-trigger')
    await openedOverTop(page, 'inside-panel')
    await page.click('#pick')
    await reaches(page, '#inside-panel', false)
    await reaches(page, '', 'inside-trigger')

    await page.click('#date-trigger')
    await openedOverTop(page, 'date-panel')
    await reaches(page, '', 'd2')
    await page.keyboard.press('Escape')
    await reaches(page, '#date-panel', false)
    await reaches(page, '#modal', true)

    // 通知靠顶层盖住弹窗，不靠比弹窗大的 z-index。
    await page.addStyleTag({ content: '#modal { z-index: 2147483647 !important }' })
    await notify(page, notices('saved'))
    await page.waitForFunction(() => document.getElementById('saved').getAnimations().length === 0 && window.onTop('saved'))
    // 点击前会核对命中的就是按钮自己，被遮住或在 inert 里时等到超时。
    await page.click('#saved-act', { timeout: 5_000 })

    await notify(page, notices())
    await page.waitForFunction(() => !document.querySelector('.kxed-notification'))
    await page.click('#copy')
    await page.click('.kxed-notification .kxed-notification-close', { timeout: 5_000 })
    await page.waitForFunction(() => !document.querySelector('.kxed-notification') && !document.querySelector('.kxed-notifications').hasAttribute('popover'))
    await reaches(page, '#modal', true)
  })
})

const bubble = (id, content) => `
  <div data-livecell-key="${id}" class="kxed-overlay-anchor" x-data="kxedDisclosure()"><button id="${id}-trigger" type="button" x-ref="trigger" x-on:click="toggle('first')">${id}</button>
    <div id="${id}-panel" class="kxed-overlay-panel" data-placement="bottom" role="dialog" tabindex="-1" x-ref="panel" x-show="open" x-cloak x-transition:leave="kxed-motion-pop-leave">${content}</div></div>`

// 没有 moveBefore 时，每次更新都要把弹窗搬出再搬回，里面的浮层随之关掉再补开。
test('没有 moveBefore 时更新弹窗里开着的气泡，焦点不被 autofocus 字段抢走，新通知盖在气泡之上', async () => {
  const region = (count) => `<div id="lc-demo" data-livecell-id="demo"><p id="count" data-livecell-key="count">${count}</p>
      <div data-livecell-key="dialog" x-data="kxedDisclosure()"><button id="open" type="button" x-ref="trigger" x-on:click="show('first')">open</button>
        <div id="modal" class="kxed-modal" x-show="open" x-cloak x-bind:data-kxed-open="open"><div class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="panel" style="position: fixed; top: 0; right: 0; width: 420px; height: 90px">
          ${bubble('form', '<div style="width: 360px; height: 160px"><input id="first" autofocus><input id="second" data-livecell-key="second"></div>')}</div></div></div></div>`
  await within(
    `<main data-livecell-page="p">${region(0)}</main>${notices()}`,
    async (page) => {
      await page.click('#open')
      await reaches(page, '#modal', true)
      await page.click('#form-trigger')
      await openedOverTop(page, 'form-panel')
      await page.click('#second')
      await morph(page, region(1))
      assert.equal(await page.textContent('#count'), '1')
      await reaches(page, '', 'second')
      assert.equal(await onTop(page, 'form-panel'), true)

      await notify(page, notices('arrived'))
      await page.waitForFunction(() => document.getElementById('arrived').getAnimations().length === 0)
      assert.equal(await onTop(page, 'arrived'), true)
      assert.equal(await onTop(page, 'form-panel'), false, 'the notification really overlaps the bubble')
    },
    { init: MOVES['plain insert'] },
  )
})

test('收起动画没播完就重开的浮层，盖住这期间打开的另一个', async () => {
  const content = '<p style="margin: 0; width: 200px; height: 60px">text</p>'
  await within(
    `<div style="display: flex; gap: 4px; padding: 40px">${bubble('one', content)}${bubble('two', content)}</div>`,
    async (page) => {
      const press = (id) => page.evaluate((target) => document.getElementById(target).click(), `${id}-trigger`)
      // 后写的那个面板本来就画在上面，所以重开先写的那个才看得出顺序。
      await press('one')
      await openedOverTop(page, 'one-panel')
      await press('one')
      await press('two')
      await placed(page, 'two-panel')
      await press('one')
      await openedOverTop(page, 'one-panel')
      assert.equal(await onTop(page, 'two-panel'), false, 'the two bubbles overlap')
    },
    { head: `${HEAD}<style>:root{--kxed-duration-fast:300ms;--kxed-duration-mid:300ms;--kxed-duration-popover:300ms}</style>` },
  )
})

test('原生模态对话框里打开的浮层盖在对话框之上且可操作', async () => {
  await within(`<dialog id="native" style="padding: 0; width: 200px; height: 36px; overflow: hidden; transform: translateX(10px)">${menu('inside', item('pick', 'Pick'))}</dialog>`, async (page) => {
    await page.evaluate(() => document.getElementById('native').showModal())
    await page.click('#inside-trigger')
    await openedOverTop(page, 'inside-panel')
    await page.click('#pick')
    await reaches(page, '#inside-panel', false)
  })
})

test('通知栈空了就退出顶层并保留播报区，下一条通知盖在已打开的浮层之上', async () => {
  // 菜单放在通知弹出的位置，叠放顺序直接体现为谁被点中。
  const body = `<div style="position: fixed; top: 0; right: 10px">${menu('corner', Array.from({ length: 6 }, (_, index) => item(`c${index}`, `Entry with a long label ${index}`)).join(''))}</div>${COPY}${notices('first')}`
  const inTopLayer = (page) => page.evaluate(() => document.getElementById('stack').matches(':popover-open'))
  const displayed = (page) => page.evaluate(() => getComputedStyle(document.getElementById('stack')).display)
  await within(body, async (page) => {
    await notify(page, notices('first'))
    assert.equal(await inTopLayer(page), true)
    await notify(page, notices())
    await page.waitForFunction(() => !document.getElementById('first'))
    await page.waitForFunction(() => !document.getElementById('stack').matches(':popover-open'))
    assert.equal(await displayed(page), 'flex', 'an empty stack is still rendered for screen readers')

    await page.click('#corner-trigger')
    await placed(page, 'corner-panel')
    await notify(page, notices('second'))
    await page.waitForFunction(() => document.getElementById('second').getAnimations().length === 0)
    assert.equal(await onTop(page, 'second'), true, 'the new notification is above the open menu')

    await page.keyboard.press('Escape')
    await page.waitForFunction(() => !document.getElementById('corner-panel').hasAttribute('data-kxed-placement'))
    await page.evaluate(() => document.getElementById('corner-trigger').click())
    await placed(page, 'corner-panel')
    assert.equal(await onTop(page, 'second'), false, 'the menu opened later covers it')
    await page.evaluate(() => document.getElementById('copy').click())
    await page.waitForSelector('[data-livecell-runtime]')
    assert.equal(await onTop(page, 'second'), true, 'a notification added to a visible stack raises it again')
  })
})
