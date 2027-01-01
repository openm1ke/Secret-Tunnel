import type { SshSecurity } from "./PrivacyPanel";
import type { DnsPolicy } from "./DnsSettings";
import type { WindowsRecoveryStatus } from "./RecoveryStatus";
import type { ConnectionChecks } from "./ConnectionHealth";
import type { TransportHealthSnapshot } from "./TransportHealth";
import type { LiveChannel } from "./StatsPanel";

export type ServerProfile = {
  id: string;
  name: string;
  host: string;
  port: number;
  user: string;
  key_path: string;
  host_key_sha256?: string | null;
  jump_server_id: string | null;
  compression: boolean;
  strict_host_key_checking: string;
  connect_timeout: number;
  server_alive_interval: number;
  server_alive_count_max: number;
};

export type ProxyProfile = { id: string; name: string; host: string; port: number };

export type SshTuning = {
  cipher: "auto" | "aes128_gcm" | "chacha20_poly1305";
  channel_buffer_messages: number;
  channel_receive_window_bytes: number;
  tcp_interactive_bytes?: number | null;
};
export const balancedTcpBudget = 96 * 1024;
export const voiceTcpBudget = 64 * 1024;
export const defaultSshTuning: SshTuning = { cipher: "auto", channel_buffer_messages: 32, channel_receive_window_bytes: 4194304, tcp_interactive_bytes: null };

export type AppSettings = {
  dns?: DnsPolicy;
  windows_system_dns?: boolean;
  windows_app_guard?: boolean;
  windows_route_mode?: "selected" | "all_apps" | "tun";
  macos_app_guard?: boolean;
  redirect_cli_path: string;
  redirect_processes: string[];
  domain_rules: DomainRule[];
  ipinfo_token: string;
  ssh_engine: string;
  ssh_tuning?: SshTuning | null;
  priority_udp_ssh?: boolean;
  priority_udp_processes?: string[];
  app_udp_routes?: { patterns: string[]; game: boolean }[];
  hide_sensitive: boolean;
  verify_proxy_on_start: boolean;
  auto_reconnect: boolean;
  backup_server_id?: string | null;
  reconnect_delay_seconds: number;
  start_tunnel_on_launch: boolean;
  clear_logs_on_start: boolean;
  bypass_vpn_for_ssh?: boolean;
  follow_child_processes?: boolean;
  close_to_tray?: boolean;
  check_updates?: boolean;
  udp_receive_window?: UdpWindow | null;
  agent_udp_receive_window?: UdpWindow | null;
  app_added_at?: Record<string, number>;
};

export type UdpWindow = { bytes: number; slots: number };
export type AppConfig = {
  selected_server_id: string;
  selected_proxy_id: string;
  servers: ServerProfile[];
  proxies: ProxyProfile[];
  settings: AppSettings;
};

export type TunnelStatus = {
  diagnostics?: { phase: string; error?: string | null } | null;
  ssh_security?: SshSecurity | null;
  priority_udp_security?: SshSecurity | null;
  dns?: DnsPolicy | null;
  failover?: {enabled:boolean;backup:boolean;switches:number;retry_in_ms:number;target_name:string};
  state: string;
  state_emoji: string;
  app_version: string;
  ssh_engine: string;
  server_id: string;
  server_name: string;
  ssh_route: string[];
  proxy_id: string;
  proxy_name: string;
  proxy_host: string;
  proxy_port: number;
  pid: number | null;
  started_at: number | null;
  ip: string;
  country_code: string;
  country_name: string;
  country_flag: string;
  rx_total: number;
  tx_total: number;
  last_error: string;
  checks: ConnectionChecks;
  recovery?: WindowsRecoveryStatus | null;
  transport_health?: TransportHealthSnapshot | null;
  priority_udp_health?: TransportHealthSnapshot | null;
  priority_udp_ssh?: { separate: boolean; connected?: number; requested?: number; error: string | null; channels?: LiveChannel[] } | null;
};

/** A program started by a selected application that went around the tunnel. */
export type Leak = { app: string; process: string; path: string; rule: string; flows: number };
/** A program a selected application started that was given a rule while running. */
export type Followed = { app: string; process: string; rule: string };
export type Tab = "connect" | "privacy" | "servers" | "monitor" | "terminal" | "catalog" | "files" | "proxies" | "applications" | "domains" | "stats" | "speed" | "settings" | "about";
export type DomainRule = { id: string; pattern: string; enabled: boolean; action: "tunnel" | "direct" };
export type DomainStats = { events: number; unknown: number; rules: { id: string; observed: number; tunnel: number; direct: number }[] };
export type RedirectStatus = { error_code?: "os_capture_failed" | null; running: boolean; starting: boolean; platform: string; requires_administrator: boolean; supports_domains: boolean; setup_message: string; pid: number | null; administrator: boolean; component_available: boolean; tun_available?: boolean; last_error: string; domain_stats?: DomainStats; system_dns_protected?: boolean; system_dns_blocking?: boolean; application_guard?: { active: boolean; ready: boolean; error: string; restarts?: number } | null };
export type InstalledApp = { id: string; name: string; executable: string; patterns: string[]; source: string; primary?: string };

export type BusyAction = "connect" | "disconnect" | "restart" | "redirect" | "save" | "delete" | "logs" | null;

export const emptyServer: ServerProfile = {
  id: "", name: "", host: "", port: 22, user: "", key_path: "~/.ssh/id_ed25519", jump_server_id: null, compression: false,
  strict_host_key_checking: "yes", connect_timeout: 8, server_alive_interval: 15, server_alive_count_max: 3,
};
export const emptyProxy: ProxyProfile = { id: "", name: "", host: "127.0.0.1", port: 1080 };
export const emptyConfig: AppConfig = {
  selected_server_id: "", selected_proxy_id: "", servers: [], proxies: [],
  settings: {
    redirect_cli_path: "", redirect_processes: [], domain_rules: [], ipinfo_token: "", ssh_engine: "embedded", hide_sensitive: true,
    verify_proxy_on_start: true, auto_reconnect: false, reconnect_delay_seconds: 3, start_tunnel_on_launch: false, clear_logs_on_start: false,
  },
};
export const emptyStatus: TunnelStatus = {
  state: "stopped", state_emoji: "", app_version: "", ssh_engine: "embedded", server_id: "", server_name: "", ssh_route: [],
  proxy_id: "", proxy_name: "", proxy_host: "127.0.0.1", proxy_port: 1080, pid: null, started_at: null, ip: "",
  country_code: "", country_name: "", country_flag: "", rx_total: 0, tx_total: 0, last_error: "",
  checks: { running: false, report: null },
};

const TRANSLIT: Record<string, string> = {
  а: "a", б: "b", в: "v", г: "g", д: "d", е: "e", ё: "e", ж: "zh", з: "z", и: "i", й: "y", к: "k", л: "l", м: "m",
  н: "n", о: "o", п: "p", р: "r", с: "s", т: "t", у: "u", ф: "f", х: "h", ц: "ts", ч: "ch", ш: "sh", щ: "sch",
  ъ: "", ы: "y", ь: "", э: "e", ю: "yu", я: "ya",
};

export function makeId(name: string) {
  return [...name.trim().toLowerCase()].map((char) => TRANSLIT[char] ?? char).join("")
    .replace(/[^a-z0-9._-]+/g, "-").replace(/^-+|-+$/g, "");
}

// The ID follows the name while it is still the one derived from it and the
// profile is unsaved; a typed ID or a saved one stays as it is.
export function nextId(key: string, value: unknown, current: { id: string; name: string }, saved: { id: string }[]) {
  if (key === "id") return String(value);
  const derived = !current.id || current.id === makeId(current.name);
  if (key === "name" && derived && !saved.some((profile) => profile.id === current.id)) return makeId(String(value));
  return current.id;
}

export function selectedServer(config: AppConfig) {
  return config.servers.find((server) => server.id === config.selected_server_id) ?? config.servers[0] ?? emptyServer;
}

export function selectedProxy(config: AppConfig) {
  return config.proxies.find((proxy) => proxy.id === config.selected_proxy_id) ?? config.proxies[0] ?? emptyProxy;
}

/** Names from the first hop to the server itself, or null for a broken chain. */
export function serverChain(server: ServerProfile, servers: ServerProfile[]): string[] | null {
  const route = [server.name];
  const seen = new Set([server.id]);
  let next = server.jump_server_id;
  while (next) {
    const hop = servers.find((item) => item.id === next);
    if (!hop || seen.has(next) || route.length >= 4) return null;
    seen.add(next);
    route.unshift(hop.name);
    next = hop.jump_server_id;
  }
  return route;
}

export function maskValue(value: string) {
  return value ? "••••••••" : "—";
}
export const emptyRedirect: RedirectStatus = { running: false, starting: false, platform: "unknown", requires_administrator: true, supports_domains: false, setup_message: "", pid: null, administrator: false, component_available: false, last_error: "" };
