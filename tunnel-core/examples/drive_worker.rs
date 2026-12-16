//! Isolated Drive QA worker. Configuration and request files must stay private.
//! Usage: drive_worker <step|control|run> <config.json> <request.json> <sandbox>
use secret_tunnel_core::drive;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() != 5 {
        return Err("mode config.json request.json sandbox".into());
    }
    let request = std::fs::read_to_string(&args[3])?;
    let result = match args[1].as_str() {
        "control" => drive::recovery::control(&args[4], &request),
        "step" => drive::execute(&std::fs::read_to_string(&args[2])?, &request, &args[4]),
        "run" => drive::recovery::transfer(
            &std::fs::read_to_string(&args[2])?,
            &args[4],
            serde_json::from_str::<serde_json::Value>(&request)?["generation"]
                .as_u64()
                .ok_or("generation required")?,
        ),
        _ => return Err("unknown mode".into()),
    };
    println!("{result}");
    if serde_json::from_str::<serde_json::Value>(&result)?["error"].is_string() {
        std::process::exit(1);
    }
    Ok(())
}
