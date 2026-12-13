import { registerComponents } from '../components'
import { withKxed } from './register'

withKxed((api) => api.registerComponents?.(registerComponents))
