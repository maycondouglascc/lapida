// Ícones de linha, 16 px, no traço dos ícones "outlined" do Ant Design.

const base = {
  width: 16,
  height: 16,
  viewBox: "0 0 24 24",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.8,
  strokeLinecap: "round" as const,
  strokeLinejoin: "round" as const,
  "aria-hidden": true,
}

export const IconGeneral = () => (
  <svg {...base}>
    <path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0" />
    <circle cx="16" cy="6" r="2" />
    <circle cx="10" cy="12" r="2" />
    <circle cx="18" cy="18" r="2" />
  </svg>
)

export const IconModes = () => (
  <svg {...base}>
    <path d="M4 7h16M4 12h10M4 17h7" />
    <path d="m17 14 1.2 2.6L21 18l-2.8 1.4L17 22l-1.2-2.6L13 18l2.8-1.4z" />
  </svg>
)

export const IconModel = () => (
  <svg {...base}>
    <rect x="6" y="6" width="12" height="12" rx="2" />
    <path d="M10 10h4v4h-4zM9 2v4M15 2v4M9 18v4M15 18v4M2 9h4M2 15h4M18 9h4M18 15h4" />
  </svg>
)

export const IconAdvanced = () => (
  <svg {...base}>
    <path d="m8 9-4 3 4 3M16 9l4 3-4 3M13.5 6l-3 12" />
  </svg>
)

export const IconUp = () => (
  <svg {...base}>
    <path d="m6 15 6-6 6 6" />
  </svg>
)

export const IconDown = () => (
  <svg {...base}>
    <path d="m6 9 6 6 6-6" />
  </svg>
)

export const IconTrash = () => (
  <svg {...base}>
    <path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3" />
  </svg>
)

export const IconPlus = () => (
  <svg {...base}>
    <path d="M12 5v14M5 12h14" />
  </svg>
)

export const IconPlay = () => (
  <svg {...base}>
    <path d="M7 5v14l11-7z" />
  </svg>
)

export const IconUndo = () => (
  <svg {...base}>
    <path d="M9 14 4 9l5-5" />
    <path d="M4 9h10a6 6 0 0 1 0 12h-3" />
  </svg>
)

export const Logo = () => (
  <svg width="28" height="28" viewBox="0 0 32 32" aria-hidden>
    <rect width="32" height="32" rx="8" fill="var(--color-primary)" />
    <rect x="8" y="9" width="17" height="3" rx="1.5" fill="#fff" />
    <rect x="8" y="15" width="14" height="3" rx="1.5" fill="#fff" />
    <rect x="8" y="21" width="10" height="3" rx="1.5" fill="#fff" />
  </svg>
)
