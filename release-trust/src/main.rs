use secret_tunnel_release_trust as trust;
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path};

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [command, path] if command == "keygen" => {
            let mut secret = [0; 32]; getrandom::fill(&mut secret)?;
            let mut options = fs::OpenOptions::new(); options.write(true).create_new(true);
            #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
            use std::io::Write;
            let mut file = options.open(path)?; file.write_all(trust::hex(&secret).as_bytes())?; file.sync_all()?;
            println!("{}", trust::hex(&ed25519_dalek::SigningKey::from_bytes(&secret).verifying_key().to_bytes()));
        }
        [command, version, path] if command == "sign" || command == "sign-candidate" => {
            let mut raw = std::env::var("ST_UPDATE_SIGNING_KEY")?;
            let mut secret = trust::unhex::<32>(raw.trim())?;
            let sums = fs::read(Path::new(path).join(trust::SUMS_NAME))?;
            let candidate = command == "sign-candidate";
            let signature = if candidate {trust::sign_candidate_sums(&sums, version, &secret)?} else {trust::sign_sums(&sums, version, &secret)?};
            secret.fill(0); raw.clear();
            fs::write(Path::new(path).join(trust::SIGNATURE_NAME), signature)?;
            let verify = if candidate {trust::verify_candidate_sums} else {trust::verify_sums};
            verify(&sums, &fs::read(Path::new(path).join(trust::SIGNATURE_NAME))?, version)?;
            println!("PASS signed {} checksums for {version} ({})", if candidate {"candidate"} else {"release"}, trust::KEY_ID);
        }
        [command,version,path] if command == "verify" || command == "verify-candidate" => {
            let directory=Path::new(path);
            let sums=fs::read(directory.join(trust::SUMS_NAME))?;
            let signature=fs::read(directory.join(trust::SIGNATURE_NAME))?;
            let verified=if command == "verify-candidate" { trust::verify_candidate_sums(&sums,&signature,version)? }
                else { trust::verify_sums(&sums,&signature,version)? };
            for (name,expected) in verified.digests() {
                let mut file=fs::File::open(directory.join(name))?;let mut hash=Sha256::new();let mut buffer=[0;65536];
                loop {let n=file.read(&mut buffer)?;if n==0{break;}hash.update(&buffer[..n]);}
                if trust::hex(&hash.finalize())!=*expected { return Err(format!("Checksum mismatch: {name}").into()); }
            }
            println!("PASS {} signed asset hashes for {version}",verified.digests().len());
        }
        _ => return Err("Usage: secret-tunnel-sign-release keygen PRIVATE_FILE | sign|sign-candidate|verify|verify-candidate VERSION ASSET_DIRECTORY (signing requires ST_UPDATE_SIGNING_KEY)".into()),
    }
    Ok(())
}
