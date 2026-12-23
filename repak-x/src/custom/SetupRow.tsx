// repakxtra: one part of Setup on one line: its name, what it is for or what is wrong, and its controls on the right
import { type ReactNode, useId, useState } from 'react'
import { Check, ChevronRight, CircleAlert } from 'lucide-react'

/** `more` folds under the name. `note` is a second, plain line: the way out of a warning. */
export function SetupRow({ name, line, warn = false, note, right, more, startOpen = false }: {
  name: string; line: ReactNode; warn?: boolean; note?: ReactNode; right?: ReactNode; more?: ReactNode; startOpen?: boolean
}) {
  const [open, setOpen] = useState(startOpen)
  const id = useId()
  return (
    <>
      <div className="su-row">
        <div className="su-row-text">
          <h3>{more
            ? <button type="button" className="su-row-open" aria-expanded={open} aria-controls={id} onClick={() => setOpen(v => !v)}>
              {name}<ChevronRight size={14} className="su-caret" aria-hidden="true" /></button>
            : name}</h3>
          {warn
            ? <p className="su-row-warn t-rise-in" role="status"><CircleAlert size={14} aria-hidden="true" /><span>{line}</span></p>
            : <p>{line}</p>}
          {note && <p>{note}</p>}
        </div>
        {right && <div className="su-row-right">{right}</div>}
      </div>
      {more && <div id={id} className="t-acc-panel" data-open={open} ref={el => el?.toggleAttribute('inert', !open)}>
        <div className="t-acc-panel-inner"><div className="su-row-more">{more}</div></div>
      </div>}
    </>
  )
}

/** A good result: the check and its words are one green. */
export const SetupOk = ({ children }: { children: ReactNode }) => <span className="su-good"><Check size={14} strokeWidth={2.5} aria-hidden="true" />{children}</span>

/** A row's button: solid blue only for Setup's one next step, quiet otherwise. */
export const setupBtn = (primary = false) => (primary ? 'btn-primary su-main' : 'lo-text-btn su-main')
