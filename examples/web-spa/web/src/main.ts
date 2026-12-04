import type { BoardEvent, SessionInfo, TaskItem } from './kxed-rpc'
import { RpcError } from './kxed-rpc'
import { rpc } from './rpc'

interface AppState {
  route: '/' | '/about'
  session: SessionInfo
  tasks: TaskItem[]
  events: BoardEvent[]
  wsStatus: string
  feedback: { text: string; kind: 'info' | 'ok' | 'err' }
}

const state: AppState = {
  route: window.location.pathname === '/about' ? '/about' : '/',
  session: { authenticated: false, username: null },
  tasks: [],
  events: [],
  wsStatus: '正在连接 /_rpc/ws ...',
  feedback: { text: '就绪', kind: 'info' },
}

let taskDraft = ''

const root = document.getElementById('app')
if (!root) {
  throw new Error('missing #app root element')
}

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag)
  if (className) node.className = className
  if (text !== undefined) node.textContent = text
  return node
}

function setFeedback(text: string, kind: 'info' | 'ok' | 'err'): void {
  state.feedback = { text, kind }
  render()
}

function formatError(err: unknown): string {
  if (err instanceof RpcError) {
    return `${err.code} (HTTP ${err.status}): ${err.message}`
  }
  return err instanceof Error ? err.message : String(err)
}

async function refreshBoard(): Promise<void> {
  try {
    const snapshot = await rpc.board.status({})
    state.session = snapshot.session
    state.tasks = snapshot.tasks
    render()
  } catch (err) {
    setFeedback(`加载失败：${formatError(err)}`, 'err')
  }
}

async function signIn(username: string): Promise<void> {
  const res = await fetch('/api/login', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ username }),
  })
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as { message?: string } | null
    setFeedback(`登录失败 (${res.status})：${body?.message ?? res.statusText}`, 'err')
    return
  }
  const session = (await res.json()) as SessionInfo
  state.session = session
  setFeedback(`已通过同源 Cookie 登录：${session.username ?? ''}`, 'ok')
  await refreshBoard()
}

async function signOut(): Promise<void> {
  const res = await fetch('/api/logout', {
    method: 'POST',
    credentials: 'same-origin',
  })
  if (!res.ok) {
    setFeedback(`登出失败 (${res.status})`, 'err')
    return
  }
  state.session = { authenticated: false, username: null }
  setFeedback('已退出登录并撤销服务端会话', 'info')
  await refreshBoard()
}

async function createTask(title: string): Promise<void> {
  try {
    await rpc.board.create({ title })
    if (taskDraft.trim() === title) {
      taskDraft = ''
    }
    setFeedback(`已创建任务：${title}`, 'ok')
    await refreshBoard()
  } catch (err) {
    setFeedback(`创建失败：${formatError(err)}`, 'err')
  }
}

async function toggleTask(id: number): Promise<void> {
  try {
    await rpc.board.toggle({ id })
    setFeedback(`已切换任务 #${id} 状态`, 'ok')
    await refreshBoard()
  } catch (err) {
    setFeedback(`切换失败：${formatError(err)}`, 'err')
  }
}

function navigate(nextRoute: '/' | '/about'): void {
  if (state.route === nextRoute) return
  window.history.pushState(null, '', nextRoute)
  state.route = nextRoute
  render()
}

function applyBoardEvent(ev: BoardEvent): void {
  const idx = state.tasks.findIndex((item) => item.id === ev.task.id)
  if (idx >= 0) {
    state.tasks[idx] = ev.task
  } else {
    state.tasks.push(ev.task)
  }
  state.events = [ev, ...state.events].slice(0, 12)
  const taskList = root!.querySelector<HTMLUListElement>('[data-role="task-list"]')
  const eventList = root!.querySelector<HTMLUListElement>('[data-role="event-list"]')
  if (state.route === '/' && taskList && eventList) {
    renderTaskItems(taskList)
    renderEventItems(eventList)
    return
  }
  render()
}

async function startSubscription(): Promise<void> {
  try {
    const stream = rpc.board.events({})
    state.wsStatus = '已订阅 /_rpc/ws (board.events)'
    render()
    for await (const ev of stream) {
      applyBoardEvent(ev)
    }
    state.wsStatus = '订阅流已结束'
    render()
  } catch (err) {
    state.wsStatus = `订阅断开：${formatError(err)}`
    render()
  }
}

function renderHeader(): HTMLElement {
  const header = el('header', 'topbar')
  header.append(el('div', 'brand', 'kxed + Vite 实时任务板'))

  const nav = el('nav', 'nav')
  const links: Array<{ path: '/' | '/about'; label: string }> = [
    { path: '/', label: '任务板' },
    { path: '/about', label: '架构说明' },
  ]
  for (const item of links) {
    const a = el('a', state.route === item.path ? 'nav-link active' : 'nav-link', item.label)
    a.href = item.path
    a.addEventListener('click', (event) => {
      event.preventDefault()
      navigate(item.path)
    })
    nav.append(a)
  }
  header.append(nav)
  return header
}

function renderSessionCard(): HTMLElement {
  const card = el('section', 'card')
  card.append(el('h2', undefined, '同源 Cookie 会话'))

  if (state.session.authenticated) {
    const row = el('div', 'row')
    row.append(el('span', 'status-ok', `当前登录用户：${state.session.username ?? ''}`))
    const logoutBtn = el('button', 'btn btn-secondary', '退出登录')
    logoutBtn.type = 'button'
    logoutBtn.addEventListener('click', () => {
      void signOut()
    })
    row.append(logoutBtn)
    card.append(row)
  } else {
    const form = el('form', 'row')
    const input = el('input', 'input')
    input.type = 'text'
    input.placeholder = '输入演示用户名（如 alice）'
    input.value = 'alice'
    input.required = true
    const submitBtn = el('button', 'btn', 'Cookie 登录')
    submitBtn.type = 'submit'
    form.append(input, submitBtn)
    form.addEventListener('submit', (event) => {
      event.preventDefault()
      void signIn(input.value)
    })
    card.append(form)
  }

  const fbClass =
    state.feedback.kind === 'ok'
      ? 'status-line status-ok'
      : state.feedback.kind === 'err'
        ? 'status-line status-err'
        : 'status-line'
  card.append(el('p', fbClass, state.feedback.text))
  return card
}

function renderTaskItems(list: HTMLUListElement): void {
  list.replaceChildren(
    ...state.tasks.map((task) => {
      const li = el('li', 'task-item')
      const info = el('div')
      info.append(el('div', task.done ? 'task-title done' : 'task-title', `#${task.id} ${task.title}`), el('div', 'task-meta', `创建者：${task.author}`))
      const toggleBtn = el('button', 'btn btn-secondary', task.done ? '标为未完成' : '标为完成')
      toggleBtn.type = 'button'
      toggleBtn.addEventListener('click', () => void toggleTask(task.id))
      li.append(info, toggleBtn)
      return li
    }),
  )
}

function renderTasksCard(): HTMLElement {
  const card = el('section', 'card')
  card.append(el('h2', undefined, '任务列表（匿名 Query + 鉴权 Mutation）'))
  const form = el('form', 'row')
  const input = el('input', 'input')
  input.type = 'text'
  input.dataset.role = 'task-draft'
  input.value = taskDraft
  input.placeholder = state.session.authenticated ? '输入新任务标题并回车' : '未登录时提交将返回 401（演示鉴权门禁）'
  input.addEventListener('input', () => {
    taskDraft = input.value
  })
  const submitBtn = el('button', 'btn', '新建任务')
  submitBtn.type = 'submit'
  form.append(input, submitBtn)
  form.addEventListener('submit', (event) => {
    event.preventDefault()
    const title = input.value.trim()
    if (!title) return
    void createTask(title)
  })
  const list = el('ul', 'list')
  list.dataset.role = 'task-list'
  renderTaskItems(list)
  card.append(form, list)
  return card
}

function renderEventItems(list: HTMLUListElement): void {
  if (state.events.length === 0) {
    list.replaceChildren(el('li', 'event-row', '尚无实时事件，登录后创建或切换任务即可看到推送。'))
    return
  }
  list.replaceChildren(...state.events.map((ev) => el('li', 'event-row', `[${ev.kind}] #${ev.task.id} "${ev.task.title}" (done=${String(ev.task.done)}) by ${ev.actor}`)))
}

function renderEventsCard(): HTMLElement {
  const card = el('section', 'card')
  const list = el('ul', 'events')
  list.dataset.role = 'event-list'
  renderEventItems(list)
  card.append(el('h2', undefined, '实时订阅流（/_rpc/ws）'), el('p', 'status-line', state.wsStatus), list)
  return card
}

function renderAboutCard(): HTMLElement {
  const card = el('section', 'card')
  card.append(el('h2', undefined, '深链接路由与同源安全模型'))
  card.append(
    el(
      'p',
      undefined,
      '当前路径为 /about。生产模式下由 kxed 的 static_files.spa 回退返回 index.html（200、Cache-Control: no-cache、Vary: Accept 与默认 SPA CSP），而 /assets/* 享有 immutable 长期缓存，缺失资源与 /_rpc/* 未知路径严格返回 404。',
    ),
  )
  card.append(
    el(
      'p',
      undefined,
      '开发模式下由 @kxed/vite-plugin（kxed-vite.ts）托管后端并同源代理 /_rpc 与 /api，保持 Host 与 Origin 原样，无需放宽 CORS、CSRF 或 WebSocket Origin 配置。',
    ),
  )
  return card
}

function render(): void {
  const active = document.activeElement
  const draftFocused = active instanceof HTMLInputElement && active.dataset.role === 'task-draft'
  const selectionStart = draftFocused ? active.selectionStart : null
  const selectionEnd = draftFocused ? active.selectionEnd : null

  const shell = el('div', 'shell')
  shell.append(renderHeader())

  const grid = el('main', 'grid')
  if (state.route === '/about') {
    grid.append(renderAboutCard())
  } else {
    grid.append(renderSessionCard(), renderTasksCard(), renderEventsCard())
  }
  shell.append(grid)
  root!.replaceChildren(shell)

  if (draftFocused) {
    const nextInput = root!.querySelector<HTMLInputElement>('[data-role="task-draft"]')
    if (nextInput) {
      nextInput.focus()
      if (selectionStart !== null && selectionEnd !== null) {
        nextInput.setSelectionRange(selectionStart, selectionEnd)
      }
    }
  }
}

window.addEventListener('popstate', () => {
  state.route = window.location.pathname === '/about' ? '/about' : '/'
  render()
})

render()
void refreshBoard()
void startSubscription()
