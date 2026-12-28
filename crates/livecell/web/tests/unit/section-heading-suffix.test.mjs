import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { afterAll, beforeAll, test } from 'vite-plus/test'
import { launchBrowser, openPage } from './support/real-browser.mjs'

const ASSETS = fileURLToPath(new URL('../../../assets/', import.meta.url))
const css = (...names) => names.map((name) => readFileSync(ASSETS + name, 'utf8')).join('\n')

let browser

beforeAll(async () => {
  browser = await launchBrowser()
}, 60_000)

afterAll(async () => {
  await browser?.close()
}, 30_000)

// 与 `Section::make(..).header_actions(Toggle::make(..).hidden_label()).body_visible_when(Condition::field(..).checked())` 的服务端输出一致，开关关着，正文首屏带 display:none。
const checked = (name) => `($get(&#39;${name}&#39;) === &#39;true&#39; || $get(&#39;${name}&#39;) === &#39;on&#39; || $get(&#39;${name}&#39;) === &#39;yes&#39; || +$get(&#39;${name}&#39;) &gt; 0 || +$get(&#39;${name}&#39;) &lt; 0)`
const provider = (id, heading) => `
  <section id="${id}" class="kxed-section" data-kxed-surface="auto">
    <div class="kxed-section-header"><div class="kxed-section-title"><h2>${heading}</h2>
      <div class="kxed-section-suffix"><div class="kxed-field kxed-field-inline kxed-toggle-field" data-livecell-field="${id}_enabled" x-data="{}">
        <input class="kxed-toggle" data-livecell-bind="field:${id}_enabled" id="${id}_enabled" type="checkbox" name="${id}_enabled" role="switch">
        <label id="${id}_enabled-label" class="kxed-label kxed-sr-only" for="${id}_enabled">Enable ${heading}</label>
        <p id="${id}_enabled-error" class="kxed-error" data-livecell-error-for="${id}_enabled" role="alert" hidden></p>
      </div></div>
    </div></div>
    <div class="kxed-section-body" x-data="{}" x-show="${checked(`${id}_enabled`)}" style="display:none">
      <div class="kxed-field" data-livecell-field="${id}_name" x-data="{}" x-show="${checked(`${id}_enabled`)}" style="display:none">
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

const STYLES = ['tokens.css', 'tokens-components.css', 'livecell.css', 'layout.css', 'field-shell.css', 'components.css', 'choice.css', 'surface.css', 'layouts.css', 'fly-enhancements.css', 'admin.css']

test('a toggle in the section title bar sits beside the heading and the body opens with it in the same frame', async () => {
  const opened = await openPage(browser, page, {
    head: '<link rel="stylesheet" href="/ux.css">',
    files: { '/ux.css': { type: 'text/css', body: css(...STYLES) } },
  })
  try {
    const read = () =>
      opened.page.evaluate(() => {
        const box = (el) => el.getBoundingClientRect()
        const one = (id) => {
          const root = document.getElementById(id)
          const header = root.querySelector(':scope > .kxed-section-header')
          const heading = box(header.querySelector('h2'))
          const toggle = root.querySelector('.kxed-toggle')
          const body = root.querySelector(':scope > .kxed-section-body')
          return {
            headerHeight: box(header).height,
            rootHeight: box(root).height,
            // 开关与标题垂直居中，并靠标题栏行尾。
            centerDelta: toggle ? Math.abs((box(toggle).top + box(toggle).bottom) / 2 - (heading.top + heading.bottom) / 2) : 0,
            gap: toggle ? box(toggle).left - heading.right : 0,
            endGap: toggle ? box(header).right - parseFloat(getComputedStyle(header).paddingRight) - box(toggle.closest('.kxed-section-suffix')).right : 0,
            inside: toggle ? box(toggle).right <= box(header).right - 1 : true,
            overflow: root.scrollWidth - root.clientWidth,
            bodyShown: body.checkVisibility(),
            toggleName: toggle ? toggle.labels[0]?.textContent : null,
          }
        }
        return { plain: one('plain'), sms: one('sms'), long: one('long'), page: document.documentElement.scrollWidth - innerWidth }
      })
    const check = async (label) => {
      const got = await read()
      const dump = `${label}: ${JSON.stringify(got)}`
      for (const id of ['sms', 'long']) {
        assert.ok(got[id].centerDelta <= 1, `${id} toggle is vertically centred on the heading; ${dump}`)
        assert.ok(got[id].inside && got[id].overflow <= 0, `${id} keeps the toggle inside the title bar; ${dump}`)
        assert.ok(got[id].gap >= 8 && Math.abs(got[id].endGap) <= 0.5, `${id} toggle sits at the end of the title bar; ${dump}`)
      }
      assert.ok(got.page <= 0, `no horizontal page scroll; ${dump}`)
      return { got, dump }
    }

    const closed = await check('closed')
    // 开关不撑高标题栏；收起时根只剩标题栏和上下两条边框，没有正文的内边距和分隔线。
    assert.ok(Math.abs(closed.got.sms.headerHeight - closed.got.plain.headerHeight) <= 0.5, closed.dump)
    assert.ok(Math.abs(closed.got.sms.rootHeight - closed.got.sms.headerHeight - 2) <= 0.5, closed.dump)
    assert.equal(closed.got.sms.bodyShown, false, closed.dump)
    assert.equal(closed.got.sms.toggleName, 'Enable SMS code', closed.dump)

    await opened.page.click('#sms_enabled')
    await opened.page.waitForSelector('#sms_name', { state: 'visible' })
    const open = await check('open')
    assert.equal(open.got.sms.bodyShown, true, open.dump)
    assert.equal(open.got.long.bodyShown, false, 'the other section keeps its own state')

    await opened.page.click('#sms_enabled')
    await opened.page.waitForSelector('#sms_name', { state: 'hidden' })
    assert.equal((await read()).sms.bodyShown, false)

    await opened.page.evaluate(() => (document.getElementById('host').style.width = '358px'))
    await opened.page.setViewportSize({ width: 390, height: 800 })
    await check('390px')
    assert.deepEqual(await opened.failures(), [])
  } finally {
    await opened.close()
  }
})
