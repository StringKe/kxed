import { expect, it } from 'vite-plus/test'
import { KxedTheme, THEME_ATTRIBUTE, THEME_STORAGE_KEY } from '../theme'
import { KxedHooks } from '../hooks'

function boot({ stored = null, prefersDark = false, storage = true } = {}) {
  const attributes = new Map()
  const values = new Map()
  if (stored !== null) values.set(THEME_STORAGE_KEY, stored)
  const changeListeners = new Set()
  const events = []
  const query = {
    matches: prefersDark,
    addEventListener(name, handler, { signal }) {
      if (name !== 'change') return
      changeListeners.add(handler)
      signal.addEventListener('abort', () => changeListeners.delete(handler))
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
  globalThis.getComputedStyle = () => ({ getPropertyValue: () => '' })
  globalThis.document = {
    documentElement: {
      getAttribute: (name) => attributes.get(name) ?? null,
      setAttribute: (name, value) => attributes.set(name, value),
      removeAttribute: (name) => attributes.delete(name),
    },
  }
  globalThis.window = {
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
  return { attribute: () => attributes.get(THEME_ATTRIBUTE), stored: () => values.get(THEME_STORAGE_KEY), themed, flipSystem, changeListeners, values }
}

it('用户选定档位之前，主题跟随系统配色查询', () => {
  const browser = boot({ prefersDark: true })
  const theme = new KxedTheme(new KxedHooks())
  theme.start()

  expect(theme.mode).toBe('system')
  expect(theme.resolved).toBe('dark')
  expect(browser.attribute()).toBe('system')
  expect(browser.themed().at(-1).detail).toStrictEqual({ mode: 'system', resolved: 'dark' })

  // 系统换成浅色时跟随档必须实时跟上，属性不变但生效配色与广播的 resolved 要改。
  browser.flipSystem(false)
  expect(theme.resolved).toBe('light')
  expect(browser.themed().at(-1).detail).toStrictEqual({ mode: 'system', resolved: 'light' })

  expect(theme.toggle()).toBe('dark')
  expect(browser.attribute()).toBe('dark')
  expect(browser.stored()).toBe('dark')
  expect(theme.resolved).toBe('dark')
})

it('显式档位不受系统配色变化影响，未知的存储值回到 system', () => {
  const browser = boot({ stored: 'light', prefersDark: true })
  const theme = new KxedTheme(new KxedHooks())
  theme.start()

  expect(theme.mode).toBe('light')
  expect(theme.resolved).toBe('light')
  expect(browser.attribute()).toBe('light')

  const before = browser.themed().length
  browser.flipSystem(false)
  expect(browser.attribute()).toBe('light')
  expect(browser.themed().length).toBe(before)

  expect(theme.set('nonsense')).toBe('system')
  expect(browser.attribute()).toBe('system')
  expect(browser.stored()).toBe('system')

  theme.stop()
  browser.flipSystem(true)
  expect(theme.resolved).toBe('light')
  expect(browser.changeListeners.size).toBe(0)
})

it('存储读写失败时启动不中断，主题控件照常生效', () => {
  const browser = boot({ storage: false })
  const theme = new KxedTheme(new KxedHooks())
  theme.start()
  expect(theme.mode).toBe('system')
  expect(browser.attribute()).toBe('system')

  const control = theme.control
  expect(control.set('dark')).toBe('dark')
  expect(control.mode).toBe('dark')
  expect(control.resolved).toBe('dark')
  expect(browser.attribute()).toBe('dark')
  expect(browser.values.has(THEME_STORAGE_KEY)).toBe(false)
  expect(control.toggle()).toBe('light')
  expect(control.resolved).toBe('light')
})
