import type { ActiveCommand, Command, KxedWaiter } from '#runtime/protocol/index'
import { transferCommandDirtySnapshots } from './dirty-snapshots'

type LoadingWriter = (target: HTMLElement | null, loading: boolean) => void
type Discard = (command: Command) => void

export class CommandQueue {
  private static readonly FINISHED_LIMIT = 128
  private readonly queued: Command[] = []
  private readonly latestByTarget = new Map<string, Command>()
  private readonly pendingById = new Map<string, ActiveCommand>()
  private readonly finishedIds = new Set<string>()
  private readonly finishedOrder: string[] = []
  private current: ActiveCommand | null = null

  enqueue(command: Command, waiter: KxedWaiter, loading: LoadingWriter) {
    command.waiters = [waiter]
    if (command.replace) {
      if (this.current?.kind === 'navigate' && command.kind === 'navigate' && this.current.target === command.target) {
        this.current.waiters!.push(waiter)
        return
      }
      if (this.current && this.isUpdate(this.current) && this.isUpdate(command) && this.key(this.current) === this.key(command)) this.current.superseded = true
      const previous = this.latestByTarget.get(this.key(command))
      if (previous) {
        if (command.kind === 'navigate') previous.target = command.target
        previous.payload = command.payload
        previous.dispatch = command.dispatch
        transferCommandDirtySnapshots(command, previous)
        if (command.optimistic) previous.optimistic = [...(previous.optimistic || []), ...command.optimistic]
        previous.waiters!.push(waiter)
        loading(previous.loading, false)
        previous.loading = command.loading
        loading(command.loading, true)
        return
      }
      this.latestByTarget.set(this.key(command), command)
    } else {
      // 不能合并的命令之后，同目标的新值不得并进它前面排着的那一条。
      this.latestByTarget.delete(this.key(command))
    }
    this.queued.push(command)
    loading(command.loading, true)
  }

  next(scope: string, discard: Discard) {
    let command: Command | undefined
    while ((command = this.queued.shift())) {
      const key = this.key(command)
      if (this.latestByTarget.get(key) === command) this.latestByTarget.delete(key)
      if (command.scope === scope) return command
      discard(command)
    }
    return undefined
  }

  activate(command: ActiveCommand) {
    this.current = command
    this.pendingById.set(command.eventId, command)
  }

  active() {
    return this.current
  }

  empty() {
    return this.queued.length === 0
  }

  has(eventId: string) {
    return this.pendingById.has(eventId)
  }

  pending(eventId: string) {
    return this.pendingById.get(eventId)
  }

  finished(eventId: string) {
    return this.finishedIds.has(eventId)
  }

  finish(eventId: string) {
    const command = this.pendingById.get(eventId)
    if (!command) return undefined
    this.pendingById.delete(eventId)
    if (this.current === command) this.current = null
    this.rememberFinished(eventId)
    return command
  }

  // 后一条排到队首：前后两条属于同一次动作，期间入队的其他命令不能插到中间。
  follow({ scope, waiters, next }: Command) {
    if (!next) return false
    next.scope = scope
    next.waiters = waiters
    this.queued.unshift(next)
    return true
  }

  discard(scope: string, discard: Discard) {
    for (let index = this.queued.length - 1; index >= 0; index -= 1) {
      const command = this.queued[index]
      if (command.scope !== scope) continue
      discard(command)
      this.queued.splice(index, 1)
    }
    for (const key of this.latestByTarget.keys()) if (key.startsWith(scope + ':')) this.latestByTarget.delete(key)
  }

  transition(from: string, to: string, discard: Discard) {
    this.latestByTarget.clear()
    for (let index = this.queued.length - 1; index >= 0; index -= 1) {
      const command = this.queued[index]
      if (command.scope !== from) continue
      if (command.kind === 'navigate') command.scope = to
      else {
        discard(command)
        this.queued.splice(index, 1)
      }
    }
    for (const command of this.queued) if (command.replace) this.latestByTarget.set(this.key(command), command)
  }

  drain(discard: Discard) {
    if (this.current) {
      const active = this.current
      this.current = null
      this.pendingById.delete(active.eventId)
      discard(active)
    }
    for (const command of this.queued.splice(0)) discard(command)
    this.latestByTarget.clear()
    this.pendingById.clear()
  }

  private key(command: Command) {
    return command.scope + ':' + (command.kind === 'navigate' ? '$navigate' : command.target)
  }

  private isUpdate(command: Command) {
    return command.operation === 'update' || (command.dispatch?.updates.length === 1 && command.dispatch.calls.length === 0)
  }

  private rememberFinished(eventId: string) {
    this.finishedIds.add(eventId)
    this.finishedOrder.push(eventId)
    if (this.finishedOrder.length <= CommandQueue.FINISHED_LIMIT) return
    this.finishedIds.delete(this.finishedOrder.shift()!)
  }
}
