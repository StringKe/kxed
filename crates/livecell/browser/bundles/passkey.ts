import { passkeyPlugin } from '../extensions/passkey'
import { withKxed } from './register'

withKxed((api) => {
  api.use?.(passkeyPlugin)
})
