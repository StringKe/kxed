import type { KxedPlugin } from '#runtime/behavior/contract'

// 今天按日历面板声明的查看者时区算；面板之外没有声明，按浏览器本地时区，与页面上其他时间的换算一致。
export function calendarToday(scope: ParentNode): string {
  const own = typeof Element !== 'undefined' && scope instanceof Element && scope.matches('[data-kxed-today-zone]')
  const zone = ((own ? scope : scope.querySelector('[data-kxed-today-zone]')) as HTMLElement | null)?.dataset.kxedTodayZone
  return new Intl.DateTimeFormat('en-CA', { timeZone: zone, year: 'numeric', month: '2-digit', day: '2-digit' }).format(new Date())
}

// 服务端只能按 UTC 或面板时区标今天：首屏与每次 morph 之后按 calendarToday 改标，没有已选日时 Tab 停靠点随之移到今天。
function markToday() {
  for (const calendar of Array.from(document.querySelectorAll<HTMLElement>('.kxed-calendar'))) {
    const today = calendarToday(calendar)
    const days = Array.from(calendar.querySelectorAll<HTMLButtonElement>('.kxed-calendar-day[data-kxed-day]'))
    for (const day of days) {
      if (day.dataset.kxedDay === today) day.dataset.today = 'true'
      else delete day.dataset.today
    }
    const target = days.find((day) => day.dataset.kxedDay === today && !day.disabled && !day.dataset.kxedOutside)
    if (!target || days.some((day) => day.getAttribute('aria-selected') === 'true')) continue
    for (const day of days) day.tabIndex = day === target ? 0 : -1
  }
}

export const calendarTodayPlugin: KxedPlugin = {
  name: 'kxed:calendar-today',
  setup(kxed) {
    markToday()
    return kxed.hook('morph.updated', markToday)
  },
}
