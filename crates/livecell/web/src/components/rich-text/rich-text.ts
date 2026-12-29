import { FIELD_PREFIX } from '#runtime/dom/field-path'
import type { KxedBrowser } from '#runtime/behavior/contract'
import { emitInput, component, type AlpineMagics } from '#runtime/behavior/alpine'
import type { RichTextConfig } from './config'
import { Images } from './images'
import { bindInput } from './input'
import { faceInterface, scrollWhenCapped, sizeWhenShown } from './layout'
import { loadEditor, type LoadedEditor } from './loader'
import { media } from './media'
import { anchorAt } from './mutate'
import { buildOptions } from './options'
import { fragment } from './references'
import { Surface, type Mode } from './surface'
import { targetControl } from './targets'
import { tidy } from './tidy'
import { roveToolbar } from './toolbar'
import { View } from './view'
import { translateAce, translateTablePicker } from './wording'

const SENDS_ON_LEAVE = '[data-livecell-events*="change"],[data-livecell-events*="blur"],[data-livecell-on-change],[data-livecell-on-blur]'

function characters(html: string) {
  const content = fragment(html)
  for (const element of content.querySelectorAll('style,script')) element.remove()
  return Array.from((content.textContent ?? '').replace(/\s*\n\s*/g, '')).length
}

const domReady = () => (document.readyState === 'loading' ? new Promise((resolve) => document.addEventListener('DOMContentLoaded', resolve, { once: true })) : Promise.resolve())

// 编辑器实例留在闭包里：被 Alpine 的响应式代理包住后 Jodit 的内部状态会错乱。
export function richtext(kxed: KxedBrowser) {
  let self: ReturnType<typeof richtext> & AlpineMagics
  let field: HTMLElement
  let host: HTMLElement
  let carrier: HTMLInputElement
  let settings = ''
  let config: RichTextConfig
  let view: View
  let surface: Surface | null = null
  let images: Images | null = null
  // 每次重建加一，晚到的加载结果据此丢弃。
  let generation = 0
  let unsent = false
  let failure = ''
  let analysis: ReturnType<typeof setTimeout> | undefined
  let following: unknown
  let lifetime: AbortController | undefined

  // init 早于子元素的 x-ref 登记，$refs 此时是空的，所以直接按属性找。
  const part = <T extends HTMLElement>(name: string) => field.querySelector<T>(`[x-ref="${name}"]`)
  const path = () => config.target.slice(FIELD_PREFIX.length)
  const locked = () => host.dataset.kxedRichtextLocked ?? ''

  const status = () => {
    const { text } = config
    const tooLong = new TextEncoder().encode(carrier.value).length > config.maxBytes
    const busy = images?.busy
    const blocked = images?.blocked ?? false
    const alert = failure || images?.error || (tooLong ? text.tooLong : blocked && !busy ? text.unfinishedImages : '')
    view.setStatus(busy === 'uploading' ? text.imageUploading : busy === 'importing' ? text.imageImporting : '', alert, !locked() && (blocked || tooLong))
    if (images) view.setImages(images.rows())
  }

  const analyze = () => {
    clearTimeout(analysis)
    analysis = undefined
    if (!surface || !images) return
    images.refresh()
    // 代码框里手写到一半的地址不处理，离开、切换或粘贴时再说。
    if (surface.mode === 'rich') images.process(false)
    view.setCount(characters(surface.stored))
    status()
  }

  const settle = () => {
    surface?.flush()
    if (analysis !== undefined) analyze()
  }

  // 失焦落在编辑区上，隐藏载体自己没有 change 与 blur，由这里补发。别的字段不发：多出来的改动记录会挡住服务端之后写回的值。
  const commit = () => {
    if (!unsent || !carrier.matches(SENDS_ON_LEAVE)) return
    unsent = false
    carrier.dispatchEvent(new Event('change', { bubbles: true }))
    // relatedTarget 指回字段内，外层浮层不会把这一次当成焦点离开而收起。
    carrier.dispatchEvent(new FocusEvent('focusout', { bubbles: true, relatedTarget: carrier }))
  }

  const save = () => {
    carrier.value = surface!.stored
    unsent = true
    emitInput(carrier)
    clearTimeout(analysis)
    analysis = setTimeout(analyze, 150)
    status()
    // 图片可能在焦点离开之后才传完，那时不会再有失焦。
    if (!field.contains(document.activeElement)) commit()
  }

  const left = () => {
    // 焦点从 iframe 移到外层控件要等一轮才落定。
    setTimeout(() => {
      if (!surface || field.contains(document.activeElement)) return
      if (unsent && surface.mode === 'html') images?.process(false)
      settle()
      commit()
    })
  }

  const switchMode = (mode: Mode) => {
    if (!surface || surface.mode === mode) return
    surface.setMode(mode)
    view.setMode(mode)
    images!.process(false)
    present()
    analyze()
  }

  // HTML 代码框的名称与说明。按键提示只对 Ace 成立，纯文本框本来就能用 Tab 离开。
  const presentSource = (label: string, described: string) => {
    const source = surface!.source()
    if (!source) return
    const name = [label, config.text.htmlMode].filter(Boolean).join(' ')
    if (source.area) {
      source.area.setAttribute('aria-label', name)
      source.area.setAttribute('aria-describedby', described)
      return
    }
    view.keys.textContent = config.text.sourceKeys
    const { ace } = source
    ace.setOption('textInputAriaLabel', name)
    ace.textInput.setAriaLabel()
    ace.renderer.scroller.setAttribute('aria-label', name)
    for (const element of [ace.renderer.scroller, ace.textInput.getElement()]) element.setAttribute('aria-describedby', `${described} ${view.keys.id}`.trim())
  }

  // 锁定与 aria 由服务端写在根元素上，每次 morph 后重读。
  const present = () => {
    view.setLocked(locked())
    if (!surface) return
    const { jodit } = surface
    const readonly = locked() !== ''
    if (jodit.o.readonly !== readonly) {
      jodit.setReadOnly(readonly)
      if (readonly) images!.abort()
    }
    jodit.setDisabled(locked() === 'disabled')
    const aria: Record<string, string> = JSON.parse(host.dataset.kxedRichtextAttrs ?? '{}')
    const named = (ids = '') =>
      ids
        .split(/\s+/)
        .map((id) => document.getElementById(id)?.textContent?.trim())
        .filter(Boolean)
        .join(' ')
    const label = aria['aria-label'] || named(aria['aria-labelledby'])
    const editable: HTMLElement = jodit.editor
    const attributes: Record<string, string | undefined> = { role: 'textbox', 'aria-multiline': 'true', 'aria-label': label, 'aria-description': named(aria['aria-describedby']), 'aria-invalid': aria['aria-invalid'], 'aria-required': aria['aria-required'], 'aria-readonly': readonly ? 'true' : undefined }
    for (const [name, value] of Object.entries(attributes)) {
      if (value) editable.setAttribute(name, value)
      else editable.removeAttribute(name)
    }
    jodit.iframe?.setAttribute('title', label)
    presentSource(label, aria['aria-describedby'] ?? '')
    status()
  }

  const create = async ({ ctor, degraded }: LoadedEditor, current: number) => {
    await domReady()
    if (current !== generation) return
    const textarea = document.createElement('textarea')
    view.body.replaceChildren(textarea)
    const mapping = media(config.imageUrl)
    textarea.value = mapping.toDisplay(carrier.value)
    let selected: Element | null = null
    // Jodit 图片弹窗的上传页走同一条流水线；回给它一个空结果，插入由这里做。
    const upload = async (data: FormData) => {
      const files = Array.from(data.values()).filter((value): value is File => value instanceof Blob)
      images!.upload(files, anchorAt(surface!))
      return { success: true, data: { files: [], baseurl: '', isImages: [], messages: [] } }
    }
    const options = buildOptions(config, ctor, {
      uploader: { customUploadFunction: upload },
      ...(!config.imageUrl && { removeButtons: ['image'] }),
      ...(config.linkTargets && { controls: { kxedTarget: targetControl(config.linkTargets, config.text, ctor, () => selected) } }),
      popupRoot: host.closest('[role=dialog]'),
    })
    window.kxedRichTextSetup?.(options, { target: config.target, element: host })
    const jodit = ctor.make(textarea, options)
    await jodit.waitForReady()
    if (current !== generation) return jodit.destruct()
    jodit.ed.documentElement.lang = config.lang
    jodit.editor.dir = config.dir
    faceInterface(jodit, host)
    roveToolbar(jodit)
    scrollWhenCapped(jodit)
    translateTablePicker(jodit, config.language)
    surface = new Surface(jodit, mapping, {
      changed: save,
      blurred: left,
      sourceReady: () => {
        translateAce(surface?.source()?.ace, config.language)
        present()
      },
    })
    images = new Images(kxed, config, surface, status)
    surface.load(carrier.value)
    images.reset()
    bindInput({
      surface,
      images,
      ownUploader: jodit.o.uploader.customUploadFunction === upload && !jodit.o.uploader.url,
      pasted: () => {
        images?.process(false)
        analyze()
      },
    })
    jodit.editor.addEventListener('mousedown', (event: Event) => {
      selected = (event.target as Element).closest?.('img') ?? null
    })
    // iframe 被挪动会重新载入成空白，编辑器要整个重建。
    jodit.iframe?.addEventListener('load', () => sync())
    sizeWhenShown(jodit)
    present()
    view.setCount(characters(surface.stored))
    if (degraded) view.say(config.text.cloudFailed)
    if (host.hasAttribute('data-kxed-richtext-autofocus') && !jodit.o.readonly && document.activeElement === document.body) jodit.s.focus()
  }

  const start = () => {
    const current = ++generation
    loadEditor(config.edition)
      .then((loaded) => (current === generation ? create(loaded, current) : undefined))
      .catch((error) => {
        if (current !== generation) return
        console.error(error)
        failure = config.text.loadFailed
        status()
      })
  }

  // interrupted 是重建时还有图片没传完的字段：图片随旧实例取消，要说明，否则它无声消失。
  const mount = (interrupted = '') => {
    host = part('root')!
    carrier = part<HTMLInputElement>('value')!
    settings = host.dataset.kxedRichtext!
    config = JSON.parse(settings)
    failure = interrupted === config.target ? config.text.uploadFailed : ''
    const element = part('mount')!
    element.dataset.livecellInvalidFor = path()
    element.tabIndex = -1
    view = new View(element, config.text, {
      mode: switchMode,
      tidy: () => {
        if (!surface || locked()) return
        tidy(surface).catch((error) => {
          console.error(error)
          view.say(config.text.loadFailed)
        })
      },
      width: (width) => view.setWidth(width),
      retry: (key) => images?.retry(key),
      replace: (key) => view.pick(config.accept ?? 'image/*', (target, file) => images?.replace(target, file), key),
      remove: (key) => images?.remove(key),
      describe: (key, alt) => images?.describe(key, alt),
    })
    // 被挡下的保存把焦点带到状态行：这时把没处理的图片处理掉。
    view.status.addEventListener('focus', () => images?.process(true))
    element.addEventListener('focus', (event) => {
      if (event.target === element) surface?.jodit.s.focus()
    })
    view.setLocked(locked())
    status()
    start()
  }

  const unmount = () => {
    generation += 1
    clearTimeout(analysis)
    analysis = undefined
    images?.abort()
    surface?.jodit.destruct()
    surface = null
    images = null
  }

  const reloaded = () => !!surface?.jodit.iframe && surface.jodit.iframe.contentDocument?.body !== surface.jodit.editor

  const sync = () => {
    // 离开页面时字段先被移出文档，再收到这个事件；脱离文档的 iframe 建不出编辑器，只拆不建。清掉配置，字段若又放回来，下一次会重建。
    if (!field.isConnected) {
      unmount()
      settings = ''
      return
    }
    // 字段外壳没有 key：前面的字段消失或所在行换了下标后，外壳连同本组件会被后一个字段沿用。
    if (part('root') !== host || host.dataset.kxedRichtext !== settings || reloaded()) {
      const interrupted = images?.busy ? config.target : ''
      unmount()
      mount(interrupted)
      return
    }
    self.adopt()
    present()
  }

  const focusout = (event: FocusEvent) => {
    if (!field.contains(event.relatedTarget as Node | null)) left()
  }

  return component({
    init() {
      self = this
      field = this.$el
      mount()
      lifetime = new AbortController()
      const { signal } = lifetime
      window.addEventListener('kxed:morph.updated', sync, { signal })
      // 提交可能早于延后的图片检查：在运行时处理点击与提交之前把它做完。
      window.addEventListener('click', settle, { capture: true, signal })
      window.addEventListener('submit', settle, { capture: true, signal })
      field.addEventListener('focusout', focusout, { signal })
      // $set 与 FormEffect 只改载体的 value，不派发事件；读一次字段值，它们写入后这里重跑。
      following = window.Alpine.effect?.(() => {
        kxed.fields.get(path())
        self.adopt()
      })
    },
    destroy() {
      window.Alpine.release?.(following)
      lifetime?.abort()
      unmount()
    },
    // 载体被 morph、草稿恢复或程序改成另一份内容时载入它；自己写的值相同，到这里是空操作。
    adopt() {
      if (!surface || carrier.value === surface.stored) return
      const current = surface
      current.whenIdle(() => {
        if (current !== surface || carrier.value === current.stored) return
        current.load(carrier.value)
        images!.reset()
        view.setCount(characters(current.stored))
        status()
      })
    },
  })
}
