import { useEffect, useMemo, useRef, useState } from 'react';

export interface PaletteCommand {
  id: string;
  label: string;
  group: string;
  hint?: string;
  run: () => void;
}

export interface CommandPaletteProps {
  open: boolean;
  commands: PaletteCommand[];
  onClose: () => void;
}

export function CommandPalette({ open, commands, onClose }: CommandPaletteProps) {
  const [query, setQuery] = useState('');
  const [index, setIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);

  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) {
      return commands;
    }
    return commands.filter((command) => command.label.toLowerCase().includes(needle));
  }, [commands, query]);

  useEffect(() => {
    if (open) {
      setQuery('');
      setIndex(0);
      inputRef.current?.focus();
    }
  }, [open]);

  if (!open) {
    return null;
  }

  const active = filtered[Math.min(index, Math.max(filtered.length - 1, 0))];
  const runActive = () => {
    if (active) {
      active.run();
      onClose();
    }
  };

  return (
    <div className="sb-palette-backdrop" onMouseDown={onClose}>
      <div
        className="sb-palette"
        role="dialog"
        aria-modal="true"
        aria-label="Command palette"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="sb-palette-input-row">
          <span className="ph ph-command sb-palette-icon" aria-hidden="true" />
          <input
            ref={inputRef}
            id="command-palette-input"
            className="sb-palette-input"
            type="text"
            role="combobox"
            aria-expanded={filtered.length > 0}
            aria-autocomplete="list"
            aria-haspopup="listbox"
            value={query}
            placeholder="Type a command…"
            aria-label="Filter commands"
            aria-controls={filtered.length > 0 ? 'command-palette-list' : undefined}
            aria-activedescendant={active ? `command-${active.id}` : undefined}
            autoComplete="off"
            onChange={(event) => {
              setQuery(event.target.value);
              setIndex(0);
            }}
            onKeyDown={(event) => {
              if (event.key === 'Escape') {
                event.preventDefault();
                event.stopPropagation();
                onClose();
              } else if (event.key === 'Tab') {
                // The command input is the only focusable control in the
                // modal; keep keyboard focus inside the dialog.
                event.preventDefault();
                inputRef.current?.focus();
              } else if (event.key === 'ArrowDown') {
                event.preventDefault();
                setIndex((current) => Math.min(current + 1, filtered.length - 1));
              } else if (event.key === 'ArrowUp') {
                event.preventDefault();
                setIndex((current) => Math.max(current - 1, 0));
              } else if (event.key === 'Enter') {
                event.preventDefault();
                runActive();
              }
            }}
          />
          <kbd className="sb-kbd">Esc</kbd>
        </div>
        {filtered.length === 0 ? (
          <p className="sb-palette-empty" role="status">
            No matching commands
          </p>
        ) : (
          <ul
            className="sb-palette-list"
            id="command-palette-list"
            role="listbox"
            aria-label="Commands"
          >
            {filtered.map((command, commandIndex) => (
              <li
                key={command.id}
                id={`command-${command.id}`}
                role="option"
                aria-selected={commandIndex === index}
                className="sb-palette-item"
                data-selected={commandIndex === index ? 'true' : undefined}
                onMouseEnter={() => setIndex(commandIndex)}
                onClick={() => {
                  command.run();
                  onClose();
                }}
              >
                <span className="sb-palette-group">{command.group}</span>
                <span className="sb-palette-label">{command.label}</span>
                {command.hint ? <kbd className="sb-kbd">{command.hint}</kbd> : null}
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
