import { uploadPlugin } from '../extensions/upload'
import { UploadTransport } from '../transports/upload'
import { withKxed } from './register'

withKxed((api) => {
  api.createUploadTransport = (deadlines) => new UploadTransport(deadlines)
  api.use?.(uploadPlugin)
})
