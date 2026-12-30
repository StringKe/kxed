import { expect, it } from 'vite-plus/test'
import type { Page } from 'playwright-core'
import type { WireMessage } from '#runtime/protocol/index'
import { expectAccessible } from '#tests/axe'
import { expectReached, styles } from '#tests/real-browser'
import { useBrowser } from '#tests/within'

const within = useBrowser()
const head = styles('buttons.css', 'button-variants.css', 'color.css', 'actions.css', 'feedback.css', 'data-display.css', 'resource.css', 'notification.css')

const SHORT = 'QF6HRFSN'
const TOKEN = 'k7Qm'.repeat(16)
const LINK = `https://example.com/i/${'a1B2c3D4'.repeat(12)}`

// 与 SecretReveal 的弹窗形态输出同一结构。
const dialog = (secret: string, length: string, confirm = 'data-livecell-click="$resource.dismiss_secret"') => `
  <div class="kxed-secret-reveal-scope" data-livecell-key="secret-reveal" x-data="kxedDisclosure({openOnMount: true})">
    <div id="modal" class="kxed-modal" data-kxed-backdrop-close="false" data-kxed-escape-close="false" data-kxed-overlay-size="lg" x-show="open" x-bind:data-kxed-open="open" x-cloak
      x-transition:enter="kxed-modal-enter" x-transition:enter-start="kxed-modal-hidden" x-transition:leave="kxed-modal-leave" x-transition:leave-end="kxed-modal-hidden">
      <div class="kxed-modal-backdrop" data-kxed-backdrop-close="false"></div>
      <div id="panel" class="kxed-modal-panel kxed-secret-reveal-panel" role="dialog" aria-modal="true" aria-label="Access code" tabindex="-1" x-ref="panel" x-on:keydown.tab="trap($event)" data-kxed-secret-reveal="modal">
        <div class="kxed-alert kxed-color-warning" data-kind="warning" role="alert"><div class="kxed-alert-body"><p class="kxed-alert-title">Access code</p><p class="kxed-alert-description">Tell it to staff only.</p></div></div>
        <p class="kxed-secret-reveal-label">Open https://example.com/i on the new computer and type this code</p>
        <div class="kxed-secret-reveal-value" data-kxed-secret-length="${length}">
          <div class="kxed-code-block">
            <pre id="secret" class="kxed-code-pre" tabindex="0"><code>${secret}</code></pre>
            <button id="copy" class="kxed-action-icon kxed-color-gray kxed-button-subtle" aria-label="Copy code" data-livecell-copy="${secret}" data-kxed-copy-button="" data-kxed-size="md" type="button"><span class="kxed-button-section" aria-hidden="true"><svg viewBox="0 0 24 24" width="1em" height="1em"></svg></span></button>
          </div>
        </div>
        <div class="kxed-modal-footer"><button id="confirm" class="kxed-button kxed-color-primary kxed-button-default" type="button" ${confirm}>Copied</button></div>
      </div>
    </div>
  </div>`

const page = (reveal = '') => `<main id="page" data-livecell-page="p" data-livecell-push="none"><h1>Computers</h1>${reveal}<button id="rotate" class="kxed-button" type="button">Rotate</button><button id="other" type="button">Other</button></main>`
const render = (target: Page, reveal = '') => target.evaluate((html) => window.kxedHooks.morph('p', window.element('#page'), html), page(reveal))

const reveal = async (target: Page, html: string) => {
  await target.focus('#rotate')
  await render(target, html)
  await expectReached(target, '#modal', true)
  await expectReached(target, '', 'secret')
}

it('焦点进弹窗并圈在里面，Esc 与点遮罩都拦下，服务端撤掉后焦点还给触发键', () =>
  within(
    page(),
    async (target) => {
      await reveal(target, dialog(SHORT, 'short'))
      await expectAccessible(target, '#modal')

      const stops: string[] = []
      for (let step = 0; step < 4; step += 1) {
        await target.keyboard.press('Tab')
        stops.push(await target.evaluate(() => document.activeElement?.id ?? ''))
      }
      expect(stops).toStrictEqual(['copy', 'confirm', 'secret', 'copy'])
      await target.keyboard.press('Shift+Tab')
      await expectReached(target, '', 'secret')

      await target.keyboard.press('Escape')
      await expect.poll(() => target.getByRole('status', { name: /does not close this dialog/ }).count()).toBe(1)
      await target.mouse.click(4, 4)
      await expect.poll(() => target.locator('#modal').getAttribute('data-kxed-backdrop-blocked')).toBe('true')
      await expectReached(target, '#modal', true)

      // 同一份结果再次渲染（页面别处更新）时弹窗不重开，焦点不动。
      await target.focus('#copy')
      await render(target, dialog(SHORT, 'short'))
      await expectReached(target, '', 'copy')

      await target.focus('#confirm')
      await render(target)
      await expect.poll(() => target.locator('#modal').count()).toBe(0)
      await expectReached(target, '', 'rotate')
      expect(await target.evaluate(() => window.element('#page').closest('[inert]') === null && document.querySelector('[inert]') === null)).toBe(true)
    },
    { head },
  ))

it('没绑服务端动作时确认按钮在浏览器里收起弹窗并归还焦点', () =>
  within(
    page(),
    async (target) => {
      await reveal(target, dialog(SHORT, 'short', 'x-on:click="dismiss()"'))
      await target.click('#confirm')
      await expectReached(target, '#modal', false)
      await expectReached(target, '', 'rotate')
    },
    { head },
  ))

const actionModal = `<div data-livecell-key="action-rotate" x-data="kxedDisclosure({trigger: 'kxedActionTrigger', panel: 'kxedModalPanel'})">
  <button id="ask" type="button" x-ref="kxedActionTrigger" x-on:click="show('first')">Rotate</button>
  <div id="action" class="kxed-modal" x-show="open" x-bind:data-kxed-open="open" x-cloak x-on:kxed:message-completed.dot.window="completed($event, 'rotate')">
    <div class="kxed-modal-panel" role="dialog" aria-label="Rotate the code?" aria-modal="true" tabindex="-1" x-ref="kxedModalPanel" x-on:keydown.tab="trap($event)"><button id="submit" type="button" data-livecell-click="rotate">Rotate now</button></div>
  </div>
</div>`
const CAPS = { protocol: 1, transport: ['post'] }
const live = (inner: string, revision: number) => `<main id="lc-p" data-livecell-page="p" data-livecell-endpoint="/live" data-livecell-connection="c" data-livecell-csrf="t" data-livecell-revision="${revision}" data-livecell-push="none"><h1>Computers</h1>${inner}</main>`

it('动作自己的弹窗提交后，结果弹窗接过焦点，关掉后焦点还给打开动作弹窗的按钮', () =>
  within(
    live(actionModal, 1),
    async (target) => {
      const calls: string[] = []
      await target.route('**/live', (route) => {
        if (route.request().method() === 'GET') return route.fulfill({ json: CAPS })
        const payload: WireMessage = route.request().postDataJSON()
        calls.push(...payload.calls.map((call) => call.method))
        const html = live(calls.at(-1) === 'rotate' ? dialog(SHORT, 'short') + actionModal : actionModal, calls.length + 1)
        return route.fulfill({ json: { version: 1, page: 'p', revision: calls.length + 1, event_id: payload.event_id, returns: [], dispatches: [], assets: [], effects: [{ kind: 'morph', target: 'p', html }] } })
      })
      await target.click('#ask')
      await expectReached(target, '', 'submit')
      await target.keyboard.press('Enter')
      await expectReached(target, '#action', false)
      await expectReached(target, '', 'secret')
      await target.click('#confirm')
      await expect.poll(() => target.locator('#modal').count()).toBe(0)
      await expectReached(target, '', 'ask')
      expect(calls).toStrictEqual(['rotate', '$resource.dismiss_secret'])
    },
    { head, files: { '/live': { type: 'application/json', body: JSON.stringify(CAPS) } } },
  ))

it('整页加载就带着结果时弹窗也会打开', () =>
  within(
    page(dialog(SHORT, 'short')),
    async (target) => {
      await expectReached(target, '#modal', true)
      await expectReached(target, '', 'secret')
    },
    { head },
  ))

for (const viewport of [
  { width: 390, height: 700 },
  { width: 1280, height: 800 },
]) {
  for (const theme of ['light', 'dark']) {
    it(`宽 ${viewport.width}px ${theme}：短码用大字，长密钥折行不溢出，复制键不压字`, () =>
      within(
        page(),
        async (target) => {
          await target.evaluate((value) => document.documentElement.setAttribute('data-kxed-theme', value), theme)
          const sizes: number[] = []
          for (const [secret, length] of [
            [SHORT, 'short'],
            [TOKEN, 'long'],
            [LINK, 'long'],
          ]) {
            await reveal(target, dialog(secret, length))
            const box = await target.evaluate(() => {
              const pre = window.element('#secret')
              const text = document.createRange()
              text.selectNodeContents(window.element('#secret code').childNodes[0])
              const written = text.getBoundingClientRect()
              const panel = window.element('#panel')
              const outer = panel.getBoundingClientRect()
              const copy = window.element('#copy').getBoundingClientRect()
              return {
                size: Number.parseFloat(getComputedStyle(pre).fontSize),
                overflow: Math.max(pre.scrollWidth - pre.clientWidth, panel.scrollWidth - panel.clientWidth),
                inside: outer.left >= 0 && outer.right <= innerWidth && outer.top >= 0 && outer.bottom <= innerHeight,
                clear: written.right <= copy.left,
                centered: Math.abs(copy.top + copy.height / 2 - (pre.getBoundingClientRect().top + pre.offsetHeight / 2)) <= 1,
                lines: text.getClientRects().length,
              }
            })
            expect(box, secret).toMatchObject({ overflow: 0, inside: true, clear: true, centered: true })
            if (secret === SHORT) expect(box.lines, '短码在一行内').toBe(1)
            sizes.push(box.size)
            await expectAccessible(target, '#modal')
            await render(target)
            await expectReached(target, '', 'rotate')
          }
          expect(sizes[0]).toBeGreaterThan(sizes[1])
        },
        { head, viewport },
      ))
  }
}
