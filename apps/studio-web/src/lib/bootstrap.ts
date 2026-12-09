const SERVER_KEY = 'fastforge-studio-server-url'
const TOKEN_KEY = 'fastforge-studio-token'

export interface ConnectionCredentials {
  serverUrl: string
  token: string
}

export interface ParsedFragment {
  serverUrl?: string
  token?: string
  projectId?: string
}

export function normalizeServerUrl(url: string): string {
  return url.trim().replace(/\/+$/, '')
}

export function parseConnectionFragment(hash: string): ParsedFragment {
  const raw = hash.startsWith('#') ? hash.slice(1) : hash
  if (!raw) return {}
  const params = new URLSearchParams(raw)
  const server = params.get('server')
  const token = params.get('token')
  const project = params.get('project')
  const result: ParsedFragment = {}
  if (server && server.trim()) {
    result.serverUrl = normalizeServerUrl(server)
  }
  if (token && token.trim()) {
    result.token = token.trim()
  }
  if (project && project.trim()) {
    result.projectId = project.trim()
  }
  return result
}

export function readStoredConnection(): ConnectionCredentials | null {
  if (typeof window === 'undefined') return null
  try {
    const serverUrl = window.sessionStorage.getItem(SERVER_KEY)
    const token = window.sessionStorage.getItem(TOKEN_KEY)
    if (serverUrl && token) {
      return { serverUrl: normalizeServerUrl(serverUrl), token }
    }
  } catch {
    // Ignore storage errors in restricted environments.
  }
  return null
}

export function writeStoredConnection(creds: ConnectionCredentials): void {
  if (typeof window === 'undefined') return
  try {
    window.sessionStorage.setItem(SERVER_KEY, normalizeServerUrl(creds.serverUrl))
    window.sessionStorage.setItem(TOKEN_KEY, creds.token.trim())
  } catch {
    // Ignore storage errors.
  }
}

export function clearStoredConnection(): void {
  if (typeof window === 'undefined') return
  try {
    window.sessionStorage.removeItem(SERVER_KEY)
    window.sessionStorage.removeItem(TOKEN_KEY)
  } catch {
    // Ignore storage errors.
  }
}

export interface BootstrappedConnection {
  credentials: ConnectionCredentials | null
  initialProjectId: string | null
}

/**
 * Reads `#server=...&token=...&project=...` from the URL fragment on first load,
 * strips the fragment from the address bar via `history.replaceState`, persists
 * credentials to `sessionStorage`, and falls back to `sessionStorage` when no
 * fragment is present.
 */
export function bootstrapConnectionFromWindow(): BootstrappedConnection {
  if (typeof window === 'undefined') {
    return { credentials: null, initialProjectId: null }
  }

  const parsed = parseConnectionFragment(window.location.hash)
  const hasFragmentParams = Boolean(
    parsed.serverUrl || parsed.token || parsed.projectId,
  )

  if (hasFragmentParams) {
    const cleanUrl = `${window.location.pathname}${window.location.search}`
    window.history.replaceState(null, '', cleanUrl)
  }

  if (parsed.serverUrl && parsed.token) {
    const credentials: ConnectionCredentials = {
      serverUrl: parsed.serverUrl,
      token: parsed.token,
    }
    writeStoredConnection(credentials)
    return {
      credentials,
      initialProjectId: parsed.projectId ?? null,
    }
  }

  return {
    credentials: readStoredConnection(),
    initialProjectId: parsed.projectId ?? null,
  }
}
