use secret_tunnel_core::release_trust as t;
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(args.len(), 3);
    let dir = std::path::Path::new(&args[0]);
    let sums = std::fs::read(dir.join(t::SUMS_NAME)).unwrap();
    let signature = std::fs::read(dir.join(t::SIGNATURE_NAME)).unwrap();
    let manifest = t::verify_sums(&sums, &signature, &args[2]).unwrap();
    println!("{}", manifest.digest(&args[1]).unwrap());
}
