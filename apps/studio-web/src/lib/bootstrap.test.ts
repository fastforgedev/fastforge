import { beforeEach, describe, expect, it } from 'vitest'
import {
  bootstrapConnectionFromWindow,
  clearStoredConnection,
  normalizeServerUrl,
  parseConnectionFragment,
  readStoredConnection,
  writeStoredConnection,
} from './bootstrap'

describe('bootstrap connection helpers', () => {
  beforeEach(() => {
    clearStoredConnection()
    window.history.replaceState(null, '', '/')
  })

  it('normalizes trailing slashes from server URLs', () => {
    expect(normalizeServerUrl('http://127.0.0.1:7391///')).toBe(
      'http://127.0.0.1:7391',
    )
    expect(normalizeServerUrl('  http://localhost:7391/  ')).toBe(
      'http://localhost:7391',
    )
  })

  it('parses server, token, and optional project from URL fragment', () => {
    const parsed = parseConnectionFragment(
      '#server=http%3A%2F%2F127.0.0.1%3A7391%2F&token=secret-tok&project=proj-123',
    )
    expect(parsed).toEqual({
      serverUrl: 'http://127.0.0.1:7391',
      token: 'secret-tok',
      projectId: 'proj-123',
    })
  })

  it('bootstraps from window hash, clears URL fragment, and persists to sessionStorage', () => {
    window.history.replaceState(
      null,
      '',
      '/#server=http://127.0.0.1:7391&token=abc123&project=p1',
    )
    const result = bootstrapConnectionFromWindow()
    expect(result).toEqual({
      credentials: {
        serverUrl: 'http://127.0.0.1:7391',
        token: 'abc123',
      },
      initialProjectId: 'p1',
    })
    expect(window.location.hash).toBe('')
    expect(readStoredConnection()).toEqual({
      serverUrl: 'http://127.0.0.1:7391',
      token: 'abc123',
    })
  })

  it('falls back to sessionStorage when no URL fragment is present', () => {
    writeStoredConnection({
      serverUrl: 'http://127.0.0.1:7391',
      token: 'stored-tok',
    })
    const result = bootstrapConnectionFromWindow()
    expect(result).toEqual({
      credentials: {
        serverUrl: 'http://127.0.0.1:7391',
        token: 'stored-tok',
      },
      initialProjectId: null,
    })
  })
})
