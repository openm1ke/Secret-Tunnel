//! The terminal is an isolated document, not another app page with Tauri's app CSP.
pub const SOURCES: &str = "terminal: http://terminal.localhost https://terminal.localhost";
pub fn policy() -> String {
    format!("default-src 'none'; script-src {SOURCES}; style-src {SOURCES} 'unsafe-inline'; connect-src 'none'; img-src 'none'; base-uri 'none'; form-action 'none'")
}
pub fn html() -> Vec<u8> {
    // AssetResolver adds the main application's CSP to .html in production.
    // Use the committed offline shell directly; resolve only JS/CSS as assets.
    include_str!("../../terminal-viewer/index.html")
        .replace("script-src 'self'", &format!("script-src {SOURCES}"))
        .replace("style-src 'self'", &format!("style-src {SOURCES}"))
        .into_bytes()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn production_shell_has_one_isolated_policy_and_no_app_csp_placeholder() {
        let body = String::from_utf8(html()).unwrap();
        assert_eq!(
            body.matches("http-equiv=\"Content-Security-Policy\"")
                .count(),
            1
        );
        assert!(!body.contains("__TAURI"));
        assert!(!body.contains("script-src 'self'"));
        assert!(body.contains("'unsafe-inline'"));
        assert!(body.contains("connect-src 'none'"));
        assert!(policy().contains("script-src terminal:"));
        assert!(!policy().contains("script-src 'unsafe-inline'"));
        assert!(body.contains("src=\"terminal.js\""));
    }
}
