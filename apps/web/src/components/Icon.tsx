const paths: Record<string, React.ReactNode> = {
  select: <path fill="currentColor" stroke="none" d="M4.5 1.8 13 9.9l-4.7.5 2.6 4.6-1.8 1-2.6-4.6-3 3.6z" />,
  frame: (
    <>
      <path d="M5.5 2v12M10.5 2v12M2 5.5h12M2 10.5h12" />
    </>
  ),
  rect: <rect x="2.5" y="3.5" width="11" height="9" rx="1" />,
  ellipse: <circle cx="8" cy="8" r="5.5" />,
  text: <path d="M3.5 4.5v-1h9v1M8 3.5V13M6.5 13h3" />,
  hand: (
    <path d="M5.2 8.4V4.6a1.1 1.1 0 0 1 2.2 0V8m0-3.9V3a1.1 1.1 0 0 1 2.2 0v5m0-3.6a1.1 1.1 0 0 1 2.2 0v5.2c0 2.9-1.7 4.6-4.1 4.6-2 0-3-.9-4-2.8L2.6 9.7c-.5-.9.7-1.7 1.4-1l1.2 1.3" />
  ),
  image: (
    <>
      <rect x="2.5" y="3" width="11" height="10" rx="1" />
      <circle cx="6" cy="6.5" r="1" fill="currentColor" stroke="none" />
      <path d="M2.5 11l3-3 2.5 2.5L11 7.5l2.5 3" />
    </>
  ),
  pen: (
    <>
      <path d="M8 1.8l2.8 4.8-1 5.4H6.2l-1-5.4z" />
      <path d="M8 1.8v7.4" />
      <circle cx="8" cy="10.4" r="1.2" />
      <path d="M6.6 14.2h2.8" />
    </>
  ),
  path: (
    <>
      <path d="M2.5 12.5C5 6 11 6 13.5 3.5" />
      <rect x="1" y="11" width="3" height="3" />
      <rect x="12" y="2" width="3" height="3" />
    </>
  ),
  component: (
    <path fill="currentColor" stroke="none" d="M8 2.2 13.8 8 8 13.8 2.2 8z" />
  ),
  instance: <path d="M8 2.9 13.1 8 8 13.1 2.9 8z" />,
  bool: (
    <>
      <circle cx="6" cy="6" r="3.8" />
      <circle cx="10" cy="10" r="3.8" />
    </>
  ),
  comment: (
    <path d="M2.5 4.5a2 2 0 0 1 2-2h7a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H8l-3 3v-3H4.5a2 2 0 0 1-2-2z" />
  ),
  minus: <path d="M3.5 8h9" />,
  plus: <path d="M8 3.5v9M3.5 8h9" />,
  fit: <path d="M2.5 5.5v-3h3M13.5 5.5v-3h-3M2.5 10.5v3h3M13.5 10.5v3h-3" />,
  group: (
    <>
      <rect x="2.5" y="2.5" width="7" height="7" rx="1" />
      <path d="M6.5 11.5v1a1 1 0 0 0 1 1h5a1 1 0 0 0 1-1v-5a1 1 0 0 0-1-1h-1" />
    </>
  ),
  eye: (
    <>
      <path d="M1.8 8s2.2-4 6.2-4 6.2 4 6.2 4-2.2 4-6.2 4-6.2-4-6.2-4z" />
      <circle cx="8" cy="8" r="1.8" />
    </>
  ),
  "eye-off": <path d="M3 3l10 10M5.2 5.6C3 6.9 1.8 8 1.8 8s2.2 4 6.2 4c1 0 1.9-.2 2.7-.6M7 4.1c.3 0 .7-.1 1-.1 4 0 6.2 4 6.2 4s-.6 1.1-1.8 2.2" />,
  lock: (
    <>
      <rect x="3.5" y="7" width="9" height="6.5" rx="1" />
      <path d="M5.5 7V5a2.5 2.5 0 0 1 5 0v2" />
    </>
  ),
  unlock: (
    <>
      <rect x="3.5" y="7" width="9" height="6.5" rx="1" />
      <path d="M5.5 7V5a2.5 2.5 0 0 1 4.9-.6" />
    </>
  ),
  chevron: <path d="M6 4.5L10 8l-4 3.5" />,
  download: <path d="M8 2.5V10M5 7.5L8 10.5l3-3M3 13h10" />,
  "align-left": (
    <>
      <path d="M2.5 2v12" />
      <rect x="5" y="4" width="8" height="3" />
      <rect x="5" y="9" width="5" height="3" />
    </>
  ),
  "align-hcenter": (
    <>
      <path d="M8 2v2M8 7v2M8 12v2" />
      <rect x="3.5" y="4" width="9" height="3" />
      <rect x="5" y="9" width="6" height="3" />
    </>
  ),
  "align-right": (
    <>
      <path d="M13.5 2v12" />
      <rect x="3" y="4" width="8" height="3" />
      <rect x="6" y="9" width="5" height="3" />
    </>
  ),
  "align-top": (
    <>
      <path d="M2 2.5h12" />
      <rect x="4" y="5" width="3" height="8" />
      <rect x="9" y="5" width="3" height="5" />
    </>
  ),
  "align-vcenter": (
    <>
      <path d="M2 8h2M7 8h2M12 8h2" />
      <rect x="4" y="3.5" width="3" height="9" />
      <rect x="9" y="5" width="3" height="6" />
    </>
  ),
  "align-bottom": (
    <>
      <path d="M2 13.5h12" />
      <rect x="4" y="3" width="3" height="8" />
      <rect x="9" y="6" width="3" height="5" />
    </>
  ),
  "text-left": <path d="M2.5 4h11M2.5 8h7M2.5 12h9" />,
  "text-center": <path d="M2.5 4h11M4.5 8h7M3.5 12h9" />,
  "text-right": <path d="M2.5 4h11M6.5 8h7M4.5 12h9" />,
  "text-top": <path d="M2.5 2.5h11M8 13.5v-8M5.5 8 8 5.5 10.5 8" />,
  "text-middle": <path d="M2.5 8h11M8 1.5v4M6.5 4 8 5.5 9.5 4M8 14.5v-4M6.5 12 8 10.5 9.5 12" />,
  "text-bottom": <path d="M2.5 13.5h11M8 2.5v8M5.5 8 8 10.5 10.5 8" />,
  "fit-width": <path d="M2.5 3v10M13.5 3v10M5 8h6M6.5 6.5 5 8l1.5 1.5M9.5 6.5 11 8 9.5 9.5" />,
  "fit-height": <path d="M3 2.5h10M3 13.5h10M8 5v6M6.5 6.5 8 5l1.5 1.5M6.5 9.5 8 11l1.5-1.5" />,
  search: (
    <>
      <circle cx="7" cy="7" r="4" />
      <path d="M10 10l3.5 3.5" />
    </>
  ),
  folder: <path d="M2 12.5v-9h4l1.5 2H14v7z" />,
  layers: <path d="M8 2.5l6 3-6 3-6-3zM2.5 8.5L8 11.3l5.5-2.8M2.5 11.2L8 14l5.5-2.8" />,
  corners: <path d="M2.5 5.5V5A2.5 2.5 0 0 1 5 2.5h.5M13.5 5.5V5A2.5 2.5 0 0 0 11 2.5h-.5M2.5 10.5v.5A2.5 2.5 0 0 0 5 13.5h.5M13.5 10.5v.5a2.5 2.5 0 0 1-2.5 2.5h-.5" />,
  solid: <circle cx="8" cy="8" r="4.5" fill="currentColor" />,
  linear: (
    <>
      <circle cx="8" cy="8" r="4.5" />
      <path fill="currentColor" d="M8 3.5a4.5 4.5 0 0 0 0 9z" />
    </>
  ),
  radial: (
    <>
      <circle cx="8" cy="8" r="4.5" />
      <circle cx="8" cy="8" r="1.5" fill="currentColor" />
    </>
  ),
  google: (
    <g stroke="none">
      <path fill="#4285F4" d="M15 8.17c0-.5-.04-.98-.13-1.44H8.14v2.72h3.85a3.3 3.3 0 0 1-1.43 2.16v1.8h2.31C14.23 12.17 15 10.34 15 8.17z" />
      <path fill="#34A853" d="M8.14 15.14c1.94 0 3.56-.64 4.75-1.73l-2.32-1.8c-.64.43-1.46.69-2.43.69-1.87 0-3.46-1.26-4.02-2.96H1.73v1.86a7.17 7.17 0 0 0 6.41 3.94z" />
      <path fill="#FBBC05" d="M4.12 9.34a4.3 4.3 0 0 1 0-2.75V4.73H1.73a7.17 7.17 0 0 0 0 6.47z" />
      <path fill="#EA4335" d="M8.14 3.63c1.05 0 2 .36 2.75 1.07l2.05-2.06A6.9 6.9 0 0 0 8.14.79a7.17 7.17 0 0 0-6.41 3.94l2.39 1.86c.56-1.7 2.15-2.96 4.02-2.96z" />
    </g>
  ),
  "dist-h": (
    <>
      <path d="M2.5 2.5v11M13.5 2.5v11" />
      <rect x="6.5" y="5" width="3" height="6" />
    </>
  ),
  "dist-v": (
    <>
      <path d="M2.5 2.5h11M2.5 13.5h11" />
      <rect x="5" y="6.5" width="6" height="3" />
    </>
  ),
};

export function Icon({ name, size = 16 }: { name: string; size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.3"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      {paths[name]}
    </svg>
  );
}
