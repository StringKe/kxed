import type { Page, Route } from 'playwright-core'
import { expect, it } from 'vite-plus/test'
import type { WireMessage } from '#runtime/protocol/index'
import { nextFrame } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

// 值回到空时，触发按钮上的文字要与服务端首次渲染空值时相同。夹具与服务端输出同形。
const within = useBrowser()
const HEAD = '<style>[x-cloak]{display:none!important}</style>'

const OPTIONS: Array<[string, string]> = [
  ['a', 'Alpha'],
  ['b', 'Beta'],
]

// 表格筛选、分页与工具条的轻量下拉：占位就是空值选项的标签，没有空值选项时显示第一项。
const simple = (value: string, idle: string | null = 'Source') => {
  const options = idle === null ? OPTIONS : [['', idle], ...OPTIONS]
  const shown = options.find(([key]) => key === value) ?? options[0]
  return `<div id="field" class="kxed-select-panel kxed-picker-root" data-livecell-custom-select x-data="kxedPicker()">
    <input id="value" type="hidden" data-kxed-select-input value="${value}" data-livecell-debounce="0" data-livecell-events="change" data-livecell-model="field:$table.orders.f_source">
    <div class="kxed-input kxed-select-trigger" role="combobox" aria-haspopup="listbox" aria-label="Source" tabindex="0" x-bind:aria-expanded="open" x-on:click="toggle()"><span id="text" class="kxed-select-trigger-text" data-kxed-select-label>${shown[1]}</span></div>
    <div class="kxed-select-dropdown" x-show="open" x-cloak><div class="kxed-select-list" role="listbox" data-livecell-key="listbox">
      ${options.map(([key, label]) => `<button class="kxed-select-option" type="button" role="option" aria-selected="${key === value}" data-kxed-label="${label}" data-kxed-value="${key}" x-on:click="close()">${label}</button>`).join('')}
    </div></div>
  </div>`
}

const PLACEHOLDER = '<span class="kxed-tree-select-placeholder">Choose one</span>'
const clearKey = (value: string, empty: unknown) => `<button id="clear" class="kxed-select-clear" type="button" aria-label="Clear" data-livecell-click="$field.select" data-livecell-params='${JSON.stringify(['pick', empty])}' ${value ? '' : 'hidden'}>x</button>`
const choices = (value: string, method: string) => `<div class="kxed-select-dropdown" x-show="open" x-cloak><div role="listbox">
    ${OPTIONS.map(([key, label]) => `<button class="kxed-select-option" type="button" role="option" aria-selected="${key === value}" data-kxed-value="${key}" data-livecell-label="${label}" data-livecell-click="${method}" data-livecell-params='["pick","${key}"]'>${label}</button>`).join('')}
  </div></div>`
const labelOf = (value: string) => OPTIONS.find(([key]) => key === value)?.[1]

const FORM_SELECTS = {
  单选: (value: string) => `<div id="field" class="kxed-select-panel kxed-picker-root" data-kxed-placeholder="Choose one" x-data="kxedPicker()">
    <input id="value" type="hidden" data-livecell-bind="field:pick" value="${value}">
    <div class="kxed-input kxed-select-trigger" role="combobox" tabindex="0" x-on:click="toggleFromTrigger($event)"><span id="text" data-livecell-selected-label="pick">${labelOf(value) ?? PLACEHOLDER}</span>${clearKey(value, '')}</div>
    ${choices(value, '$field.select')}</div>`,
  可搜索单选: (value: string) => `<div id="field" class="kxed-select-panel kxed-picker-root" data-kxed-placeholder="Choose one" x-data="kxedPicker({search:''})">
    <input id="value" type="hidden" data-livecell-bind="field:pick" value="${value}">
    <div class="kxed-input kxed-select-trigger kxed-select-search-trigger"><input id="text" class="kxed-options-search kxed-select-search-input" type="text" role="combobox" x-model="search" placeholder="${labelOf(value) ?? 'Choose one'}" data-livecell-selected-label="pick" ${value ? 'data-kxed-has-value' : ''}>${clearKey(value, '')}</div>
    ${choices(value, '$field.select')}</div>`,
  多选: (value: string) => `<div id="field" class="kxed-select-panel kxed-picker-root" data-kxed-placeholder="Choose one" data-kxed-select-multiple x-data="kxedPicker()">
    <input id="value" type="hidden" data-livecell-bind="field:pick" data-livecell-value="array" value="${value}">
    <div class="kxed-input kxed-select-trigger" role="combobox" tabindex="0" x-on:click="toggleFromTrigger($event)"><span id="text" class="kxed-select-trigger-text${value ? ' kxed-select-tags' : ''}">${value ? `<span class="kxed-tag kxed-select-tag" data-kxed-select-tag-value="${value}"><span>${labelOf(value)}</span></span>` : PLACEHOLDER}</span>${clearKey(value, [])}</div>
    ${choices(value, '$field.toggle')}</div>`,
}

const range = (start: string, end: string) => {
  const text = (role: string, value: string, idle: string) => `<span data-kxed-range-text="${role}" data-kxed-placeholder="${idle}"${value ? '' : ' class="kxed-date-input-placeholder"'}>${value || idle}</span>`
  const part = (role: string, value: string) => `<input type="text" hidden data-kxed-range-part="${role}" data-livecell-selected-label="period" value="${value}">`
  return `<div id="field" class="kxed-date-picker kxed-range-picker" data-livecell-date-range data-kxed-range-month="2026-05" data-kxed-range-months="[]" x-data="kxedPicker()">
    <button class="kxed-date-input" type="button"><span id="text" class="kxed-date-input-text">${text('start', start, 'From')}<span> - </span>${text('end', end, 'To')}</span></button>
    ${start ? `<button id="clear" type="button" data-kxed-range-clear data-livecell-click="$field.select" data-livecell-params='["period",""]' data-livecell-label="">x</button>` : ''}
    ${part('start', start)}${part('end', end)}
    <input id="value" type="text" hidden data-kxed-carrier data-livecell-bind="field:period" value="${start && `${start}/${end}`}">
  </div>`
}

interface Server {
  reply(html: string | null): Promise<void>
  morph(html: string): Promise<void>
}

async function withField(html: string, run: (page: Page, server: Server) => Promise<void>, local: string[] = []) {
  const capabilities = { protocol: 1, transport: ['post'] }
  const wrap = (inner: string, revision = 0) => `<div id="lc-p" data-livecell-id="p" data-reply="${revision}">${inner}<button id="reset" type="button" data-livecell-click="$table.orders.$filters" data-livecell-params='["reset"]'>Reset</button></div>`
  await within(
    `<main data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="0" data-livecell-push="none"><script type="application/json" data-livecell-local>${JSON.stringify(local)}</script>${wrap(html)}</main>`,
    async (page) => {
      const waiting: Route[] = []
      await page.route('**/live', (route) => (route.request().method() === 'GET' ? route.fulfill({ json: capabilities }) : void waiting.push(route)))
      let revision = 0
      await run(page, {
        // 传 null 时这条命令失败。
        reply: async (inner) => {
          await expect.poll(() => waiting.length).toBeGreaterThan(0)
          const [route] = waiting.splice(0, 1)
          const request: WireMessage = route.request().postDataJSON()
          revision += 1
          const error = inner === null ? { code: 'component_error', message: 'rejected', operation_index: 0, target: '' } : undefined
          await route.fulfill({ json: { version: 1, page: 'p', revision, event_id: request.event_id, returns: [], assets: [], error, effects: inner === null ? [] : [{ kind: 'morph', target: 'p', html: wrap(inner, revision) }] } })
          if (inner !== null) await page.locator(`[data-reply="${revision}"]`).waitFor()
          await nextFrame(page)
          await nextFrame(page)
        },
        morph: async (inner) => {
          await page.evaluate((next) => window.kxedHooks.morph('p', window.element('#lc-p'), next), wrap(inner))
          await nextFrame(page)
          await nextFrame(page)
        },
      })
    },
    { head: HEAD, files: { '/live': { type: 'application/json', body: JSON.stringify(capabilities) } } },
  )
}

const shown = (page: Page) =>
  page.evaluate(() => {
    const text = window.element('#text')
    const clear = document.querySelector<HTMLElement>('#clear')
    return {
      text: text instanceof HTMLInputElement ? text.placeholder : text.textContent.trim(),
      placeholders: Array.from(text.querySelectorAll('.kxed-tree-select-placeholder,.kxed-date-input-placeholder'), (element) => element.textContent),
      hasValue: text.hasAttribute('data-kxed-has-value'),
      value: window.element<HTMLInputElement>('#value').value,
      selected: Array.from(document.querySelectorAll('[role="option"][aria-selected="true"]'), (option) => option.textContent.trim()),
      clearable: clear !== null && !clear.hidden,
    }
  })

async function firstRender(html: string) {
  let state: Awaited<ReturnType<typeof shown>> | undefined
  await withField(html, async (page) => {
    state = await shown(page)
  })
  return state
}

const pickOption = async (page: Page, label: string) => {
  await page.click('#field [role="combobox"]')
  await page.locator('#field [role="option"]', { hasText: label }).click()
}

it.each([
  ['有空值选项', 'Source'],
  ['没有空值选项', null],
])('筛选下拉选中生效后点「重置」，触发按钮回到首次渲染的占位文字：%s', async (_, idle) => {
  const empty = await firstRender(simple('', idle))
  await withField(simple('', idle), async (page, server) => {
    await pickOption(page, 'Beta')
    await server.reply(simple('b', idle))
    expect(await shown(page)).toMatchObject({ text: 'Beta', value: 'b', selected: ['Beta'] })
    await page.click('#reset')
    await server.reply(simple('', idle))
    expect(await shown(page)).toStrictEqual(empty)
    expect(await page.getAttribute('#field [role="combobox"]', 'aria-expanded')).toBe('false')
  })
})

it('筛选下拉选回空值选项时立即显示占位文字', async () => {
  const empty = await firstRender(simple(''))
  await withField(simple('b'), async (page, server) => {
    await pickOption(page, 'Source')
    expect(await shown(page), '回执之前').toStrictEqual(empty)
    await server.reply(simple(''))
    expect(await shown(page)).toStrictEqual(empty)
  })
})

it.each([['轻量下拉', simple] as const, ...Object.entries(FORM_SELECTS)])('服务端把值改回空时，触发按钮显示占位文字：%s', async (_, render) => {
  const empty = await firstRender(render(''))
  await withField(render('a'), async (page, server) => {
    await server.morph(render(''))
    expect(await shown(page)).toStrictEqual(empty)
  })
})

for (const [name, render] of Object.entries(FORM_SELECTS)) {
  it.each([
    ['等回执时', []],
    ['只改本地时', ['pick']],
  ])(`${name}点清除键后显示占位文字，%s来一次带旧值的更新也不变`, async (_, local) => {
    const empty = await firstRender(render(''))
    await withField(
      render('a'),
      async (page, server) => {
        await page.click('#clear')
        await expect.poll(() => shown(page)).toStrictEqual(empty)
        await server.morph(render('a'))
        expect(await shown(page)).toStrictEqual(empty)
      },
      local,
    )
  })
}

it('日期区间点清除键后两端立即显示占位文字，命令失败时还原', async () => {
  const filled = range('2026-05-04', '2026-05-06')
  const before = await firstRender(filled)
  await withField(filled, async (page, server) => {
    await page.click('#clear')
    expect(await shown(page)).toMatchObject({ value: '', placeholders: ['From', 'To'], text: 'From - To' })
    await server.morph(filled)
    expect(await shown(page), '等回执时来一次带旧值的更新').toMatchObject({ value: '', placeholders: ['From', 'To'] })
    await server.reply(range('', ''))
    expect(await shown(page)).toStrictEqual(await firstRender(range('', '')))
  })
  await withField(filled, async (page, server) => {
    await page.click('#clear')
    await server.reply(null)
    await expect.poll(() => shown(page)).toStrictEqual(before)
  })
})
