import {
  Activity,
  ArrowLeftRight,
  Check,
  ChevronDown,
  Cpu,
  Crosshair,
  Download,
  Eye,
  FolderArchive,
  Layers,
  Link2,
  LogOut,
  Moon,
  Package,
  Play,
  Plus,
  RefreshCw,
  Scan,
  Server,
  Settings,
  ShieldCheck,
  SlidersHorizontal,
  Sun,
  Trash2,
  TrendingUp,
  Unlink,
  Upload,
  Zap,
  type IconNode,
} from "lucide";

const ICONS = {
  activity: Activity,
  compare: ArrowLeftRight,
  check: Check,
  chevronDown: ChevronDown,
  device: Cpu,
  reticle: Crosshair,
  download: Download,
  preview: Eye,
  archive: FolderArchive,
  layers: Layers,
  link: Link2,
  logout: LogOut,
  moon: Moon,
  package: Package,
  play: Play,
  plus: Plus,
  refresh: RefreshCw,
  scan: Scan,
  server: Server,
  settings: Settings,
  verify: ShieldCheck,
  sliders: SlidersHorizontal,
  sun: Sun,
  trash: Trash2,
  trends: TrendingUp,
  unlink: Unlink,
  upload: Upload,
  charging: Zap,
} as const satisfies Record<string, IconNode>;

export type IconName = keyof typeof ICONS;

function renderAttrs(attrs: Record<string, string | number>): string {
  return Object.entries(attrs)
    .map(([k, v]) => `${k}="${String(v)}"`)
    .join(" ");
}

/**
 * Render a Lucide icon as an inline SVG string.
 * Enforces DESIGN.md Rule 3: single icon set, uniform stroke (1.5), currentColor.
 */
export function icon(name: IconName, size = 16, className = ""): string {
  const nodes = ICONS[name];
  const inner = nodes
    .map(([tag, attrs]) => `<${tag} ${renderAttrs(attrs as Record<string, string | number>)} />`)
    .join("");
  const cls = className ? ` class="ui-icon ${className}"` : ` class="ui-icon"`;
  return `<svg${cls} viewBox="0 0 24 24" width="${size}" height="${size}" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${inner}</svg>`;
}
