import { reportError } from '#runtime/protocol/errors'
import type { KxedDispose } from './contract'
import type { KxedHooks } from './hooks'
import { streamDelete, streamInsert } from '#runtime/dom/stream'

const DOM_EFFECTS = new Set(['append', 'stream_insert', 'stream_delete'])

function applyDom(effect: any) {
  if (effect.kind === 'append') {
    const element = document.getElementById('lc-' + effect.target)
    if (!element) throw new Error('Missing append target ' + effect.target)
    element.insertAdjacentHTML('beforeend', effect.html)
  } else if (effect.kind === 'stream_insert') streamInsert(effect)
  else if (effect.kind === 'stream_delete') streamDelete(effect.name, effect.key)
}

function redirect(url: string) {
  const target = new URL(url, window.location.href)
  if (target.protocol === 'http:' || target.protocol === 'https:') window.location.assign(target.href)
  else reportError(new Error('Unsafe redirect protocol'))
}

function pushHistory(url: string) {
  const target = new URL(url, window.location.href)
  if (target.origin !== window.location.origin || target.hash) reportError(new Error('Unsafe navigate URL'))
  else if (window.location.pathname + window.location.search !== target.pathname + target.search) history.pushState({}, '', target.pathname + target.search)
}

export class KxedEffects {
  readonly #hooks: KxedHooks
  readonly #handlers = new Map<string, (effect: Record<string, unknown>) => void>()
  readonly #morphs = new Map<string, string>()
  readonly #commits: Array<{ resolve: () => void; reject: (error: unknown) => void }> = []
  #alpineReady = false

  constructor(hooks: KxedHooks) {
    this.#hooks = hooks
  }

  #applyPatch(effect: any) {
    const element = document.getElementById('lc-' + effect.target)
    if (!element) {
      window.dispatchEvent(new CustomEvent('livecell:patch-desynced', { detail: { target: effect.target, reason: 'missing-target' } }))
      throw new Error('Missing patch target ' + effect.target)
    }
    let applied: boolean
    try {
      applied = this.#hooks.patchFrame(effect.target, element, effect.frame)
    } catch (error) {
      window.dispatchEvent(new CustomEvent('livecell:patch-desynced', { detail: { target: effect.target, reason: 'exception' } }))
      throw error
    }
    if (!applied) {
      window.dispatchEvent(new CustomEvent('livecell:patch-desynced', { detail: { target: effect.target, reason: 'rejected' } }))
      throw new Error('Failed to apply patch frame for ' + effect.target)
    }
  }

  #apply(effect: any) {
    if (effect.kind === 'redirect') redirect(effect.url)
    else if (effect.kind === 'navigate') pushHistory(effect.url)
    else if (effect.kind === 'validation') window.dispatchEvent(new CustomEvent('livecell:validation', { detail: effect.errors }))
    else if (effect.kind === 'event') window.dispatchEvent(new CustomEvent(effect.name, { detail: effect.payload }))
    else {
      const handler = this.#handlers.get(effect.kind)
      if (handler) {
        try {
          handler(effect)
        } catch (error) {
          reportError(error)
        }
      } else window.dispatchEvent(new CustomEvent('kxed:effect', { detail: effect }))
    }
  }

  #scheduleMorphs() {
    if (!this.#alpineReady) return
    this.#hooks.frame('morph', () => {
      let failure: unknown
      try {
        for (const [target, html] of this.#morphs) this.#morph(target, html)
      } catch (error) {
        failure = error
      } finally {
        this.#morphs.clear()
        this.#resolveCommits(failure)
      }
    })
  }

  #commitMorphs() {
    return new Promise<void>((resolve, reject) => {
      this.#commits.push({ resolve, reject })
      this.#scheduleMorphs()
    })
  }

  #resolveCommits(failure?: unknown) {
    for (const commit of this.#commits.splice(0)) {
      if (failure === undefined) commit.resolve()
      else commit.reject(failure)
    }
  }

  #morph(target: string, html: string) {
    const element = document.getElementById('lc-' + target)
    if (!element) throw new Error('Missing morph target ' + target)
    this.#hooks.morph(target, element, html)
  }

  register(kind: string, handler: (effect: Record<string, unknown>) => void): KxedDispose {
    this.#handlers.set(kind, handler)
    return () => {
      if (this.#handlers.get(kind) === handler) this.#handlers.delete(kind)
    }
  }

  ready() {
    this.#alpineReady = true
    this.#scheduleMorphs()
  }

  clear() {
    this.#hooks.cancelFrame('morph')
    this.#morphs.clear()
    this.#resolveCommits()
  }

  // 改 DOM 的追加与列表差量按 effect 顺序与 morph 交错提交，其余 effect 在全部 morph 之后应用。
  // 单条追加或列表差量失败只派发 livecell:error，同一响应里其余 effect 照常应用。
  async applyAll(effects: any[]) {
    let pending = false
    for (const effect of effects) {
      if (effect.kind === 'morph') {
        this.#morphs.set(effect.target, effect.html)
        pending = true
      } else if (effect.kind === 'patch') {
        if (pending) await this.#commitMorphs()
        pending = false
        this.#applyPatch(effect)
      } else if (DOM_EFFECTS.has(effect.kind)) {
        if (pending) await this.#commitMorphs()
        pending = false
        try {
          applyDom(effect)
        } catch (error) {
          reportError(error)
        }
      }
    }
    if (pending) await this.#commitMorphs()
    for (const effect of effects) if (effect.kind !== 'morph' && effect.kind !== 'patch' && !DOM_EFFECTS.has(effect.kind)) this.#apply(effect)
  }
}
