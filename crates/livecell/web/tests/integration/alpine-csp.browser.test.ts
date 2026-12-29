import type { Browser, Page } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, nextFrame, openPage, type OpenPageOptions } from '#tests/real-browser'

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

const text = (page: Page, selector: string) => page.locator(selector).textContent()

it('alpine:init 时运行时注册 magic 与 window.$kxed，表达式在 script-src self 下可以访问', async () => {
  const body = `
    <p id="kxed" x-data="{}" x-text="$kxed.theme.mode"></p>
    <p id="set" x-data="{}" x-init="$set('profile.name', 'Ada')" x-text="$get('profile.name')"></p>
    <p id="theme" x-data="{mode: $theme.mode}" x-init="mode = $theme.set('dark')" x-text="mode"></p>
    <p id="component" x-data="kxedDisclosure({open:true})" x-text="open.toString()"></p>`
  await within(body, async (page) => {
    expect(await text(page, '#kxed')).toBe('system')
    expect(await text(page, '#set')).toBe('Ada')
    expect(await text(page, '#theme')).toBe('dark')
    expect(await page.evaluate(() => document.documentElement.getAttribute('data-kxed-theme'))).toBe('dark')
    expect(await text(page, '#component')).toBe('true')
    expect(await page.evaluate(() => typeof window.$kxed.send)).toBe('function')
    expect(await page.evaluate(() => window.__kxedRuntime)).toBe(true)
  })
})

it('SDUI 模板用到的 CSP 表达式子集在真实构建里可以求值', async () => {
  const body = `
    <p id="includes" x-data="{search:'b'}" x-text="'abc'.toLowerCase().includes(search)"></p>
    <p id="ternary" x-data="{open:true}" x-text="open ? ['Hide','Show'][0] : ['Hide','Show'][1]"></p>
    <p id="concat" x-data="{progress:40}" x-text="progress + '%'"></p>
    <p id="closest" class="pick" x-data="{open:true}" x-init="open = $el.closest('.pick') ? false : open" x-text="open"></p>
    <p id="member" x-data="{active:1}" x-text="$refs.list.querySelectorAll('i')[active].textContent"><span x-ref="list"><i>a</i><i>b</i></span></p>
    <p id="literal" x-data="{value:{&quot;$toggle&quot;:&quot;k&quot;}}" x-text="value['$toggle']"></p>
    <p id="newline" x-data="{value:'a\\nb'}" x-text="value.split('\\n').length"></p>
    <button id="toggle" type="button" x-data="{open:false}" x-on:mousedown.prevent="" x-on:click="open = !open" x-bind:aria-expanded="open ? 'true' : 'false'">t</button>`
  await within(body, async (page) => {
    expect(await text(page, '#includes')).toBe('true')
    expect(await text(page, '#ternary')).toBe('Hide')
    expect(await text(page, '#concat')).toBe('40%')
    expect(await text(page, '#closest')).toBe('false')
    expect(await text(page, '#member')).toBe('b')
    expect(await text(page, '#literal')).toBe('k')
    expect(await text(page, '#newline')).toBe('2')
    await page.click('#toggle')
    expect(await page.getAttribute('#toggle', 'aria-expanded')).toBe('true')
  })
})

it('子集之外的表达式不求值，直接报错', async () => {
  const opened = await openPage(browser, `<p x-data="{}" x-text="Math.max(1, 2)"></p><p x-data="{a:null}" x-text="a?.b"></p><p x-data="{}" x-init="window.$kxed.send('x')"></p>`)
  try {
    const failures = await opened.failures()
    expect(
      failures.some((failure) => failure.includes('Undefined variable: Math')),
      failures.join('\n'),
    ).toBeTruthy()
    expect(
      failures.some((failure) => failure.includes('CSP Parser Error')),
      failures.join('\n'),
    ).toBeTruthy()
    expect(
      failures.some((failure) => failure.includes('Undefined variable: window')),
      failures.join('\n'),
    ).toBeTruthy()
    expect(!failures.some((failure) => failure.startsWith('csp:')), failures.join('\n')).toBeTruthy()
  } finally {
    await opened.close()
  }
})

it('CSP 构建下 Kxed.patchDomTree 保留组件状态，运行时只启动一次', async () => {
  const body = `<div id="host"><div id="box" x-data="kxedDisclosure()"><button id="open" type="button" x-on:click="toggle()">o</button><span id="state" x-text="open"></span></div></div>`
  await within(
    body,
    async (page) => {
      await page.click('#open')
      await page.evaluate(() => {
        const host = window.element('#host')
        window.defined(window.Kxed?.patchDomTree)(host, '<div id="host"><div id="box" x-data="kxedDisclosure()"><button id="open" type="button" x-on:click="toggle()">o</button><span id="state" x-text="open"></span><em>added</em></div></div>')
      })
      await nextFrame(page)
      expect(await text(page, '#state')).toBe('true')
      expect(await page.locator('em').count()).toBe(1)
      expect(await page.evaluate(() => document.querySelectorAll('script[src="/runtime.js"]').length)).toBe(2)
    },
    { head: '<script defer src="/runtime.js"></script>' },
  )
})

it('Alpine CSP 下 kxedCheckboxBulk 切换分组的值并更新按钮文字', async () => {
  const optsA = JSON.stringify({
    field: 'abilities',
    values: ['orders:read', 'orders:write'],
    selectAllLabel: '全选',
    deselectAllLabel: '取消全选',
  }).replace(/"/g, '&quot;')
  const optsB = JSON.stringify({
    field: 'abilities',
    values: ['users:read'],
    selectAllLabel: '全选',
    deselectAllLabel: '取消全选',
  }).replace(/"/g, '&quot;')
  const body = `
    <div x-data="{}" x-init="$set('abilities', ['users:read'])">
      <button id="bulk-a" type="button" x-data="kxedCheckboxBulk(${optsA})" x-on:click="toggle()" x-text="label()">全选</button>
      <button id="bulk-b" type="button" x-data="kxedCheckboxBulk(${optsB})" x-on:click="toggle()" x-text="label()">取消全选</button>
      <span id="val" x-text="($get('abilities') || []).join(',')"></span>
    </div>`
  await within(body, async (page) => {
    expect(await text(page, '#bulk-a')).toBe('全选')
    expect(await text(page, '#bulk-b')).toBe('取消全选')
    const active = new Set(['b'])
    const groups: Record<string, string[]> = { a: ['orders:read', 'orders:write'], b: ['users:read'] }
    for (const id of ['a', 'a', 'b', 'a', 'b', 'a', 'b']) {
      await page.click('#bulk-' + id)
      if (active.has(id)) active.delete(id)
      else active.add(id)
      expect(await text(page, '#val')).toBe(
        Array.from(active)
          .flatMap((key) => groups[key])
          .join(','),
      )
      for (const group of Object.keys(groups)) expect(await text(page, '#bulk-' + group)).toBe(active.has(group) ? '取消全选' : '全选')
    }
  })
})

it('严格的 Alpine CSP 下 kxedSearch 按平台渲染快捷键文字，不报正则错误', async () => {
  const keys = Array.from({ length: 11 }, (_, i) => String.fromCharCode(65 + i))
  const body = `
    <div x-data="kxedSearch({open: false})">
      <input x-ref="input" type="search">
      ${keys.map((key) => `<span x-text="shortcutLabel('⌘${key}', 'Ctrl ${key}')"></span>`).join('')}
    </div>`
  for (const [platform, expected] of [
    ['MacIntel', '⌘'],
    ['Win32', 'Ctrl '],
    ['Linux x86_64', 'Ctrl '],
  ]) {
    await within(
      body,
      async (page) => {
        expect(await page.$$eval('span[x-text]', (labels) => labels.map((label) => label.textContent)), platform).toStrictEqual(keys.map((key) => expected + key))
      },
      {
        init: `Object.defineProperty(navigator, 'platform', { configurable: true, get: () => ${JSON.stringify(platform)} })`,
      },
    )
  }
})
