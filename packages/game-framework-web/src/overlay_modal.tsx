import {
  Show,
  createEffect,
  createMemo,
  createRoot,
  createSignal,
  onCleanup,
  type Accessor,
  type JSX,
} from 'solid-js'

export type OverlayKind = 'rules' | 'history' | 'settings' | 'notice' | 'custom'

export interface OverlayEntry<T = unknown> {
  id: string
  kind: OverlayKind
  title?: string
  dismissible?: boolean
  payload?: T
}

export type OverlayOpenInput<T = unknown> = Omit<OverlayEntry<T>, 'id'> & { id?: string }

export interface OverlayManager {
  readonly stack: Accessor<readonly OverlayEntry[]>
  readonly top: Accessor<OverlayEntry | undefined>
  readonly isOpen: Accessor<boolean>
  open<T = unknown>(entry: OverlayOpenInput<T>): string
  close(id?: string, force?: boolean): boolean
  closeTop(): boolean
  clear(): void
  has(id: string): boolean
  dispose(): void
}

/** 创建轻量 DOM 浮层栈管理器，支持规则、历史记录、设置与提示等弹窗叠放。 */
export function createOverlayManager(): OverlayManager {
  let seq = 0
  let disposeRoot = () => {}

  return createRoot((dispose) => {
    disposeRoot = dispose
    const [stack, setStack] = createSignal<readonly OverlayEntry[]>([])

    const top = createMemo(() => {
      const list = stack()
      return list.length > 0 ? list[list.length - 1] : undefined
    })

    const isOpen = createMemo(() => stack().length > 0)

    const open = <T = unknown>(input: OverlayOpenInput<T>): string => {
      const id = input.id ?? `overlay-${++seq}`
      const next: OverlayEntry<T> = {
        id,
        kind: input.kind,
        title: input.title,
        dismissible: input.dismissible ?? true,
        payload: input.payload,
      }
      setStack((prev) => [...prev.filter((item) => item.id !== id), next])
      return id
    }

    const close = (id?: string, force = false): boolean => {
      const list = stack()
      if (list.length === 0) return false
      const target = id ? list.find((item) => item.id === id) : list[list.length - 1]
      if (!target) return false
      if (!force && target.dismissible === false) return false
      setStack((prev) => prev.filter((item) => item.id !== target.id))
      return true
    }

    const closeTop = (): boolean => close(undefined, false)

    const clear = (): void => {
      setStack([])
    }

    const has = (id: string): boolean => stack().some((item) => item.id === id)

    return {
      stack,
      top,
      isOpen,
      open,
      close,
      closeTop,
      clear,
      has,
      dispose() {
        setStack([])
        disposeRoot()
      },
    }
  })
}

const FOCUSABLE_SELECTOR = [
  'a[href]',
  'button:not([disabled])',
  'input:not([disabled])',
  'select:not([disabled])',
  'textarea:not([disabled])',
  '[tabindex]:not([tabindex="-1"])',
].join(', ')

function getFocusableElements(root: HTMLElement): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)).filter(
    (el) => !el.hasAttribute('hidden') && el.getAttribute('aria-hidden') !== 'true',
  )
}

export interface OverlayModalProps {
  manager?: OverlayManager
  open?: boolean
  title?: string
  kind?: OverlayKind
  dismissible?: boolean
  closeLabel?: string
  class?: string
  onClose?: () => void
  renderContent?: (entry: OverlayEntry) => JSX.Element
  children?: JSX.Element
}

/** 挂在画布之上的轻量 DOM 浮层组件，内置 Esc 关闭、遮罩点击与焦点闭环管理。 */
export function OverlayModal(props: OverlayModalProps): JSX.Element {
  let panelRef: HTMLDivElement | undefined

  const activeEntry = createMemo<OverlayEntry | undefined>(() => {
    if (props.manager) return props.manager.top()
    if (!props.open) return undefined
    return {
      id: 'controlled-overlay',
      kind: props.kind ?? 'custom',
      title: props.title,
      dismissible: props.dismissible ?? true,
    }
  })

  const canDismiss = () => activeEntry()?.dismissible !== false

  const requestClose = () => {
    if (!canDismiss()) return
    if (props.manager) {
      props.manager.closeTop()
    }
    props.onClose?.()
  }

  createEffect(() => {
    const entry = activeEntry()
    if (!entry || typeof document === 'undefined') return

    const previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null

    queueMicrotask(() => {
      if (!panelRef) return
      const focusables = getFocusableElements(panelRef)
      const target = focusables[0] ?? panelRef
      target.focus()
    })

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        if (canDismiss()) {
          event.preventDefault()
          requestClose()
        }
        return
      }
      if (event.key === 'Tab' && panelRef) {
        const focusables = getFocusableElements(panelRef)
        if (focusables.length === 0) {
          event.preventDefault()
          panelRef.focus()
          return
        }
        const first = focusables[0]!
        const last = focusables[focusables.length - 1]!
        const current = document.activeElement
        if (event.shiftKey && (current === first || !panelRef.contains(current))) {
          event.preventDefault()
          last.focus()
        } else if (!event.shiftKey && (current === last || !panelRef.contains(current))) {
          event.preventDefault()
          first.focus()
        }
      }
    }

    document.addEventListener('keydown', handleKeyDown)
    onCleanup(() => {
      document.removeEventListener('keydown', handleKeyDown)
      if (previousFocus && document.contains(previousFocus)) {
        previousFocus.focus()
      }
    })
  })

  return (
    <Show when={activeEntry()}>
      {(entry) => {
        const titleId = `gfw-overlay-title-${entry().id}`
        return (
          <div
            class={props.class ? `gfw-overlay-backdrop ${props.class}` : 'gfw-overlay-backdrop'}
            data-overlay-kind={entry().kind}
            onClick={(event) => {
              if (event.target === event.currentTarget) requestClose()
            }}
          >
            <div
              ref={panelRef}
              class="gfw-overlay-panel"
              role="dialog"
              aria-modal="true"
              aria-labelledby={entry().title ? titleId : undefined}
              tabIndex={-1}
            >
              <Show when={entry().title || canDismiss()}>
                <header class="gfw-overlay-header">
                  <Show when={entry().title}>
                    <h2 id={titleId} class="gfw-overlay-title">
                      {entry().title}
                    </h2>
                  </Show>
                  <Show when={canDismiss()}>
                    <button
                      type="button"
                      class="gfw-overlay-close"
                      aria-label={props.closeLabel ?? '关闭'}
                      onClick={requestClose}
                    >
                      ×
                    </button>
                  </Show>
                </header>
              </Show>
              <div class="gfw-overlay-body">
                {props.renderContent ? props.renderContent(entry()) : props.children}
              </div>
            </div>
          </div>
        )
      }}
    </Show>
  )
}
