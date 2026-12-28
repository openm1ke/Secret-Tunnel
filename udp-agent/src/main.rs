#[cfg(unix)]
mod devices;
mod diagnostic_log;
mod dns;
#[cfg(all(unix, feature = "download"))]
mod download;
mod dot;
#[cfg(unix)]
mod files;
mod multiplex;
#[cfg(target_os = "linux")]
mod ssh_pacing;
#[cfg(any(test, target_os = "linux"))]
mod ssh_path;
#[cfg(target_os = "linux")]
mod channel_pacing;
mod policy;
#[cfg(all(unix, feature = "share-control"))]
mod share;
#[cfg(all(unix, feature = "share-https"))]
mod share_https;
use secret_tunnel_mux::udp_protocol;

use multiplex::Mode;

const USAGE: &str = "Usage: secret-tunnel-agent (--stdio-v3 | --stdio-v3-diagnostics | --stdio-v3-flow-control | --stdio-v3-udp-config | --stdio-v3-qos) [--dns-config] [--elastic-tcp] [--syslog-diagnostics] | --capabilities | --version";
#[cfg(unix)]
const FILE_USAGE: &str = "File transfer with an explicit storage policy: secret-tunnel-agent --file-stdio-v1";

// Separate services, each with a single shared ceiling. Neither the tunnel
// nor small control messages wait for background transfers.
#[cfg(all(unix, any(feature = "download", feature = "share-https")))]
const BACKGROUND_KIB_S: u32 = 2048;

fn main() -> std::io::Result<()> {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    #[cfg(unix)]
    if args.first().is_some_and(|s| matches!(s.as_str(), "--devices-v1" | "--device-v1")) {
        match devices::dispatch(&args)? {
            Some(permitted) => args = permitted,
            None => return Ok(()),
        }
    }
    #[cfg(target_os = "linux")]
    if args == ["--pace-ssh-socket"] {
        return ssh_pacing::observe();
    }
    let mut syslog=false;
    let mut elastic_tcp=false;
    let mut dns_config=false;
    while args.len()>1 {
        let flag=args.last().unwrap().as_str();
        let target=match flag {
            "--syslog-diagnostics"=>&mut syslog,
            "--elastic-tcp"=>&mut elastic_tcp,
            "--dns-config"=>&mut dns_config,
            _=>break,
        };
        if *target {return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,USAGE));}
        *target=true;args.pop();
    }
    #[cfg(target_os = "linux")]
    if matches!(args.as_slice(), [arg] if matches!(arg.as_str(),
        "--file-stdio-v1" | "--download-worker-v1" | "--share-upload-v1" |
        "--share-worker-v1" | "--share-https-v1"))
    {
        // Best effort, before worker threads start. Leave SSH/STMUX,
        // installer and management processes at normal priority.
        unsafe { libc::nice(8); }
    }
    match args.as_slice() {
        [arg] if (elastic_tcp || syslog || dns_config) && !arg.starts_with("--stdio-v3") => {
            Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, USAGE))
        }
        [arg] if arg == "--capabilities" => {
            let policy = policy::AgentPolicy::load()?;
            policy.restrict_process()?;
            let mut caps = secret_tunnel_mux::agent::Capabilities::current(
                env!("CARGO_PKG_VERSION"),
                policy.flow_limit(),
            );
            caps.diagnostics = true;
            caps.flow_control = true;
            caps.udp_config = true;
            caps.qos = true;
            caps.elastic_tcp = true;
            caps.domain_dns = true;
            caps.dns_tls = true;
            #[cfg(all(unix, feature = "share-control"))]
            {
                caps.share_protocol = Some(secret_tunnel_files::share_control::PROTOCOL);
            }
            println!("{}", serde_json::to_string(&caps)?);
            Ok(())
        }
        [arg] if arg == "--version" => {
            println!("secret-tunnel-agent {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        [arg] if arg == "--stdio-v3" => multiplex::run(Mode::Basic, elastic_tcp, syslog, dns_config),
        [arg] if arg == "--stdio-v3-diagnostics" => {
            multiplex::run(Mode::Diagnostics, elastic_tcp, syslog, dns_config)
        }
        [arg] if arg == "--stdio-v3-flow-control" => {
            multiplex::run(Mode::FlowControl, elastic_tcp, syslog, dns_config)
        }
        [arg] if arg == "--stdio-v3-udp-config" => {
            multiplex::run(Mode::UdpConfig, elastic_tcp, syslog, dns_config)
        }
        [arg] if arg == "--stdio-v3-qos" => multiplex::run(Mode::Qos, elastic_tcp, syslog, dns_config),
        #[cfg(unix)]
        [arg] if arg == "--file-stdio-v1" => files::serve(),
        #[cfg(all(unix, feature = "download"))]
        [arg] if arg == "--download-stdio-v1" => download::control(),
        #[cfg(all(unix, feature = "download"))]
        [arg] if arg == "--download-worker-v1" => download::worker(),
        #[cfg(all(unix, feature = "share-control"))]
        [arg] if arg == "--share-status-v1" => share::status(),
        #[cfg(all(unix, feature = "share-control"))]
        [arg] if arg == "--share-upload-v1" => share::upload(),
        #[cfg(all(unix, feature = "share-control"))]
        [arg] if arg == "--share-link-v1" => share::manage(),
        #[cfg(all(unix, feature = "share-control"))]
        [arg] if arg == "--share-worker-v1" => share::worker(),
        #[cfg(all(unix, feature = "share-https"))]
        [arg] if arg == "--share-https-v1" => share_https::run(false),
        #[cfg(all(unix, feature = "share-https"))]
        [arg] if arg == "--share-cert-v1" => share_https::run(true),
        [arg] if arg == "--help" => {
            println!("{USAGE}");
            #[cfg(unix)]
            println!("{FILE_USAGE}");
            #[cfg(all(unix, feature = "download"))]
            println!("HTTPS downloads: --download-stdio-v1 | --download-worker-v1");
            #[cfg(all(unix, feature = "share-control"))]
            println!("Private Share control: --share-status-v1 | --share-worker-v1 | --share-upload-v1 | --share-link-v1");
            #[cfg(all(unix, feature = "share-https"))]
            println!("Isolated IP HTTPS: --share-https-v1 | --share-cert-v1");
            Ok(())
        }
        _ => Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, USAGE)),
    }
}
