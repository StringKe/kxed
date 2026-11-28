const block = (name: string, count = 1) => `<i class="kxed-sk-block ${name}"></i>`.repeat(count)
const card = (body: string, name = '') => `<div class="kxed-sk-card ${name}" data-kxed-surface="card">${body}</div>`
const lines = (count: number) => block('kxed-sk-line', count)
const field = `<div class="kxed-sk-field">${block('kxed-sk-label')}${block('kxed-sk-input')}</div>`
const row = `<div class="kxed-sk-row">${block('kxed-sk-cell', 4)}</div>`
const buttons = (count: number) => `<div class="kxed-sk-actions">${block('kxed-sk-button', count)}</div>`
const heading = (extra = '') => `<div class="kxed-sk-head">${block('kxed-sk-title')}${extra}</div>`
const head = heading(block('kxed-sk-sub'))
const grid = (body: string) => `<div class="kxed-sk-grid">${body}</div>`
const cardTitle = (sub = false) => `<div class="kxed-sk-head">${block('kxed-sk-label kxed-sk-card-title')}${sub ? block('kxed-sk-sub') : ''}</div>`
// 页头：左边标题加说明或状态徽标，右边是操作按钮（0 个时不出），与 Fly 的列表、详情、分析页同形。
const pageHead = (left: string, buttonCount: number) => `<div class="kxed-sk-page-head">${left}${buttonCount ? buttons(buttonCount) : ''}</div>`

// 列表页：筛选卡是一行字段加操作按钮、分隔线和搜索行；表格卡是表头加数据行，勾选框与缩略图按真实列可选，页脚是分页条。树形表格这类只有搜索框的列表没有筛选卡，搜索行直接放在页头下面。
interface ListColumns {
  select: boolean
  thumb: boolean
  filters: boolean
  actions: number
  rows: number
}
const listFilters = card(`<div class="kxed-sk-filters">${field.repeat(3)}${buttons(2)}</div><div class="kxed-sk-divider"></div><div class="kxed-sk-toolbar">${block('kxed-sk-search')}${block('kxed-sk-button')}</div>`, 'kxed-sk-filter-card')
const searchBar = `<div class="kxed-sk-toolbar">${block('kxed-sk-search')}</div>`
const pager = `<div class="kxed-sk-pager">${block('kxed-sk-sub')}${block('kxed-sk-button', 3)}</div>`
function listShape({ select, thumb, filters, actions, rows }: ListColumns) {
  const lead = (select ? block('kxed-sk-check') : '') + (thumb ? block('kxed-sk-thumb') : '')
  const first = thumb ? `<div class="kxed-sk-field">${block('kxed-sk-line')}${block('kxed-sk-sub')}</div>` : block('kxed-sk-cell')
  const row = `<div class="kxed-sk-table-row">${lead}${first}${block('kxed-sk-cell', 5)}</div>`
  const head = `<div class="kxed-sk-table-row kxed-sk-table-head">${lead}${block('kxed-sk-cell', 6)}</div>`
  const modifier = `${select ? ' kxed-sk-select' : ''}${thumb ? ' kxed-sk-media' : ''}`
  const table = card(head + row.repeat(rows), `kxed-sk-table${modifier}`)
  return pageHead(heading(), actions) + (filters ? listFilters : searchBar) + table + pager
}
const LIST_SHAPES = {
  list: { select: false, thumb: false, filters: true, actions: 1, rows: 6 },
  'list-select': { select: true, thumb: false, filters: true, actions: 1, rows: 6 },
  'list-media': { select: false, thumb: true, filters: true, actions: 1, rows: 6 },
  'list-media-select': { select: true, thumb: true, filters: true, actions: 1, rows: 6 },
  'list-search': { select: false, thumb: false, filters: false, actions: 0, rows: 4 },
}

// 详情页：页头带状态徽标与两个操作，信息卡是三列「标签加取值」，明细表卡之后是两张并排的记录卡。
const term = `<div class="kxed-sk-field">${block('kxed-sk-label')}${block('kxed-sk-line')}</div>`
const detailInfo = card(`${cardTitle()}<div class="kxed-sk-terms">${term.repeat(9)}</div>`)
const detailLines = card(`${cardTitle()}<div class="kxed-sk-row kxed-sk-table-head">${block('kxed-sk-cell', 4)}</div>${row.repeat(2)}`)
const detailPair = grid(card(`${cardTitle()}${block('kxed-sk-fill kxed-sk-note')}`) + card(`${cardTitle()}${lines(3)}`))

// 仪表盘与分析页：页头带范围切换，一排指标卡（标签、读数、对比、脚注），其后是并排的图表卡与列表卡。
const stat = card(block('kxed-sk-label') + block('kxed-sk-value') + block('kxed-sk-sub') + block('kxed-sk-label kxed-sk-foot'), 'kxed-sk-stat')
const chart = card(`${cardTitle(true)}${block('kxed-sk-fill')}`, 'kxed-sk-chart')
const rows = card(`${cardTitle(true)}${row.repeat(3)}`)

// 带页签的表单（店铺设置这类）：页头加说明，页签条，其后是带标题说明的字段卡，富文本字段更高。
const tabs = `<div class="kxed-sk-tabs">${block('kxed-sk-tab', 4)}</div>`
const tabbedFields = card(`${cardTitle(true)}${field.repeat(2)}<div class="kxed-sk-field">${block('kxed-sk-label')}${block('kxed-sk-area')}</div>`, 'kxed-sk-form-card')

// 与页面同形的占位。page 是没声明或值未知时的通用页（页头加两张卡片）。
const SHAPES: Record<string, string> = {
  page: head + card(lines(3)) + card(lines(3)),
  ...Object.fromEntries(Object.entries(LIST_SHAPES).map(([name, columns]) => [name, listShape(columns)])),
  form: head + card(field.repeat(4), 'kxed-sk-fields') + buttons(2),
  'form-tabs': head + tabs + tabbedFields + buttons(2),
  detail: pageHead(heading(block('kxed-sk-badge')), 2) + detailInfo + detailLines + detailPair,
  dashboard: pageHead(head, 1) + `<div class="kxed-sk-stats">${stat.repeat(4)}</div>` + grid(chart + chart) + grid(rows + rows),
}

// 表单页单列居中限宽，占位随之收窄，否则占位铺满内容区、页面到达时整体收窄一次。
const FORM_SHAPES = new Set(['form', 'form-tabs'])

/** 在内容区（没有 main 时是页面根）末尾放一块占位，原内容由 CSS 随之收起；返回撤掉占位的函数。 */
export function showRouteSkeleton(root: HTMLElement, shape: string | null | undefined): () => void {
  const host = root.querySelector('main') || root
  const node = document.createElement('div')
  node.className = FORM_SHAPES.has(shape || '') ? 'kxed-route-skeleton kxed-sk-form' : 'kxed-route-skeleton'
  node.setAttribute('aria-hidden', 'true')
  node.innerHTML = SHAPES[shape || ''] || SHAPES.page
  host.appendChild(node)
  return () => node.remove()
}
