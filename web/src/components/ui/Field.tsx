import type { ReactNode } from 'react'

/** The look of a text field, a number or a list: the same everywhere (hover, focus and errors come from index.css). */
export const INPUT = 'h-9 w-full rounded-md border border-line bg-bg-2 px-3 text-sm text-fg outline-none disabled:opacity-60'

/**
 * A field with its label above, one line of help under it and, when the value
 * is refused, the reason in red in place of the help.
 */
export function Field({ label, help, error, children, className = '' }: { label: ReactNode; help?: ReactNode; error?: ReactNode; children: ReactNode; className?: string }) {
  return (
    <label className={`block min-w-0 text-sm ${className}`}>
      <span className="mb-1 block font-medium">{label}</span>
      {children}
      {error ? (
        <span role="alert" className="mt-1 block text-xs text-err">
          {error}
        </span>
      ) : (
        help && <span className="mt-1 block text-xs text-muted">{help}</span>
      )}
    </label>
  )
}
