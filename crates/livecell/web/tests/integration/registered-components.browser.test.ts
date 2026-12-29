import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage, type OpenPageOptions } from '#tests/real-browser'
import type { Browser, Page } from 'playwright-core'

type ProbeWindow = typeof window & { __taken: boolean }

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 夹具与 Rust 组件的输出同构。每条用例都核对组件包确实在页面资源里：只有它注册这些组件，缺了页面上点不动。
async function within(body: string, run: (page: Page) => Promise<void>, options?: OpenPageOptions) {
  const opened = await openPage(browser, body, options)
  const { page } = opened
  try {
    const resources = await page.evaluate(() => performance.getEntriesByType('resource').map((entry) => new URL(entry.name).pathname))
    expect(resources.includes('/kxed-sdui-components.js'), resources.join(' ')).toBeTruthy()
    await run(page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const morph = (page: Page, selector: string, html: string) => page.evaluate(([target, next]) => window.defined(window.Kxed?.patchDomTree)(window.element(target), next), [selector, html] as const)
const expectAttribute = (page: Page, selector: string, name: string, value: string) => expect(page.waitForFunction(([target, key, wanted]) => window.element(target).getAttribute(key) === wanted, [selector, name, value] as const)).resolves.not.toThrow()
const focused = (page: Page) => page.evaluate(() => window.defined(document.activeElement).id)

it('提示条关闭自己时不影响外层对话框，服务端更新后仍保持关闭', async () => {
  const alert = (text: string) => `<div id="alert" class="kxed-alert" role="status" x-data="kxedAlert()" x-show="shown" x-transition:leave="kxed-alert-leave" x-transition:leave-end="kxed-alert-hidden"><p id="text">${text}</p><button id="close" type="button" x-on:click="closeAlert()">x</button></div>`
  await within(`<div x-data="{shown:'outer'}"><output id="outer" x-text="shown"></output>${alert('First')}</div>`, async (page) => {
    expect(await page.isVisible('#alert')).toBe(true)
    await page.click('#close')
    await page.waitForSelector('#alert', { state: 'hidden' })
    expect(await page.textContent('#outer')).toBe('outer')
    await morph(page, '#alert', alert('Second'))
    expect(await page.textContent('#text')).toBe('Second')
    expect(await page.isVisible('#alert')).toBe(false)
  })
})

it('折叠项用鼠标或键盘只切换自己，服务端更新后保持开合状态', async () => {
  const item = (id: string, open: boolean, content: string): string => `<div id="${id}" class="kxed-repeater-item" x-data="kxedCollectionItem({open: ${open}})">
    <div class="kxed-repeater-header"><button id="${id}-toggle" type="button" x-on:click="toggleItem()" :aria-expanded="open">toggle</button></div>
    <div id="${id}-body" class="kxed-repeater-body" x-show="open">${content}</div></div>`
  const outer = (note: string) => item('outer', true, `<p id="note">${note}</p>${item('inner', false, '<p>deep</p>')}`)
  await within(outer('first'), async (page) => {
    expect([await page.isVisible('#outer-body'), await page.isVisible('#inner-body')]).toStrictEqual([true, false])
    await page.click('#inner-toggle')
    await page.waitForSelector('#inner-body', { state: 'visible' })
    await expectAttribute(page, '#inner-toggle', 'aria-expanded', 'true')
    expect(await page.isVisible('#outer-body')).toBe(true)
    await morph(page, '#outer', outer('second'))
    expect(await page.textContent('#note')).toBe('second')
    expect(await page.isVisible('#inner-body')).toBe(true)
    await page.focus('#outer-toggle')
    await page.keyboard.press('Enter')
    await page.waitForSelector('#outer-body', { state: 'hidden' })
    await expectAttribute(page, '#inner-toggle', 'aria-expanded', 'true')
  })
})

it('点显示密码键时显示密码、焦点留在输入框，原地切换语言后名称随之更新', async () => {
  const field = (show: string, hide: string) =>
    `<div id="field" class="kxed-field" x-data="kxedReveal()"><input id="secret" type="password" value="" :type="reveal ? 'text' : 'password'"><button id="eye" type="button" aria-label="${show}" aria-pressed="false" data-kxed-show-label="${show}" data-kxed-hide-label="${hide}" x-on:click="toggleReveal()" x-on:mousedown.prevent="" :aria-pressed="reveal ? 'true' : 'false'" :aria-label="revealLabel($el)">o</button></div>`
  await within(field('Show', 'Hide'), async (page) => {
    await page.fill('#secret', 'hunter2')
    await page.click('#eye')
    await expectAttribute(page, '#secret', 'type', 'text')
    await expectAttribute(page, '#eye', 'aria-label', 'Hide')
    await expectAttribute(page, '#eye', 'aria-pressed', 'true')
    expect(await focused(page)).toBe('secret')
    await morph(page, '#field', field('显示', '隐藏'))
    await expectAttribute(page, '#eye', 'aria-label', '隐藏')
    expect(await page.getAttribute('#secret', 'type')).toBe('text')
    await page.click('#eye')
    await expectAttribute(page, '#secret', 'type', 'password')
    await expectAttribute(page, '#eye', 'aria-label', '显示')
  })
})

it('页签按点击与 Enter 切换，方向键只移动焦点，嵌套页签互不影响', async () => {
  const tabs = (id: string, active: number, bodies: string[]): string => `<div id="${id}" class="kxed-tabs" x-data="kxedTabs({active: ${active}})">
    <div class="kxed-tab-list" role="tablist" data-livecell-tabs="">${bodies.map((_, index) => `<button id="${id}-tab-${index}" class="kxed-tab" type="button" role="tab" aria-controls="${id}-panel-${index}" x-bind:aria-selected="active === ${index}" x-bind:tabindex="active === ${index} ? 0 : -1" x-on:click="activate(${index})">${index}</button>`).join('')}</div>
    ${bodies.map((content, index) => `<div id="${id}-panel-${index}" class="kxed-tab-panel" role="tabpanel" aria-labelledby="${id}-tab-${index}" x-cloak="" x-show="active === ${index}">${content}</div>`).join('')}</div>`
  const page1 = (note: string) => tabs('outer', 1, ['first', `<p id="note">${note}</p>${tabs('inner', 0, ['a', 'b'])}`])
  await within(page1('one'), async (page) => {
    expect([await page.isVisible('#outer-panel-0'), await page.isVisible('#outer-panel-1')]).toStrictEqual([false, true])
    await page.click('#inner-tab-1')
    await page.waitForSelector('#inner-panel-1', { state: 'visible' })
    expect(await page.getAttribute('#outer-tab-1', 'aria-selected')).toBe('true')
    await morph(page, '#outer', page1('two'))
    expect(await page.textContent('#note')).toBe('two')
    expect(await page.isVisible('#inner-panel-1')).toBe(true)
    await page.focus('#outer-tab-1')
    await page.keyboard.press('ArrowLeft')
    expect(await focused(page)).toBe('outer-tab-0')
    expect(await page.getAttribute('#outer-tab-1', 'aria-selected')).toBe('true')
    await page.keyboard.press('Enter')
    await page.waitForSelector('#outer-panel-0', { state: 'visible' })
    await expectAttribute(page, '#outer-tab-0', 'tabindex', '0')
    await expectAttribute(page, '#outer-tab-1', 'tabindex', '-1')
  })
})

it('主题切换按已保存的模式起步，选中后应用、焦点回到触发键并更新自身名称', async () => {
  const option = (mode: string) => `<button id="to-${mode}" class="kxed-menu-item" type="button" role="menuitemradio" tabindex="-1" x-bind:aria-checked="mode === '${mode}'" x-on:click="setMode('${mode}')">${mode}</button>`
  const names = (prefix: string) => ['light', 'dark', 'system'].map((mode) => `data-kxed-${mode}-label="${prefix}: ${mode}"`).join(' ')
  const theme = (prefix: string) => `<div id="switch" class="kxed-theme-switch" x-data="kxedThemeSwitch()"><div class="kxed-menu" data-livecell-menu="" x-data="kxedMenu()" x-on:click.outside="close()" x-on:click="select($event)" x-on:keydown.escape="escape($event)">
    <button id="trigger" type="button" ${names(prefix)} data-kxed-label="${prefix}" aria-label="${prefix}: system" x-bind:aria-label="modeLabel($el)" x-ref="trigger" x-on:click="toggle()">icon</button>
    <div id="panel" class="kxed-menu-panel" role="menu" tabindex="-1" x-ref="panel" x-show="open" x-cloak="">${option('light')}${option('dark')}${option('system')}</div></div></div>`
  await within(
    theme('Theme'),
    async (page) => {
      await expectAttribute(page, '#trigger', 'aria-label', 'Theme: light')
      await page.click('#trigger')
      await page.waitForSelector('#panel', { state: 'visible' })
      expect(await page.getAttribute('#to-light', 'aria-checked')).toBe('true')
      await page.click('#to-dark')
      await page.waitForSelector('#panel', { state: 'hidden' })
      expect(await focused(page)).toBe('trigger')
      await expectAttribute(page, '#trigger', 'aria-label', 'Theme: dark')
      expect(await page.getAttribute('html', 'data-kxed-theme')).toBe('dark')
      expect(await page.evaluate(() => localStorage.getItem('kxed-theme'))).toBe('dark')
      await morph(page, '#switch', theme('主题'))
      await expectAttribute(page, '#trigger', 'aria-label', '主题: dark')
    },
    { init: () => localStorage.setItem('kxed-theme', 'light') },
  )
})

it('spoiler 点击后展开，原地切换语言后按键名称换成新语言', async () => {
  const spoiler = (show: string, hide: string) => `<div id="spoiler" class="kxed-spoiler" x-data="kxedSpoiler({open: false})"><div id="content" x-ref="body" x-bind:class="{'kxed-spoiler-clipped': !open}"><p style="height:200px">long</p></div>
    <button id="more" type="button" aria-expanded="false" x-show="overflow || open" x-bind:aria-expanded="open ? 'true' : 'false'" data-kxed-show-label="${show}" data-kxed-hide-label="${hide}" x-on:click="toggleSpoiler()" x-text="spoilerLabel($el)">${show}</button></div>`
  await within(
    spoiler('More', 'Less'),
    async (page) => {
      const text = (wanted: string) => page.waitForFunction((label) => window.element('#more').textContent === label, wanted)
      await text('More')
      await page.click('#more')
      await text('Less')
      await expectAttribute(page, '#more', 'aria-expanded', 'true')
      await expectAttribute(page, '#content', 'class', '')
      await morph(page, '#spoiler', spoiler('展开', '收起'))
      await text('收起')
      await page.click('#more')
      await text('展开')
    },
    { head: '<style>.kxed-spoiler-clipped{max-height:20px;overflow:hidden}</style>' },
  )
})

it('搜索框聚焦时展开、点外面时收起，对话框打开时它的快捷键不生效', async () => {
  const help = `<div class="kxed-page-help" x-data="kxedDisclosure({trigger: 'kxedActionTrigger', panel: 'kxedModalPanel'})">
      <button id="help" type="button" x-ref="kxedActionTrigger" x-on:click="show('entry')">help</button>
      <div class="kxed-modal" x-show="open" x-bind:data-kxed-open="open" x-cloak="" x-on:keydown.escape.window="escape($event)"><div class="kxed-modal-backdrop" x-on:click="dismiss()"></div>
        <div id="help-panel" class="kxed-modal-panel" role="dialog" aria-modal="true" tabindex="-1" x-ref="kxedModalPanel" x-on:keydown.tab="trap($event)"><button id="help-ok" type="button">ok</button></div></div></div>`
  const body = `<main data-livecell-page="p"><div x-data="kxedSearch({open: false})" x-on:click.outside="close()" x-on:keydown.meta.k.window="focusShortcut($event)" x-on:keydown.ctrl.k.window="focusShortcut($event)"><input id="q" type="search" value="old" x-ref="input" x-on:focus="show()"><div id="results" x-ref="panel" x-show="open">results</div></div>
    <button id="elsewhere" type="button">elsewhere</button>${help}<dialog id="native"><button id="native-ok" type="button">ok</button></dialog></main>`
  await within(body, async (page) => {
    // 搜索框在停用的背景里时本来就聚焦不了，还要看按键有没有被它截走。
    await page.evaluate(() => window.addEventListener('keydown', (event) => ((window as ProbeWindow).__taken = event.defaultPrevented)))
    const shortcut = async () => {
      await page.keyboard.press('Control+k')
      return [await focused(page), await page.evaluate(() => (window as ProbeWindow).__taken)]
    }
    const expectTaken = async () => {
      expect(await shortcut()).toStrictEqual(['q', true])
      await page.waitForSelector('#results', { state: 'visible' })
      expect(await page.evaluate(() => window.defined(getSelection()).toString())).toBe('old')
      await page.click('#elsewhere')
      await page.waitForSelector('#results', { state: 'hidden' })
    }
    await page.focus('#elsewhere')
    for (const keys of ['Control+Shift+k', 'Control+Alt+k']) await page.keyboard.press(keys)
    expect(await focused(page)).toBe('elsewhere')
    await expectTaken()

    await page.click('#help')
    await page.waitForFunction(() => document.activeElement?.id === 'help-ok')
    expect(await shortcut()).toStrictEqual(['help-ok', false])
    await page.keyboard.press('Escape')
    await page.waitForSelector('#help-panel', { state: 'hidden' })
    await expectTaken()

    await page.evaluate(() => window.element<HTMLDialogElement>('#native').show())
    expect(await shortcut()).toStrictEqual(['native-ok', false])
    await page.evaluate(() => window.element<HTMLDialogElement>('#native').close())
    await expectTaken()
  })
})

it('指针移入时打开子菜单，移出时收起', async () => {
  const body = `<div x-data="{open:true}"><div id="row" style="width:120px" x-data="kxedSubmenu()" x-on:mouseenter="enter()" x-on:mouseleave="leave()"><button id="more" type="button" role="menuitem">more</button><div id="sub" role="menu" x-show="sub">items</div></div></div><p id="away" style="margin-top:300px">away</p>`
  await within(body, async (page) => {
    expect(await page.isVisible('#sub')).toBe(false)
    await page.hover('#more')
    await page.waitForSelector('#sub', { state: 'visible' })
    await page.hover('#away')
    await page.waitForSelector('#sub', { state: 'hidden' })
  })
})

it('侧栏折叠键按下一步动作命名，切换语言后名称随之更新', async () => {
  const shell = (collapse: string, expand: string) =>
    `<div id="shell" data-kxed-sidebar="open" x-data="kxedSidebar()"><aside class="kxed-panel-sidebar" x-ref="sidebar"><button id="fold" type="button" aria-label="${collapse}" data-kxed-collapse-label="${collapse}" data-kxed-expand-label="${expand}" x-bind:aria-expanded="sidebar" x-bind:aria-label="toggleLabel($el)" x-on:click="toggle()">fold</button></aside></div>`
  await within(shell('Collapse', 'Expand'), async (page) => {
    await expectAttribute(page, '#fold', 'aria-label', 'Collapse')
    await page.click('#fold')
    await expectAttribute(page, '#fold', 'aria-label', 'Expand')
    await expectAttribute(page, '#fold', 'aria-expanded', 'false')
    await morph(page, '#shell', shell('收起', '展开'))
    await expectAttribute(page, '#fold', 'aria-label', '展开')
  })
})

it('选项过滤不分大小写，隐藏空分组，服务端改名后重新匹配', async () => {
  const option = (id: string, text: string) => `<label id="${id}" data-kxed-search-text="${text}" x-show="matches($el)">${text}</label>`
  const list = (first: string) => `<div id="list" class="kxed-checkbox-list" x-data="kxedOptionFilter()"><input id="search" type="search" x-model="search">
    <div id="read" data-kxed-search-text="Read ${first}" x-show="matches($el)">${option('one', `Read ${first}`)}</div>
    <div id="write" data-kxed-search-text="Write Save" x-show="matches($el)">${option('two', 'Write Save')}</div></div>`
  await within(list('Export'), async (page) => {
    const shown = () => page.evaluate(() => ['read', 'one', 'write', 'two'].filter((id) => window.element(`#${id}`).getClientRects().length > 0).join(' '))
    const settles = (expected: string) => page.waitForFunction((wanted) => ['read', 'one', 'write', 'two'].filter((id) => window.element(`#${id}`).getClientRects().length > 0).join(' ') === wanted, expected)
    expect(await shown()).toBe('read one write two')
    await page.fill('#search', 'SAVE')
    await settles('write two')
    await morph(page, '#list', list('Saved views'))
    await settles('read one write two')
    expect(await page.inputValue('#search')).toBe('SAVE')
    await page.fill('#search', '')
    await settles('read one write two')
  })
})

it('折叠状态存在本地、live 面板才上报；校验出错时打开出错处的页签、折叠项与 live 面板且不发请求', async () => {
  const fold = (id: string, path: string, extra = '', content = 'body') => `<details id="${id}" x-data="kxedFold()" data-kxed-fold="${path}" x-on:toggle="fold($event)" ${extra}><summary id="${id}-head">${id}</summary>${content}</details>`
  const live = 'data-kxed-fold-live=""'
  const invalid = fold('error', '$collapse.faq.two', live, '<div data-livecell-field="quota"><input id="quota" type="text" aria-invalid="true"></div>')
  const hidden = `<div x-data="kxedTabs({active: 0})"><div role="tablist" data-livecell-tabs=""><button id="tab" type="button" role="tab" aria-controls="tab-panel" x-on:click="activate(1)">more</button></div>
    <div id="tab-panel" role="tabpanel" aria-labelledby="tab" x-cloak="" x-show="active === 1"><div class="kxed-repeater-item" x-data="kxedCollectionItem({open: false})">
      <div class="kxed-repeater-header"><button type="button" x-on:click="toggleItem()" :aria-expanded="open">toggle</button></div><div class="kxed-repeater-body" x-show="open">${invalid}</div></div></div></div>`
  const body = `<main data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none">
    <div id="lc-p" data-livecell-id="p">${fold('section', '$section.billing', 'open')}${fold('panel', '$collapse.faq.one', `open ${live}`)}${hidden}</div></main>`
  const capabilities = { type: 'application/json', body: JSON.stringify({ protocol: 1, transport: ['post'] }) }
  await within(
    body,
    async (page) => {
      const stored = (path: string, value: boolean) => page.waitForFunction(([target, wanted]) => window.$kxed.fields.get(target) === wanted, [path, value] as const)
      const posted: unknown[] = []
      page.on('request', (request) => {
        if (request.method() === 'POST') posted.push((request.postDataJSON() as { updates: unknown }).updates)
      })
      await page.click('#section-head')
      await stored('$section.billing', false)
      expect(await page.isVisible('#tab-panel')).toBe(false)
      await page.evaluate(() => window.dispatchEvent(new CustomEvent('livecell:validation')))
      await page.waitForFunction(() => document.activeElement?.id === 'quota')
      await stored('$collapse.faq.two', true)
      expect(posted).toStrictEqual([])
      const request = page.waitForRequest((candidate) => candidate.method() === 'POST')
      await page.focus('#panel-head')
      await page.keyboard.press('Enter')
      await request
      expect(posted).toStrictEqual([[{ path: 'field:$collapse.faq.one', value: false }]])
    },
    { files: { '/live': capabilities } },
  )
})
