import { AiSettings } from '../components/settings/AiSettings'
import { McpSettings } from '../components/settings/McpSettings'
import { SettingsSection } from '../components/settings/SettingsSection'
import { PageHeader } from '../components/ui/Card'
import { Tabs } from '../components/ui/Tabs'
import { useData } from '../data/DataContext'
import { t } from '../lib/i18n'
import { navigate, useLocation } from '../lib/router'
import type { Capabilities } from '../types/api'

type AiTab = 'recognition' | 'mcp'

/**
 * « IA » (administrators), out of the settings since 2027.01.01: object
 * recognition, and the MCP server for AI assistants (`?tab=mcp`). The old
 * address `/settings?section=ai` shows this page too.
 */
export function AiPage() {
  const { query } = useLocation()
  const { capabilities } = useData()
  const cap = (k: keyof Capabilities) => (capabilities ? Boolean(capabilities[k]) : null)
  const tab: AiTab = query.get('tab') === 'mcp' ? 'mcp' : 'recognition'
  const choose = (next: AiTab) => navigate(next === 'mcp' ? '/ai?tab=mcp' : '/ai', { replace: true })
  return (
    <>
      <PageHeader title={t('settings.artificialIntelligence')} description={t('aiPage.description')} />
      <div className="space-y-3">
        <Tabs
          tabs={[
            { key: 'recognition' as const, label: t('settings.aiTabRecognition') },
            { key: 'mcp' as const, label: t('settings.aiTabMcp') },
          ]}
          active={tab}
          onChange={choose}
        />
        {tab === 'recognition' ? (
          <SettingsSection title={t('settings.artificialIntelligence')} description={t('settings.optionalRecognizesObjectsPeopleVehicles')} available={cap('settings_write')}>
            <AiSettings />
          </SettingsSection>
        ) : (
          <SettingsSection title={t('settings.mcpServer')} description={t('settings.mcpServerDescription')} available={cap('mcp_available') === false ? false : cap('mcp')}>
            <McpSettings />
          </SettingsSection>
        )}
      </div>
    </>
  )
}
