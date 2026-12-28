import type { KxedPlugin } from '#runtime/behavior/contract'
import { formatFullDateTime, normalizeTimeZone } from '#components/time-display'

const TZ_CLOCK = 'data-kxed-tz-clock'
const TZ_CLOCK_SELECTOR = `time[${TZ_CLOCK}]`
const TZ_ATTR = 'data-kxed-timezone'
const TZ_LOCAL_ROW = '[data-kxed-tz-local]'
const TZ_LOCAL_NAME = '[data-kxed-tz-local-name]'
const TZ_LOCAL_CLOCK = '[data-kxed-tz-local-clock]'
const TZ_DUAL_ATTR = 'data-kxed-tz-dual'

// 驱动顶栏时区切换器的每秒实时时钟与跨时区双行对照。
export const timezoneClockPlugin: KxedPlugin = {
  name: 'kxed:timezone-clock',
  setup(kxed) {
    const dispose = kxed.hook('morph.updated', () => updateTimezoneClocks(document))
    updateTimezoneClocks(document)
    const timer = typeof setInterval === 'function' ? setInterval(() => updateTimezoneClocks(document), 1000) : null
    return () => {
      dispose()
      if (timer !== null) clearInterval(timer)
    }
  },
}

function detectBrowserTimeZone(override?: string): string | undefined {
  if (override !== undefined) return normalizeTimeZone(override)
  try {
    return normalizeTimeZone(Intl.DateTimeFormat().resolvedOptions().timeZone)
  } catch {
    return undefined
  }
}

function resolveLocalZoneLabel(root: Element | null, localTz: string): string {
  if (root) {
    for (const opt of root.querySelectorAll<HTMLElement>('[data-kxed-timezone-option]')) {
      const iana = normalizeTimeZone(opt.getAttribute('data-kxed-timezone-option') ?? '')
      if (iana && iana === localTz) {
        const label = (opt.querySelector('.kxed-menu-label')?.textContent ?? opt.textContent ?? '').trim()
        if (label) return label
      }
    }
  }
  return localTz
}

export function updateTimezoneClocks(scope: ParentNode = document, nowMs = Date.now(), browserTimeZone?: string) {
  if (!scope || typeof scope.querySelectorAll !== 'function') return
  const clocks = [...scope.querySelectorAll<HTMLTimeElement>(TZ_CLOCK_SELECTOR)]
  if (typeof HTMLTimeElement !== 'undefined' && scope instanceof HTMLTimeElement && scope.matches(TZ_CLOCK_SELECTOR)) {
    clocks.push(scope)
  }
  if (clocks.length === 0) return

  const instant = new Date(nowMs)
  if (Number.isNaN(instant.getTime())) return
  const locale = typeof document !== 'undefined' ? document.documentElement?.lang || '' : ''
  const localTz = detectBrowserTimeZone(browserTimeZone)

  for (const clock of clocks) {
    const selectedTz = normalizeTimeZone(clock.getAttribute(TZ_ATTR) ?? undefined)
    const primaryText = formatFullDateTime(instant, locale, selectedTz)
    if (clock.textContent !== primaryText) clock.textContent = primaryText

    const trigger = typeof clock.closest === 'function' ? clock.closest('.kxed-timezone-switch-trigger') : null
    const localRow = trigger?.querySelector<HTMLElement>(TZ_LOCAL_ROW) ?? null
    if (!trigger || !localRow) continue

    const isDifferent = Boolean(selectedTz && localTz && selectedTz !== localTz)
    if (!isDifferent) {
      localRow.hidden = true
      trigger.removeAttribute(TZ_DUAL_ATTR)
      continue
    }

    localRow.hidden = false
    trigger.setAttribute(TZ_DUAL_ATTR, 'true')
    const root = typeof trigger.closest === 'function' ? trigger.closest('.kxed-timezone-switch') : null
    const localLabel = resolveLocalZoneLabel(root, localTz!)
    const localNameEl = localRow.querySelector<HTMLElement>(TZ_LOCAL_NAME)
    if (localNameEl && localNameEl.textContent !== localLabel) localNameEl.textContent = localLabel
    const localClockEl = localRow.querySelector<HTMLElement>(TZ_LOCAL_CLOCK)
    const localText = formatFullDateTime(instant, locale, localTz)
    if (localClockEl && localClockEl.textContent !== localText) localClockEl.textContent = localText
  }
}
