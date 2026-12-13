//! Blocking adapter for mobile workers. Secrets remain in the existing SSH key path.
pub fn inspect_json(config: &str, include_updates: bool) -> String {
    let result = (|| -> Result<crate::server_monitor::Snapshot, String> {
        let endpoint: crate::drive::Endpoint =
            serde_json::from_str(config).map_err(|_| "Не удалось прочитать профиль сервера.")?;
        let (server, options) = endpoint.target()?;
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "Не удалось запустить монитор сервера.")?
            .block_on(crate::server_monitor::inspect(
                server,
                options,
                include_updates,
            ))
    })();
    match result {
        Ok(snapshot) => serde_json::to_string(&snapshot).unwrap(),
        Err(error) => serde_json::json!({"error":error}).to_string(),
    }
}
