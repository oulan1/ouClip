export function BrandLogo({ size = 24 }: { size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 256 256"
      fill="none"
      aria-hidden="true"
      className="shrink-0"
    >
      <defs>
        <linearGradient id="ouclip-bg" x1="28" y1="20" x2="228" y2="236" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#381E72" />
          <stop offset="55%" stopColor="#2A1854" />
          <stop offset="100%" stopColor="#1D1233" />
        </linearGradient>
        <linearGradient id="ouclip-ring" x1="56" y1="48" x2="204" y2="208" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#EADDFF" />
          <stop offset="100%" stopColor="#B69DF8" />
        </linearGradient>
      </defs>
      <rect x="16" y="16" width="224" height="224" rx="56" fill="url(#ouclip-bg)" />
      <rect
        x="19"
        y="19"
        width="218"
        height="218"
        rx="53"
        stroke="#D0BCFF"
        strokeOpacity="0.28"
        strokeWidth="4"
      />
      <path
        d="M128 54C87.13 54 54 87.13 54 128C54 168.87 87.13 202 128 202C168.87 202 202 168.87 202 128"
        stroke="url(#ouclip-ring)"
        strokeWidth="18"
        strokeLinecap="round"
      />
      <path d="M128 32L158 54L128 76" fill="#D0BCFF" />
      <path d="M111 98L165 128L111 158V98Z" fill="#EADDFF" />
      <circle cx="195" cy="70" r="14" fill="#EFB8C8" />
    </svg>
  );
}
