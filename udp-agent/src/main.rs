mod diagnostic_log;
mod dns;
mod dot;
mod multiplex;
mod policy;
#[path = "../../src-tauri/src/udp_protocol.rs"]
mod udp_protocol;

use multiplex::Mode;

const USAGE: &str = "Usage: secret-tunnel-agent (--stdio-v3 | --stdio-v3-diagnostics | --stdio-v3-flow-control | --stdio-v3-udp-config | --stdio-v3-qos) [--dns-config] [--elastic-tcp] [--syslog-diagnostics] | --capabilities | --version";

fn main() -> std::io::Result<()> {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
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
        [arg] if arg == "--help" => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, USAGE)),
    }
}
