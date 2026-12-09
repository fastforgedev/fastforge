import * as React from 'react'
import {
  Outlet,
  createRootRoute,
  useNavigate,
} from '@tanstack/react-router'
import {
  ToastProvider,
  ToastViewport,
  TooltipProvider,
} from '@dazzlabs/dazzui'
import { ConnectionScreen } from '#/components/connection-screen'
import { ConnectionProvider, useConnection } from '#/lib/connection'
import { I18nProvider } from '#/lib/i18n'
import { ThemeProvider } from '#/lib/theme'

export const Route = createRootRoute({
  component: RootLayout,
})

function RootLayout() {
  return (
    <ThemeProvider>
      <I18nProvider>
        <TooltipProvider>
          <ToastProvider>
            <ConnectionProvider>
              <ConnectionGate />
            </ConnectionProvider>
            <ToastViewport />
          </ToastProvider>
        </TooltipProvider>
      </I18nProvider>
    </ThemeProvider>
  )
}

function ConnectionGate() {
  const { status, initialProjectId, consumeInitialProjectId } = useConnection()
  const navigate = useNavigate()

  React.useEffect(() => {
    if (status === 'connected' && initialProjectId) {
      const targetId = consumeInitialProjectId()
      if (targetId) {
        void navigate({
          to: '/p/$projectId',
          params: { projectId: targetId },
          replace: true,
        })
      }
    }
  }, [status, initialProjectId, consumeInitialProjectId, navigate])

  if (status !== 'connected') {
    return <ConnectionScreen />
  }

  return <Outlet />
}
