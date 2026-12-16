import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { KxedTheme, THEME_ATTRIBUTE, THEME_STORAGE_KEY } from '../dom/theme.ts'
import { KxedHooks } from '../extensions/hooks.ts'

function boot({ stored = null, prefersDark = false, storage = true, nonce = null } = {}) {
  const attributes = new Map()
  const values = new Map()
  if (stored !== null) values.set(THEME_STORAGE_KEY, stored)
  const changeListeners = new Set()
  const events = []
  const query = {
    matches: prefersDark,
    addEventListener(name, handler) {
      if (name === 'change') changeListeners.add(handler)
    },
    removeEventListener(name, handler) {
      if (name === 'change') changeListeners.delete(handler)
    },
  }
  const localStorage = {
    getItem(key) {
      if (!storage) throw new Error('storage denied')
      return values.has(key) ? values.get(key) : null
    },
    setItem(key, value) {
      if (!storage) throw new Error('storage denied')
      values.set(key, value)
    },
  }
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  const styles = []
  const timers = []
  const meta = nonce === null ? null : { getAttribute: (name) => (name === 'content' ? nonce : null) }
  globalThis.document = {
    documentElement: {
      setAttribute(name, value) {
        attributes.set(name, value)
      },
    },
    head: {
      appendChild(style) {
        styles.push(style)
      },
    },
    createElement: () => {
      const attrs = new Map()
      return {
        textContent: '',
        attrs,
        setAttribute: (name, value) => attrs.set(name, value),
        remove() {
          styles.splice(styles.indexOf(this), 1)
        },
      }
    },
    querySelector: (selector) => (selector === 'meta[name="csp-nonce"]' ? meta : null),
    querySelectorAll: () => [...styles],
  }
  globalThis.window = {
    setTimeout: (fn) => timers.push(fn),
    clearTimeout() {},
    localStorage,
    matchMedia: () => query,
    dispatchEvent(event) {
      events.push(event)
      return true
    },
  }
  const themed = () => events.filter((event) => event.type === 'kxed:theme.changed')
  const flipSystem = (dark) => {
    query.matches = dark
    for (const handler of changeListeners) handler({ matches: dark })
  }
  return { styles, timers, attribute: () => attributes.get(THEME_ATTRIBUTE), stored: () => values.get(THEME_STORAGE_KEY), themed, flipSystem, changeListeners, values }
}

test('theme follows the system query until the user picks a mode', () => {
  const browser = boot({ prefersDark: true })
  const theme = new KxedTheme(new KxedHooks())
  theme.start()

  assert.equal(theme.mode, 'system')
  assert.equal(theme.resolved, 'dark')
  assert.equal(browser.attribute(), 'system')
  assert.deepEqual(browser.themed().at(-1).detail, { mode: 'system', resolved: 'dark' })

  // 系统换成浅色时跟随档必须实时跟上，属性不变但生效配色与广播的 resolved 要改。
  browser.flipSystem(false)
  assert.equal(theme.resolved, 'light')
  assert.deepEqual(browser.themed().at(-1).detail, { mode: 'system', resolved: 'light' })

  assert.equal(theme.toggle(), 'dark')
  assert.equal(browser.attribute(), 'dark')
  assert.equal(browser.stored(), 'dark')
  assert.equal(theme.resolved, 'dark')
})

test('explicit modes survive system changes and unknown stored values', () => {
  const browser = boot({ stored: 'light', prefersDark: true })
  const theme = new KxedTheme(new KxedHooks())
  theme.start()

  assert.equal(theme.mode, 'light')
  assert.equal(theme.resolved, 'light')
  assert.equal(browser.attribute(), 'light')

  const before = browser.themed().length
  browser.flipSystem(false)
  assert.equal(browser.attribute(), 'light')
  assert.equal(browser.themed().length, before)

  assert.equal(theme.set('nonsense'), 'system')
  assert.equal(browser.attribute(), 'system')
  assert.equal(browser.stored(), 'system')

  theme.stop()
  browser.flipSystem(true)
  assert.equal(theme.resolved, 'light')
  assert.equal(browser.changeListeners.size, 0)
})

test('theme control stays live and storage failures never break startup', () => {
  const browser = boot({ storage: false })
  const theme = new KxedTheme(new KxedHooks())
  theme.start()
  assert.equal(theme.mode, 'system')
  assert.equal(browser.attribute(), 'system')

  const control = theme.control
  assert.equal(control.set('dark'), 'dark')
  assert.equal(control.mode, 'dark')
  assert.equal(control.resolved, 'dark')
  assert.equal(browser.attribute(), 'dark')
  assert.equal(browser.values.has(THEME_STORAGE_KEY), false)
  assert.equal(control.toggle(), 'light')
  assert.equal(control.resolved, 'light')
})

test('switching injects a transition guard with the nonce and removes it afterwards', () => {
  const browser = boot({ nonce: 'abc123' })
  const theme = new KxedTheme(new KxedHooks())
  theme.start()
  assert.equal(browser.styles.length, 0)

  theme.set('dark')
  assert.equal(browser.styles.length, 1)
  assert.match(browser.styles[0].textContent, /transition:\s*none\s*!important/)
  assert.equal(browser.styles[0].attrs.get('nonce'), 'abc123')

  browser.timers.at(-1)()
  assert.equal(browser.styles.length, 0)

  browser.flipSystem(true)
  theme.set('system')
  assert.equal(browser.styles.length, 1)
  browser.flipSystem(false)
  assert.equal(browser.styles.length, 2)
})
