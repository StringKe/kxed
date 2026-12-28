import { uploadPlugin } from '#components/upload'
import { UploadTransport } from '#runtime/transport/upload'
import { withKxed } from './register'

withKxed((api) => {
  api.createUploadTransport = (deadlines) => new UploadTransport(deadlines)
  api.use?.(uploadPlugin)
})
