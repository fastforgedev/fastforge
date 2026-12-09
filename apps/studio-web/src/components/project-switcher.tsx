import { useState } from 'react'
import { Link } from '@tanstack/react-router'
import {
  Divider,
  EmptyState,
  Popover,
  SearchField,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
} from '@dazzlabs/dazzui'
import { CheckIcon, ChevronsUpDownIcon, LayoutGridIcon } from 'lucide-react'
import type { Project } from 'studio-api-client'
import { BrandIcon } from '#/components/brand-icon'
import { useStudioSidebar } from '#/components/studio-sidebar'
import { useI18n } from '#/lib/i18n'

export function ProjectSwitcher({
  project,
  projects,
}: {
  project?: Project
  projects: Project[]
}) {
  const { isMobile } = useStudioSidebar()
  const { t } = useI18n()
  const [query, setQuery] = useState('')
  const [open, setOpen] = useState(false)

  const matches = projects.filter((candidate) =>
    candidate.name.toLowerCase().includes(query.trim().toLowerCase()),
  )

  return (
    <SidebarMenu>
      <SidebarMenuItem>
        <Popover
          open={open}
          onOpenChange={(next) => {
            setOpen(next)
            setQuery('')
          }}
          title={t('Projects')}
          width="18rem"
          align="start"
          side={isMobile ? 'bottom' : 'right'}
          trigger={
            <SidebarMenuButton
              size="large"
              variant="normal"
              icon={<BrandIcon size={20} />}
            >
              <span
                style={{
                  minWidth: 0,
                  flex: 1,
                  overflow: 'hidden',
                  textOverflow: 'ellipsis',
                  whiteSpace: 'nowrap',
                  textAlign: 'left',
                  fontWeight: 600,
                }}
              >
                {project ? project.name : 'Fastforge'}
              </span>
              <ChevronsUpDownIcon size={14} style={{ flexShrink: 0 }} />
            </SidebarMenuButton>
          }
        >
          <SearchField
            value={query}
            onValueChange={setQuery}
            aria-label={t('Search projects…')}
            placeholder={t('Search projects…')}
            size="small"
          />
          <nav
            aria-label={t('Projects')}
            style={{ maxHeight: '16rem', overflowY: 'auto', marginBlock: 'var(--spacing-2)' }}
          >
            <SidebarMenu>
              {matches.length === 0 ? (
                <SidebarMenuItem>
                  <EmptyState title={t('No matching project')} />
                </SidebarMenuItem>
              ) : (
                matches.map((candidate) => (
                  <SidebarMenuItem key={candidate.id}>
                    <SidebarMenuButton
                      variant="tinted"
                      active={project?.id === candidate.id}
                      render={
                        <Link
                          to="/p/$projectId"
                          params={{ projectId: candidate.id }}
                          onClick={() => setOpen(false)}
                          aria-current={
                            project?.id === candidate.id ? 'page' : undefined
                          }
                        />
                      }
                    >
                      <span
                        style={{
                          flex: 1,
                          minWidth: 0,
                          overflow: 'hidden',
                          textOverflow: 'ellipsis',
                          whiteSpace: 'nowrap',
                        }}
                      >
                        {candidate.name}
                      </span>
                      {project?.id === candidate.id ? (
                        <CheckIcon size={14} style={{ flexShrink: 0 }} />
                      ) : null}
                    </SidebarMenuButton>
                  </SidebarMenuItem>
                ))
              )}
            </SidebarMenu>
          </nav>
          <Divider />
          <SidebarMenu>
            <SidebarMenuItem>
              <SidebarMenuButton
                render={<Link to="/" onClick={() => setOpen(false)} />}
                icon={<LayoutGridIcon size={16} />}
                variant="plain"
              >
                <span>{t('All projects')}</span>
              </SidebarMenuButton>
            </SidebarMenuItem>
          </SidebarMenu>
        </Popover>
      </SidebarMenuItem>
    </SidebarMenu>
  )
}
