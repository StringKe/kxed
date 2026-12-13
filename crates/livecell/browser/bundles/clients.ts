import { kxedClients } from '../clients'
import { withKxed } from './register'

withKxed((api) => {
  api.attachClients?.(kxedClients)
})
