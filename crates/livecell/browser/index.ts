import { bootstrap } from './bootstrap'

export * from './clients'
export { bootstrap }

if (typeof window !== 'undefined') bootstrap()
