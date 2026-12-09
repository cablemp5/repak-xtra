import React, { createContext, useContext, useState, useCallback, useEffect, useLayoutEffect, useRef, useMemo, memo } from 'react';
import type { ReactNode } from 'react';
import { motion, AnimatePresence, useMotionValue } from 'framer-motion';
import { Check, X } from 'lucide-react'; // repakxtra: a plain check for success, X for Clear all
import './ui/Alert.css';
import { alertSound } from '../custom/sounds' // repakxtra
import { quietToast } from '../custom/uiPrefs' // repakxtra
import { ToastAnnouncer, clockElapsed, holdClock, survivor, type ToastClock } from '../custom/toastA11y' // repakxtra
import { focusInto, topModal } from '../custom/dialogFocus' // repakxtra
import { useToastExit } from '../custom/toastExit' // repakxtra: retain the faded frame until removal
import { logProblem } from '../custom/toastLog' // repakxtra: problem toasts land in Logs, with Details

// Toast Icons
type ToastColor = 'success' | 'danger' | 'warning' | 'info' | 'default' | 'crash' | 'primary' | 'secondary';
type IconColor = Exclude<ToastColor, 'primary' | 'secondary'>;

const Icons: Record<IconColor, React.ReactNode> = {
    success: <Check size={18} strokeWidth={2.5} />,
    danger: (
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
            <circle cx="12" cy="12" r="10"></circle>
            <line x1="15" y1="9" x2="9" y2="15"></line>
            <line x1="9" y1="9" x2="15" y2="15"></line>
        </svg>
    ),
    warning: (
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
            <path d="M10.29 3.86L1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"></path>
            <line x1="12" y1="9" x2="12" y2="13"></line>
            <line x1="12" y1="17" x2="12.01" y2="17"></line>
        </svg>
    ),
    info: (
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
            <circle cx="12" cy="12" r="10"></circle>
            <line x1="12" y1="16" x2="12" y2="12"></line>
            <line x1="12" y1="8" x2="12.01" y2="8"></line>
        </svg>
    ),
    default: (
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
            <circle cx="12" cy="12" r="10"></circle>
            <line x1="12" y1="16" x2="12" y2="12"></line>
            <line x1="12" y1="8" x2="12.01" y2="8"></line>
        </svg>
    ),
    crash: (
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
            <path d="M10.29 3.86L1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"></path>
            <line x1="12" y1="9" x2="12" y2="13"></line>
            <line x1="12" y1="17" x2="12.01" y2="17"></line>
        </svg>
    )
};

type ToastAction = {
    label?: string;
    onClick?: (event: React.MouseEvent<HTMLButtonElement>) => void;
};

type Toast = {
    id: number;
    color?: ToastColor;
    variant?: string;
    title?: string;
    description?: string;
    duration?: number;
    createdAt?: number;
    icon?: React.ReactNode;
    hideIcon?: boolean;
    endContent?: React.ReactNode;
    action?: ToastAction | React.ReactNode;
    isLoading?: boolean;
    progressValue?: number;
    ownerModal?: HTMLElement | null; // repakxtra: the dialog open when this toast fired, if any
    [key: string]: unknown;
};

type PromiseToastState = {
    title?: string;
    description?: string;
    [key: string]: unknown;
};

type PromiseToastConfig = PromiseToastState | ((value: any) => PromiseToastState);

type AlertOptions = Partial<Toast> & {
    loading?: PromiseToastState;
    success?: PromiseToastConfig;
    error?: PromiseToastConfig;
};

type AlertContextValue = {
    showAlert: (alertConfig: AlertOptions) => number;
    dismissAlert: (id: number) => void;
    dismissAllAlerts: () => void;
    updateToast: (id: number, updates: AlertOptions) => void;
    success: (title: string, description?: string, options?: AlertOptions) => number;
    error: (title: string, description?: string, options?: AlertOptions) => number;
    warning: (title: string, description?: string, options?: AlertOptions) => number;
    info: (title: string, description?: string, options?: AlertOptions) => number;
    crash: (title?: string, description?: string, options?: AlertOptions) => number;
    promise: <T = any>(promiseOrFn: Promise<T> | (() => Promise<T>), options?: AlertOptions) => number;
};

type AlertProviderProps = {
    children: ReactNode;
    placement?: string;
};

// Create the Alert Context
const AlertContext = createContext<AlertContextValue | null>(null);

// Custom hook to use alerts from any component
export const useAlert = (): AlertContextValue => {
    const context = useContext(AlertContext);
    if (!context) {
        throw new Error('useAlert must be used within an AlertProvider');
    }
    return context;
};

// Default configuration
const DEFAULT_CONFIG = {
    placement: 'bottom-center', // bottom-center as requested
    maxVisible: 5,
    defaultDuration: 5000
};

// Alert Provider Component
export function AlertProvider({ children, placement = DEFAULT_CONFIG.placement }: AlertProviderProps) {
    const [toasts, setToasts] = useState<Toast[]>([]);
    const toastsNow = useRef(toasts); // repakxtra: read by dismissals, so their onDismiss runs once, outside a state update
    toastsNow.current = toasts;
    const clocksRef = useRef<Map<number, ToastClock>>(new Map()); // repakxtra: elapsed countdown per toast ID, kept across modal/background deck moves
    const [activeModal, setActiveModal] = useState<HTMLElement | null>(() => topModal()); // repakxtra: tracks open dialogs to layer and pause background toasts
    useEffect(() => {
        const sync = () => setActiveModal(prev => { const next = topModal(); return prev === next ? prev : next; });
        const mo = new MutationObserver(sync);
        mo.observe(document.body, { childList: true, subtree: true });
        sync();
        return () => mo.disconnect();
    }, []);

    // Add a new toast
    const showAlert = useCallback((alertConfig: AlertOptions) => {
        // repakxtra: a held toast keeps its id, so its caller's dismiss and update reach it when it shows later (FirstRun)
        const id = alertConfig.id ?? Date.now() + Math.random();
        if (quietToast({ ...alertConfig, id })) return id; // repakxtra: Minimal toasts skips everyday confirmations
        // repakxtra: the same problem again in the same stack while its toast is up is one notice (never deduplicate a dialog error against one hidden behind it)
        const owner = topModal();
        const same = toastsNow.current.find(t => (t.color === 'danger' || t.color === 'warning') && t.color === alertConfig.color
            && t.title === alertConfig.title && (t.fullText ?? t.description) === alertConfig.description && !t.isLoading
            && (t.ownerModal ?? null) === (owner ?? null));
        if (same) return same.id;
        const toast: Toast = {
            id,
            color: 'default',
            variant: 'flat',
            ...alertConfig,
            ...logProblem(alertConfig, () => dismissAlert(id)), // repakxtra
            duration: typeof alertConfig.duration === 'number'
                ? alertConfig.duration
                : DEFAULT_CONFIG.defaultDuration,
            createdAt: Date.now(),
            ownerModal: owner // repakxtra: layered above its owning dialog only (older background toasts stay behind)
        };

        clocksRef.current.set(id, { elapsed: 0, since: null }); // repakxtra
        toastsNow.current = [...toastsNow.current, toast]; // repakxtra: a second call in the same tick sees it
        setToasts(prev => [...prev, toast]);
        alertSound(toast.color, toast.isLoading); // repakxtra
        return id;
    }, []);

    // Dismiss a toast by ID
    const dismissAlert = useCallback((id: number) => {
        // repakxtra: a toast's own `onDismiss` hears it was closed (custom/scanProgress.ts stops showing it)
        const t = toastsNow.current.find(toast => toast.id === id);
        clocksRef.current.delete(id); // repakxtra
        toastsNow.current = toastsNow.current.filter(toast => toast.id !== id); // repakxtra: the same problem right after shows again
        setToasts(prev => prev.filter(toast => toast.id !== id));
        if (typeof t?.onDismiss === 'function') (t.onDismiss as () => void)();
    }, []);

    // Dismiss all toasts
    const dismissAllAlerts = useCallback(() => {
        const all = toastsNow.current; // repakxtra: Clear all tells each toast too
        clocksRef.current.clear(); // repakxtra
        toastsNow.current = [];
        setToasts([]);
        for (const t of all) if (typeof t.onDismiss === 'function') (t.onDismiss as () => void)();
    }, []);

    // Update an existing toast
    const updateToast = useCallback((id: number, updates: AlertOptions) => {
        // repakxtra: Minimal toasts: a progress toast that finished as an everyday success goes away instead
        if (updates.color && quietToast(updates)) { clocksRef.current.delete(id); setToasts(prev => prev.filter(toast => toast.id !== id)); return; }
        // repakxtra: a loading toast that ends as a problem lands in Logs once (outside the updater, which may run twice)
        const was = toastsNow.current.find(toast => toast.id === id);
        // repakxtra: a loading toast that ends as the same problem another toast already shows goes away (an install's
        // failure toast from the backend and the install's own result)
        const end = was && { ...was, ...updates };
        const owner = was?.ownerModal ?? null;
        if (end && updates.color && (end.color === 'danger' || end.color === 'warning') && toastsNow.current.some(t => t.id !== id && t.color === end.color
            && t.title === end.title && (t.fullText ?? t.description) === end.description && (t.ownerModal ?? null) === owner)) {
            clocksRef.current.delete(id);
            toastsNow.current = toastsNow.current.filter(toast => toast.id !== id);
            setToasts(prev => prev.filter(toast => toast.id !== id)); return;
        }
        if (was?.isLoading && updates.isLoading === false) clocksRef.current.set(id, { elapsed: 0, since: null }); // repakxtra: fresh countdown after loading finishes
        if (updates.color) alertSound(updates.color, updates.isLoading); // repakxtra: a loading toast that finished (after the fold: one notice, one sound)
        const logged = updates.color && was && !was.logId ? logProblem({ ...was, ...updates }, () => dismissAlert(id)) : null;
        toastsNow.current = toastsNow.current.map(toast => toast.id === id ? { ...toast, ...updates, ...logged } : toast); // repakxtra: in step for a same-tick call
        setToasts(prev => prev.map(toast =>
            toast.id === id ? { ...toast, ...updates, ...logged } : toast
        ));
    }, []);

    // Convenience methods for common toast types
    const success = useCallback((title: string, description?: string, options: AlertOptions = {}) => {
        return showAlert({ color: 'success', title, description, ...options });
    }, [showAlert]);

    const error = useCallback((title: string, description?: string, options: AlertOptions = {}) => {
        return showAlert({ color: 'danger', title, description, ...options });
    }, [showAlert]);

    const warning = useCallback((title: string, description?: string, options: AlertOptions = {}) => {
        return showAlert({ color: 'warning', title, description, ...options });
    }, [showAlert]);

    const info = useCallback((title: string, description?: string, options: AlertOptions = {}) => {
        return showAlert({ color: 'primary', title, description, ...options });
    }, [showAlert]);

    const crash = useCallback((title?: string, description?: string, options: AlertOptions = {}) => {
        return showAlert({
            color: 'danger',
            icon: Icons.crash,
            title: title || 'Game crashed',
            description,
            duration: 0, // Persistent by default
            ...options
        });
    }, [showAlert]);

    // Promise toast - shows loading state while promise is pending
    const promise = useCallback(<T = any>(promiseOrFn: Promise<T> | (() => Promise<T>), options: AlertOptions = {}) => {
        const {
            loading = { title: 'Loading...', description: 'This can take a moment' },
            success: successConfig = { title: 'Success', description: 'Operation completed' },
            error: errorConfig = { title: 'Error', description: 'Something went wrong' },
            ...restOptions
        } = options;

        // Create the loading toast
        const id = showAlert({
            ...loading,
            color: 'default',
            isLoading: true,
            duration: 0, // Don't auto-dismiss while loading
            ...restOptions
        });

        // Execute the promise
        const thePromise = typeof promiseOrFn === 'function' ? promiseOrFn() : promiseOrFn;

        thePromise
            .then((result) => {
                // Update to success state
                const successOptions = typeof successConfig === 'function'
                    ? successConfig(result)
                    : successConfig;
                updateToast(id, {
                    color: 'success',
                    ...successOptions, // repakxtra: after the color, so a partial result can end as a warning
                    isLoading: false,
                    duration: DEFAULT_CONFIG.defaultDuration
                });
            })
            .catch((err) => {
                // Update to error state
                const errorOptions = typeof errorConfig === 'function'
                    ? errorConfig(err)
                    : errorConfig;
                updateToast(id, {
                    ...errorOptions,
                    color: 'danger',
                    isLoading: false,
                    duration: DEFAULT_CONFIG.defaultDuration
                });
            });

        return id;
    }, [showAlert, updateToast]);

    // Memoize context value to prevent unnecessary re-renders
    const contextValue = useMemo(() => ({
        showAlert,
        dismissAlert,
        dismissAllAlerts,
        updateToast,
        success,
        error,
        warning,
        info,
        crash,
        promise
    }), [showAlert, dismissAlert, dismissAllAlerts, updateToast, success, error, warning, info, crash, promise]);

    // repakxtra: separate background toasts from toasts owned by the active dialog so older toasts never jump over an open dialog
    const isModalToast = (t: Toast) => Boolean(activeModal && t.ownerModal === activeModal);
    const modalToasts = activeModal ? toasts.filter(isModalToast) : [];
    const bgToasts = activeModal ? toasts.filter(t => !isModalToast(t)) : toasts;

    return (
        <AlertContext.Provider value={contextValue}>
            {children}
            <ToastContainer
                toasts={bgToasts}
                onDismiss={dismissAlert}
                onDismissAll={() => bgToasts.forEach(t => dismissAlert(t.id))}
                placement={placement}
                behindModal={Boolean(activeModal)}
                clocks={clocksRef.current}
            />
            <ToastContainer
                toasts={modalToasts}
                onDismiss={dismissAlert}
                onDismissAll={() => modalToasts.forEach(t => dismissAlert(t.id))}
                placement={placement}
                overModal
                clocks={clocksRef.current}
            />
            <ToastAnnouncer toasts={toasts} />{/* repakxtra: results read out once, failures at once */}
        </AlertContext.Provider>
    );
}

// Animation variants - extracted as constants to avoid recalculation
const ANIMATION_VARIANTS = {
    bottomCenter: {
        initial: { opacity: 0, y: 50, scale: 0.9 },
        animate: { opacity: 1, x: 0, y: 0, scale: 1 },
        exit: { opacity: 0, y: 20, scale: 0.9 }
    },
    topCenter: {
        initial: { opacity: 0, y: -50, scale: 0.9 },
        animate: { opacity: 1, x: 0, y: 0, scale: 1 },
        exit: { opacity: 0, y: -20, scale: 0.9 }
    },
    left: {
        initial: { opacity: 0, x: -100, scale: 0.9 },
        animate: { opacity: 1, x: 0, y: 0, scale: 1 },
        exit: { opacity: 0, x: -50, scale: 0.9 }
    },
    right: {
        initial: { opacity: 0, x: 100, scale: 0.9 },
        animate: { opacity: 1, x: 0, y: 0, scale: 1 },
        exit: { opacity: 0, x: 50, scale: 0.9 }
    }
};

// Get animation variants based on placement
function getAnimationVariants(placement: string) {
    const isBottom = placement.startsWith('bottom');
    const isCenter = placement.includes('center');
    const isLeft = placement.includes('left');

    if (isCenter) {
        return isBottom ? ANIMATION_VARIANTS.bottomCenter : ANIMATION_VARIANTS.topCenter;
    } else if (isLeft) {
        return ANIMATION_VARIANTS.left;
    }
    return ANIMATION_VARIANTS.right;
}

// repakxtra: transitions.dev Banner stacking (theme.css .t-stack) with toasts of any height. An older toast at `index`
// scales down by --stack-depth-scale and is cut to the newest toast's height, so its top edge sits index * --stack-peek
// px above the newest's top: a taller one never hangs out, a shorter one still peeks. Returns how far it moves up (px, on
// screen), how much of its top is cut (px, before scaling) and its scale. Pure.
const PEEK = 12;
export function stackBack(index: number, ownH: number, frontH: number) {
    const scale = 1 - index * 0.06;
    const top = frontH + index * PEEK; // where its top edge goes, above the stack's bottom
    const shown = top / scale; // its own px that reach from there down to the bottom
    return ownH > shown ? { shift: 0, clip: ownH - shown, scale } : { shift: top - ownH * scale, clip: 0, scale };
}

// Toast Container - renders all active toasts with card stacking
function ToastContainer({ toasts, onDismiss, onDismissAll, placement, behindModal = false, overModal = false, clocks }: { toasts: Toast[]; onDismiss: (id: number) => void; onDismissAll: () => void; placement: string; behindModal?: boolean; overModal?: boolean; clocks: Map<number, ToastClock> }) {
    // repakxtra: Banner stacking's spread is pointer geometry, not :hover. The pointer inside the collapsed stack spreads
    // it, and it holds until the pointer leaves the taller spread column (the wrapper takes the pointer while spread, so
    // the gaps between spread toasts count as inside)
    const [spreadOn, setSpread] = useState(false);
    const stackRef = useRef<HTMLDivElement>(null);
    const [hasFocus, setHasFocus] = useState(false); // repakxtra: keyboard focus fans the stack out too
    const isHovered = spreadOn || hasFocus;
    const onPointerMove = (e: React.PointerEvent) => {
        const r = stackRef.current?.getBoundingClientRect();
        if (!spreadOn && r && e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom) setSpread(true);
    };
    const maxVisible = 3; // Show max 3 stacked cards

    // Get the most recent toasts (reverse so newest is first)
    const recentToasts = [...toasts].reverse().slice(0, maxVisible);

    // repakxtra: a focused toast that goes (Close, Undo, Clear all) hands focus to the toast now in its place, else back
    // to where focus came from, else into the open dialog. Never when focus has moved on by itself
    const focusedId = useRef<number | null>(null);
    const cameFrom = useRef<HTMLElement | null>(null);
    const order = useRef<number[]>([]);
    useEffect(() => {
        const before = order.current;
        const now = [...toasts].reverse().map(t => t.id);
        order.current = now;
        const gone = focusedId.current;
        if (gone === null || now.includes(gone)) return;
        const active = document.activeElement;
        if (active && active !== document.body && !active.closest(`[data-toast-id="${gone}"]`)) return;
        focusedId.current = null;
        const next = survivor(before, now, gone);
        const target = next === null ? null : document.querySelector<HTMLElement>(`[data-toast-id="${next}"] button`);
        const back = cameFrom.current;
        if (target) target.focus();
        else if (back?.isConnected && !back.closest('[inert]')) back.focus();
        else { const top = topModal(); if (top) focusInto(top); }
    }, [toasts]);
    const onFocus = (e: React.FocusEvent<HTMLDivElement>) => {
        const toast = (e.target as HTMLElement).closest<HTMLElement>('[data-toast-id]');
        focusedId.current = toast ? Number(toast.dataset.toastId) : null;
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) cameFrom.current = e.relatedTarget as HTMLElement | null;
        setHasFocus((e.target as HTMLElement).matches(':focus-visible')); // keyboard focus spreads it, a click does not
    };
    // A focused toast that is removed takes its focus without a blur event: once focus is outside, the stack collapses
    // (and with no toasts left there is nothing to send pointerleave, so the pointer spread ends too)
    useEffect(() => { if (!toasts.length) setSpread(false); }, [toasts.length]);
    useEffect(() => { if (!document.activeElement?.closest('.toast-container')) setHasFocus(false); }, [toasts]);
    const onBlur = (e: React.FocusEvent<HTMLDivElement>) => {
        if (e.currentTarget.contains(e.relatedTarget as Node | null)) return;
        // Moved on by itself, or clicked away while that toast stays: not a toast that went
        if (e.relatedTarget || toasts.some(t => t.id === focusedId.current)) focusedId.current = null;
        setHasFocus(false);
    };

    // repakxtra: fanned out on hover, each toast sits 8px past the real height of the ones in front of it (a fixed
    // 100px step left big gaps under short toasts)
    const [heights, setHeights] = useState<Record<number, number>>({});
    const reportHeight = useCallback((id: number, h: number) => setHeights(prev => (prev[id] === h ? prev : { ...prev, [id]: h })), []);
    const spread = recentToasts.map((_, i) => recentToasts.slice(0, i).reduce((sum, t) => sum + (heights[t.id] ?? 72) + 8, 0));
    // repakxtra: the stack's visible height (its toasts are absolute), so the footer below it never covers one
    // repakxtra: not hovered, the older toasts sit behind the newest at its height, each peeking PEEK px above the one in
    // front, so the stack is the front toast plus the peeks
    const frontH = recentToasts[0] ? heights[recentToasts[0].id] ?? 72 : 0;
    const extent = isHovered ? Math.max(0, ...recentToasts.map((t, i) => (heights[t.id] ?? 72) + spread[i])) : frontH + Math.max(0, recentToasts.length - 1) * PEEK;

    const isBottom = placement.startsWith('bottom');

    return (
        <div
            className={`toast-container ${placement}${overModal ? ' has-modal-toast' : ''}`} /* repakxtra */
            onPointerMove={onPointerMove}
            onPointerLeave={() => setSpread(false)}
            onFocus={onFocus} onBlur={onBlur} // repakxtra
        >
            {/* Wrapper for stacked cards - relative positioned to contain absolutes */}
            <div
                ref={stackRef}
                className={`toast-stack-wrapper t-stack${isHovered ? ' is-spread' : ''}`}
                style={{
                    pointerEvents: spreadOn ? 'auto' : undefined, // repakxtra: the spread column, gaps included
                    position: 'relative',
                    width: '100%',
                    height: extent + (toasts.length > 1 ? 36 : 0), // repakxtra: 28px footer plus its 8px gap
                    display: 'flex',
                    flexDirection: 'column',
                    alignItems: 'center',
                    justifyContent: isBottom ? 'flex-end' : 'flex-start',
                }}
            >
                <AnimatePresence>
                    {recentToasts.map((toast, index) => (
                        <ToastItem
                            key={toast.id}
                            toast={toast}
                            onDismiss={onDismiss}
                            index={index}
                            footerLift={isBottom && toasts.length > 1 ? 36 : 0}
                            isHovered={isHovered}
                            behindModal={behindModal}
                            placement={placement}
                            spread={spread[index]}
                            frontH={frontH} ownH={heights[toast.id] ?? 72}
                            onHeight={reportHeight}
                            clocks={clocks}
                        />
                    ))}
                </AnimatePresence>
            </div>

            {/* repakxtra: footer below the stack */}
            {toasts.length > 1 && (
                <div className="toast-footer-overlay">
                    {toasts.length > maxVisible && (
                        <span className="toast-count-badge">
                            +{toasts.length - maxVisible}
                        </span>
                    )}
                    <button
                        className="toast-clear-all"
                        onClick={onDismissAll}
                        title="Clear all notifications"
                    >
                        <X size={14} /> Clear all
                    </button>
                </div>
            )}
        </div>
    );
}

// Individual Toast Item with card stacking effect - memoized to prevent unnecessary re-renders
const ToastItem = memo(function ToastItem({ toast, onDismiss, index, footerLift, isHovered, behindModal = false, placement, spread = index * 100, frontH = 72, ownH = 72, onHeight, clocks }: any) {
    const itemRef = useRef<HTMLDivElement>(null);
    const isPresent = useToastExit(itemRef); // repakxtra
    useEffect(() => { // repakxtra: report this toast's height so the hovered stack spaces by it
        const el = itemRef.current;
        if (!el || !onHeight) return;
        const ro = new ResizeObserver(() => onHeight(toast.id, el.offsetHeight));
        ro.observe(el);
        return () => ro.disconnect();
    }, [toast.id, onHeight]);
    const initialClock: ToastClock = clocks?.get(toast.id) ?? { elapsed: 0, since: null };
    const progress = useMotionValue(toast.duration > 0 ? Math.max(0, 1 - clockElapsed(initialClock, Date.now()) / toast.duration) : 1); // repakxtra: the countdown updates its bar without rerendering the toast
    const [isPaused, setIsPaused] = useState(false);
    const [hasFocus, setHasFocus] = useState(false); // repakxtra: focus in the toast holds its timer, like the pointer
    const held = isPaused || hasFocus || isHovered || Boolean(behindModal) || !isPresent; // repakxtra: paused while hovered, focused, leaving, or hidden behind a dialog

    const { id, title, description, color, variant, icon, hideIcon, duration, endContent, action, isLoading, progressValue } = toast;
    const link = toast.link as { label: string; onClick: () => void } | undefined; // repakxtra: where the description leads, beside the action (Undo)

    // Only the front toast (index 0) should auto-dismiss
    const shouldAutoDismiss = index === 0;

    // Handle auto-dismiss with progress (repakxtra: held while hovered or focused, elapsed time kept across deck moves)
    useEffect(() => {
        if (!shouldAutoDismiss || duration <= 0 || held) return;
        const read = (): ToastClock => clocks?.get(id) ?? { elapsed: 0, since: null };
        const started = holdClock(read(), false, Date.now());
        if (clocks?.has(id)) clocks.set(id, started);

        const tick = () => {
            const remaining = Math.max(0, 100 - (clockElapsed(clocks?.get(id) ?? started, Date.now()) / duration) * 100);
            progress.set(remaining / 100);
            if (remaining <= 0) {
                onDismiss(id);
                return true;
            }
            return false;
        };
        if (tick()) return;

        const interval = setInterval(() => { if (tick()) clearInterval(interval); }, 50);

        return () => {
            clearInterval(interval);
            if (clocks?.has(id)) clocks.set(id, holdClock(clocks.get(id) ?? started, true, Date.now()));
        };
    }, [id, duration, held, onDismiss, shouldAutoDismiss, progress, clocks]);

    // Get the appropriate icon
    const getIcon = () => {
        if (isLoading) {
            return (
                <svg className="toast-spinner" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
                    <circle cx="12" cy="12" r="10" strokeOpacity="0.25"></circle>
                    <path d="M12 2a10 10 0 0 1 10 10" strokeLinecap="round"></path>
                </svg>
            );
        }
        if (icon) return icon;
        if (color === 'primary' || color === 'secondary') return Icons.info;
        return color && color in Icons ? Icons[color as IconColor] : Icons.default;
    };

    // repakxtra: transitions.dev Banner stacking (theme.css .t-stack). The depth classes carry the opacity, blur and
    // timing; the moves come from here as --y, --s and --clip, since toasts differ in height (stackBack) and sit above
    // the Clear all footer. Spread: each older toast climbs the measured heights in front of it
    const back = !isHovered && index > 0;
    const { shift, clip, scale } = back ? stackBack(index, ownH, frontH) : { shift: 0, clip: 0, scale: 1 };
    const y = -(isHovered ? spread : shift) - footerLift;
    // A new toast mounts in the pre-open pose (.is-enter), the reflow flushes it, and it is released in the same task
    const [entering, setEntering] = useState(index === 0); // one that comes back into the three from behind does not arrive again
    useLayoutEffect(() => { void itemRef.current?.offsetWidth; setEntering(false); }, []);

    return (
        <div
            ref={itemRef}
            data-depth={index}
            className={`t-stack-banner toast-item ${color} ${variant}${isLoading || typeof progressValue === 'number' ? ' is-working' : ''}${entering ? ' is-enter' : ''}${isPresent ? '' : ' is-leaving'}`} /* repakxtra: shimmer while it works */
            style={{
                pointerEvents: isPresent ? 'auto' : 'none',
                '--y': `${y}px`, '--s': scale, '--clip': `${clip}px`,
            } as React.CSSProperties}
            onMouseEnter={() => setIsPaused(true)}
            onMouseLeave={() => setIsPaused(false)}
            onFocus={e => setHasFocus((e.target as HTMLElement).matches(':focus-visible'))} // repakxtra: keyboard focus holds its timer, a clicked button does not
            onBlur={(e: React.FocusEvent<HTMLDivElement>) => { if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setHasFocus(false); }}
            data-toast-id={id}
        >
            {!hideIcon && (
                <div className="toast-icon">
                    {getIcon()}
                </div>
            )}

            <div className="toast-content">
                {title && <div className="toast-title">{title}</div>}
                {description && <div className="toast-description">{description}{link && <> <button type="button" className="su-link" disabled={!isPresent} onClick={e => { e.stopPropagation(); link.onClick(); }}>{link.label}</button></>}</div>}{/* repakxtra: link */}
            </div>

            {action && (
                <div className="toast-end-content">
                    {action.label && action.onClick ? (
                        <button
                            className="toast-action-btn"
                            disabled={!isPresent}
                            onClick={(e) => {
                                e.stopPropagation();
                                action.onClick(e);
                            }}
                        >
                            {action.label}
                        </button>
                    ) : (
                        action
                    )}
                </div>
            )}

            {endContent && (
                <div className="toast-end-content">
                    {endContent}
                </div>
            )}

            <button
                className="toast-close"
                disabled={!isPresent}
                onClick={() => onDismiss(id)}
                aria-label="Close"
            >
                <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                    <line x1="18" y1="6" x2="6" y2="18"></line>
                    <line x1="6" y1="6" x2="18" y2="18"></line>
                </svg>
            </button>

            {/* Progress bar - either auto-dismiss or manual progress */}
            {((shouldAutoDismiss && duration > 0) || typeof progressValue === 'number') && (
                <div className="toast-progress-track">
                    <motion.div
                        className="toast-progress-bar"
                        style={{ scaleX: typeof progressValue === 'number' ? progressValue / 100 : progress }}
                    />
                </div>
            )}
        </div>
    );
});

export default AlertProvider;

if (import.meta.env.DEV) {
    const tall = stackBack(1, 200, 72), short = stackBack(2, 40, 72);
    console.assert(Math.abs((200 - tall.clip) * tall.scale - 84) < 0.01 && tall.shift === 0, 'a taller older toast is cut to peek 12px above the newest', tall);
    console.assert(Math.abs(short.shift + 40 * short.scale - 96) < 0.01 && short.clip === 0, 'a shorter one moves up to peek 24px', short);
}
