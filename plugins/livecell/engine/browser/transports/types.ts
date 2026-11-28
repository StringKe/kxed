export type TransportReceiver = (response: unknown) => void | Promise<void>
export type TransportFailure = (eventId: string, error: unknown) => void
