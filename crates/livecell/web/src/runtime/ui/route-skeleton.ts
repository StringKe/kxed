const block = (name: string, count = 1) => `<i class="kxed-sk-block ${name}"></i>`.repeat(count)
const card = (body: string, name = '') => `<div class="kxed-sk-card ${name}" data-kxed-surface="card">${body}</div>`
const lines = (count: number) => block('kxed-sk-line', count)
const row = `<div class="kxed-sk-row">${block('kxed-sk-cell', 4)}</div>`
const buttons = (count: number) => `<div class="kxed-sk-actions">${block('kxed-sk-button', count)}</div>`
const heading = (extra = '') => `<div class="kxed-sk-head">${block('kxed-sk-title')}${extra}</div>`
const head = heading(block('kxed-sk-sub'))
const grid = (body: string) => `<div class="kxed-sk-grid">${body}</div>`
const cardTitle = (sub = false) => `<div class="kxed-sk-head">${block('kxed-sk-label kxed-sk-card-title')}${sub ? block('kxed-sk-sub') : ''}</div>`
// 页头：左边标题加说明或状态徽标，右边是操作按钮（0 个时不出），与 Fly 的列表、详情、分析页同形。
const pageHead = (left: string, buttonCount: number) => `<div class="kxed-sk-page-head">${left}${buttonCount ? buttons(buttonCount) : ''}</div>`

// 列表页：页签条、筛选、工具条、表格卡（表头加数据行）与分页条。描述由 Table::route_skeleton 写成「排布 筛选框数 . 列数 标记」，标记含义：t 页签条、f 搜索框、e 查询卡的「展开」行、k 勾选框、m 图片列、c 新建按钮；末尾的 .<n> 是表格上方的统计卡片数。
const MAX_BAR_FILTERS = 4
const MAX_STATS = 12
const summary = (count: number) => `<div class="kxed-sk-summary">${card(block('kxed-sk-label') + block('kxed-sk-value') + block('kxed-sk-sub')).repeat(Math.min(count, MAX_STATS))}</div>`
const tabStrip = (count: number) => `<div class="kxed-sk-tabs">${block('kxed-sk-tab', Math.min(count, 6))}</div>`
function listShape(body: string): string | undefined {
  const parts = /^([pbqn])(\d+)\.(\d+)([a-z]*)(?:\.(\d+))?$/.exec(body)
  if (!parts) return undefined
  const [, area, filters, columns, flags, stats] = parts
  const has = (flag: string) => flags.includes(flag)
  const count = Number(filters)
  const search = has('f') ? block('kxed-sk-search') : ''
  let top: string
  if (area === 'q') {
    const more = has('e') ? block('kxed-sk-more') : ''
    top = card(`<div class="kxed-sk-filters">${block('kxed-sk-input', count)}${buttons(2)}</div>${more}`, 'kxed-sk-filter-card') + `<div class="kxed-sk-toolbar">${block('kxed-sk-button')}</div>`
  } else {
    const bar = area === 'b' && count ? block('kxed-sk-filter', Math.min(count, MAX_BAR_FILTERS)) + buttons(1) : ''
    top = `<div class="kxed-sk-toolbar">${bar}${search}${block('kxed-sk-button')}</div>`
  }
  const lead = (has('k') ? block('kxed-sk-check') : '') + (has('m') ? block('kxed-sk-thumb') : '')
  const first = has('m') ? `<div class="kxed-sk-field">${block('kxed-sk-line')}${block('kxed-sk-sub')}</div>` : block('kxed-sk-cell')
  const rest = Math.max(Number(columns) - 1, 1)
  const tableHead = `<div class="kxed-sk-table-row kxed-sk-table-head">${lead}${block('kxed-sk-cell', rest + 1)}</div>`
  const tableRow = `<div class="kxed-sk-table-row">${lead}${first}${block('kxed-sk-cell', rest)}</div>`
  const modifier = `${has('k') ? ' kxed-sk-select' : ''}${has('m') ? ' kxed-sk-media' : ''}`
  const table = `<div style="--kxed-sk-columns:${rest}">${card(tableHead + tableRow.repeat(6), `kxed-sk-table${modifier}`)}</div>`
  const pager = `<div class="kxed-sk-pager">${block('kxed-sk-sub')}${block('kxed-sk-button', 3)}</div>`
  return `${pageHead(heading(), has('c') ? 1 : 0)}${stats ? summary(Number(stats)) : ''}<div class="kxed-sk-list">${has('t') ? tabStrip(4) : ''}${top}${table}${pager}</div>`
}

// 正文形状：语法见 schema/closure/shape/mod.rs。分节、栅格与条目直接用真实组件的 class，间距、断点与卡片外观因此与页面同一份样式；tabs.css 不一定已加载，页签条自己画。
const STEPS = ['', '-sm', '-md', '-lg']
const declare = (name: string, steps = '') =>
  steps
    .split('.')
    .map((value, index) => value && `--kxed-${name}${STEPS[index]}:${value};`)
    .join('')
const declareSpan = (span: string) => (span === 'full' ? '--kxed-span-full:1 / -1;' : declare('span', span))
const styled = (style: string) => (style ? ` style="${style}"` : '')
// 容器根元素的外观记号：`-` 是 plain、`_` 是 filled、`~` 是 compact，与服务端组件写同样的属性和 class。
const surface = (look: string) => `data-kxed-surface="${look.includes('-') ? 'plain' : look.includes('_') ? 'filled' : 'auto'}"`
const section = (look: string, span: string) => `<div class="kxed-section${look.includes('~') ? ' kxed-section-compact' : ''}" ${surface(look)}${styled(span)}>`
// 没声明栏数的分节不套 kxed-grid，与真实分节一致：套上后，跨列的字段会撑出多余的列，把同一分节的其他字段挤没。
const sectionBody = (steps: string) => `<div class="kxed-section-body${steps && ' kxed-grid'}"${styled(declare('cols', steps))}>`
const sectionHead = `<div class="kxed-section-header"><h2>${block('kxed-sk-heading')}</h2></div>`
const CONTAINERS: Record<string, (steps: string, span: string, look: string) => [string, string]> = {
  s: (steps, span, look) => [`${section(look, span)}${sectionHead}${sectionBody(steps)}`, '</div></div>'],
  f: (steps, span, look) => [`<fieldset class="kxed-fieldset${look.includes('~') ? ' kxed-fieldset-compact' : ''}" ${surface(look)}${styled(span)}><legend>${block('kxed-sk-heading')}</legend><div class="kxed-fieldset-body${steps && ' kxed-grid'}"${styled(declare('cols', steps))}>`, '</div></fieldset>'],
  h: (steps, span, look) => [`${section(look, span)}${sectionBody(steps)}`, '</div></div>'],
  g: (steps, span) => [`<div class="kxed-grid"${styled(declare('cols', steps) + span)}>`, '</div>'],
  l: (steps, span) => [`<div class="kxed-infolist${steps && ' kxed-grid'}" data-kxed-surface="auto"${styled(declare('cols', steps) + span)}>`, '</div>'],
  t: (count, span, look) => [`<div class="kxed-tabs" ${surface(look)}${styled(span)}>${tabStrip(Number(count))}<div class="kxed-tab-panel">`, '</div></div>'],
  d: (_, span, look) => [`<div class="kxed-collapse" ${surface(look)}${styled(span)}><div class="kxed-collapse-body kxed-sk-panels">`, '</div></div>'],
  // 空的操作条表示停在第一步，没有「上一步」。
  w: (count, span) => [`<div class="kxed-wizard"${styled(span)}><div class="kxed-wizard-list kxed-sk-steps">${`<div>${block('kxed-sk-dot')}${block('kxed-sk-tab')}</div>`.repeat(Math.min(Number(count), 6))}</div><div class="kxed-wizard-panel">`, '</div><div class="kxed-wizard-actions"></div></div>'],
}
const CONTROLS: Record<string, string> = { i: 'kxed-sk-input', a: 'kxed-sk-area', m: 'kxed-sk-upload', e: 'kxed-sk-editor', r: 'kxed-sk-rich' }
const detailLines = card(`${cardTitle()}<div class="kxed-sk-row kxed-sk-table-head">${block('kxed-sk-cell', 4)}</div>${row.repeat(2)}`)
function leaf(code: string, noted: boolean, steps: string, look: string): string {
  const span = declareSpan(steps)
  if (code === 'c') return `${section(look, span)}${sectionHead}</div>`
  if (code === 'k') return detailLines
  if (code === 'x') return `<div class="kxed-infolist-entry"${styled(span)}>${block('kxed-sk-caption')}${block('kxed-sk-line')}</div>`
  // 与服务端字段的 kxed-field-wide 同一判定：写了跨列按取值，没写时长内容控件占整行。
  const long = steps && steps !== 'full' ? steps.split('.').some((step) => Number(step) >= 2) : 'amer'.includes(code)
  const wide = long ? ' kxed-field-wide' : ''
  if (code === 'b') return `<div class="kxed-field kxed-field-inline kxed-sk-toggle${wide}"${styled(span)}>${block('kxed-sk-switch')}${block('kxed-sk-label')}</div>`
  if (!(code in CONTROLS)) return ''
  return `<div class="kxed-field${wide}"${styled(span)}>${block('kxed-sk-caption')}${noted ? block('kxed-sk-hint') : ''}${block(CONTROLS[code])}</div>`
}

// 栅格里没展示的分组：不占位，只让表单样式的 `:has()` 与实页一样匹配到。分组用 kxed-wizard，它没有按相邻关系写的间距规则。
const HIDDEN: Record<string, string> = {
  '!s': '<i class="kxed-wizard" style="display:none"></i>',
  '!d': '<i class="kxed-collapse" data-kxed-surface="auto" style="display:none"></i>',
}

function content(body: string): string {
  const closers: string[] = []
  let html = ''
  for (const [token, code, look, steps, span, open] of body.matchAll(/![sd]|([a-z])([-_~]*)(\+|[\d.]*)(?::(full|[\d.]+))?(\(\)?)?|\)/g)) {
    if (token === ')' || token in HIDDEN) {
      html += HIDDEN[token] ?? closers.pop() ?? ''
      continue
    }
    if (!open || !(code in CONTAINERS)) {
      html += leaf(code, steps === '+', span, look)
      continue
    }
    const [start, end] = CONTAINERS[code](steps, declareSpan(span), look)
    html += start
    // 内容不是字段的容器（自定义视图、内嵌表格）画几行线示意。
    if (open === '()') html += `<div>${lines(3)}</div>${end}`
    else closers.push(end)
  }
  return html + closers.reverse().join('')
}

// 开头的数字是页头按钮数，p<n> 是表单上方独立的页签条，不在纸面里。
// 页头何时折行、纸面、缩进与负外边距由 resource.css 与 admin.css 按表单里有哪些容器决定。占位用与实页相同的 class 和层级，同一批选择器给出同样的列位，这里不另判一遍。
function formShape(described: string): string {
  const [, buttons, tabs, body] = /^(\d*)(?:p(\d+))?(.*)$/.exec(described) ?? ['', '', '', described]
  const controls = buttons ? `<div class="kxed-resource-page-actions">${block('kxed-sk-button', Math.min(Number(buttons), 3))}</div>` : ''
  const head = `<div class="kxed-sk-page-head kxed-resource-page-header">${heading()}${controls}</div>`
  const actions = `<div class="kxed-sk-form-actions kxed-resource-form-actions">${block('kxed-sk-button', 2)}</div>`
  return `${head}${tabs ? tabStrip(Number(tabs)) : ''}<div class="kxed-resource-page-body"><div class="kxed-sk-form kxed-resource-form">${content(body)}${actions}</div></div>`
}

const detailHead = pageHead(`<div class="kxed-sk-titled">${block('kxed-sk-title')}${block('kxed-sk-badge')}</div>`, 2)
const PAGES: Record<string, (body: string) => string | undefined> = {
  list: listShape,
  form: formShape,
  detail: (body) => `${detailHead}<div class="kxed-sk-form">${content(body)}</div>`,
}

// 仪表盘与分析页：页头带范围切换，一排指标卡（标签、读数、对比、脚注），其后是并排的图表卡与列表卡。
const stat = card(block('kxed-sk-label') + block('kxed-sk-value') + block('kxed-sk-sub') + block('kxed-sk-label kxed-sk-foot'), 'kxed-sk-stat')
const chart = card(`${cardTitle(true)}${block('kxed-sk-fill')}`, 'kxed-sk-chart')
const rows = card(`${cardTitle(true)}${row.repeat(3)}`)

const detailPair = grid(card(`${cardTitle()}${block('kxed-sk-fill kxed-sk-note')}`) + card(`${cardTitle()}${lines(3)}`))

// 手写声明的预设：列表与表单用同一套描述，其余没有描述的页面直接画。
const PRESETS: Record<string, string> = {
  list: 'list/p1.6fc',
  'list-select': 'list/p1.6fkc',
  'list-media': 'list/p1.6fmc',
  'list-media-select': 'list/p1.6fkmc',
  'list-search': 'list/n0.6f',
  form: 'form/h(iiii)',
  'form-tabs': 'form/t4(iia)',
}
const DRAWN: Record<string, string> = {
  detail: `${detailHead}<div class="kxed-sk-form">${content('s1.2.3(xxxxxxxxx)')}</div>${detailLines}${detailPair}`,
  dashboard: pageHead(head, 1) + `<div class="kxed-sk-stats">${stat.repeat(4)}</div>` + grid(chart + chart) + grid(rows + rows),
}

/** 没声明或值未知时是通用页：页头加两张卡片。 */
function draw(shape: string): string {
  const described = PRESETS[shape] ?? shape
  const slash = described.indexOf('/')
  const page = slash > 0 ? PAGES[described.slice(0, slash)]?.(described.slice(slash + 1)) : DRAWN[described]
  return page ?? head + card(lines(3)) + card(lines(3))
}

/** 在内容区（没有 main 时是页面根）末尾放一块占位，原内容由 CSS 随之收起；返回撤掉占位的函数。 */
export function showRouteSkeleton(root: HTMLElement, shape: string | null | undefined): () => void {
  const host = root.querySelector('main') ?? root
  const node = document.createElement('div')
  node.className = 'kxed-route-skeleton'
  node.setAttribute('aria-hidden', 'true')
  node.innerHTML = draw(shape ?? '')
  host.appendChild(node)
  return () => node.remove()
}
