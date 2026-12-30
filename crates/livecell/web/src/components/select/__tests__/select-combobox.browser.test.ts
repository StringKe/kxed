import type { Locator, Page } from 'playwright-core'
import type { WireMessage } from '#runtime/protocol/wire'
import { expect, it } from 'vite-plus/test'
import { useBrowser } from '#tests/within'
import { expectAccessible } from '#tests/axe'
import { expectReached, styles } from '#tests/real-browser'

// 可搜索 Select 的组合框模型：焦点始终在搜索框，当前项由 aria-activedescendant 指向。标记照服务端输出写。
const within = useBrowser()

const CAPS = { protocol: 1, transport: ['post'] }
// 列表限高后可以滚动：滚动容器不能多出一个 Tab 停靠点。
const OPTIONS = {
  head: styles('buttons.css', 'input.css', 'collections.css') + '<style>[role=listbox]{max-height:40px;overflow:auto}</style>',
  files: { '/live': { type: 'application/json', body: JSON.stringify(CAPS) } },
}

const option = (index: number, label: string, extra = '') =>
  `<button id="region-listbox-${index}" type="button" role="option" tabindex="-1" class="kxed-select-option" aria-selected="false" data-kxed-value="${label}" data-livecell-key="option:region:${label}" data-livecell-label="${label}" x-show="matches($el)" ${extra}>${label}</button>`
const pick = (index: number, label: string) => option(index, label, 'x-on:click="close()"')
const toggle = (index: number, label: string) => option(index, label, `data-livecell-click="$field.toggle" data-livecell-params='["region","${label}"]'`)
const group = (label: string, options: string) => `<div role="group" aria-label="${label}" x-show="matchesGroup($el)">${options}</div>`
const MORE = '<button id="region-listbox-more" type="button" role="option" tabindex="-1" class="kxed-select-more">Load more</button>'
const listbox = (options: string) => `<div id="region-listbox" role="listbox" aria-label="Regions" tabindex="-1" x-on:mousedown.prevent="">${options}</div>`

const COMBOBOX = `id="region-listbox-input" role="combobox" aria-controls="region-listbox" aria-autocomplete="list" x-bind:aria-expanded="open ? 'true' : 'false'" data-livecell-combobox="region-listbox" x-model="search"`
const ROOT = `x-data="kxedPicker({search:''})" x-on:keydown.escape="escape($event)" x-on:click.outside="close()"`

const page = (content: string) =>
  `<main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none"><button type="button" class="kxed-button">Before</button>${content}<button type="button" class="kxed-button">After</button></main>`

const singlePanel = (options: string, search = '', scope = ROOT) =>
  `<div class="kxed-select-panel" ${scope}>
      <div class="kxed-select-trigger" x-on:click="showFromTrigger($event)">
        <input type="text" class="kxed-options-search kxed-select-search-input" aria-label="Region" ${COMBOBOX} ${search} x-on:input="show()" x-on:keydown.arrow-down="show()" x-on:keydown.arrow-up="show()" x-on:keydown.tab="close()">
      </div>
      <div class="kxed-select-dropdown" x-show="open" x-cloak="">${listbox(options)}</div>
    </div>`
const single = (options: string, search = '') => page(singlePanel(options, search))

const multiple = (options: string) =>
  page(`<div class="kxed-select-panel" data-kxed-select-multiple ${ROOT}>
      <input type="hidden" data-livecell-bind="field:region" data-livecell-value="array" data-kxed-commit-on-close="field:region" value="">
      <div class="kxed-select-trigger" role="combobox" aria-label="Region" tabindex="0" x-bind:aria-expanded="open" x-on:click="toggleFromTrigger($event)" x-on:keydown.arrow-down.prevent="show()"><span class="kxed-select-trigger-text">Pick</span></div>
      <div class="kxed-select-dropdown" x-show="open" x-cloak="">
        <input type="search" class="kxed-options-search" aria-label="Find" ${COMBOBOX} x-on:keydown.shift.tab="close()">${listbox(options)}
      </div>
    </div>`)

const DROPDOWN = '.kxed-select-dropdown'
const expectFocused = async (target: Locator) => await expect.poll(() => target.evaluate((node) => node === document.activeElement)).toBe(true)
const current = (control: Locator) => control.getAttribute('aria-activedescendant')
const chosen = (opened: Page) => opened.locator('[role="option"][aria-selected="true"]').allTextContents()
const button = (opened: Page, name: string) => opened.getByRole('button', { name })

// 点过的选项与没被下拉拦下的 Esc 依次记在 body 上。
const record = (opened: Page) =>
  opened.evaluate(() => {
    const log = (entry: string) => {
      document.body.dataset.log = [document.body.dataset.log, entry].filter(Boolean).join(',')
    }
    document.addEventListener('click', (event) => {
      if (event.target instanceof Element && event.target.getAttribute('role') === 'option') log(event.target.textContent ?? '')
    })
    document.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') log('Escape')
    })
  })
const recorded = (opened: Page) => opened.evaluate(() => document.body.dataset.log ?? '')

async function serve(opened: Page) {
  const requests: WireMessage[] = []
  await opened.route('**/live', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: CAPS })
    const payload: WireMessage = route.request().postDataJSON()
    requests.push(payload)
    return route.fulfill({ json: { version: 1, page: 'p', revision: 1 + requests.length, event_id: payload.event_id, returns: [], assets: [], effects: [] } })
  })
  return requests
}

it('单选：方向键跳过禁用项移动当前项，Enter 选中后收起，焦点一直在输入框', async () => {
  await within(
    single(pick(0, 'Dubai') + option(1, 'Doha', 'disabled') + pick(2, 'London')),
    async (opened) => {
      await record(opened)
      const input = opened.getByRole('combobox', { name: 'Region' })
      await input.focus()
      for (const [key, active] of [
        ['ArrowDown', 'region-listbox-0'],
        ['ArrowDown', 'region-listbox-2'],
        ['ArrowDown', 'region-listbox-0'],
        ['ArrowUp', 'region-listbox-2'],
      ]) {
        await opened.keyboard.press(key)
        expect(await current(input)).toBe(active)
        await expectFocused(input)
      }
      await expectReached(opened, DROPDOWN, true)
      expect(await input.getAttribute('aria-expanded')).toBe('true')
      await expectAccessible(opened)
      await opened.keyboard.press('Enter')
      await expectReached(opened, DROPDOWN, false)
      expect(await recorded(opened)).toBe('London')
      expect(await current(input)).toBe(null)
      await expectFocused(input)
      await opened.keyboard.press('Enter')
      expect(await recorded(opened), '收起后的 Enter 不再选中').toBe('London')
    },
    OPTIONS,
  )
})

it('打字清掉当前项，方向键只在过滤后的分组里走', async () => {
  await within(
    single(group('UAE', pick(0, 'Dubai')) + group('UK', pick(1, 'London'))),
    async (opened) => {
      await record(opened)
      const input = opened.getByRole('combobox', { name: 'Region' })
      await input.focus()
      await opened.keyboard.press('ArrowDown')
      expect(await current(input)).toBe('region-listbox-0')
      await opened.keyboard.type('lon')
      expect(await current(input)).toBe(null)
      await opened.keyboard.press('Enter')
      expect(await recorded(opened)).toBe('')
      await expectReached(opened, '#region-listbox-0', false)
      await opened.keyboard.press('ArrowDown')
      expect(await current(input)).toBe('region-listbox-1')
    },
    OPTIONS,
  )
})

it('打字后下一帧还没画出来就按方向键，也不会走到已滤掉的选项', async () => {
  for (const options of [pick(0, 'Dubai') + pick(1, 'London'), group('UAE', pick(0, 'Dubai')) + group('UK', pick(1, 'London'))]) {
    await within(
      single(options),
      async (opened) => {
        const input = opened.getByRole('combobox', { name: 'Region' })
        await input.click()
        await expectReached(opened, DROPDOWN, true)
        // x-show 在 requestAnimationFrame 里才写 display，停掉它等于这一帧一直没来。
        await opened.evaluate(() => {
          window.requestAnimationFrame = () => 0
        })
        await opened.keyboard.type('lon')
        await opened.keyboard.press('ArrowDown')
        expect(await current(input)).toBe('region-listbox-1')
      },
      OPTIONS,
    )
  }
})

it('单选：Tab 与 Shift+Tab 直接离开控件并收起，不选中当前项', async () => {
  await within(
    single(['Dubai', 'London', 'Paris', 'Tokyo'].map((label, index) => pick(index, label)).join('')),
    async (opened) => {
      await record(opened)
      const input = opened.getByRole('combobox', { name: 'Region' })
      for (const [key, landed] of [
        ['Tab', 'After'],
        ['Shift+Tab', 'Before'],
      ]) {
        await input.focus()
        await opened.keyboard.press('ArrowDown')
        await expectReached(opened, DROPDOWN, true)
        await opened.keyboard.press(key)
        await expectFocused(button(opened, landed))
        await expectReached(opened, DROPDOWN, false)
      }
      expect(await recorded(opened)).toBe('')
    },
    OPTIONS,
  )
})

it('点选项不把焦点带离输入框', async () => {
  await within(
    single(pick(0, 'Dubai') + option(1, 'London')),
    async (opened) => {
      await record(opened)
      const input = opened.getByRole('combobox', { name: 'Region' })
      await input.click()
      await opened.getByRole('option', { name: 'London' }).click()
      await expectFocused(input)
      await expectReached(opened, DROPDOWN, true)
      expect(await recorded(opened)).toBe('London')
    },
    OPTIONS,
  )
})

it('Esc 先收起，再按清掉留下的远程搜索词，没有词时才传给外层', async () => {
  await within(
    single(pick(0, 'Dubai'), 'data-livecell-model="field:region:search" data-livecell-events="input" data-livecell-debounce="0"'),
    async (opened) => {
      await serve(opened)
      await record(opened)
      const input = opened.getByRole('combobox', { name: 'Region' })
      await input.focus()
      await opened.keyboard.type('du')
      await expectReached(opened, DROPDOWN, true)
      await opened.keyboard.press('Escape')
      await expectReached(opened, DROPDOWN, false)
      expect(await input.inputValue()).toBe('du')
      await opened.keyboard.press('Escape')
      expect(await input.inputValue()).toBe('')
      expect(await input.getAttribute('aria-expanded')).toBe('false')
      expect(await recorded(opened)).toBe('')
      await opened.keyboard.press('Escape')
      expect(await recorded(opened)).toBe('Escape')
      await expectFocused(input)
    },
    OPTIONS,
  )
})

it('单选：远程搜索结果回写后面板保持展开，焦点仍在搜索框，方向键可选中', async () => {
  // 服务端的 x-data 不带搜索词：带上的话结果回写会重建组件，面板收起。
  const scope = `x-data="kxedPicker()" x-on:keydown.escape="escape($event)" x-on:click.outside="close()"`
  const model = 'data-livecell-model="field:region:search" data-livecell-events="input" data-livecell-debounce="0"'
  await within(
    page(singlePanel(pick(0, 'London'), `${model} value=""`, scope)),
    async (opened) => {
      const requests = await serve(opened)
      await record(opened)
      const input = opened.getByRole('combobox', { name: 'Region' })
      await input.focus()
      await opened.keyboard.type('du')
      await expectReached(opened, DROPDOWN, true)
      await expect.poll(() => requests.length).toBeGreaterThan(0)
      await opened.evaluate((html) => window.kxedHooks.morph('p', window.element('.kxed-select-panel'), html), singlePanel(pick(0, 'Dubai') + pick(1, 'Dublin'), `${model} value="du"`, scope))
      await expect.poll(() => opened.getByRole('option').allTextContents()).toStrictEqual(['Dubai', 'Dublin'])
      await expectReached(opened, DROPDOWN, true)
      expect(await input.getAttribute('aria-expanded')).toBe('true')
      expect(await input.inputValue()).toBe('du')
      await expectFocused(input)
      await opened.keyboard.press('ArrowDown')
      await opened.keyboard.press('ArrowDown')
      expect(await current(input)).toBe('region-listbox-1')
      await opened.keyboard.press('Enter')
      expect(await recorded(opened)).toBe('Dublin')
    },
    OPTIONS,
  )
})

it('单选：页面带来的搜索词留在搜索框里', async () => {
  const scope = `x-data="kxedPicker()"`
  await within(
    page(singlePanel(pick(0, 'Dubai'), 'data-livecell-model="field:region:search" value="du"', scope)),
    async (opened) => {
      const input = opened.getByRole('combobox', { name: 'Region' })
      await expect.poll(() => input.getAttribute('aria-expanded')).toBe('false')
      expect(await input.inputValue()).toBe('du')
    },
    OPTIONS,
  )
})

it('服务端补来更多选项后保留当前项，「加载更多」是方向键走得到的末项', async () => {
  await within(
    single(pick(0, 'Dubai') + MORE),
    async (opened) => {
      await record(opened)
      const input = opened.getByRole('combobox', { name: 'Region' })
      await input.focus()
      await opened.keyboard.press('ArrowUp')
      expect(await current(input)).toBe('region-listbox-more')
      await expectReached(opened, DROPDOWN, true)
      await opened.keyboard.press('Enter')
      expect(await recorded(opened)).toBe('Load more')
      await opened.keyboard.press('ArrowDown')
      expect(await current(input)).toBe('region-listbox-0')
      await opened.evaluate((html) => window.kxedHooks.morph('p', window.element('#region-listbox'), html), listbox(pick(0, 'Dubai') + pick(1, 'London')))
      expect(await current(input)).toBe('region-listbox-0')
      await opened.keyboard.press('ArrowDown')
      expect(await current(input)).toBe('region-listbox-1')
      await expectReached(opened, DROPDOWN, true)
    },
    OPTIONS,
  )
})

it('同一筛选渲染两份时列表 id 不重复，局部更新后打开中的列表与当前选项的焦点都还在', async () => {
  const simple = (id: string, label: string) => `<div id="${id}" class="kxed-select-panel" x-data="kxedPicker()">
      <div class="kxed-select-trigger" role="combobox" aria-label="${id}" tabindex="0" x-bind:aria-expanded="open" x-bind:aria-controls="listId()" x-on:click="toggle()">Pick</div>
      <div class="kxed-select-dropdown" x-show="open" x-cloak=""><div role="listbox" aria-label="${id}" data-livecell-key="listbox" x-bind:id="listId()"><button type="button" role="option" class="kxed-select-option">${label}</button></div></div>
    </div>`
  await within(
    simple('bar', 'Dubai') + simple('drawer', 'Dubai'),
    async (opened) => {
      const ids = await opened.locator('[role="listbox"]').evaluateAll((lists) => lists.map((item) => item.id))
      expect(new Set(ids).size).toBe(2)
      expect(await opened.locator('[role="combobox"]').evaluateAll((triggers) => triggers.map((item) => item.getAttribute('aria-controls')))).toStrictEqual(ids)
      await opened.getByRole('combobox', { name: 'bar' }).click()
      const option = opened.locator('#bar [role="option"]')
      await expect.poll(() => option.evaluate((item) => item === document.activeElement)).toBe(true)
      await opened.evaluate((html) => window.kxedHooks.morph('p', window.element('#bar'), html), simple('bar', 'London'))
      await expect.poll(() => option.textContent()).toBe('London')
      expect(await option.evaluate((item) => item === document.activeElement)).toBe(true)
      expect(await opened.locator('#bar [role="listbox"]').getAttribute('id')).toBe(ids[0])
    },
    OPTIONS,
  )
})

it('多选：Enter 连续勾选不收起，Tab 离开时收起并提交一次，Shift+Tab 回到控件之前', async () => {
  await within(
    multiple(toggle(0, 'Dubai') + toggle(1, 'London') + toggle(2, 'Paris')),
    async (opened) => {
      const requests = await serve(opened)
      const trigger = opened.getByRole('combobox', { name: 'Region' })
      const search = opened.getByRole('combobox', { name: 'Find' })
      await trigger.click()
      await expectFocused(search)
      for (const active of ['region-listbox-0', 'region-listbox-1']) {
        await opened.keyboard.press('ArrowDown')
        expect(await current(search)).toBe(active)
        await opened.keyboard.press('Enter')
        expect(await current(search), '勾选后当前项不动').toBe(active)
      }
      expect(await chosen(opened)).toStrictEqual(['Dubai', 'London'])
      await expectFocused(search)
      await expectReached(opened, DROPDOWN, true)
      expect(requests.length).toBe(0)

      await opened.keyboard.press('Tab')
      await expectFocused(button(opened, 'After'))
      await expectReached(opened, DROPDOWN, false)
      await opened.locator('[data-livecell-revision="2"]').waitFor()
      expect(requests.map((request) => request.updates)).toStrictEqual([[{ path: 'field:region', value: ['Dubai', 'London'] }]])

      await trigger.focus()
      await opened.keyboard.press('ArrowDown')
      await expectFocused(search)
      await opened.keyboard.press('Shift+Tab')
      await expectFocused(button(opened, 'Before'))
      await expectReached(opened, DROPDOWN, false)
      expect(requests.length, '没有改动不再提交').toBe(1)
    },
    OPTIONS,
  )
})

it('多选：远程搜索换掉列表后，没提交的勾选与名称都还在，收起时一次提交全部', async () => {
  const named = (index: number, value: string, label: string) =>
    `<button id="region-listbox-${index}" type="button" role="option" tabindex="-1" class="kxed-select-option" aria-selected="false" data-kxed-value="${value}" data-livecell-key="option:region:${value}" data-livecell-label="${label}" data-livecell-click="$field.toggle" data-livecell-params='["region","${value}"]'>${label}</button>`
  const tag = `<span class="kxed-tag kxed-select-tag" data-kxed-select-tag-value="par"><span>Paris</span><button type="button" class="kxed-tag-close" aria-hidden="true" tabindex="-1" data-kxed-select-remove-tag="par" data-livecell-click="$field.toggle" data-livecell-params='["region","par"]'>×</button></span>`
  const content = (options: string) => multiple(options).replace('<span class="kxed-select-trigger-text">Pick</span>', `<span class="kxed-select-trigger-text kxed-select-tags">${tag}</span>`)
  await within(
    content(named(0, 'dxb', 'Dubai') + named(1, 'lon', 'London')),
    async (opened) => {
      const requests = await serve(opened)
      const tags = () => opened.locator('[data-kxed-select-tag-value]').evaluateAll((items) => items.map((item) => item.firstElementChild?.textContent))
      // 服务端还不知道这些勾选：每次搜索的结果都带着打开时的标签，选项全是未选中。
      const search = (options: string) =>
        opened.evaluate(
          ([list, tagHtml]) => {
            window.kxedHooks.morph('p', window.element('#region-listbox'), list)
            window.kxedHooks.morph('p', window.element('.kxed-select-trigger-text'), tagHtml)
          },
          [listbox(options), `<span class="kxed-select-trigger-text kxed-select-tags">${tag}</span>`],
        )
      await opened.locator('.kxed-select-trigger').click({ position: { x: 2, y: 2 } })
      await expectReached(opened, DROPDOWN, true)
      await opened.getByRole('option', { name: 'Dubai' }).click()
      expect(await tags()).toStrictEqual(['Paris', 'Dubai'])

      await search(named(0, 'tyo', 'Tokyo'))
      await expect.poll(tags).toStrictEqual(['Paris', 'Dubai'])
      await opened.getByRole('option', { name: 'Tokyo' }).click()
      await search(named(0, 'dxb', 'Dubai'))
      await expect.poll(tags).toStrictEqual(['Paris', 'Dubai', 'Tokyo'])
      expect(await chosen(opened), '重新搜到的已选项仍是选中').toStrictEqual(['Dubai'])
      expect(requests.length).toBe(0)

      // 点标签上的移除键同时收起下拉。
      await opened.locator('[data-kxed-select-remove-tag="par"]').click()
      await expectReached(opened, DROPDOWN, false)
      await opened.locator('[data-livecell-revision="2"]').waitFor()
      expect(requests.map((request) => request.updates)).toStrictEqual([[{ path: 'field:region', value: ['dxb', 'tyo'] }]])
    },
    OPTIONS,
  )
})

it('纯本地的远程多选：搜索请求带上还没发出过的勾选，服务端才能认出已选项', async () => {
  const content = `<script type="application/json" data-livecell-local>["region"]</script><form>
      <input type="hidden" data-livecell-bind="field:region" data-livecell-value="array" value="">
      <button type="button" role="option" aria-selected="false" data-kxed-value="dxb" data-livecell-click="$field.toggle" data-livecell-params='["region","dxb"]'>Dubai</button>
      <input type="search" aria-label="Find" data-livecell-model="field:region:search">
    </form>`
  await within(
    page(content),
    async (opened) => {
      const requests = await serve(opened)
      await opened.getByRole('option', { name: 'Dubai' }).click()
      expect(requests.length).toBe(0)
      await opened.getByRole('searchbox', { name: 'Find' }).fill('zz')
      await expect
        .poll(() => requests.map((request) => request.updates))
        .toStrictEqual([
          [
            { path: 'field:region', value: ['dxb'] },
            { path: 'field:region:search', value: 'zz' },
          ],
        ])
    },
    OPTIONS,
  )
})

it('多选：Esc 收起后焦点回到触发器', async () => {
  await within(
    multiple(toggle(0, 'Dubai')),
    async (opened) => {
      const trigger = opened.getByRole('combobox', { name: 'Region' })
      await trigger.click()
      await expectFocused(opened.getByRole('combobox', { name: 'Find' }))
      await opened.keyboard.press('Escape')
      await expectReached(opened, DROPDOWN, false)
      await expectFocused(trigger)
    },
    OPTIONS,
  )
})
