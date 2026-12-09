import type { CSSProperties, ReactNode } from 'react'

export function PageBody({
  children,
  maxWidth = '1200px',
}: {
  children: ReactNode
  maxWidth?: string
}) {
  return (
    <div style={{ flex: 1, minHeight: 0, overflowY: 'auto' }}>
      <main
        style={{
          width: '100%',
          maxWidth,
          marginInline: 'auto',
          padding: 'var(--spacing-5)',
          display: 'flex',
          flexDirection: 'column',
          gap: 'var(--spacing-5)',
          boxSizing: 'border-box',
        }}
      >
        {children}
      </main>
    </div>
  )
}

export function PageTitle({
  title,
  description,
  actions,
}: {
  title: ReactNode
  description?: ReactNode
  actions?: ReactNode
}) {
  return (
    <div
      style={{
        display: 'flex',
        alignItems: 'flex-start',
        justifyContent: 'space-between',
        gap: 'var(--spacing-4)',
        flexWrap: 'wrap',
      }}
    >
      <div
        style={{
          display: 'flex',
          flexDirection: 'column',
          gap: 'var(--spacing-1)',
          minWidth: 0,
        }}
      >
        <h1
          style={{
            margin: 0,
            color: 'var(--color-content)',
            fontFamily: 'var(--title-large-font-family, var(--base-font-ui))',
            fontSize: 'var(--title-large-font-size, 20px)',
            fontWeight: 'var(--title-large-font-weight, 600)',
            lineHeight: 'var(--title-large-line-height, 1.3)',
          }}
        >
          {title}
        </h1>
        {description ? (
          <div
            style={{
              color: 'var(--color-content-subtle)',
              fontSize: 'var(--body-small-font-size, 13px)',
              lineHeight: 1.5,
            }}
          >
            {description}
          </div>
        ) : null}
      </div>
      {actions ? (
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: 'var(--spacing-2)',
            flexShrink: 0,
          }}
        >
          {actions}
        </div>
      ) : null}
    </div>
  )
}

export function SectionHeader({
  title,
  actions,
}: {
  title: ReactNode
  actions?: ReactNode
}) {
  return (
    <div
      style={{
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'space-between',
        gap: 'var(--spacing-3)',
        flexWrap: 'wrap',
      }}
    >
      <h2
        style={{
          margin: 0,
          color: 'var(--color-content)',
          fontSize: 'var(--title-small-font-size, 14px)',
          fontWeight: 600,
        }}
      >
        {title}
      </h2>
      {actions ? (
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: 'var(--spacing-2)',
            flexWrap: 'wrap',
          }}
        >
          {actions}
        </div>
      ) : null}
    </div>
  )
}

export function CardGrid({
  children,
  minColumnWidth = '320px',
  style,
}: {
  children: ReactNode
  minColumnWidth?: string
  style?: CSSProperties
}) {
  return (
    <div
      style={{
        display: 'grid',
        gridTemplateColumns: `repeat(auto-fill, minmax(${minColumnWidth}, 1fr))`,
        gap: 'var(--spacing-4)',
        ...style,
      }}
    >
      {children}
    </div>
  )
}

export function StatGrid({ children }: { children: ReactNode }) {
  return (
    <div
      style={{
        display: 'grid',
        gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))',
        gap: 'var(--spacing-4)',
      }}
    >
      {children}
    </div>
  )
}

export function FormGrid({ children }: { children: ReactNode }) {
  return (
    <div
      style={{
        display: 'grid',
        gridTemplateColumns: 'repeat(auto-fit, minmax(260px, 1fr))',
        gap: 'var(--spacing-4)',
      }}
    >
      {children}
    </div>
  )
}

export function Stack({
  children,
  gap = 'var(--spacing-3)',
}: {
  children: ReactNode
  gap?: string
}) {
  return (
    <div
      style={{
        display: 'flex',
        flexDirection: 'column',
        gap,
        minWidth: 0,
      }}
    >
      {children}
    </div>
  )
}

export function Inline({
  children,
  gap = 'var(--spacing-2)',
  justify,
  align = 'center',
  wrap = true,
}: {
  children: ReactNode
  gap?: string
  justify?: CSSProperties['justifyContent']
  align?: CSSProperties['alignItems']
  wrap?: boolean
}) {
  return (
    <div
      style={{
        display: 'flex',
        alignItems: align,
        justifyContent: justify,
        gap,
        flexWrap: wrap ? 'wrap' : 'nowrap',
        minWidth: 0,
      }}
    >
      {children}
    </div>
  )
}

export function TruncatedText({
  children,
  title,
  muted = false,
  mono = false,
}: {
  children: ReactNode
  title?: string
  muted?: boolean
  mono?: boolean
}) {
  return (
    <span
      title={title}
      style={{
        display: 'block',
        minWidth: 0,
        overflow: 'hidden',
        textOverflow: 'ellipsis',
        whiteSpace: 'nowrap',
        color: muted ? 'var(--color-content-subtle)' : 'inherit',
        fontFamily: mono ? 'var(--base-font-mono)' : undefined,
        fontSize: mono ? '12px' : undefined,
      }}
    >
      {children}
    </span>
  )
}
