import React from 'react';
// Unified linear SVG icon set (stroke=currentColor, 24 viewBox).
const P: Record<string, React.ReactNode> = {
  chat: <><path d="M21 11a9 9 0 0 1-13 8l-6 2 2-6a9 9 0 1 1 17-4Z"/><path d="M8 10h8M8 14h5"/></>,
  inbox: <><path d="M3 13h5l2 3h4l2-3h5"/><path d="M5 5h14l2 8v5a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-5z"/></>,
  chart: <><path d="M4 20V10M10 20V4M16 20v-8M22 20H2"/></>,
  channels: <><rect x="3" y="3" width="8" height="8" rx="2"/><rect x="13" y="3" width="8" height="8" rx="2"/><rect x="3" y="13" width="8" height="8" rx="2"/><rect x="13" y="13" width="8" height="8" rx="2"/></>,
  heart: <><path d="M3 12h4l2-6 4 12 2-6h6"/></>,
  key: <><circle cx="8" cy="15" r="5"/><path d="M12 11l9-9M17 6l3 3M14 9l2 2"/></>,
  offer: <><path d="M5 3h11l3 3v15H5z"/><path d="M9 9h6M9 13h6M9 17h4"/></>,
  wallet: <><rect x="3" y="6" width="18" height="14" rx="2"/><path d="M3 10h18M16 15h2"/></>,
  gear: <><circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.5 4.5l2 2M17.5 17.5l2 2M19.5 4.5l-2 2M6.5 17.5l-2 2"/></>,
  plus: <path d="M12 5v14M5 12h14"/>,
  refresh: <><path d="M20 12a8 8 0 1 1-2.3-5.6M20 3v5h-5"/></>,
  x: <path d="M6 6l12 12M18 6L6 18"/>,
  check: <path d="M4 12.5l5 5L20 6.5"/>,
  alert: <><path d="M12 3L2 20h20z"/><path d="M12 10v5M12 18h.01"/></>,
  qq: <><circle cx="12" cy="10" r="6"/><path d="M6 21c1-3 3-4 6-4s5 1 6 4"/></>,
  telegram: <><path d="M21 3L3 10.5l6 2.5 2.5 6L15 14l5 4z"/><path d="M9 13l12-10"/></>,
  discord: <><rect x="4" y="6" width="16" height="12" rx="5"/><circle cx="9" cy="12" r="1" fill="currentColor"/><circle cx="15" cy="12" r="1" fill="currentColor"/><path d="M8 18l-1 3M16 18l1 3"/></>,
  reddit: <><circle cx="12" cy="14" r="7"/><circle cx="9.5" cy="13" r="1" fill="currentColor"/><circle cx="14.5" cy="13" r="1" fill="currentColor"/><path d="M9 17c2 1.4 4 1.4 6 0M14 7l3-3M17 4h3v3"/></>,
  manual: <><path d="M5 20h4L20 9l-4-4L5 16z"/><path d="M14 7l3 3"/></>,
  list: <><path d="M8 6h13M8 12h13M8 18h13"/><circle cx="4" cy="6" r="1" fill="currentColor"/><circle cx="4" cy="12" r="1" fill="currentColor"/><circle cx="4" cy="18" r="1" fill="currentColor"/></>,
  shield: <><path d="M12 3l7 3v6c0 4.5-3 7.5-7 9-4-1.5-7-4.5-7-9V6z"/><path d="M9 12l2 2 4-4"/></>,
  bell: <><path d="M6 16v-5a6 6 0 0 1 12 0v5l2 3H4z"/><path d="M10 21a2 2 0 0 0 4 0"/></>,
  spark: <><path d="M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8z"/><path d="M19 16l.8 2.2L22 19l-2.2.8L19 22l-.8-2.2L16 19l2.2-.8z"/></>,
  menu: <path d="M4 7h16M4 12h16M4 17h16"/>,
};
export const Icon = ({ name, size = 18 }: { name: string; size?: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor"
    strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"
    style={{ flexShrink: 0, verticalAlign: '-3px' }}>{P[name] || P.channels}</svg>
);
export const channelIcon = (kind: string) =>
  ({ qq: 'qq', qq_guild: 'qq', telegram: 'telegram', discord: 'discord', reddit: 'reddit', manual: 'manual' } as any)[kind] || 'channels';
