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

// 分节、部件与关联表：标题带在灰底上，正文是白面板，直接用真实分节的 class。
const framed = (body: string, sub = false, name = '') => `<div class="kxed-section" data-kxed-surface="auto"><div class="kxed-section-header">${cardTitle(sub)}</div><div class="kxed-section-body ${name}">${body}</div></div>`

// 列表页：灰底容器里是标题带、筛选行、表格卡（页签条、表头加数据行）与分页条。描述由 Table::route_skeleton 写成「排布 筛选框数 . 列数 标记」，标记含义：t 页签条、f 搜索框、e 查询卡的「展开」行、k 勾选框、m 图片列、c 新建按钮、l 列表页排法（页签在容器外，搜索框与筛选同在第二行）；末尾的 .<n> 是表格上方的统计卡片数。
const MAX_BAR_FILTERS = 4
const MAX_STATS = 12
const summary = (count: number) => `<div class="kxed-sk-summary">${card(block('kxed-sk-label') + block('kxed-sk-value') + block('kxed-sk-sub')).repeat(Math.min(count, MAX_STATS))}</div>`
const tabStrip = (count: number) => `<div class="kxed-sk-tabs">${block('kxed-sk-tab', Math.min(count, 6))}</div>`
function listShape(body: string) {
  const parts = /^([pbqn])(\d+)\.(\d+)([a-z]*)(?:\.(\d+))?$/.exec(body)
  if (!parts) return undefined
  const [, area, filters, columns, flags, stats] = parts
  const has = (flag: string) => flags.includes(flag)
  const count = Number(filters)
  const search = has('f') && area !== 'q' ? block('kxed-sk-search') : ''
  const more = has('e') ? block('kxed-sk-more') : ''
  const query = area === 'q' ? card(`<div class="kxed-sk-filters">${block('kxed-sk-input', count)}${buttons(2)}</div>${more}`, 'kxed-sk-filter-card') : ''
  const page = has('l')
  const controls = area === 'b' && count ? block('kxed-sk-filter', Math.min(count, MAX_BAR_FILTERS)) + buttons(1) : ''
  const second = (page ? search : '') + controls
  const bar = second ? `<div class="kxed-sk-toolbar kxed-table-toolbar-filters">${second}</div>` : ''
  const tabs = has('t') ? tabStrip(4) : ''
  const above = (page ? tabs : '') + (stats ? summary(Number(stats)) : '')
  const toolbar = `<div class="kxed-sk-toolbar kxed-table-toolbar">${block('kxed-sk-label')}${page ? '' : search}${block('kxed-sk-button')}${bar}</div>`
  const lead = (has('k') ? block('kxed-sk-check') : '') + (has('m') ? block('kxed-sk-thumb') : '')
  const first = has('m') ? `<div class="kxed-sk-field">${block('kxed-sk-line')}${block('kxed-sk-sub')}</div>` : block('kxed-sk-cell')
  const rest = Math.max(Number(columns) - 1, 1)
  const tableHead = `<div class="kxed-sk-table-row kxed-sk-table-head">${lead}${block('kxed-sk-cell', rest + 1)}</div>`
  const tableRow = `<div class="kxed-sk-table-row">${lead}${first}${block('kxed-sk-cell', rest)}</div>`
  const modifier = `${has('k') ? ' kxed-sk-select' : ''}${has('m') ? ' kxed-sk-media' : ''}`
  const table = `<div style="--kxed-sk-columns:${rest}">${card((page ? '' : tabs) + tableHead + tableRow.repeat(6), `kxed-sk-table${modifier}`)}</div>`
  const pager = `<div class="kxed-sk-pager kxed-table-pagination">${block('kxed-sk-sub')}${block('kxed-sk-button', 3)}</div>`
  return `${pageHead(heading(), has('c') ? 1 : 0)}<div class="kxed-sk-list">${above}<div class="kxed-table-block">${toolbar}${query}${table}${pager}</div></div>`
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
const detailLines = framed(`<div class="kxed-sk-row kxed-sk-table-head">${block('kxed-sk-cell', 4)}</div>${row.repeat(2)}`)
function leaf(code: string, noted: boolean, steps: string, look: string) {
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

// 栅格里没展示的分组：不占位，只让表单样式的 `:has()` 与实页一样匹配到。分组用 kxed-wizard，它没有按相邻关系写的间距规则。外面多一层，因为实页上它藏在条目里，不是栅格的直接子元素。
const HIDDEN: Record<string, string> = {
  '!s': '<i style="display:none"><i class="kxed-wizard"></i></i>',
  '!d': '<i style="display:none"><i class="kxed-collapse" data-kxed-surface="auto"></i></i>',
}

const TOKENS = /![sd]|([a-z])([-_~]*)(\+|[\d.]*)(?::(full|[\d.]+))?(\(\)?)?|\)/g

// 顶层有两个及以上带标题的区块时，表单拆成几块，按钮进贴底的保存栏。判定与 schema/closure/shape/titled.rs 相同：栅格不算一层，分步表单不拆。
function splits(body: string) {
  const inside: boolean[] = []
  let titled = 0
  for (const [token, code, look, , , open] of body.matchAll(TOKENS)) {
    if (token === ')') inside.pop()
    if (!code) continue
    if (code === 'w') return false
    if (!inside.includes(true) && (code === 't' ? look === '' : 'sfc'.includes(code) && !/[-_]/.test(look))) titled += 1
    if (open === '(') inside.push(code !== 'g')
  }
  return titled >= 2
}

function content(body: string) {
  const closers: string[] = []
  let html = ''
  for (const [token, code, look, steps, span, open] of body.matchAll(TOKENS)) {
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
function formShape(described: string) {
  const [, buttons, tabs, body] = /^(\d*)(?:p(\d+))?(.*)$/.exec(described) ?? ['', '', '', described]
  const controls = buttons ? `<div class="kxed-resource-page-actions">${block('kxed-sk-button', Math.min(Number(buttons), 3))}</div>` : ''
  const head = `<div class="kxed-sk-page-head kxed-resource-page-header">${heading()}${controls}</div>`
  const actions = `<div class="kxed-sk-form-actions kxed-resource-form-actions">${block('kxed-sk-button', 2)}</div>`
  const [blocks, footer] = splits(body) ? [' data-kxed-blocks=""', `<div class="kxed-resource-form-footer">${actions}</div>`] : ['', actions]
  return `${head}${tabs ? tabStrip(Number(tabs)) : ''}<div class="kxed-resource-page-body"><div class="kxed-sk-form kxed-resource-form"${blocks}>${content(body)}${footer}</div></div>`
}

const detailHead = pageHead(`<div class="kxed-sk-titled">${block('kxed-sk-title')}${block('kxed-sk-badge')}</div>`, 2)
const PAGES: Record<string, (body: string) => string | undefined> = {
  list: listShape,
  form: formShape,
  detail: (body) => `${detailHead}<div class="kxed-sk-form">${content(body)}</div>`,
}

// 仪表盘与分析页：页头带范围切换，一排指标卡（标签、读数、对比、脚注），其后是并排的图表卡与列表卡。
const stat = card(block('kxed-sk-label') + block('kxed-sk-value') + block('kxed-sk-sub') + block('kxed-sk-label kxed-sk-foot'), 'kxed-sk-stat')
const chart = framed(block('kxed-sk-fill'), true, 'kxed-sk-chart')
const rows = framed(row.repeat(3), true)

const detailPair = grid(framed(block('kxed-sk-note')) + framed(lines(3)))

// 手写声明的预设：列表与表单用同一套描述，其余没有描述的页面直接画。
const PRESETS: Record<string, string> = {
  list: 'list/p1.6fcl',
  'list-select': 'list/p1.6fkcl',
  'list-media': 'list/p1.6fmcl',
  'list-media-select': 'list/p1.6fkmcl',
  'list-search': 'list/n0.6fl',
  form: 'form/h(iiii)',
  'form-tabs': 'form/t4(iia)',
}
const DRAWN: Record<string, string> = {
  detail: `${detailHead}<div class="kxed-sk-form">${content('s1.2.3(xxxxxxxxx)')}</div>${detailLines}${detailPair}`,
  dashboard: pageHead(head, 1) + `<div class="kxed-sk-stats">${stat.repeat(4)}</div>` + grid(chart + chart) + grid(rows + rows),
}

/** 没声明或值未知时是通用页：页头加两张卡片。 */
function draw(shape: string) {
  const described = PRESETS[shape] ?? shape
  const slash = described.indexOf('/')
  const page = slash > 0 ? PAGES[described.slice(0, slash)]?.(described.slice(slash + 1)) : DRAWN[described]
  return page ?? head + card(lines(3)) + card(lines(3))
}

/** 在内容区（没有 main 时是页面根）末尾放一块占位，原内容由 CSS 随之收起；返回撤掉占位的函数。 */
export function showRouteSkeleton(root: HTMLElement, shape?: string | null) {
  const host = root.querySelector('main') ?? root
  const node = document.createElement('div')
  node.className = 'kxed-route-skeleton'
  node.setAttribute('aria-hidden', 'true')
  node.innerHTML = draw(shape ?? '')
  host.appendChild(node)
  return () => node.remove()
}
