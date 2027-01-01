import type { ButtonHTMLAttributes, ReactNode } from 'react'

type Variant = 'primary' | 'secondary' | 'ghost' | 'danger'

/** One hierarchy for the whole interface: one primary action per area, secondary for the others, ghost in toolbars, danger to delete. */
const styles: Record<Variant, string> = {
  primary: 'bg-accent text-on-accent border-transparent shadow-sm enabled:hover:bg-accent/90 enabled:active:bg-accent/80',
  secondary: 'bg-card text-fg border-line shadow-sm enabled:hover:bg-line/60 enabled:hover:border-muted/40 enabled:active:bg-line',
  ghost: 'bg-transparent text-muted border-transparent enabled:hover:text-fg enabled:hover:bg-line/50 enabled:active:bg-line/70',
  danger: 'bg-err/15 text-err border-err/40 enabled:hover:bg-err/25 enabled:active:bg-err/30',
}

/** Shared by the buttons and the links drawn as buttons. */
export const BUTTON_BASE =
  'inline-flex max-w-full shrink-0 select-none items-center justify-center rounded-md border font-medium transition-[background-color,border-color,color,box-shadow] duration-150 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent disabled:cursor-not-allowed disabled:opacity-45 disabled:shadow-none [&_svg]:shrink-0'

/** Classes of a button of this variant and size, for a `<Link>` or an `<a>` that must look like one. */
export function buttonClass(variant: Variant = 'secondary', size: 'sm' | 'md' = 'md'): string {
  const pad = size === 'sm' ? 'h-8 px-2.5 text-xs gap-1.5' : 'h-9 px-3.5 text-sm gap-2'
  return `${BUTTON_BASE} ${pad} ${styles[variant]}`
}

interface Props extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: Variant
  size?: 'sm' | 'md'
  icon?: ReactNode
  /**
   * When set, the button is disabled and this text explains why (tooltip and
   * accessible description). Every inactive control must say why.
   */
  disabledReason?: string | null
}

export function Button({ variant = 'secondary', size = 'md', icon, disabledReason, className = '', children, title, ...rest }: Props) {
  const disabled = Boolean(disabledReason) || rest.disabled
  const label = children ?? null
  return (
    <button
      type="button"
      {...rest}
      disabled={disabled}
      title={disabledReason ?? title}
      aria-description={disabledReason ?? undefined}
      className={`${buttonClass(variant, size)} ${className}`}
    >
      {icon}
      {label}
    </button>
  )
}

/** Square icon-only button; `label` is required for screen readers. */
export function IconButton({ label, icon, disabledReason, className = '', ...rest }: Omit<Props, 'children'> & { label: string; icon: ReactNode }) {
  const disabled = Boolean(disabledReason) || rest.disabled
  return (
    <button
      type="button"
      {...rest}
      disabled={disabled}
      aria-label={label}
      title={disabledReason ? `${label} — ${disabledReason}` : label}
      className={`inline-flex size-8 shrink-0 items-center justify-center rounded-md text-muted transition-colors enabled:hover:bg-line/60 enabled:hover:text-fg enabled:active:bg-line disabled:cursor-not-allowed disabled:opacity-40 ${className}`}
    >
      {icon}
    </button>
  )
}
