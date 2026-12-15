import { createRoot, createSignal, type Accessor } from 'solid-js'
import { flushWrite } from './reactivity.js'

export interface TransitionContext<S extends string, E extends string, P = unknown> {
  from: S
  to: S
  event: E
  payload?: P
}

export type TransitionGuard<S extends string, E extends string, P = unknown> = (
  ctx: TransitionContext<S, E, P>,
) => boolean | Promise<boolean>

export type TransitionHook<S extends string, E extends string, P = unknown> = (
  ctx: TransitionContext<S, E, P>,
) => void | Promise<void>

export interface TransitionRule<S extends string, E extends string, P = unknown> {
  target: S
  guard?: TransitionGuard<S, E, P>
  before?: TransitionHook<S, E, P>
  after?: TransitionHook<S, E, P>
}

export type TransitionSpec<S extends string, E extends string> = S | TransitionRule<S, E>

export interface StateMachineConfig<S extends string, E extends string> {
  initial: S
  transitions: Partial<Record<S, Partial<Record<E, TransitionSpec<S, E>>>>>
  onEnter?: Partial<Record<S, TransitionHook<S, E>>>
  onExit?: Partial<Record<S, TransitionHook<S, E>>>
  onTransition?: TransitionHook<S, E>
}

export type TransitionFailureReason = 'invalid_transition' | 'guard_rejected' | 'busy'

export type TransitionResult<S extends string> =
  | { ok: true; from: S; to: S }
  | { ok: false; state: S; reason: TransitionFailureReason }

export type TransitionListener<S extends string, E extends string> = (
  ctx: TransitionContext<S, E>,
) => void

export interface StateMachine<S extends string, E extends string> {
  readonly state: Accessor<S>
  readonly transitioning: Accessor<boolean>
  can(event: E): boolean
  send<P = unknown>(event: E, payload?: P): Promise<TransitionResult<S>>
  subscribe(listener: TransitionListener<S, E>): () => void
  reset(nextState?: S): void
  dispose(): void
}

function normalizeRule<S extends string, E extends string>(
  spec: TransitionSpec<S, E>,
): TransitionRule<S, E> {
  return typeof spec === 'string' ? { target: spec } : spec
}

/** 创建轻量前端有限状态机，支持同步/异步守卫、防重入保护与响应式状态 Signal。 */
export function createStateMachine<S extends string, E extends string>(
  config: StateMachineConfig<S, E>,
): StateMachine<S, E> {
  const listeners = new Set<TransitionListener<S, E>>()
  let disposeRoot = () => {}
  let busy = false

  return createRoot((dispose) => {
    disposeRoot = dispose
    const [state, setState] = createSignal<S>(config.initial as Exclude<S, Function>)
    const [transitioning, setTransitioning] = createSignal(false)

    const resolveRule = (from: S, event: E): TransitionRule<S, E> | null => {
      const stateTable = config.transitions[from]
      if (!stateTable) return null
      const spec = stateTable[event]
      if (spec === undefined) return null
      return normalizeRule(spec)
    }

    const can = (event: E): boolean => resolveRule(state(), event) !== null

    const send = async <P = unknown>(event: E, payload?: P): Promise<TransitionResult<S>> => {
      const from = state()
      if (busy) {
        return { ok: false, state: from, reason: 'busy' }
      }

      const rule = resolveRule(from, event)
      if (!rule) {
        return { ok: false, state: from, reason: 'invalid_transition' }
      }

      const ctx: TransitionContext<S, E, P> = {
        from,
        to: rule.target,
        event,
        payload,
      }

      busy = true
      flushWrite(() => setTransitioning(true))
      try {
        if (rule.guard) {
          const allowed = await rule.guard(ctx as TransitionContext<S, E>)
          if (!allowed) {
            return { ok: false, state: from, reason: 'guard_rejected' }
          }
        }

        await rule.before?.(ctx as TransitionContext<S, E>)
        await config.onExit?.[from]?.(ctx as TransitionContext<S, E>)

        flushWrite(() => setState(() => rule.target))

        await config.onEnter?.[rule.target]?.(ctx as TransitionContext<S, E>)
        await rule.after?.(ctx as TransitionContext<S, E>)
        await config.onTransition?.(ctx as TransitionContext<S, E>)

        for (const listener of listeners) {
          listener(ctx as TransitionContext<S, E>)
        }

        return { ok: true, from, to: rule.target }
      } finally {
        busy = false
        flushWrite(() => setTransitioning(false))
      }
    }

    return {
      state,
      transitioning,
      can,
      send,
      subscribe(listener: TransitionListener<S, E>): () => void {
        listeners.add(listener)
        return () => {
          listeners.delete(listener)
        }
      },
      reset(nextState?: S) {
        busy = false
        flushWrite(() => {
          setTransitioning(false)
          setState(() => nextState ?? config.initial)
        })
      },
      dispose() {
        listeners.clear()
        disposeRoot()
      },
    }
  })
}
