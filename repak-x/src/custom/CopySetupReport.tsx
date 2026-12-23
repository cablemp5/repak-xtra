// repakxtra: while the report is read, the button takes the header's Scanning look, shown only past 300 ms
import { useCallback, useRef, useState } from 'react'
import { AnimatePresence, motion } from 'framer-motion'
import { createPortal } from 'react-dom'
import { syncInert, useDialogFocus } from './dialogFocus'
import { invoke } from '@tauri-apps/api/core'
import { Check, ClipboardCopy } from 'lucide-react'
import type { useAlert } from '../components/AlertHandler'
import { DISCORD_LIMIT, gatherReport, type ReportStage } from './setupReport'
import { useShownBusy } from './shownBusy'

export const reportHint = 'Includes enabled mod names, subfolders, and recent diagnostics. Full PC paths are hidden.'

type Alert = ReturnType<typeof useAlert>

export const copyText = (text: string) => navigator.clipboard.writeText(text).catch(() => invoke('copy_to_clipboard', { text }))

async function saveTxt(text: string, alert: Alert) {
  try {
    const { save } = await import('@tauri-apps/plugin-dialog')
    const target = await save({ defaultPath: 'repakxtra-setup-report.txt', filters: [{ name: 'Text', extensions: ['txt'] }] })
    if (!target) return
    const { writeFile } = await import('@tauri-apps/plugin-fs')
    await writeFile(target, new TextEncoder().encode(text.replace(/^```\n|\n```$/g, '')))
    alert.success('Setup report saved', 'Attach the .txt file to your Discord message.')
  } catch (e) {
    alert.warning('Not saved', String(e))
  }
}

export default function CopySetupReport({ alert, className = 'action-btn', label = 'Review setup report' }: { alert: Alert; className?: string; label?: string }) {
  const [busy, setBusy] = useState(false)
  const [copied, setCopied] = useState(false)
  const [stage, setStage] = useState<ReportStage>('setup')
  const spin = useShownBusy(busy)
  const [report, setReport] = useState('')
  const opener = useRef<HTMLButtonElement>(null)
  const close = () => setReport('')
  // Return focus when the overlay actually leaves the DOM, including after an animated exit.
  const overlay = useCallback((node: HTMLDivElement | null) => {
    if (node) return
    requestAnimationFrame(() => {
      const button = opener.current
      if (!button) return
      syncInert(false)
      if (document.activeElement === document.body || document.activeElement === button.closest('[role="dialog"]')) button.focus()
    })
  }, [])
  const focus = useDialogFocus(Boolean(report), close)
  const run = async () => {
    if (busy) return // one report at a time: a second click never races the first to the clipboard
    setBusy(true)
    try {
      if (!report) {
        setStage('setup')
        setReport(await gatherReport(setStage))
        return
      }
      const text = report
      await copyText(text)
      close()
      setCopied(true); setTimeout(() => setCopied(false), 3000)
      if (text.length <= DISCORD_LIMIT) {
        alert.success('Setup report copied', 'Paste it in your Discord help message.')
        return
      }
      const id = alert.info('Setup report copied', `It is ${text.length.toLocaleString()} characters, over Discord's ${DISCORD_LIMIT.toLocaleString()} limit. Save it as .txt and attach the file, or paste only the summary at the top.`, {
        duration: 15000,
        action: { label: 'Save as .txt', onClick: () => { alert.dismissAlert(id); saveTxt(text, alert) } },
      })
    } catch (e) {
      alert.warning(report ? 'Could not copy the report' : 'Could not read the report', String(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <><button ref={opener} type="button" className={`${className}${spin ? ' is-working' : ''}`} aria-disabled={busy} aria-busy={busy} onClick={run}
      title={reportHint} aria-haspopup="dialog">
      {spin
        ? <span key={stage} className="scan-status-in t-shimmer-all" role="status"><ClipboardCopy size={14} aria-hidden="true" />{stage === 'setup' ? 'Reading setup' : 'Scanning mods'}</span>
        : <>{copied ? <Check size={14} /> : <ClipboardCopy size={14} />}{' '}
          <span key={copied ? 'copied' : 'idle'} className={copied ? 't-text-in' : undefined}>{copied ? 'Copied' : label}</span></>}
    </button>
    {createPortal(<AnimatePresence>{report && <motion.div ref={overlay} className="modal-overlay" exit={{ opacity: 0 }} transition={{ duration: 0.12 }} onClick={e => { e.stopPropagation(); close() }}>
      <motion.div className="modal-content settings-report" initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} transition={{ duration: 0.15 }} role="dialog" aria-modal="true" aria-label="Setup report"
        ref={focus.ref} tabIndex={-1} onClick={e => e.stopPropagation()}
        onKeyDown={e => { if (e.key === 'Escape') { e.stopPropagation(); close() } else focus.onKeyDown(e) }}>
        <div className="modal-header"><h2>Setup report</h2><button type="button" className="modal-close" aria-label="Close" onClick={close}>×</button></div>
        <div className="modal-body">
          <p>Review what you’ll copy. Nothing is sent automatically.</p>
          <pre tabIndex={0}>{report}</pre>
        </div>
        <div className="modal-footer">
          <button type="button" className="lo-text-btn" onClick={close}>Cancel</button>
          <button type="button" className="btn-primary" onClick={run} disabled={busy}>Copy report</button>
        </div>
      </motion.div>
    </motion.div>}</AnimatePresence>, document.body)}</>
  )
}
