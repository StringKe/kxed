import '@kxed/solid/styles.css'
import { Errored, Loading } from 'solid-js'
import type { JSX } from '@solidjs/web'
import {
  PlatformProvider,
  RpcProvider,
  UpdateBanner,
  createRpcQuery,
  useAppUpdate,
  usePlatform,
  type KxedSsrContext,
  type Transport,
} from '@kxed/solid'

export interface AppProps {
  transport: Transport
  ssrContext?: KxedSsrContext
  url?: string
}

function AppContent(): JSX.Element {
  const platform = usePlatform()
  const update = useAppUpdate()
  const health = createRpcQuery<void, { status: string }>({
    name: 'system.health',
  })

  return (
    <main data-platform={platform.info.kind}>
      <h1>kxed SolidJS Cross-Platform App</h1>
      <p>Host: {platform.info.kind}</p>
      <Errored fallback={(err) => <p>Error: {String(err())}</p>}>
        <Loading fallback={<p>Loading...</p>}>
          <p>Status: {health.data()?.status ?? 'ready'}</p>
        </Loading>
      </Errored>
      <UpdateBanner update={update} />
    </main>
  )
}

export function App(props: AppProps): JSX.Element {
  return (
    <PlatformProvider>
      <RpcProvider
        transport={props.transport}
        scope={{
          tenant: props.ssrContext?.tenant,
          viewerId: props.ssrContext?.viewer?.id,
          buildId: props.ssrContext?.buildId,
        }}
      >
        <AppContent />
      </RpcProvider>
    </PlatformProvider>
  )
}
