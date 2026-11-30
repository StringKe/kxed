import { createEffect, createRoot } from 'solid-js'
import { describe, expect, it } from 'vitest'
import { createStateMachine } from '../src/index.js'

type Phase = 'idle' | 'loading' | 'ready' | 'paused'
type Event = 'LOAD' | 'LOADED' | 'PAUSE' | 'RESUME'

describe('createStateMachine', () => {
  it('runs sync and async guards, hooks, and updates Solid state signal', async () => {
    const trace: string[] = []
    let allowLoad = false

    const machine = createStateMachine<Phase, Event>({
      initial: 'idle',
      transitions: {
        idle: {
          LOAD: {
            target: 'loading',
            guard: async () => allowLoad,
            before: () => {
              trace.push('before:LOAD')
            },
            after: () => {
              trace.push('after:LOAD')
            },
          },
        },
        loading: {
          LOADED: 'ready',
        },
        ready: {
          PAUSE: 'paused',
        },
        paused: {
          RESUME: 'ready',
        },
      },
      onExit: {
        idle: () => {
          trace.push('exit:idle')
        },
      },
      onEnter: {
        loading: () => {
          trace.push('enter:loading')
        },
      },
    })

    const observedStates: Phase[] = []
    const stopEffect = createRoot((dispose) => {
      createEffect(() => {
        observedStates.push(machine.state())
      })
      return dispose
    })

    expect(machine.can('LOAD')).toBe(true)
    expect(machine.can('PAUSE')).toBe(false)

    const rejected = await machine.send('LOAD')
    expect(rejected).toEqual({ ok: false, state: 'idle', reason: 'guard_rejected' })
    expect(machine.state()).toBe('idle')

    allowLoad = true
    const accepted = await machine.send('LOAD')
    expect(accepted).toEqual({ ok: true, from: 'idle', to: 'loading' })
    expect(trace).toEqual(['before:LOAD', 'exit:idle', 'enter:loading', 'after:LOAD'])

    const invalid = await machine.send('PAUSE')
    expect(invalid).toEqual({ ok: false, state: 'loading', reason: 'invalid_transition' })

    await machine.send('LOADED')
    expect(observedStates).toEqual(['idle', 'loading', 'ready'])

    stopEffect()
    machine.dispose()
  })

  it('rejects concurrent re-entrant send while transitioning', async () => {
    let releaseGuard: () => void = () => {}
    const machine = createStateMachine<'a' | 'b', 'GO'>({
      initial: 'a',
      transitions: {
        a: {
          GO: {
            target: 'b',
            guard: () =>
              new Promise<boolean>((resolve) => {
                releaseGuard = () => resolve(true)
              }),
          },
        },
      },
    })

    const first = machine.send('GO')
    expect(machine.transitioning()).toBe(true)
    const second = await machine.send('GO')
    expect(second).toEqual({ ok: false, state: 'a', reason: 'busy' })

    releaseGuard()
    expect(await first).toEqual({ ok: true, from: 'a', to: 'b' })
    expect(machine.transitioning()).toBe(false)
    machine.dispose()
  })
})
