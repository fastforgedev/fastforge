import type { ReactNode } from 'react'
import { Splitter, SplitterPanel } from '@dazzlabs/dazzui'

export function MasterDetailPane({
  list,
  detail,
  defaultListSize = 30,
  minListSize = 20,
  maxListSize = 46,
}: {
  list: ReactNode
  detail: ReactNode
  defaultListSize?: number
  minListSize?: number
  maxListSize?: number
}) {
  return (
    <div style={{ flex: 1, minHeight: 0, display: 'flex', overflow: 'hidden' }}>
      <Splitter
        orientation="horizontal"
        style={{ flex: 1, minHeight: 0, width: '100%' }}
      >
        <SplitterPanel
          defaultSize={defaultListSize}
          minSize={minListSize}
          maxSize={maxListSize}
          style={{
            display: 'flex',
            flexDirection: 'column',
            minWidth: 0,
            minHeight: 0,
            overflow: 'hidden',
            backgroundColor: 'var(--color-surface-subtle, var(--color-surface))',
          }}
        >
          {list}
        </SplitterPanel>
        <SplitterPanel
          defaultSize={100 - defaultListSize}
          minSize={40}
          style={{
            display: 'flex',
            flexDirection: 'column',
            minWidth: 0,
            minHeight: 0,
            overflow: 'hidden',
            backgroundColor: 'var(--color-surface)',
          }}
        >
          {detail}
        </SplitterPanel>
      </Splitter>
    </div>
  )
}

export function StatusDot({
  tone = 'neutral',
}: {
  tone?: 'success' | 'warning' | 'danger' | 'info' | 'neutral'
}) {
  const color =
    tone === 'success'
      ? 'var(--color-success-500, #22c55e)'
      : tone === 'warning'
        ? 'var(--color-warning-500, #f59e0b)'
        : tone === 'danger'
          ? 'var(--color-danger-500, #ef4444)'
          : tone === 'info'
            ? 'var(--color-info-500, #3b82f6)'
            : 'var(--color-content-subtle)'

  return (
    <span
      aria-hidden
      style={{
        width: '7px',
        height: '7px',
        borderRadius: '999px',
        backgroundColor: color,
        flexShrink: 0,
        display: 'inline-block',
      }}
    />
  )
}

export function MasterListRow({
  active,
  title,
  subtitle,
  leading,
  trailing,
  onClick,
}: {
  active: boolean
  title: ReactNode
  subtitle?: ReactNode
  leading?: ReactNode
  trailing?: ReactNode
  onClick: () => void
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-current={active ? 'true' : undefined}
      style={{
        width: '100%',
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'space-between',
        gap: 'var(--spacing-2-5, 10px)',
        paddingBlock: 'var(--spacing-2-5, 10px)',
        paddingInline: 'var(--spacing-3)',
        border: 'none',
        borderBottom: 'var(--stroke-hairline, 1px) solid var(--color-border)',
        backgroundColor: active
          ? 'var(--color-surface-raised, var(--color-surface-muted))'
          : 'transparent',
        color: 'var(--color-content)',
        textAlign: 'left',
        cursor: 'pointer',
        fontFamily: 'inherit',
      }}
    >
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          gap: 'var(--spacing-2)',
          minWidth: 0,
          flex: 1,
        }}
      >
        {leading}
        <div
          style={{
            display: 'flex',
            flexDirection: 'column',
            gap: '2px',
            minWidth: 0,
            flex: 1,
          }}
        >
          <span
            style={{
              fontSize: '13px',
              fontWeight: active ? 600 : 500,
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              whiteSpace: 'nowrap',
            }}
          >
            {title}
          </span>
          {subtitle ? (
            <span
              style={{
                fontSize: '11px',
                color: 'var(--color-content-subtle)',
                overflow: 'hidden',
                textOverflow: 'ellipsis',
                whiteSpace: 'nowrap',
                fontFamily: 'var(--base-font-mono)',
              }}
            >
              {subtitle}
            </span>
          ) : null}
        </div>
      </div>
      {trailing ? (
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: 'var(--spacing-1-5, 6px)',
            flexShrink: 0,
          }}
        >
          {trailing}
        </div>
      ) : null}
    </button>
  )
}
