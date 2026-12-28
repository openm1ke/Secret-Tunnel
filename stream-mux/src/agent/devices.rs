//! Device management runs on a separate SSH exec channel, never inside STMUX.
use serde::{Deserialize, Serialize};
pub const MANAGE: &str = r#"exec "$HOME/.local/bin/secret-tunnel-agent" --devices-v1"#;
pub const CLAIM: &str = "secret-tunnel-claim-v1";
pub const WHO: &str = "secret-tunnel-device-v1";
pub const TTL: u64 = 600;
pub const LIMIT: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Access {
    pub name: String,
    pub tunnel: bool,
    pub files: bool,
}
impl Access {
    pub fn valid(&self) -> bool {
        (self.tunnel || self.files)
            && !self.name.is_empty()
            && self.name.chars().count() <= 40
            && self.name.trim() == self.name
            && self
                .name
                .chars()
                .all(|c| c.is_alphanumeric() || " ._()-".contains(c))
    }
}
pub fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub id: String,
    pub access: Access,
    pub expires: Option<u64>,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    List,
    ListWithActivity,
    Invite { access: Access, public: String },
    Revoke { id: String, pending: bool },
    Claim { id: String, public: String },
    Who,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub version: u8,
    pub owner: bool,
    pub devices: Vec<Device>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub last_started: std::collections::BTreeMap<String, u64>,
}
