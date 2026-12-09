import * as React from 'react'
import {
  createStudioClient,
  type MetaResponse,
  type Project,
  type StudioClient,
} from 'studio-api-client'
import {
  bootstrapConnectionFromWindow,
  clearStoredConnection,
  normalizeServerUrl,
  writeStoredConnection,
  type ConnectionCredentials,
} from '#/lib/bootstrap'

export type ConnectionStatus =
  | 'disconnected'
  | 'connecting'
  | 'connected'
  | 'error'

export interface ConnectionContextValue {
  status: ConnectionStatus
  credentials: ConnectionCredentials | null
  client: StudioClient | null
  meta: MetaResponse | null
  projects: Project[]
  errorMessage: string | null
  initialProjectId: string | null
  consumeInitialProjectId: () => string | null
  connect: (creds: ConnectionCredentials) => Promise<boolean>
  disconnect: () => void
  retry: () => Promise<boolean>
  refreshProjects: () => Promise<Project[]>
}

const ConnectionContext = React.createContext<ConnectionContextValue | null>(
  null,
)

export function ConnectionProvider({
  children,
}: {
  children: React.ReactNode
}) {
  const bootRef = React.useRef<ReturnType<
    typeof bootstrapConnectionFromWindow
  > | null>(null)
  if (!bootRef.current) {
    bootRef.current = bootstrapConnectionFromWindow()
  }

  const [credentials, setCredentials] =
    React.useState<ConnectionCredentials | null>(bootRef.current.credentials)
  const [initialProjectId, setInitialProjectId] = React.useState<string | null>(
    bootRef.current.initialProjectId,
  )
  const [status, setStatus] = React.useState<ConnectionStatus>(
    bootRef.current.credentials ? 'connecting' : 'disconnected',
  )
  const [meta, setMeta] = React.useState<MetaResponse | null>(null)
  const [projects, setProjects] = React.useState<Project[]>([])
  const [errorMessage, setErrorMessage] = React.useState<string | null>(null)

  const client = React.useMemo(() => {
    if (!credentials) return null
    return createStudioClient({
      baseUrl: credentials.serverUrl,
      token: credentials.token,
    })
  }, [credentials])

  const verifyConnection = React.useCallback(
    async (creds: ConnectionCredentials): Promise<boolean> => {
      const normalized: ConnectionCredentials = {
        serverUrl: normalizeServerUrl(creds.serverUrl),
        token: creds.token.trim(),
      }
      setStatus('connecting')
      setErrorMessage(null)

      const nextClient = createStudioClient({
        baseUrl: normalized.serverUrl,
        token: normalized.token,
      })

      try {
        await nextClient.system.getHealth()
        const [metaResp, projectsResp] = await Promise.all([
          nextClient.system.getMeta(),
          nextClient.projects.listProjects(),
        ])
        writeStoredConnection(normalized)
        setCredentials(normalized)
        setMeta(metaResp)
        setProjects(projectsResp.items)
        setStatus('connected')
        return true
      } catch (err) {
        const message =
          err instanceof Error ? err.message : 'Failed to connect to server'
        setMeta(null)
        setProjects([])
        setErrorMessage(message)
        setStatus('error')
        return false
      }
    },
    [],
  )

  React.useEffect(() => {
    if (bootRef.current?.credentials) {
      void verifyConnection(bootRef.current.credentials)
    }
  }, [verifyConnection])

  const connect = React.useCallback(
    async (creds: ConnectionCredentials) => {
      setCredentials({
        serverUrl: normalizeServerUrl(creds.serverUrl),
        token: creds.token.trim(),
      })
      return verifyConnection(creds)
    },
    [verifyConnection],
  )

  const disconnect = React.useCallback(() => {
    clearStoredConnection()
    setCredentials(null)
    setMeta(null)
    setProjects([])
    setErrorMessage(null)
    setInitialProjectId(null)
    setStatus('disconnected')
  }, [])

  const retry = React.useCallback(async () => {
    if (!credentials) return false
    return verifyConnection(credentials)
  }, [credentials, verifyConnection])

  const refreshProjects = React.useCallback(async (): Promise<Project[]> => {
    if (!client) return []
    const resp = await client.projects.listProjects()
    setProjects(resp.items)
    return resp.items
  }, [client])

  const consumeInitialProjectId = React.useCallback(() => {
    const id = initialProjectId
    if (id) setInitialProjectId(null)
    return id
  }, [initialProjectId])

  const value = React.useMemo<ConnectionContextValue>(
    () => ({
      status,
      credentials,
      client,
      meta,
      projects,
      errorMessage,
      initialProjectId,
      consumeInitialProjectId,
      connect,
      disconnect,
      retry,
      refreshProjects,
    }),
    [
      status,
      credentials,
      client,
      meta,
      projects,
      errorMessage,
      initialProjectId,
      consumeInitialProjectId,
      connect,
      disconnect,
      retry,
      refreshProjects,
    ],
  )

  return (
    <ConnectionContext.Provider value={value}>
      {children}
    </ConnectionContext.Provider>
  )
}

export function useConnection() {
  const value = React.useContext(ConnectionContext)
  if (!value) {
    throw new Error('useConnection must be used inside ConnectionProvider')
  }
  return value
}
