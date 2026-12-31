import { readFileSync } from 'node:fs'
import type { Browser } from 'playwright-core'
import { ASSETS } from '#tests/paths'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'

const css = (...names: string[]) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser: Browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 与 `Section::make(..).header_actions(Toggle::make(..).hidden_label()).body_visible_when(Condition::field(..).checked())` 的服务端输出一致，开关关着，正文首屏带 display:none。
const whenChecked = (name: string) => `data-kxed-when="[&quot;checked&quot;,&quot;${name}&quot;]" x-show="$when"`
const provider = (id: string, heading: string) => `
  <section id="${id}" class="kxed-section" data-kxed-surface="auto">
    <div class="kxed-section-header"><div class="kxed-section-title"><h2>${heading}</h2>
      <div class="kxed-section-suffix"><div class="kxed-field kxed-field-inline kxed-toggle-field" data-livecell-field="${id}_enabled" x-data="{}">
        <input class="kxed-toggle" data-livecell-bind="field:${id}_enabled" id="${id}_enabled" type="checkbox" name="${id}_enabled" role="switch">
        <label id="${id}_enabled-label" class="kxed-label kxed-sr-only" for="${id}_enabled">Enable ${heading}</label>
        <p id="${id}_enabled-error" class="kxed-error" data-livecell-error-for="${id}_enabled" role="alert" hidden></p>
      </div></div>
    </div></div>
    <div class="kxed-section-body" x-data="{}" ${whenChecked(`${id}_enabled`)} style="display:none">
      <div class="kxed-field" data-livecell-field="${id}_name" x-data="{}" ${whenChecked(`${id}_enabled`)} style="display:none">
        <label class="kxed-label" for="${id}_name">Display name</label>
        <div class="kxed-input-wrap"><input class="kxed-input" data-livecell-bind="field:${id}_name" id="${id}_name" type="text" name="${id}_name"></div>
      </div>
    </div>
  </section>`
const page = `
  <div id="host" class="kxed-fly" data-livecell-page style="width: 40rem; display: grid; gap: 1rem">
    <section id="plain" class="kxed-section" data-kxed-surface="auto"><div class="kxed-section-header"><h2>Plain</h2></div><div class="kxed-section-body"></div></section>
    ${provider('sms', 'SMS code')}
    ${provider('long', 'A sign-in method whose heading is long enough to wrap on a phone screen')}
  </div>`

const STYLES = ['tokens.css', 'tokens-components.css', 'livecell.css', 'input.css', 'layout.css', 'field-shell.css', 'components.css', 'choice.css', 'layouts.css', 'surface.css', 'block.css', 'admin.css']

it('标题、徽标与短注在窄容器里换行，不溢出也不压右侧动作', async () => {
  const noted = `
    <div class="kxed-fly" data-livecell-page id="host" style="width: 40rem">
      <section class="kxed-section" data-kxed-surface="auto">
        <div class="kxed-section-header"><div class="kxed-section-title">
          <span class="kxed-section-heading"><h2>Adjust attribution callbacks</h2><span class="kxed-badge kxed-color-primary" data-variant="light" data-kxed-size="md">3 records</span><span class="kxed-section-note">Last callback 12-31 12:40</span></span>
          <div class="kxed-section-suffix"><button type="button" class="kxed-button">Retry</button></div>
        </div></div>
        <div class="kxed-section-body"></div>
      </section>
    </div>`
  const opened = await openPage(browser, noted, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css(...STYLES, 'buttons.css', 'display.css') } },
  })
  try {
    const read = () =>
      opened.page.evaluate(() => {
        const box = (selector: string) => window.element(selector).getBoundingClientRect()
        const action = box('.kxed-section-suffix')
        const items = ['h2', '.kxed-badge', '.kxed-section-note'].map((selector) => box(selector))
        const root = window.element('.kxed-section')
        return {
          oneLine: Math.max(...items.map((item) => item.top)) < Math.min(...items.map((item) => item.bottom)),
          clear: items.every((item) => item.right <= action.left + 0.5),
          overflow: root.scrollWidth - root.clientWidth,
        }
      })
    const wide = await read()
    expect(wide, JSON.stringify(wide)).toStrictEqual({ oneLine: true, clear: true, overflow: 0 })
    await opened.page.evaluate(() => (window.element('#host').style.width = '320px'))
    const narrow = await read()
    expect(narrow, JSON.stringify(narrow)).toStrictEqual({ oneLine: false, clear: true, overflow: 0 })
  } finally {
    await opened.close()
  }
})

it('标题右侧的几个按钮在手机上折到标题下面，不溢出', async () => {
  const buttons = ['Repair downstream entry', 'Probe downstream site', 'Run checks again'].map((label) => `<button type="button" class="kxed-button">${label}</button>`).join('')
  const acted = `
    <div class="kxed-fly" data-livecell-page id="host">
      <section class="kxed-section" data-kxed-surface="auto">
        <div class="kxed-section-header"><div class="kxed-section-title"><h2>Downstream</h2><div class="kxed-section-suffix">${buttons}</div></div></div>
        <div class="kxed-section-body"></div>
      </section>
    </div>`
  const opened = await openPage(browser, acted, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css(...STYLES, 'buttons.css') } },
  })
  try {
    const read = () =>
      opened.page.evaluate(() => {
        const heading = window.element('h2').getBoundingClientRect()
        const root = window.element('.kxed-section')
        const box = root.getBoundingClientRect()
        const placed = Array.from(document.querySelectorAll('.kxed-button'), (button) => button.getBoundingClientRect())
        return {
          below: placed.every((button) => button.top >= heading.bottom),
          inside: placed.every((button) => button.left >= box.left && button.right <= box.right),
          overflow: root.scrollWidth - root.clientWidth,
        }
      })
    await opened.page.setViewportSize({ width: 1280, height: 800 })
    expect(await read()).toStrictEqual({ below: false, inside: true, overflow: 0 })
    await opened.page.setViewportSize({ width: 390, height: 800 })
    expect(await read()).toStrictEqual({ below: true, inside: true, overflow: 0 })
  } finally {
    await opened.close()
  }
})

it('分节标题栏里的开关与标题同行，正文随开关显隐', async () => {
  const opened = await openPage(browser, page, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css(...STYLES) } },
  })
  try {
    const read = () =>
      opened.page.evaluate(() => {
        const box = (el: Element) => el.getBoundingClientRect()
        const one = (id: string) => {
          const root = window.element(`#${id}`)
          const header = window.element(':scope > .kxed-section-header', root)
          const heading = box(window.element('h2', header))
          const toggle = root.querySelector<HTMLInputElement>('.kxed-toggle')
          const body = window.element(':scope > .kxed-section-body', root)
          return {
            headerHeight: box(header).height,
            rootHeight: box(root).height,
            // 开关与标题垂直居中，并靠标题栏行尾。
            centerDelta: toggle ? Math.abs((box(toggle).top + box(toggle).bottom) / 2 - (heading.top + heading.bottom) / 2) : 0,
            gap: toggle ? box(toggle).left - heading.right : 0,
            endGap: toggle ? box(header).right - parseFloat(getComputedStyle(header).paddingRight) - box(window.defined(toggle.closest('.kxed-section-suffix'))).right : 0,
            inside: toggle ? box(toggle).right <= box(header).right - 1 : true,
            overflow: root.scrollWidth - root.clientWidth,
            bodyShown: body.checkVisibility(),
            toggleName: toggle ? toggle.labels?.[0]?.textContent : null,
          }
        }
        return { plain: one('plain'), sms: one('sms'), long: one('long'), page: document.documentElement.scrollWidth - innerWidth }
      })
    const expectTitleBar = async (label: string) => {
      const got = await read()
      const dump = `${label}: ${JSON.stringify(got)}`
      for (const id of ['sms', 'long'] as const) {
        expect(got[id].centerDelta <= 1, `${id} 的开关与标题垂直居中；${dump}`).toBeTruthy()
        expect(got[id].inside && got[id].overflow <= 0, `${id} 的开关不超出标题栏；${dump}`).toBeTruthy()
        expect(got[id].gap >= 8 && Math.abs(got[id].endGap) <= 0.5, `${id} 的开关靠标题栏行尾；${dump}`).toBeTruthy()
      }
      expect(got.page <= 0, `页面不出现横向滚动；${dump}`).toBeTruthy()
      return { got, dump }
    }

    const closed = await expectTitleBar('closed')
    // 开关不撑高标题带；收起时容器只剩标题带，没有正文面板和它的灰边。
    expect(Math.abs(closed.got.sms.headerHeight - 44) <= 0.5 && Math.abs(closed.got.plain.headerHeight - 44) <= 0.5, closed.dump).toBeTruthy()
    expect(Math.abs(closed.got.sms.rootHeight - closed.got.sms.headerHeight) <= 0.5, closed.dump).toBeTruthy()
    expect(closed.got.sms.bodyShown, closed.dump).toBe(false)
    expect(closed.got.sms.toggleName, closed.dump).toBe('Enable SMS code')

    await opened.page.click('#sms_enabled')
    await opened.page.waitForSelector('#sms_name', { state: 'visible' })
    const open = await expectTitleBar('open')
    expect(open.got.sms.bodyShown, open.dump).toBe(true)
    expect(open.got.long.bodyShown, '另一个分节保持自己的状态').toBe(false)

    await opened.page.click('#sms_enabled')
    await opened.page.waitForSelector('#sms_name', { state: 'hidden' })
    expect((await read()).sms.bodyShown).toBe(false)

    await opened.page.evaluate(() => (window.element('#host').style.width = '358px'))
    await opened.page.setViewportSize({ width: 390, height: 800 })
    await expectTitleBar('390px')
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
