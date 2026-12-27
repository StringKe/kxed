// RangePicker 与日期区间筛选的区间月历绘制：纯前端翻月、区间高亮、唯一 Tab 停靠点与触发按钮里的起止文字。
const DEFAULT_MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December']

export function shiftYearMonth(ym: string, delta: number): { year: number; month: number; key: string } {
  const [rawY, rawM] = ym.split('-').map(Number)
  const baseYear = Number.isInteger(rawY) && rawY >= 1 && rawY <= 9999 ? rawY : new Date().getUTCFullYear()
  const baseMonth = Number.isInteger(rawM) && rawM >= 1 && rawM <= 12 ? rawM : new Date().getUTCMonth() + 1
  const ordinal = Math.max(12, Math.min(9999 * 12 + 11, baseYear * 12 + (baseMonth - 1) + delta))
  const year = Math.floor(ordinal / 12)
  const month = (ordinal % 12) + 1
  return { year, month, key: `${String(year).padStart(4, '0')}-${String(month).padStart(2, '0')}` }
}

// 与服务端同一网格：首尾用相邻月份的日期补满整周，超出 1..=9999 年的格子为 null。
export function monthDays(year: number, month: number, firstColumn = 1): Array<string | null> {
  // setUTCFullYear 不把 0..99 当成 1900 年代。
  const at = (day: number) => {
    const date = new Date(0)
    date.setUTCFullYear(year, month - 1, day)
    return date
  }
  const total = new Date(at(1).setUTCMonth(month, 0)).getUTCDate()
  const lead = (at(1).getUTCDay() + 7 - (firstColumn % 7)) % 7
  return Array.from({ length: Math.ceil((lead + total) / 7) * 7 }, (_, cell) => {
    const date = at(cell - lead + 1)
    const full = date.getUTCFullYear()
    return full >= 1 && full <= 9999 ? date.toISOString().slice(0, 10) : null
  })
}

function isWeekend(iso: string): boolean {
  return new Date(`${iso}T00:00:00Z`).getUTCDay() % 6 === 0
}

function parseMonthNames(root: HTMLElement): string[] {
  try {
    const parsed = JSON.parse(root.dataset.kxedRangeMonths || '[]')
    if (Array.isArray(parsed) && parsed.length === 12) return parsed.map(String)
  } catch {
    // 缺省或格式非法时回退到英文月份名。
  }
  return DEFAULT_MONTHS
}

// 今天按日历面板声明的查看者时区算；面板之外没有声明，按浏览器本地时区，与页面上其他时间的换算一致。
export function calendarToday(scope: ParentNode): string {
  const own = typeof Element !== 'undefined' && scope instanceof Element && scope.matches('[data-kxed-today-zone]')
  const zone = ((own ? scope : scope.querySelector('[data-kxed-today-zone]')) as HTMLElement | null)?.dataset.kxedTodayZone
  return new Intl.DateTimeFormat('en-CA', { timeZone: zone, year: 'numeric', month: '2-digit', day: '2-digit' }).format(new Date())
}

// 服务端只能按 UTC 或面板时区标今天：首屏与每次 morph 之后按 calendarToday 改标，没有已选日时 Tab 停靠点随之移到今天。
export function markToday(scope: ParentNode) {
  for (const calendar of Array.from(scope.querySelectorAll<HTMLElement>('.kxed-calendar'))) {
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

function paintDayButton(button: HTMLButtonElement, iso: string, start: string, end: string, min: string, max: string, locked: boolean, today: string) {
  const isStart = Boolean(start) && iso === start
  const isEnd = Boolean(end) && iso === end
  const inRange = Boolean(start && end) && iso > start && iso < end
  const blocked = locked || (Boolean(min) && iso < min) || (Boolean(max) && iso > max)
  button.disabled = blocked
  button.setAttribute('aria-selected', isStart || isEnd ? 'true' : 'false')
  if (isStart && isEnd) button.dataset.kxedRangeEdge = 'both'
  else if (isStart) button.dataset.kxedRangeEdge = 'start'
  else if (isEnd) button.dataset.kxedRangeEdge = 'end'
  else delete button.dataset.kxedRangeEdge
  if (inRange) button.dataset.kxedInRange = 'true'
  else delete button.dataset.kxedInRange
  if (iso === today) button.dataset.today = 'true'
  else delete button.dataset.today
}

export function refreshHighlights(root: HTMLElement, start: string, end: string, locked: boolean) {
  const min = root.dataset.kxedRangeMin || ''
  const max = root.dataset.kxedRangeMax || ''
  const today = calendarToday(root)
  for (const button of Array.from(root.querySelectorAll<HTMLButtonElement>('button[data-kxed-range-date]'))) {
    const iso = button.dataset.kxedRangeDate || ''
    if (iso) paintDayButton(button, iso, start, end, min, max, locked, today)
  }
}

// 与服务端同一规则的唯一 Tab 停靠点：已选的一端、今天、第一个可用日。
function roveRange(root: HTMLElement) {
  const cells = Array.from(root.querySelectorAll<HTMLButtonElement>('button[data-kxed-range-date]'))
  const enabled = cells.filter((cell) => !cell.disabled && !cell.dataset.kxedOutside)
  const today = calendarToday(root)
  const stop = enabled.find((cell) => cell.getAttribute('aria-selected') === 'true') ?? enabled.find((cell) => cell.dataset.kxedRangeDate === today) ?? enabled[0]
  for (const cell of cells) cell.tabIndex = cell === stop ? 0 : -1
}

// 触发按钮里的起止文字：空的一端显示它的占位。
function paintRangeText(root: HTMLElement, start: string, end: string) {
  for (const [role, value] of [
    ['start', start],
    ['end', end],
  ] as const) {
    const text = root.querySelector<HTMLElement>(`[data-kxed-range-text="${role}"]`)
    if (!text) continue
    text.textContent = value || text.dataset.kxedPlaceholder || ''
    text.classList.toggle('kxed-date-input-placeholder', !value)
  }
}

export function settleRange(root: HTMLElement, start: string, end: string) {
  paintRangeText(root, start, end)
  roveRange(root)
}

export function renderMonth(root: HTMLElement, ym: string, start: string, end: string, locked: boolean) {
  const { year, month, key } = shiftYearMonth(ym, 0)
  root.dataset.kxedRangeMonth = key
  const titleText = `${parseMonthNames(root)[month - 1]} ${year}`
  const title = root.querySelector<HTMLElement>('[data-kxed-range-title]')
  if (title) title.textContent = titleText
  const grid = root.querySelector<HTMLElement>('.kxed-calendar-grid')
  if (grid) grid.setAttribute('aria-label', titleText)
  const body = root.querySelector<HTMLElement>('[data-kxed-range-body]')
  if (!body || typeof document === 'undefined') return
  const firstColumn = Number(root.dataset.kxedFirstDay || '1') || 1
  const min = root.dataset.kxedRangeMin || ''
  const max = root.dataset.kxedRangeMax || ''
  const cells = monthDays(year, month, firstColumn)
  const today = calendarToday(root)
  body.textContent = ''
  for (let rowStart = 0; rowStart < cells.length; rowStart += 7) {
    const tr = document.createElement('tr')
    for (let offset = 0; offset < 7; offset += 1) {
      const td = document.createElement('td')
      td.className = 'kxed-calendar-cell'
      const iso = cells[rowStart + offset]
      if (iso) {
        const button = document.createElement('button')
        button.type = 'button'
        button.className = 'kxed-calendar-day'
        button.dataset.kxedRangeDate = iso
        button.dataset.kxedDay = iso
        if (isWeekend(iso)) button.dataset.weekend = 'true'
        if (!iso.startsWith(key)) button.dataset.kxedOutside = 'true'
        button.textContent = String(Number(iso.slice(8, 10)))
        paintDayButton(button, iso, start, end, min, max, locked, today)
        td.append(button)
      }
      tr.append(td)
    }
    body.append(tr)
  }
  roveRange(root)
}
