import React, { useState, useMemo, memo, useRef, useLayoutEffect, useSyncExternalStore } from 'react';
import { VscFolder, VscFolderOpened, VscFile } from 'react-icons/vsc';
import './FileTree.css';

type TreeNodeData = {
  id: string;
  name: string;
  fullPath?: string;
  children: TreeNodeData[];
  isFolder: boolean;
};

type FileTreeProps = {
  files?: string[];
};

const FileIcon = memo(({ name }: { name: string }) => { // repakxtra: memo
  return <VscFile className="node-icon file-icon" />;
});

const FolderIcon = memo(({ isOpen }: { isOpen: boolean }) => { // repakxtra: memo
  return isOpen ?
    <VscFolderOpened className="node-icon folder-icon" /> :
    <VscFolder className="node-icon folder-icon" />;
});

// repakxtra: which folders are closed lives here, so a long tree can be flattened and windowed.
// A node re-renders only when its own folder flips.
const createOpenStore = () => {
  const closed = new Set<string>();
  const subs = new Set<() => void>();
  let version = 0;
  return {
    isOpen: (id: string) => !closed.has(id),
    toggle: (node: TreeNodeData) => {
      if (!closed.delete(node.id)) {
        closed.add(node.id);
        // closing unmounted the subfolders before, so they came back open: keep that
        const reopen = (n: TreeNodeData) => n.children.forEach((c) => { closed.delete(c.id); reopen(c); });
        reopen(node);
      }
      version++;
      subs.forEach((f) => f());
    },
    subscribe: (f: () => void) => { subs.add(f); return () => { subs.delete(f); }; },
    version: () => version,
  };
};
type OpenStore = ReturnType<typeof createOpenStore>;

// repakxtra: a nested node sits in a .tree-node (4px padding in App.css) around its 28px row, so a row is 32px and every node
// that closes right after it adds 4px. The windowed layout draws the same heights, indents, and guide lines.
const ROW_HEAD = 32;
const ROW_PAD = 4;
const OVERSCAN = 6; // rows mounted above and below the viewport
const WINDOW_FROM_ROWS = 300; // below this many visible rows every row is mounted, as before
const FIRST_ROWS = 60; // rows mounted before the first measurement

// Right-click copies the full path; modifiers narrow what lands on the clipboard.
const copyVariant = (fullPath: string, isFolder: boolean, nameOnly: boolean, stripExtension: boolean) => {
  let value = nameOnly ? (fullPath.split('/').pop() || fullPath) : fullPath;
  // Folder names can legitimately contain dots, so only files lose a suffix.
  if (stripExtension && !isFolder) {
    value = value.replace(/\.[^./]+$/, '');
  }
  return value;
};

// repakxtra: the row itself (icon, name, copy on right click), shared by the nested and the windowed layout
const NodeRow = memo(({ node, isOpen, onToggle }: { node: TreeNodeData; isOpen: boolean; onToggle: (node: TreeNodeData) => void }) => {
  const [copiedLabel, setCopiedLabel] = useState<string | null>(null);
  const isFolder = node.isFolder;

  const handleToggle = (e: React.MouseEvent<HTMLDivElement>) => {
    e.stopPropagation();
    if (isFolder) {
      onToggle(node);
    }
  };

  const handleContextMenu = (e: React.MouseEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();

    if (!node.fullPath) return;

    // Ctrl -> name only, Shift -> drop the extension. They combine.
    const nameOnly = e.ctrlKey || e.metaKey;
    const stripExtension = e.shiftKey;
    const value = copyVariant(node.fullPath, isFolder, nameOnly, stripExtension);

    const label = nameOnly ? 'Copied name' : 'Copied path';

    navigator.clipboard.writeText(value).then(() => {
      setCopiedLabel(stripExtension && !isFolder ? `${label} (no ext)` : label);
      setTimeout(() => setCopiedLabel(null), 1500);
    }).catch(err => console.error('Failed to copy:', err));
  };

  const copyHint = node.fullPath
    ? [
      'Right click to copy full path',
      'Ctrl + right click: name only',
      ...(isFolder ? [] : ['Shift + right click: without extension'])
    ].join('\n')
    : node.name;

  return (
    <div
      className={`node-content ${isFolder ? 'folder' : 'file'}`}
      onClick={handleToggle}
      onContextMenu={handleContextMenu}
      title={copyHint}
    >
      {isFolder ? <FolderIcon isOpen={isOpen} /> : <FileIcon name={node.name} />}
      <span className="node-label">{node.name}</span>
      {copiedLabel && <span className="copied-tooltip">{copiedLabel}</span>}
    </div>
  );
});

const TreeNode = memo(({ node, store }: { node: TreeNodeData; store: OpenStore }) => {
  // Default to open for better visibility
  const isOpen = useSyncExternalStore(store.subscribe, () => store.isOpen(node.id)); // repakxtra: state lives in the store

  return (
    <div className="tree-node">
      <NodeRow node={node} isOpen={isOpen} onToggle={store.toggle} />

      {node.isFolder && isOpen && (
        <div className="node-children">
          {node.children.map((child) => (
            <TreeNode key={child.id} node={child} store={store} />
          ))}
        </div>
      )}
    </div>
  );
});

// repakxtra: the scrolling ancestor of an element (the details panel body), or null
const scrollParent = (el: HTMLElement): HTMLElement | null => {
  for (let p = el.parentElement; p; p = p.parentElement) {
    const o = getComputedStyle(p).overflowY;
    if (o === 'auto' || o === 'scroll') return p;
  }
  return null;
};

// closing: how many nodes end right after this row (its own bottom padding when it has no open children, and its ancestors' when it is their last)
type FlatRow = { node: TreeNodeData; depth: number; closing: number };

// repakxtra: one row of the windowed layout, drawn like the nested one: the row, then a 4px band for each node that closes here.
// Each band keeps the guide lines of the levels above that node.
const FlatNode = memo(({ node, depth, closing, isOpen, onToggle }: { node: TreeNodeData; depth: number; closing: number; isOpen: boolean; onToggle: (node: TreeNodeData) => void }) => (
  <div className="tree-row">
    <div className="tree-row-head" style={{ '--depth': depth } as React.CSSProperties}>
      <NodeRow node={node} isOpen={isOpen} onToggle={onToggle} />
    </div>
    {Array.from({ length: closing }, (_, i) => (
      <div key={i} className="tree-row-pad" style={{ '--lines': depth - i } as React.CSSProperties} />
    ))}
  </div>
));

/** The rows to mount for the part of the tree between `from` and `to`. tops[i] is where row i starts, tops[n] is the full height. */
const flatWindow = (tops: number[], from: number, to: number) => {
  const n = tops.length - 1;
  let lo = 0, hi = n - 1; // the first row that ends below `from`
  while (lo < hi) { const mid = (lo + hi) >> 1; if (tops[mid + 1] > from) hi = mid; else lo = mid + 1; }
  const start = Math.max(0, lo - OVERSCAN);
  let a = start, b = n; // the rows that start above `to`
  while (a < b) { const mid = (a + b) >> 1; if (tops[mid] < to) a = mid + 1; else b = mid; }
  const end = Math.min(n, Math.max(a, lo + 1) + OVERSCAN);
  return { start, end, top: tops[start], bottom: tops[n] - tops[end] };
};

// repakxtra: only the rows near the viewport are mounted, two spacers stand in for the rest
const WindowedRows = ({ rows, tops, store }: { rows: FlatRow[]; tops: number[]; store: OpenStore }) => {
  const box = useRef<HTMLDivElement>(null);
  const [view, setView] = useState<{ offset: number; viewport: number; scrollTop: number } | 'all' | null>(null);

  useLayoutEffect(() => {
    const el = box.current;
    const scroller = el && scrollParent(el);
    if (!el) return;
    if (!scroller) { setView('all'); return; } // nothing scrolls it: every row mounts, as before
    const read = () => {
      // rects are in screen pixels, scrollTop and the row height are not when the UI scale zooms the page
      const sr = scroller.getBoundingClientRect();
      const scale = scroller.offsetHeight ? sr.height / scroller.offsetHeight : 1;
      const offset = (el.getBoundingClientRect().top - sr.top) / scale - scroller.clientTop + scroller.scrollTop;
      const viewport = scroller.clientHeight, scrollTop = scroller.scrollTop;
      setView((v) => (v && v !== 'all' && v.scrollTop === scrollTop && v.offset === offset && v.viewport === viewport ? v : { offset, viewport, scrollTop }));
    };
    read();
    let queued = 0;
    const onScroll = () => { if (!queued) queued = requestAnimationFrame(() => { queued = 0; read(); }); };
    const ro = new ResizeObserver(read);
    scroller.addEventListener('scroll', onScroll, { passive: true });
    ro.observe(scroller);
    return () => { scroller.removeEventListener('scroll', onScroll); ro.disconnect(); cancelAnimationFrame(queued); };
  }, [rows.length]);

  const win = view === 'all' ? { start: 0, end: rows.length, top: 0, bottom: 0 }
    : view
    ? flatWindow(tops, view.scrollTop - view.offset, view.scrollTop - view.offset + view.viewport)
    : { start: 0, end: Math.min(rows.length, FIRST_ROWS), top: 0, bottom: tops[rows.length] - tops[Math.min(rows.length, FIRST_ROWS)] };

  return (
    <div ref={box}>
      {win.top > 0 && <div style={{ height: win.top }} />}
      {rows.slice(win.start, win.end).map(({ node, depth, closing }) => (
        <FlatNode key={node.id} node={node} depth={depth} closing={closing} isOpen={store.isOpen(node.id)} onToggle={store.toggle} />
      ))}
      {win.bottom > 0 && <div style={{ height: win.bottom }} />}
    </div>
  );
};

const FileTree = memo(({ files }: FileTreeProps) => { // repakxtra: memo
  const store = useRef<OpenStore>();
  if (!store.current) store.current = createOpenStore();
  const open = store.current;
  const version = useSyncExternalStore(open.subscribe, open.version);

  const treeData = useMemo(() => {
    const root: TreeNodeData = { id: 'root', name: 'root', children: [], isFolder: true };
    let idCounter = 0;
    const byPath = new Map<string, TreeNodeData>(); // repakxtra: child lookup by full path, not a scan of the siblings

    const fileList: string[] = Array.isArray(files) ? files : [];

    fileList.forEach((path) => {
      // Skip repak/iostore metadata files (chunknames, patched_files) - not real mod content
      const lowerPath = path.toLowerCase();
      if (lowerPath.includes('chunknames') || lowerPath.includes('patched_files')) {
        return;
      }

      // Normalize path separators
      let normalizedPath = path.replace(/\\/g, '/');

      // 1. Skip "Game" folder if it's at the start
      // Handle cases like "Game/Marvel/..." or just "Game" or "Game/"
      if (normalizedPath.startsWith('Game/')) {
        normalizedPath = normalizedPath.substring(5);
      } else if (normalizedPath === 'Game') {
        return; // Skip the folder itself if it's just "Game"
      }

      // Also handle cases where the path might be absolute or have leading slashes
      // e.g. "/Game/Marvel/..."
      if (normalizedPath.startsWith('/Game/')) {
        normalizedPath = normalizedPath.substring(6);
      }

      // Filter out empty parts to handle double slashes or trailing slashes
      const parts = normalizedPath.split('/').filter(p => p && p !== '.');

      // Double check if the first part is still "Game" (case insensitive?)
      if (parts.length > 0 && parts[0].toLowerCase() === 'game') {
         parts.shift();
      }

      if (parts.length === 0) return;

      let current = root;
      let currentPath = '';

      parts.forEach((part, index) => {
        const isFile = index === parts.length - 1;
        currentPath = currentPath ? `${currentPath}/${part}` : part;
        let child = byPath.get(currentPath);

        if (!child) {
          child = {
            id: `node-${idCounter++}`,
            name: part,
            fullPath: currentPath,
            children: [],
            isFolder: !isFile
          };
          current.children.push(child);
          byPath.set(currentPath, child);
        }
        current = child;
      });
    });

    // Recursive sort
    const collator = new Intl.Collator(); // repakxtra: the order localeCompare gives, built once
    const sortNode = (node: TreeNodeData) => {
      if (node.children) {
        node.children.sort((a, b) => {
          if (a.isFolder === b.isFolder) return collator.compare(a.name, b.name);
          return a.isFolder ? -1 : 1;
        });
        node.children.forEach(sortNode);
      }
    };
    sortNode(root);

    // 2. Merge single-child folders
    const mergeSingleChildFolders = (node: TreeNodeData) => {
      if (!node.children) return;

      // Process children first (bottom-up might be safer, but top-down works for merging downwards)
      // Actually, let's do top-down merging.

      // We iterate through children. If a child is a folder and has exactly one child which is also a folder, merge them.
      // However, we need to be careful about modifying the array while iterating.

      // Better approach: Recursively process children first, then try to merge current node with its single child if applicable?
      // No, the requirement is "merge the folders up to the first folder with assets/subfolders".
      // This means if A has only child B, and B is a folder, display as "A/B".

      // Let's do a post-order traversal (process children first) to ensure deep merges happen correctly?
      // Actually, pre-order (top-down) is fine for "A" -> "A/B" -> "A/B/C".

      for (let i = 0; i < node.children.length; i++) {
        let child = node.children[i];

        // While child is a folder and has exactly one child that is ALSO a folder
        while (
          child.isFolder &&
          child.children &&
          child.children.length === 1 &&
          child.children[0].isFolder
        ) {
          const grandChild = child.children[0];
          // Merge name
          child.name = `${child.name}/${grandChild.name}`;
          // Update fullPath to point to the deepest merged child
          child.fullPath = grandChild.fullPath;
          // Adopt grandchildren
          child.children = grandChild.children;
          // Update ID to ensure uniqueness if needed, or keep child's ID
        }

        // Recurse for the next level (which might now be several levels deep originally)
        mergeSingleChildFolders(child);
      }
    };

    mergeSingleChildFolders(root);

    return root.children;
  }, [files]);

  // repakxtra: the rows on screen, top to bottom, closed folders left out
  const { rows, tops } = useMemo(() => {
    const out: FlatRow[] = [];
    const walk = (nodes: TreeNodeData[], depth: number) => {
      for (const node of nodes) {
        out.push({ node, depth, closing: 0 });
        if (node.isFolder && open.isOpen(node.id)) walk(node.children, depth + 1);
      }
    };
    walk(treeData, 0);
    const tops = [0];
    out.forEach((row, i) => {
      // an open folder closes after its last child, any other row closes itself and every ancestor the next row leaves
      if (!(row.node.isFolder && open.isOpen(row.node.id))) row.closing = row.depth - (out[i + 1]?.depth ?? 0) + 1;
      tops.push(tops[i] + ROW_HEAD + row.closing * ROW_PAD);
    });
    return { rows: out, tops };
  }, [treeData, version]);

  if (!files || files.length === 0) {
    return <div className="file-tree" style={{ padding: '1rem', color: 'var(--text-secondary)' }}>No files to display</div>;
  }

  return (
    <div className="file-tree">
      {rows.length > WINDOW_FROM_ROWS ? (
        <WindowedRows rows={rows} tops={tops} store={open} />
      ) : (
        treeData.map(node => (
          <TreeNode key={node.id} node={node} store={open} />
        ))
      )}
    </div>
  );
});

export default FileTree;
