import type { KxedThemeControl, KxedThemeMode, KxedThemeScheme } from './contract'
import type { KxedHooks } from './hooks'

// 属性名与 storage key 必须与 sdui 的 ThemeMode::ATTRIBUTE / STORAGE_KEY 逐字一致：
// <head> 里同步加载的 assets/theme.js（entries/theme.ts）先写属性避免首屏闪烁，runtime 加载后接管切换、持久化与跟随系统。
export const THEME_ATTRIBUTE = 'data-kxed-theme'
export const THEME_STORAGE_KEY = 'kxed-theme'
// 服务端声明的默认配色，只有 light 与 dark；默认跟随系统时不输出。
export const DEFAULT_THEME_ATTRIBUTE = 'data-kxed-default-theme'

const DARK_QUERY = '(prefers-color-scheme: dark)'

// motion.css 在这个属性出现时停掉全部过渡：悬停用的颜色 transition 会在换配色时跟着过渡、闪出中间色。
const SWITCHING_ATTRIBUTE = 'data-kxed-theme-switching'

function withoutTransitions(root: HTMLElement, change: () => void) {
  root.setAttribute(SWITCHING_ATTRIBUTE, '')
  change()
  // 读一次计算值，让新配色在过渡停用时就算完；不读的话加上与移除属性合进同一次重算，过渡照样启动。
  getComputedStyle(root).getPropertyValue('color')
  root.removeAttribute(SWITCHING_ATTRIBUTE)
}

// 未知取值退回 system，与 ThemeMode::parse 的行为一致：偏好读坏不该让页面失去配色。
export function parseThemeMode(value: unknown): KxedThemeMode {
  return value === 'light' || value === 'dark' ? value : 'system'
}

// localStorage 在隐私模式与沙箱 iframe 里访问即抛。配色是纯 UI 偏好，存储不可用时只放弃持久化，不能让 runtime 起不来。
function stored(): string | null {
  try {
    return window.localStorage ? window.localStorage.getItem(THEME_STORAGE_KEY) : null
  } catch {
    return null
  }
}

// 从没选过或存储不可用时用服务端声明的默认配色，没有声明就跟随系统。首屏脚本与 runtime 都经这里取值，否则后者会盖掉前者。
export function preferredThemeMode(): KxedThemeMode {
  return parseThemeMode(stored() ?? document.documentElement?.getAttribute(DEFAULT_THEME_ATTRIBUTE))
}

function persist(mode: KxedThemeMode) {
  try {
    if (window.localStorage) window.localStorage.setItem(THEME_STORAGE_KEY, mode)
  } catch {
    // 存不下时当前页仍然按用户选择渲染，只是刷新后回到默认配色。
  }
}

export class KxedTheme {
  readonly #hooks: KxedHooks
  #preference: KxedThemeMode = 'system'
  #query: MediaQueryList | null = null
  #lifetime?: AbortController
  readonly control: KxedThemeControl = themeControl(this)

  constructor(hooks: KxedHooks) {
    this.#hooks = hooks
  }

  // 系统配色变化只影响 system 档：light 与 dark 是用户显式覆盖，不该被系统改写。
  readonly #onQueryChange = () => {
    if (this.#preference === 'system') this.#apply()
  }

  #watch() {
    // matchMedia 在非浏览器宿主与测试替身里可能缺席，按能力探测；缺席时跟随档退化为浅色。
    const query = typeof window.matchMedia === 'function' ? window.matchMedia(DARK_QUERY) : null
    if (!query) return
    this.#query = query
    this.#lifetime = new AbortController()
    if (typeof query.addEventListener === 'function') query.addEventListener('change', this.#onQueryChange, { signal: this.#lifetime.signal })
  }

  // 启动时只是把首屏脚本已设的属性对齐，没有可见的配色变化，不需要压制过渡。
  #apply(animated = true) {
    const root = document.documentElement
    const write = () => root.setAttribute(THEME_ATTRIBUTE, this.#preference)
    if (root && animated) withoutTransitions(root, write)
    else if (root) write()
    this.#hooks.emit('theme.changed', { mode: this.#preference, resolved: this.resolved })
  }

  get mode(): KxedThemeMode {
    return this.#preference
  }

  // system 档的生效配色来自媒体查询，另外两档是显式覆盖，直接返回自身。
  get resolved(): KxedThemeScheme {
    if (this.#preference !== 'system') return this.#preference
    return this.#query?.matches ? 'dark' : 'light'
  }

  start() {
    this.#preference = preferredThemeMode()
    this.#watch()
    this.#apply(false)
  }

  stop() {
    this.#lifetime?.abort()
    this.#query = null
  }

  set(mode: string): KxedThemeMode {
    const next = parseThemeMode(mode)
    const changed = next !== this.#preference
    this.#preference = next
    persist(next)
    if (changed) this.#apply()
    return next
  }

  // 从 system 档切换时按当前生效配色取反，用户看到的永远是「和眼前相反的那一档」。
  toggle(): KxedThemeMode {
    return this.set(this.resolved === 'dark' ? 'light' : 'dark')
  }
}

// getter 转发而不是取值快照，因此 Alpine 表达式与 window.$kxed.theme 读到的永远是当前值。
function themeControl(theme: KxedTheme): KxedThemeControl {
  return Object.freeze({
    get mode() {
      return theme.mode
    },
    get resolved() {
      return theme.resolved
    },
    set: (mode: string) => theme.set(mode),
    toggle: () => theme.toggle(),
  })
}
