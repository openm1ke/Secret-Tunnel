/** Small, readable counterpart of design/logo.svg; its light reflects SSH only. */
export default function TunnelMark({ state }: { state: string }) {
  const phase = state === "running" ? "on" : ["starting", "waiting", "recovering", "stopping"].includes(state) ? "connecting" : "off";
  return <svg className={`tunnelMark ${phase}`} viewBox="0 0 512 512" aria-hidden="true">
    <rect width="512" height="512" rx="112" fill="#1c293b"/>
    <path d="M104 412V254a152 152 0 0 1 304 0v158" fill="none" stroke="#9fb6cc" strokeWidth="30"/>
    <path d="M164 412V278a92 92 0 0 1 184 0v134" fill="none" stroke="#7089a3" strokeWidth="24"/>
    <path d="M211 412V304a45 45 0 0 1 90 0v108" fill="none" stroke="#52647b" strokeWidth="18"/>
    <circle className="tunnelHalo" cx="256" cy="332" r="48" fill="#ffe3ad"/>
    <path className="tunnelLight" d="M240 344v-22a16 16 0 0 1 32 0v22Z"/>
  </svg>;
}
