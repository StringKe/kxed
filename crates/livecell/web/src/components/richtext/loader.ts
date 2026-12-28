import type { Edition, EditorSource } from './config'

// Jodit 构造函数只用到这几项，免费版、付费版与云端版相同。
export interface JoditStatic {
  version: string
  defaultOptions: Record<string, unknown>
  make(element: HTMLElement, options: Record<string, unknown>): Jodit
  atom<T>(value: T): T
}

export type Jodit = any

export interface LoadedEditor {
  ctor: JoditStatic
  // 云端版没加载出来，换成了自带的免费版。
  degraded: boolean
}

const MAJOR = '4'
const scripts = new Map<string, Promise<void>>()
const editors = new Map<string, Promise<LoadedEditor>>()

export function loadScript(url: string, attributes: Record<string, string> = {}, timeoutMs = 0): Promise<void> {
  let pending = scripts.get(url)
  if (pending) return pending
  pending = new Promise<void>((resolve, reject) => {
    const script = document.createElement('script')
    for (const [name, value] of Object.entries(attributes)) script.setAttribute(name, value)
    const fail = () => {
      clearTimeout(timer)
      script.remove()
      scripts.delete(url)
      reject(new Error(`script failed: ${url.split('?')[0]}`))
    }
    const timer = timeoutMs > 0 ? setTimeout(fail, timeoutMs) : undefined
    script.addEventListener('load', () => {
      clearTimeout(timer)
      resolve()
    })
    script.addEventListener('error', fail)
    script.src = url
    document.head.append(script)
  })
  scripts.set(url, pending)
  return pending
}

function loadStyle(url: string) {
  if (document.querySelector(`link[data-kxed-richtext-style="${CSS.escape(url)}"]`)) return
  const link = document.createElement('link')
  link.rel = 'stylesheet'
  link.href = url
  link.dataset.kxedRichtextStyle = url
  document.head.append(link)
}

async function loadFrom(source: EditorSource, attributes?: Record<string, string>, timeoutMs?: number): Promise<JoditStatic> {
  const global = window as unknown as { Jodit?: JoditStatic }
  await loadScript(source.script, attributes, timeoutMs)
  const ctor = global.Jodit
  if (!ctor) throw new Error('Jodit is not defined')
  if (!String(ctor.version).startsWith(MAJOR + '.')) throw new Error(`Jodit ${ctor.version} is not ${MAJOR}.x`)
  if (source.style) loadStyle(source.style)
  return ctor
}

export function loadEditor(edition: Edition): Promise<LoadedEditor> {
  let pending = editors.get(edition.script)
  if (pending) return pending
  const cloud = edition.kind === 'cloud'
  // 云端版按来源域名校验，后台页面常用 no-referrer，只给这一个脚本放开。
  pending = loadFrom(edition, cloud ? { referrerpolicy: 'origin' } : {}, cloud ? (edition.timeoutMs ?? 10_000) : 0)
    .then((ctor) => ({ ctor, degraded: false }))
    .catch(async (error) => {
      if (!cloud || !edition.fallback) {
        editors.delete(edition.script)
        throw error
      }
      return { ctor: await loadFrom(edition.fallback), degraded: true }
    })
  editors.set(edition.script, pending)
  return pending
}
