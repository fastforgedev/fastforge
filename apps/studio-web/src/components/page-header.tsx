import * as React from 'react'
import { Link } from '@tanstack/react-router'
import { ActionBar, Divider, SidebarTrigger } from '@dazzlabs/dazzui'
import { ChevronRightIcon } from 'lucide-react'
import { ConnectionStatusBadge } from '#/components/connection-status'
import { LocaleMenu } from '#/components/locale-menu'
import { ThemeToggle } from '#/components/theme-toggle'

export interface Crumb {
  label: string
  to?: string
  params?: Record<string, string>
}

/**
 * Single-row merged workbench pane header inspired by DazzBuild:
 * leading identity/breadcrumbs + optional inline primary controls + trailing actions.
 */
export function PageHeader({
  crumbs,
  primary,
  actions,
}: {
  crumbs: Crumb[]
  primary?: React.ReactNode
  actions?: React.ReactNode
}) {
  return (
    <header style={{ flexShrink: 0 }}>
      <ActionBar
        align="between"
        style={{
          minHeight: '44px',
          paddingInline: 'var(--spacing-4)',
        }}
      >
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: 'var(--spacing-3)',
            minWidth: 0,
          }}
        >
          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              gap: 'var(--spacing-2)',
              minWidth: 0,
            }}
          >
            <SidebarTrigger />
            <nav aria-label="breadcrumb" style={{ minWidth: 0 }}>
              <ol
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 'var(--spacing-1-5, 6px)',
                  listStyle: 'none',
                  margin: 0,
                  padding: 0,
                  fontSize: '13px',
                }}
              >
                {crumbs.map((crumb, index) => {
                  const isLast = index === crumbs.length - 1
                  return (
                    <React.Fragment key={`${crumb.label}-${index}`}>
                      <li>
                        {isLast || !crumb.to ? (
                          <span
                            aria-current={isLast ? 'page' : undefined}
                            style={{
                              color: isLast
                                ? 'var(--color-content)'
                                : 'var(--color-content-subtle)',
                              fontWeight: isLast ? 600 : 400,
                            }}
                          >
                            {crumb.label}
                          </span>
                        ) : (
                          <Link
                            to={crumb.to}
                            params={crumb.params}
                            style={{
                              textDecoration: 'none',
                              color: 'var(--color-content-subtle)',
                              fontWeight: 500,
                            }}
                          >
                            {crumb.label}
                          </Link>
                        )}
                      </li>
                      {!isLast ? (
                        <li
                          aria-hidden
                          style={{
                            display: 'flex',
                            alignItems: 'center',
                            color: 'var(--color-content-subtle)',
                          }}
                        >
                          <ChevronRightIcon size={13} />
                        </li>
                      ) : null}
                    </React.Fragment>
                  )
                })}
              </ol>
            </nav>
          </div>
          {primary}
        </div>

        <ActionBar>
          {actions}
          <ConnectionStatusBadge />
          <ThemeToggle />
          <LocaleMenu />
        </ActionBar>
      </ActionBar>
      <Divider />
    </header>
  )
}
