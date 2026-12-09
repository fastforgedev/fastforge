import { useConnection } from '#/lib/connection'
import { useI18n } from '#/lib/i18n'

export function StatusBar({ projectPath }: { projectPath?: string }) {
  const { status, credentials, meta } = useConnection()
  const { t } = useI18n()

  const dotColor =
    status === 'connected'
      ? 'var(--color-success-500, #22c55e)'
      : status === 'connecting'
        ? 'var(--color-info-500, #3b82f6)'
        : status === 'error'
          ? 'var(--color-danger-500, #ef4444)'
          : 'var(--color-content-subtle)'

  return (
    <footer
      style={{
        height: '26px',
        flexShrink: 0,
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'space-between',
        gap: 'var(--spacing-4)',
        paddingInline: 'var(--spacing-3)',
        borderTop: 'var(--stroke-hairline, 1px) solid var(--color-border)',
        backgroundColor: 'var(--color-surface-column)',
        color: 'var(--color-content-subtle)',
        fontSize: '11px',
        userSelect: 'none',
      }}
    >
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          gap: 'var(--spacing-3)',
          minWidth: 0,
          overflow: 'hidden',
        }}
      >
        <span
          style={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: '6px',
            flexShrink: 0,
          }}
        >
          <span
            aria-hidden
            style={{
              width: '7px',
              height: '7px',
              borderRadius: '999px',
              backgroundColor: dotColor,
              display: 'inline-block',
            }}
          />
          <span>
            {status === 'connected'
              ? credentials?.serverUrl ?? t('Connected')
              : t('Disconnected')}
          </span>
        </span>
        {projectPath ? (
          <span
            title={projectPath}
            style={{
              minWidth: 0,
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              whiteSpace: 'nowrap',
              fontFamily: 'var(--base-font-mono)',
            }}
          >
            {projectPath}
          </span>
        ) : null}
      </div>

      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          gap: 'var(--spacing-3)',
          flexShrink: 0,
          fontFamily: 'var(--base-font-mono)',
        }}
      >
        {meta ? (
          <span>
            fastforge {meta.fastforgeVersion} · {meta.os}/{meta.arch}
          </span>
        ) : null}
      </div>
    </footer>
  )
}
