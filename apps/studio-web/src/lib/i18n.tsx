import * as React from 'react'

export type Locale = 'en' | 'zh-CN'

const STORAGE_KEY = 'fastforge-studio-locale'

type Entry = Partial<Record<Locale, string>>

const messages: Record<string, Entry | undefined> = {
  // Brand & Shell
  'Fastforge Studio': { 'zh-CN': 'Fastforge Studio' },
  'Build, package, and publish your apps with Fastforge Studio.': {
    'zh-CN': '使用 Fastforge Studio 构建、打包和发布应用。',
  },
  Navigation: { 'zh-CN': '导航' },
  Close: { 'zh-CN': '关闭' },
  Cancel: { 'zh-CN': '取消' },
  Delete: { 'zh-CN': '删除' },
  Refresh: { 'zh-CN': '刷新' },
  Open: { 'zh-CN': '打开' },
  Copy: { 'zh-CN': '复制' },
  Copied: { 'zh-CN': '已复制' },
  Back: { 'zh-CN': '返回' },
  Loading: { 'zh-CN': '加载中…' },
  'Loading…': { 'zh-CN': '加载中…' },
  'Coming soon': { 'zh-CN': '即将推出' },

  // Appearance & Language
  Appearance: { 'zh-CN': '外观' },
  'Toggle theme': { 'zh-CN': '切换主题' },
  Light: { 'zh-CN': '浅色' },
  Dark: { 'zh-CN': '深色' },
  Theme: { 'zh-CN': '主题' },
  Default: { 'zh-CN': '默认' },
  Language: { 'zh-CN': '语言' },
  English: { 'zh-CN': 'English' },
  '简体中文': { 'zh-CN': '简体中文' },

  // Navigation items
  Project: { 'zh-CN': '项目' },
  Projects: { 'zh-CN': '项目列表' },
  'All projects': { 'zh-CN': '所有项目' },
  'Search projects…': { 'zh-CN': '搜索项目…' },
  'No matching project': { 'zh-CN': '没有匹配的项目' },
  Overview: { 'zh-CN': '概览' },
  Workflows: { 'zh-CN': '工作流' },
  Runs: { 'zh-CN': '运行记录' },
  Stores: { 'zh-CN': '应用商店' },
  Settings: { 'zh-CN': '设置' },
  'Coming Soon': { 'zh-CN': '即将推出' },

  // Connection
  Connected: { 'zh-CN': '已连接' },
  Connecting: { 'zh-CN': '连接中' },
  Disconnected: { 'zh-CN': '未连接' },
  'Connection error': { 'zh-CN': '连接失败' },
  'Connect to local Fastforge Studio': {
    'zh-CN': '连接到本地 Fastforge Studio',
  },
  'Run `fastforge studio` in your terminal to start a local server, or enter its URL and token below.':
    {
      'zh-CN':
        '在终端中运行 `fastforge studio` 启动本地服务，或在下方输入服务地址和令牌。',
    },
  'Quick start': { 'zh-CN': '快速开始' },
  'Server URL': { 'zh-CN': '服务地址' },
  'Access token': { 'zh-CN': '访问令牌' },
  'Paste the token printed by `fastforge studio`': {
    'zh-CN': '粘贴 `fastforge studio` 输出的访问令牌',
  },
  Connect: { 'zh-CN': '连接' },
  'Connecting…': { 'zh-CN': '正在连接…' },
  Disconnect: { 'zh-CN': '断开连接' },
  Retry: { 'zh-CN': '重试' },
  'Server connection': { 'zh-CN': '服务器连接' },
  'Could not reach the local Studio server. Make sure `fastforge studio` is running and the token is valid.':
    {
      'zh-CN':
        '无法连接到本地 Studio 服务。请确认 `fastforge studio` 正在运行且令牌有效。',
    },
  'Server URL and token are required.': {
    'zh-CN': '请输入服务地址和访问令牌。',
  },
  'Local server': { 'zh-CN': '本地服务' },

  // Projects Home
  'Local Projects': { 'zh-CN': '本地项目' },
  'Manage local repositories registered with this Studio server.': {
    'zh-CN': '管理已注册到此 Studio 服务的本地项目目录。',
  },
  'Add project': { 'zh-CN': '添加项目' },
  'Add local project': { 'zh-CN': '添加本地项目' },
  'Project directory path': { 'zh-CN': '项目目录路径' },
  'Absolute path to the local project directory.': {
    'zh-CN': '本地项目目录的绝对路径。',
  },
  'Project name (optional)': { 'zh-CN': '项目名称（可选）' },
  'Defaults to the directory name.': { 'zh-CN': '默认使用目录名称。' },
  'Register project': { 'zh-CN': '注册项目' },
  'Registering…': { 'zh-CN': '正在注册…' },
  'No projects registered yet': { 'zh-CN': '尚未注册任何项目' },
  'Path not found on disk': { 'zh-CN': '磁盘上未找到该路径' },
  'Remove registration': { 'zh-CN': '移除注册' },
  'Remove project registration?': { 'zh-CN': '确认移除项目注册？' },
  'This removes the project from Studio only. Files on disk are not modified.':
    {
      'zh-CN': '这仅会从 Studio 中移除该项目，不会修改磁盘上的文件。',
    },
  'Last run': { 'zh-CN': '最近运行' },
  'Never run': { 'zh-CN': '尚未运行' },
  'Has config': { 'zh-CN': '已配置' },
  'No config': { 'zh-CN': '未配置' },

  // Project Overview & Analysis
  'Project Overview': { 'zh-CN': '项目概览' },
  'Project Analysis': { 'zh-CN': '项目分析' },
  Framework: { 'zh-CN': '框架' },
  Builders: { 'zh-CN': '构建器' },
  Platforms: { 'zh-CN': '平台' },
  Configuration: { 'zh-CN': '配置状态' },
  'Workflow count': { 'zh-CN': '工作流数量' },
  'Configured stores': { 'zh-CN': '已配置商店' },
  Unknown: { 'zh-CN': '未知' },
  None: { 'zh-CN': '无' },
  Valid: { 'zh-CN': '有效' },
  Invalid: { 'zh-CN': '无效' },
  'Not configured': { 'zh-CN': '未配置' },

  // Diagnostics
  'Doctor Diagnostics': { 'zh-CN': '环境诊断' },
  'Re-run diagnostics': { 'zh-CN': '重新诊断' },
  'Running diagnostics…': { 'zh-CN': '正在运行诊断…' },
  Passed: { 'zh-CN': '通过' },
  Warnings: { 'zh-CN': '警告' },
  Errors: { 'zh-CN': '错误' },
  OK: { 'zh-CN': '正常' },
  Warning: { 'zh-CN': '警告' },
  Error: { 'zh-CN': '错误' },
  Version: { 'zh-CN': '版本' },
  Path: { 'zh-CN': '路径' },
  Hint: { 'zh-CN': '提示' },

  // Recent Runs
  'Recent Runs': { 'zh-CN': '最近运行' },
  'View all runs': { 'zh-CN': '查看全部运行记录' },
  'No runs yet': { 'zh-CN': '暂无运行记录' },

  // Workflows
  'Workflows in this project': { 'zh-CN': '项目中的工作流' },
  'No workflows found': { 'zh-CN': '未找到工作流' },
  'Add YAML workflow files under `.fastforge/workflows/` or `.github/workflows/`.':
    {
      'zh-CN':
        '请在 `.fastforge/workflows/` 或 `.github/workflows/` 目录下添加 YAML 工作流文件。',
    },
  'Parse error': { 'zh-CN': '解析错误' },
  Triggers: { 'zh-CN': '触发条件' },
  Jobs: { 'zh-CN': '任务' },
  Steps: { 'zh-CN': '步骤' },
  'Run workflow': { 'zh-CN': '运行工作流' },
  'Starting run…': { 'zh-CN': '正在启动运行…' },
  'Workflow inputs': { 'zh-CN': '工作流输入参数' },
  'No dispatch inputs defined for this workflow.': {
    'zh-CN': '此工作流未定义手动触发输入参数。',
  },
  Required: { 'zh-CN': '必填' },
  'YAML source': { 'zh-CN': 'YAML 源码' },
  Structure: { 'zh-CN': '结构' },
  'Runs on': { 'zh-CN': '运行环境' },
  Needs: { 'zh-CN': '依赖' },
  Source: { 'zh-CN': '来源' },

  // Runs
  'Run History': { 'zh-CN': '运行历史' },
  Status: { 'zh-CN': '状态' },
  Kind: { 'zh-CN': '类型' },
  Title: { 'zh-CN': '标题' },
  Duration: { 'zh-CN': '耗时' },
  Started: { 'zh-CN': '开始时间' },
  All: { 'zh-CN': '全部' },
  Queued: { 'zh-CN': '排队中' },
  Running: { 'zh-CN': '运行中' },
  Success: { 'zh-CN': '成功' },
  Failed: { 'zh-CN': '失败' },
  Cancelled: { 'zh-CN': '已取消' },
  Skipped: { 'zh-CN': '已跳过' },
  Workflow: { 'zh-CN': '工作流' },
  'Cancel run': { 'zh-CN': '取消运行' },
  'Cancelling…': { 'zh-CN': '正在取消…' },
  'Delete run': { 'zh-CN': '删除记录' },
  'Delete this run?': { 'zh-CN': '确认删除此次运行记录？' },
  'Logs and metadata for this run will be permanently removed.': {
    'zh-CN': '此次运行的日志和元数据将被永久删除。',
  },
  Logs: { 'zh-CN': '日志' },
  'Filter logs…': { 'zh-CN': '筛选日志…' },
  'Auto-scroll': { 'zh-CN': '自动滚动' },
  'Copy logs': { 'zh-CN': '复制日志' },
  'No logs recorded yet.': { 'zh-CN': '暂无日志输出。' },
  'Live stream connected': { 'zh-CN': '实时日志已连接' },
  Artifacts: { 'zh-CN': '产物' },
  'No artifacts produced by this run.': { 'zh-CN': '此次运行未生成产物。' },
  Download: { 'zh-CN': '下载' },
  Size: { 'zh-CN': '大小' },
  'Exit code': { 'zh-CN': '退出码' },
  'No matching runs': { 'zh-CN': '没有符合条件的运行记录' },

  // Stage 2: Settings (Configuration, Packaging, Signing)
  Packaging: { 'zh-CN': '打包配置' },
  Signing: { 'zh-CN': '签名与密钥' },
  'Project Configuration': { 'zh-CN': '项目配置' },
  'Edit `.fastforge/config.yaml` directly on disk.': {
    'zh-CN': '直接编辑磁盘上的 `.fastforge/config.yaml`。',
  },
  'Native Packaging': { 'zh-CN': '原生打包文件' },
  'Edit platform-specific packaging metadata under `.fastforge/packaging/`.': {
    'zh-CN': '编辑 `.fastforge/packaging/` 下的各平台打包元数据文件。',
  },
  'Signing & Secrets': { 'zh-CN': '签名与密钥状态' },
  'Read-only readiness check for signing identities and store credentials. Raw secret values are never exposed.':
    {
      'zh-CN': '签名身份与商店凭据的只读就绪检查，绝不暴露原始密钥值。',
    },
  Save: { 'zh-CN': '保存' },
  'Saving…': { 'zh-CN': '正在保存…' },
  Saved: { 'zh-CN': '已保存' },
  Reload: { 'zh-CN': '重新加载' },
  Revision: { 'zh-CN': '修订版本' },
  'On disk': { 'zh-CN': '已保存' },
  'New file': { 'zh-CN': '新文件' },
  'Unsaved changes': { 'zh-CN': '未保存的更改' },
  'Initialize from template': { 'zh-CN': '使用模板初始化' },
  'File changed on disk': { 'zh-CN': '文件已在磁盘上被修改' },
  'The file was modified externally (409 Conflict). Reload to get the latest content before saving.':
    {
      'zh-CN': '文件已被外部修改（409 冲突）。请重新加载最新内容后再保存。',
    },
  'No packaging files available for this project.': {
    'zh-CN': '此项目暂无可用的原生打包配置。',
  },
  Configured: { 'zh-CN': '已配置' },
  Missing: { 'zh-CN': '缺失' },
  'No signing checks reported.': { 'zh-CN': '暂无签名检查项。' },

  // Stage 3: Stores
  'Store Connections': { 'zh-CN': '应用商店连接' },
  'Inspect configured app stores, credential readiness, and linked apps.': {
    'zh-CN': '查看已配置的应用商店、凭据就绪状态以及关联应用。',
  },
  Ready: { 'zh-CN': '就绪' },
  Unconfigured: { 'zh-CN': '未配置' },
  Apps: { 'zh-CN': '应用' },
  'Missing fields': { 'zh-CN': '缺失字段' },
  'No stores available.': { 'zh-CN': '暂无可用的应用商店。' },
  Credentials: { 'zh-CN': '凭据' },
  'Verify connection': { 'zh-CN': '验证连接' },
  'Verifying…': { 'zh-CN': '正在验证…' },
  'Verification result': { 'zh-CN': '验证结果' },
  'Checked at': { 'zh-CN': '检查时间' },
  'Configured Apps': { 'zh-CN': '已配置应用' },
  'No apps configured for this store.': {
    'zh-CN': '此商店尚未配置应用。',
  },
  Identifier: { 'zh-CN': '应用标识' },
  Platform: { 'zh-CN': '平台' },
  'Latest version': { 'zh-CN': '最新版本' },
  'Edit configuration': { 'zh-CN': '编辑配置' },

  // Store Catalog Editor
  'Catalog Editor': { 'zh-CN': '商店资料编辑器' },
  Pull: { 'zh-CN': '拉取' },
  'Dry-run Push': { 'zh-CN': '预演推送' },
  Push: { 'zh-CN': '推送' },
  'All limits passed': { 'zh-CN': '全部字数校验通过' },
  'App identifier': { 'zh-CN': '应用标识' },
  'Open app ID': { 'zh-CN': '打开应用 ID' },
  Load: { 'zh-CN': '加载' },
  'Locale Editor': { 'zh-CN': '多语言编辑' },
  'Matrix & Translate': { 'zh-CN': '多语言矩阵与翻译' },
  'Screenshots & Framer': { 'zh-CN': '截图与设备边框' },
  Locales: { 'zh-CN': '语言列表' },
  Locale: { 'zh-CN': '语言' },
  'No locales yet.': { 'zh-CN': '暂无语言配置。' },
  'Select or add a locale to start editing.': {
    'zh-CN': '选择或添加一个语言开始编辑。',
  },
  'Add a locale such as en-US or zh-Hans from the left panel.': {
    'zh-CN': '请在左侧添加例如 en-US 或 zh-Hans 语言。',
  },
  'Editing locale': { 'zh-CN': '正在编辑语言' },
  'Real-time character limits match official store submission requirements.': {
    'zh-CN': '实时字数校验遵循官方应用商店提交规范。',
  },
  'Catalog locales saved to disk.': { 'zh-CN': '商店多语言资料已保存到磁盘。' },
  'Multi-Locale Comparison Matrix': { 'zh-CN': '多语言横向对比矩阵' },
  'Compare field completion and character compliance side by side. Click any locale cell to jump directly to editing it.':
    {
      'zh-CN': '横向对比各语言字段完成度与字数合规状态，点击任意单元格即可跳转编辑。',
    },
  'Add at least one locale to compare.': { 'zh-CN': '请至少添加一个语言进行对比。' },
  Field: { 'zh-CN': '字段' },
  Limit: { 'zh-CN': '字数上限' },
  'Batch Translation Assist': { 'zh-CN': '批量翻译辅助' },
  'Translate missing fields from a source locale using an OpenAI-compatible endpoint with automatic character-limit rules, or export a ready-to-use LLM prompt without an API key.':
    {
      'zh-CN':
        '使用 OpenAI 兼容接口将基准语言批量翻译至目标语言（自动附带字数上限约束），未配置 API Key 时可直接导出结构化 Prompt。',
    },
  'Translating…': { 'zh-CN': '正在翻译…' },
  'Translate / Generate Prompt': { 'zh-CN': '批量翻译 / 生成 Prompt' },
  'Source locale': { 'zh-CN': '源语言' },
  'Target locales': { 'zh-CN': '目标语言' },
  'API Base URL (OpenAI-compatible)': { 'zh-CN': 'API 地址（OpenAI 兼容）' },
  Model: { 'zh-CN': '模型' },
  'API Key (optional, never stored)': { 'zh-CN': 'API Key（可选，不持久化存储）' },
  'Leave blank to use server env var or generate a copyable LLM prompt.': {
    'zh-CN': '留空将使用服务端环境变量，或生成可直接复制的翻译 Prompt。',
  },
  'Overwrite non-empty target fields': { 'zh-CN': '覆盖目标语言中已填写的字段' },
  'Select at least one target locale to translate.': {
    'zh-CN': '请至少选择一个目标语言。',
  },
  'Translation preview': { 'zh-CN': '翻译结果预览' },
  'Apply to draft': { 'zh-CN': '应用到编辑草稿' },
  'Translations applied to editor draft. Review character counts and click Save.': {
    'zh-CN': '翻译结果已应用到草稿，请复核字数后点击保存。',
  },
  'Character-limit-aware prompt': { 'zh-CN': '带字数约束的翻译 Prompt' },
  'Copy prompt': { 'zh-CN': '复制 Prompt' },
  'Screenshot Gallery': { 'zh-CN': '截图画廊' },
  'Drag cards or use arrows to reorder screenshots. Filenames are prefixed 001_, 002_, … automatically for store push.':
    {
      'zh-CN': '拖拽卡片或使用箭头调整截图顺序，文件名将自动按 001_、002_ 编号以便商店推送。',
    },
  'Save order': { 'zh-CN': '保存排序' },
  'Upload screenshot': { 'zh-CN': '上传截图' },
  'Device display type': { 'zh-CN': '设备截图类型' },
  'No screenshots for this locale and device type.': {
    'zh-CN': '当前语言与设备类型下暂无截图。',
  },
  'Upload a raw screenshot or generate one with the Device Frame Composer below.': {
    'zh-CN': '请上传原始截图，或使用下方的设备边框合成器生成合规截图。',
  },
  'Screenshot uploaded to catalog.': { 'zh-CN': '截图已上传至商店目录。' },
  'Screenshot order saved.': { 'zh-CN': '截图排序已保存。' },
  'Screenshot deleted.': { 'zh-CN': '截图已删除。' },
  'Framed PNG saved to catalog screenshots.': {
    'zh-CN': '带边框 PNG 截图已保存到商店目录。',
  },
  'Use in Device Framer': { 'zh-CN': '加载到设备边框合成器' },
  'Device Frame Screenshot Composer': { 'zh-CN': '设备边框截图合成器' },
  'Wrap raw app screenshots in compliant store resolutions with device bezels, gradient backgrounds, and marketing headlines.':
    {
      'zh-CN': '为原始应用截图套上设备边框、渐变背景和营销标题，直接导出符合商店尺寸规范的 PNG。',
    },
  'Export PNG': { 'zh-CN': '导出 PNG' },
  'Save to Catalog': { 'zh-CN': '保存到商店目录' },
  'Target resolution preset': { 'zh-CN': '目标分辨率预设' },
  'Source screenshot image': { 'zh-CN': '原始截图素材' },
  'Choose image…': { 'zh-CN': '选择图片…' },
  'Or click ✨ on any gallery screenshot above': {
    'zh-CN': '或点击上方画廊中的 ✨ 按钮载入现有截图',
  },
  Headline: { 'zh-CN': '主标题' },
  Subtitle: { 'zh-CN': '副标题' },
  'Output filename slug': { 'zh-CN': '输出文件名前缀' },
  'Background gradient': { 'zh-CN': '背景渐变' },
  Start: { 'zh-CN': '起始色' },
  End: { 'zh-CN': '结束色' },
  Text: { 'zh-CN': '文字色' },
  Bezel: { 'zh-CN': '边框色' },
  'Live preview': { 'zh-CN': '实时预览' },
  'Unable to load store catalog.': { 'zh-CN': '无法加载商店资料目录。' },
}

type I18nContextValue = {
  locale: Locale
  setLocale: (locale: Locale) => void
  t: (key: string, values?: Record<string, string | number>) => string
}

const I18nContext = React.createContext<I18nContextValue | null>(null)

function initialLocale(): Locale {
  if (typeof window === 'undefined') return 'en'
  const stored = window.localStorage.getItem(STORAGE_KEY)
  if (stored === 'en' || stored === 'zh-CN') return stored
  const language = (window.navigator.language || 'en').toLowerCase()
  if (language.startsWith('zh')) return 'zh-CN'
  return 'en'
}

function interpolate(value: string, values?: Record<string, string | number>) {
  if (!values) return value
  return value.replace(/\{(\w+)\}/g, (_, name: string) =>
    String(values[name] ?? `{${name}}`),
  )
}

export function translate(
  locale: Locale,
  key: string,
  values?: Record<string, string | number>,
) {
  const entry = messages[key]
  return interpolate((entry && entry[locale]) ?? key, values)
}

export function I18nProvider({ children }: { children: React.ReactNode }) {
  const [locale, setLocaleState] = React.useState<Locale>(initialLocale)

  const setLocale = React.useCallback((nextLocale: Locale) => {
    window.localStorage.setItem(STORAGE_KEY, nextLocale)
    setLocaleState(nextLocale)
  }, [])

  const t = React.useCallback(
    (key: string, values?: Record<string, string | number>) =>
      translate(locale, key, values),
    [locale],
  )

  React.useEffect(() => {
    document.documentElement.lang = locale
    document.title = t('Fastforge Studio')
  }, [locale, t])

  const value = React.useMemo(
    () => ({ locale, setLocale, t }),
    [locale, setLocale, t],
  )

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>
}

export function useI18n() {
  const value = React.useContext(I18nContext)
  if (!value) throw new Error('useI18n must be used inside I18nProvider')
  return value
}
