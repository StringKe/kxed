import type { KxedHooks } from '../extensions/hooks'

// 属性名与 storage key 必须与 sdui 的 ThemeMode::ATTRIBUTE / STORAGE_KEY 逐字一致：
// <head> 里同步加载的 assets/theme.js 先写属性避免首屏闪烁，runtime 加载后接管切换、持久化与跟随系统。
export const THEME_ATTRIBUTE = 'data-kxed-theme'
export const THEME_STORAGE_KEY = 'kxed-theme'

export type KxedThemeMode = 'system' | 'light' | 'dark'
export type KxedThemeScheme = 'light' | 'dark'

const DARK_QUERY = '(prefers-color-scheme: dark)'

const TRANSITION_GUARD_ATTRIBUTE = 'data-kxed-disable-transition'
const TRANSITION_GUARD_MS = 10
let transitionGuardTimer = -1

// 悬停用的颜色 transition 会在换配色时跟着过渡、闪出中间色；切换期间注入 transition: none 再移除，同 Mantine 9.9.1 的 disableTransition。
// nonce 取自 <meta name="csp-nonce">：当前 style-src 放行 'unsafe-inline' 不需要它，收紧到 nonce 时由服务端输出该 meta。
// 已知限制：依赖样式重算先于 10ms 定时器（实测余量约 1.5ms），更慢的环境若闪色，移除前读一次 getComputedStyle 强制重算。
export function withoutTransitions() {
  const style = document.createElement('style')
  style.setAttribute(TRANSITION_GUARD_ATTRIBUTE, 'true')
  style.textContent = '*, *::before, *::after {transition: none !important;}'
  const nonce = document.querySelector?.('meta[name="csp-nonce"]')?.getAttribute('content')
  if (nonce) style.setAttribute('nonce', nonce)
  document.head.appendChild(style)
  window.clearTimeout(transitionGuardTimer)
  transitionGuardTimer = window.setTimeout(() => {
    document.querySelectorAll(`[${TRANSITION_GUARD_ATTRIBUTE}]`).forEach((element) => element.remove())
  }, TRANSITION_GUARD_MS)
}

// 页面与 Alpine 拿到的窄面。只有读当前档、读生效配色与两个切换入口，start/stop 属于 runtime 生命周期，不交给页面脚本。
export interface KxedThemeControl {
  readonly mode: KxedThemeMode
  readonly resolved: KxedThemeScheme
  set(mode: string): KxedThemeMode
  toggle(): KxedThemeMode
}

// 未知取值退回 system，与 ThemeMode::parse 的行为一致：偏好读坏不该让页面失去配色。
export function parseThemeMode(value: unknown): KxedThemeMode {
  return value === 'light' || value === 'dark' ? value : 'system'
}

export class KxedTheme {
  private preference: KxedThemeMode = 'system'
  private query: MediaQueryList | null = null
  private readonly onQueryChange = () => this.systemChanged()
  readonly control: KxedThemeControl = themeControl(this)

  constructor(private readonly hooks: KxedHooks) {}

  get mode(): KxedThemeMode {
    return this.preference
  }

  // system 档的生效配色来自媒体查询，另外两档是显式覆盖，直接返回自身。
  get resolved(): KxedThemeScheme {
    if (this.preference !== 'system') return this.preference
    return this.query && this.query.matches ? 'dark' : 'light'
  }

  start() {
    this.preference = parseThemeMode(this.stored())
    this.watch()
    this.apply(false)
  }

  stop() {
    if (this.query && typeof this.query.removeEventListener === 'function') this.query.removeEventListener('change', this.onQueryChange)
    this.query = null
  }

  set(mode: string): KxedThemeMode {
    const next = parseThemeMode(mode)
    const changed = next !== this.preference
    this.preference = next
    this.persist(next)
    if (changed) this.apply()
    return next
  }

  // 从 system 档切换时按当前生效配色取反，用户看到的永远是「和眼前相反的那一档」。
  toggle(): KxedThemeMode {
    return this.set(this.resolved === 'dark' ? 'light' : 'dark')
  }

  private watch() {
    // matchMedia 在非浏览器宿主与测试替身里可能缺席，按能力探测；缺席时跟随档退化为浅色。
    const query = typeof window.matchMedia === 'function' ? window.matchMedia(DARK_QUERY) : null
    if (!query) return
    this.query = query
    if (typeof query.addEventListener === 'function') query.addEventListener('change', this.onQueryChange)
  }

  // 系统配色变化只影响 system 档：light 与 dark 是用户显式覆盖，不该被系统改写。
  private systemChanged() {
    if (this.preference !== 'system') return
    this.apply()
  }

  // 启动时只是把首屏脚本已设的属性对齐，没有可见的配色变化，不需要压制过渡。
  private apply(animated = true) {
    if (animated) withoutTransitions()
    const root = document.documentElement
    if (root) root.setAttribute(THEME_ATTRIBUTE, this.preference)
    this.hooks.emit('theme.changed', { mode: this.preference, resolved: this.resolved })
  }

  // localStorage 在隐私模式与沙箱 iframe 里访问即抛。配色是纯 UI 偏好，存储不可用时只放弃持久化，不能让 runtime 起不来。
  private stored(): string | null {
    try {
      return window.localStorage ? window.localStorage.getItem(THEME_STORAGE_KEY) : null
    } catch {
      return null
    }
  }

  private persist(mode: KxedThemeMode) {
    try {
      if (window.localStorage) window.localStorage.setItem(THEME_STORAGE_KEY, mode)
    } catch {
      // 存不下时当前页仍然按用户选择渲染，只是刷新后回到跟随系统。
    }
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
