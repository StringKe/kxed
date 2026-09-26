import type { Command } from './requests'
import type { WireMessage } from './wire'

interface WirePageState {
  connection: string
  page: string
  guard: string
  csrf: string
  revision: number
}

export function createWireMessage(command: Command, state: WirePageState, eventId: string, empty: Record<string, never>): WireMessage {
  const updates = command.dispatch?.updates || (command.operation === 'update' ? [{ path: command.target, value: command.payload.value }] : [])
  const calls = command.dispatch?.calls || (command.operation === 'call' ? [{ method: command.target, params: command.payload === empty ? [] : [command.payload], metadata: {} }] : [])
  return {
    version: 1,
    connection: state.connection,
    page: state.page,
    ...(state.guard ? { guard: state.guard } : {}),
    csrf: state.csrf,
    revision: state.revision,
    event_id: eventId,
    kind: command.kind,
    target: command.target,
    payload: command.payload,
    updates,
    calls,
  }
}
