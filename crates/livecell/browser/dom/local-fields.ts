// 读取服务端下发的 `<script type="application/json" data-livecell-local>` 清单，判断字段点选是否可纯本地完成。

let cachedScript: Element | null = null
let cachedText: string | null = null
let cachedPaths = new Set<string>()

function readLocalPaths(anchor: Element | null): Set<string> {
  const root = anchor?.closest?.('[data-livecell-page]') ?? (typeof document !== 'undefined' ? document.querySelector?.('[data-livecell-page]') : null)
  const script = root?.querySelector?.('script[type="application/json"][data-livecell-local]') ?? null
  if (!script) {
    cachedScript = null
    cachedText = null
    cachedPaths = new Set()
    return cachedPaths
  }
  const text = script.textContent ?? ''
  if (script === cachedScript && text === cachedText) return cachedPaths
  cachedScript = script
  cachedText = text
  try {
    const parsed: unknown = JSON.parse(text)
    cachedPaths = Array.isArray(parsed) ? new Set(parsed.filter((item): item is string => typeof item === 'string')) : new Set()
  } catch {
    cachedPaths = new Set()
  }
  return cachedPaths
}

export function isLocalChoiceField(anchor: Element | null, path: string): boolean {
  if (!path) return false
  return readLocalPaths(anchor).has(path)
}

export function hideClosingToast(action: HTMLElement, target: string) {
  if (target !== '$notifications.close') return
  const toast = action.closest<HTMLElement>('[data-notification-id]')
  if (toast) toast.hidden = true
}

export function tryLocalFieldClick(
  action: HTMLElement,
  target: string,
  params: unknown[],
  optimisticField: boolean,
  optimistic: { applyLocalField(trigger: HTMLElement, method: string, params: readonly unknown[]): { path: string; carriers: HTMLElement[] } | null } | undefined,
  note: (el: EventTarget | null) => void,
  stage: (marker: string) => void,
  prefix: string,
): boolean {
  hideClosingToast(action, target)
  const fieldPath = typeof params[0] === 'string' ? params[0] : ''
  if (!optimisticField || !fieldPath || !isLocalChoiceField(action, fieldPath)) return false
  const applied = optimistic?.applyLocalField(action, target, params)
  if (!applied) return false
  for (const carrier of applied.carriers) note(carrier)
  stage(prefix + applied.path)
  return true
}

export function parseJsonArg(value: string | undefined, fallback: unknown) {
  return value ? JSON.parse(value) : fallback
}

// 表格密度纯本地当帧切换，同时用 history.replaceState 同步网址参数（保留链接分享能力），不发服务端请求。
export function handleLocalDensityChange(target: EventTarget | null): boolean {
  const input = target as HTMLInputElement | null
  const param = input?.dataset?.kxedDensitySelect
  if (!param) return false
  const value = input.value
  const table = input.closest?.<HTMLElement>('[data-density]')
  if (table && value) table.dataset.density = value
  if (typeof window !== 'undefined' && typeof window.history?.replaceState === 'function') {
    try {
      const url = new URL(window.location.href)
      const def = input.dataset.kxedDensityDefault || ''
      if (!value || value === def) url.searchParams.delete(param)
      else url.searchParams.set(param, value)
      window.history.replaceState(window.history.state, '', url.toString())
    } catch {
      // 非标准 URL 环境下仅更新 DOM 密度
    }
  }
  return true
}
