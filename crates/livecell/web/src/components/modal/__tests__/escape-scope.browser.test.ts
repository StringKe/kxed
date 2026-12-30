import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import type { Browser, Page } from 'playwright-core'
import type { WireMessage } from '#runtime/protocol/index'
import { expectReached, launchBrowser, openPage } from '#tests/real-browser'

// 按 Escape 时哪些操作算「未保存的改动」，点遮罩用同一套判断，两者逐例对照。
let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
  // 首次打开页面要现场打包全部脚本，在这里做完，不占第一条用例的时限。
  await (await openPage(browser, '')).close()
}, 60_000)
afterAll(async () => {
  await browser?.close()
}, 30_000)

// 面板带 data-livecell-validate-scope，与 Rust 一致：弹窗打开时搬到页面根外，改动记录靠它归到面板名下，页面 morph 时才认得出没提交的输入。
const modal = (id: string, content: string) => `
  <div x-data="kxedDisclosure({trigger: '${id}Trigger', panel: '${id}Panel'})">
    <button id="${id}-open" type="button" x-ref="${id}Trigger" x-on:click="show()">打开</button>
    <div id="${id}" class="kxed-modal" data-kxed-backdrop-close="" x-show="open" x-cloak x-on:keydown.escape.window="escape($event)">
      <div id="${id}-backdrop" class="kxed-modal-backdrop" data-kxed-backdrop-close="" x-on:click="dismiss()"></div>
      <div class="kxed-modal-panel" role="dialog" aria-modal="true" data-livecell-validate-scope="" tabindex="-1" x-ref="${id}Panel" x-on:keydown.tab="trap($event)">${content}</div>
    </div>
  </div>`

const page = (content: string) => `<main data-livecell-page="p" data-livecell-push="none">${content}</main>`

type BlockedWindow = typeof window & { blocked: string[] }

// 记下每次被拦下的弹窗。抖动标记 320ms 后就撤掉，弹窗收起又晚于按键：直接读标记或可见性，繁忙时会读晚或读早。
const recordBlocked = () => {
  const { blocked } = Object.assign(window, { blocked: [] as string[] })
  addEventListener('kxed:backdrop-blocked', ({ target }) => target instanceof Element && target.matches('[data-kxed-backdrop-blocked="true"]') && blocked.push(target.id))
}
const blocked = (page: Page) => page.evaluate(() => (window as BlockedWindow).blocked)

async function within(content: string, run: (page: Page) => Promise<void>) {
  const opened = await openPage(browser, page(content), { init: recordBlocked })
  try {
    await run(opened.page)
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
}

const escape = (page: Page) => page.keyboard.press('Escape')
const backdrop = (id: string) => (page: Page) => page.evaluate((target) => window.element(`#${target}`).click(), `${id}-backdrop`)

const FIELDS = `
  <input id="text" value="原值">
  <input id="readonly" readonly value="只读">
  <input id="plain-hidden" type="hidden" name="csrf_token" value="t">
  <input id="carrier" type="hidden" data-livecell-model="field:body" value="<p>原文</p>">
  <input id="file" type="file" data-livecell-upload="cover">
  <div class="kxed-select-panel"><input id="search" type="text" class="kxed-options-search"></div>
  <span class="kxed-table-search-wrap"><input id="table-search" type="search" class="kxed-table-search"></span>
  <div role="tabpanel" hidden><input id="other-tab" value="另一页签"></div>`

const write = (id: string, value: string) => (page: Page) =>
  page.evaluate(
    ([target, next]) => {
      const control = window.element<HTMLInputElement>(`#${target}`)
      control.value = next
      control.dispatchEvent(new Event('input', { bubbles: true }))
    },
    [id, value] as const,
  )

it.each<[string, string, (page: Page) => unknown, boolean]>([
  ['没有表单', '<p>确定？</p><button type="button">好</button>', () => {}, false],
  ['只有只读与不追踪的隐藏字段', '<input readonly value="只读"><input type="hidden" name="csrf_token" value="t">', () => {}, false],
  ['有字段但没改', FIELDS, () => {}, false],
  ['改了文本', FIELDS, write('text', '新值'), true],
  ['改了又改回', FIELDS, async (page) => (await write('text', '新值')(page), await write('text', '原值')(page)), true],
  ['改了富文本的隐藏载体', FIELDS, write('carrier', '<p>新</p>'), true],
  ['选了上传文件', FIELDS, (page) => page.setInputFiles('#file', { name: 'a.txt', mimeType: 'text/plain', buffer: Buffer.from('a') }), true],
  ['改动在没显示的页签里', FIELDS, write('other-tab', '新值'), true],
  ['只在下拉里搜索', FIELDS, write('search', '北京'), false],
  ['只搜索弹窗里的表格', FIELDS, write('table-search', '北京'), false],
])('%s', async (_name, content, edit, guarded) => {
  for (const close of [escape, backdrop('m')]) {
    await within(modal('m', content), async (page) => {
      await page.click('#m-open')
      await expectReached(page, '#m', true)
      await edit(page)
      await close(page)
      expect(await blocked(page)).toStrictEqual(guarded ? ['m'] : [])
      await expectReached(page, '#m', guarded)
    })
  }
})

it('焦点丢到 body 时 Escape 仍按最上层弹窗判断', async () => {
  await within(modal('m', FIELDS), async (page) => {
    await page.click('#m-open')
    await expectReached(page, '#m', true)
    await write('text', '新值')(page)
    await page.evaluate(() => (document.activeElement as HTMLElement).blur())
    await escape(page)
    expect(await blocked(page)).toStrictEqual(['m'])
    await expectReached(page, '#m', true)
  })
})

it('两层弹窗各看各的改动：下层改过不拦上层，上层留下的字段不算下层改过', async () => {
  const PATH = '$ui:modal:nested'
  const nested = (open: boolean) => `
    <div x-data="kxedDisclosure({trigger: 'nestedTrigger', path: '${PATH}', open: ${open}})">
      <button id="nested-open" type="button" x-ref="nestedTrigger" x-on:click="show('entry')">再开一层</button>
      <input type="hidden" x-ref="kxedModalState" data-livecell-model="field:${PATH}" data-livecell-debounce="0" value="${open}">
      <div id="nested" class="kxed-modal" data-livecell-key="modal:nested" data-kxed-backdrop-close="" x-show="open" x-cloak x-on:keydown.escape.window="escape($event)">
        <div class="kxed-modal-backdrop" data-kxed-backdrop-close="" x-on:click="dismiss()"></div>
        ${open ? '<div class="kxed-modal-panel" role="dialog" aria-modal="true" data-livecell-validate-scope="" tabindex="-1" x-init="panelReady()"><input id="inner" value="内层"></div>' : ''}
      </div>
    </div>`
  const region = (open: boolean) => `<main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="1" data-livecell-push="none">${modal('m', `<input id="text" value="原值">${nested(open)}`)}</main>`
  const caps = { protocol: 1, transport: ['post'] }
  for (const edited of [false, true]) {
    const opened = await openPage(browser, region(false), { init: recordBlocked, files: { '/live': { type: 'application/json', body: JSON.stringify(caps) } } })
    const { page } = opened
    try {
      let revision = 1
      await page.route('**/live', (route) => {
        if (route.request().method() === 'GET') return route.fulfill({ json: caps })
        const payload: WireMessage = route.request().postDataJSON()
        return route.fulfill({ json: { version: 1, page: 'p', revision: ++revision, event_id: payload.event_id, returns: [], assets: [], effects: [{ kind: 'morph', target: 'p', html: region(true) }] } })
      })
      await page.click('#m-open')
      await expectReached(page, '#m', true)
      if (edited) await page.fill('#text', '新值')
      await page.click('#nested-open')
      await expectReached(page, '', 'inner')
      await escape(page)
      await expectReached(page, '#nested', false)
      await expectReached(page, '#m', true)
      expect(await blocked(page)).toStrictEqual([])
      await escape(page)
      expect(await blocked(page)).toStrictEqual(edited ? ['m'] : [])
      await expectReached(page, '#m', edited)
      expect(await opened.failures()).toStrictEqual([])
    } finally {
      await opened.close()
    }
  }
}, 30_000)

// 与 Rust 的筛选抽屉、筛选弹窗、窄屏查询面板一致：面板与遮罩并列，外面没有 .kxed-drawer。
it.each(['kxed-bar-filter-drawer', 'kxed-filter-modal', 'kxed-query-filter'])('筛选面板 %s 改过条件后按 Escape 照常收起', async (name) => {
  const panel = `
    <div x-data='kxedDrawer({"path":"filters","open":false})' x-effect="kxedSync()">
      <input type="hidden" value="false" x-ref="kxedDrawerState" data-livecell-restore="field:filters">
      <button id="open" type="button" x-ref="kxedDrawerTrigger" x-on:click="kxedSet(true)">筛选</button>
      <div x-ref="kxedDrawerBackdrop" x-show="kxedOpen()" x-on:click="kxedSet(false)"></div>
      <div id="filters" class="${name}" role="dialog" aria-modal="true" tabindex="-1" data-kxed-filter-form x-ref="kxedDrawerPanel" x-show="kxedOpen()" x-cloak x-on:keydown.escape.window="kxedEscape($event)"><input id="keyword"></div>
    </div>`
  await within(panel, async (page) => {
    await page.click('#open')
    await expectReached(page, '', 'keyword')
    await page.fill('#keyword', '条件')
    await escape(page)
    await expectReached(page, '#filters', false)
  })
})
