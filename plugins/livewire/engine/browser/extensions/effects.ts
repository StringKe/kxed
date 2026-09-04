import { KxedHooks } from './hooks'
import type { KxedDispose } from '../protocol'

export class KxedEffects {
  private readonly handlers = new Map<string, (effect: Record<string, unknown>) => void>()
  private readonly morphs = new Map<string, string>()
  private readonly commits: Array<{ resolve: () => void; reject: (error: unknown) => void }> = []
  private alpineReady = false

  constructor(private readonly hooks: KxedHooks) {}

  register(kind: string, handler: (effect: Record<string, unknown>) => void): KxedDispose {
    this.handlers.set(kind, handler)
    return () => {
      if (this.handlers.get(kind) === handler) this.handlers.delete(kind)
    }
  }

  ready() {
    this.alpineReady = true
    this.scheduleMorphs()
  }

  clear() {
    this.hooks.cancelFrame('morph')
    this.morphs.clear()
    this.resolveCommits()
  }

  async applyAll(effects: any[]) {
    const morphs = effects.filter((effect) => effect.kind === 'morph')
    for (const effect of morphs) this.morphs.set(effect.target, effect.html)
    if (morphs.length > 0) await this.commitMorphs()
    for (const effect of effects) if (effect.kind !== 'morph') this.apply(effect)
  }

  private apply(effect: any) {
    if (effect.kind === 'redirect') this.redirect(effect.url)
    else if (effect.kind === 'navigate') this.history(effect.url)
    else if (effect.kind === 'validation') window.dispatchEvent(new CustomEvent('livewire:validation', { detail: effect.errors }))
    else if (effect.kind === 'event') window.dispatchEvent(new CustomEvent(effect.name, { detail: effect.payload }))
    else {
      const handler = this.handlers.get(effect.kind)
      if (handler) {
        try {
          handler(effect)
        } catch (error) {
          window.dispatchEvent(new CustomEvent('livewire:error', { detail: error }))
        }
      } else window.dispatchEvent(new CustomEvent('kxed:effect', { detail: effect }))
    }
  }

  private redirect(url: string) {
    const target = new URL(url, window.location.href)
    if (target.protocol === 'http:' || target.protocol === 'https:') window.location.assign(target.href)
    else window.dispatchEvent(new CustomEvent('livewire:error', { detail: new Error('Unsafe redirect protocol') }))
  }

  private history(url: string) {
    const target = new URL(url, window.location.href)
    if (target.origin !== window.location.origin || target.hash) window.dispatchEvent(new CustomEvent('livewire:error', { detail: new Error('Unsafe navigate URL') }))
    else if (window.location.pathname + window.location.search !== target.pathname + target.search) history.pushState({}, '', target.pathname + target.search)
  }

  private scheduleMorphs() {
    if (!this.alpineReady) return
    this.hooks.frame('morph', () => {
      let failure: unknown
      try {
        for (const [target, html] of this.morphs) this.morph(target, html)
      } catch (error) {
        failure = error
      } finally {
        this.morphs.clear()
        this.resolveCommits(failure)
      }
    })
  }

  private commitMorphs() {
    return new Promise<void>((resolve, reject) => {
      this.commits.push({ resolve, reject })
      this.scheduleMorphs()
    })
  }

  private resolveCommits(failure?: unknown) {
    for (const commit of this.commits.splice(0)) {
      if (failure === undefined) commit.resolve()
      else commit.reject(failure)
    }
  }

  private morph(target: string, html: string) {
    const element = document.getElementById('lw-' + target)
    if (!element) throw new Error('Missing morph target ' + target)
    this.hooks.morph(target, element, html)
  }
}
