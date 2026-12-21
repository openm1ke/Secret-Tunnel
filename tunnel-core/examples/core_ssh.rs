//! Non-interactive tooling for fixtures and deployment. Uses the same route,
//! host-key checks and authentication as the clients. No shell or process fallback.
#[path = "core_ssh/key.rs"]
mod key;
use russh::ChannelMsg;
use secret_tunnel_core::embedded_ssh::{with_terminal_channel, EmbeddedOptions, EmbeddedServer};
use std::io::{Read, Write};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};

fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [mode, path] = args.as_slice() {
        if mode == "fixture" {
            let mut phrase = zeroize::Zeroizing::new(Vec::new());
            std::io::stdin().take(4097).read_to_end(&mut phrase)?;
            if phrase.len() > 4096 {
                return Err("invalid fixture passphrase".into());
            }
            println!("{}", key::fixture(path, &phrase)?);
            return Ok(ExitCode::SUCCESS);
        }
    }
    let [mode, host, port, user, key, pin, command] = args.as_slice() else {
        return Err("expected exec|pipe|verify HOST PORT USER KEY PIN COMMAND".into());
    };
    if !matches!(mode.as_str(), "exec" | "pipe" | "verify")
        || host.is_empty()
        || user.is_empty()
        || key.is_empty()
        || command.is_empty()
        || (pin != "known_hosts" && (!pin.starts_with("SHA256:") || pin.len() != 50))
    {
        return Err("invalid SSH arguments".into());
    }
    let server = EmbeddedServer {
        name: "tool".into(),
        host: host.clone(),
        port: port.parse()?,
        user: user.clone(),
        key_path: key.clone(),
        strict_host_key_checking: "yes".into(),
    };
    let observed = Arc::new(Mutex::new(None));
    let options = EmbeddedOptions {
        host_key_sha256: (pin != "known_hosts").then(|| pin.clone()),
        observed_host_key: Some(observed.clone()),
        ..Default::default()
    };
    let (_owner, cancel) = watch::channel(false);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mut status = None;
    let exit = &mut status;
    let connection = with_terminal_channel(server, options, cancel, |channel| async move {
        channel
            .exec(true, command.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        let (mut reader, writer) = channel.split();
        let mut accepted = false;
        let mut input = None;
        loop {
            tokio::select! {
                msg = reader.wait() => match msg {
                    Some(ChannelMsg::Success) if !accepted => {
                        accepted = true;
                        if mode == "pipe" {
                            let (tx, mut rx) = mpsc::channel::<Vec<u8>>(4);
                            // A remote exit must not wait for a blocked local stdin.
                            let (done, completion) = tokio::sync::oneshot::channel();
                            std::thread::spawn(move || {
                                let mut stdin = std::io::stdin().lock();
                                let mut block = [0; 32768];
                                loop {
                                    match stdin.read(&mut block) {
                                        Ok(0) => {let _ = done.send(()); break;}
                                        Ok(n) => if tx.blocking_send(block[..n].to_vec()).is_err() {break;},
                                        Err(_) => break,
                                    }
                                }
                            });
                            let mut sink = writer.make_writer();
                            input = Some(tokio::spawn(async move {
                                use tokio::io::AsyncWriteExt;
                                while let Some(bytes) = rx.recv().await {
                                    sink.write_all(&bytes).await.map_err(|e|e.to_string())?;
                                }
                                completion.await.map_err(|_| "stdin failed".to_string())?;
                                sink.shutdown().await.map_err(|e|e.to_string())
                            }));
                        } else {
                            writer.eof().await.map_err(|e|e.to_string())?;
                        }
                    }
                    Some(ChannelMsg::Failure | ChannelMsg::ExitSignal{..}) => return Err("remote exec failed".into()),
                    Some(ChannelMsg::Data{data}) => {
                        let mut out = std::io::stdout().lock();
                        out.write_all(&data).and_then(|_|out.flush()).map_err(|e|e.to_string())?;
                    }
                    Some(ChannelMsg::ExtendedData{data,..}) => std::io::stderr().write_all(&data).map_err(|e|e.to_string())?,
                    Some(ChannelMsg::ExitStatus{exit_status}) => *exit = Some(exit_status),
                    Some(ChannelMsg::Close) | None => break,
                    _ => {}
                },
                result = async {input.as_mut().unwrap().await}, if input.is_some() => {
                    result.map_err(|e|e.to_string())??;
                    input = None;
                }
            }
        }
        if !accepted || exit.is_none() {
            return Err("server did not confirm command completion".into());
        }
        Ok(())
    });
    runtime.block_on(connection)?;
    if status != Some(0) {
        return Ok(ExitCode::from(
            status
                .and_then(|code| u8::try_from(code).ok())
                .unwrap_or(255),
        ));
    }
    if mode == "verify" {
        eprintln!(
            "verified {}",
            observed
                .lock()
                .unwrap()
                .as_ref()
                .ok_or("missing host pin")?
        );
    }
    Ok(ExitCode::SUCCESS)
}
