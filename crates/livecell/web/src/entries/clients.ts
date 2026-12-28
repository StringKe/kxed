import { kxedClients } from '#sdk'
import { withKxed } from './register'

withKxed((api) => {
  api.attachClients?.(kxedClients)
})
