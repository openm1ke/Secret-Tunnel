//! Device management runs on a separate SSH exec channel, never inside STMUX.
use serde::{Deserialize, Serialize};
pub const MANAGE: &str = r#"exec "$HOME/.local/bin/secret-tunnel-agent" --devices-v1"#;
pub const CLAIM: &str = "secret-tunnel-claim-v1";
pub const WHO: &str = "secret-tunnel-device-v1";
pub const RELAY: &str = "secret-tunnel-fixed-relay-v1";
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub host: String,
    pub port: u16,
}
impl Target {
    pub fn valid(&self) -> bool {
        self.port != 0
            && !self.host.is_empty()
            && self.host.len() <= 253
            && self
                .host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-:".contains(&c))
    }
}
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
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    #[default]
    Guest,
    Manager,
    Master,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub role: Role,
    pub issuer: String,
    pub created: u64,
    pub claimed: Option<u64>,
    pub paused: bool,
    pub session: u64,
    pub revision: u64,
    pub detached: bool,
    pub issuer_name: String,
    pub hardware: String,
}

#[derive(Serialize, Deserialize, Default)]
pub struct State {
    pub online: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation: Option<String>,
    // Only the authenticated holder receives its own challenge for migration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_challenge: Option<String>,

    pub manageable: bool,
    pub affected: usize,
}

#[derive(Serialize, Deserialize)]
pub struct Event {
    pub at: u64,
    pub actor: String,
    pub action: String,
    pub id: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Dashboard {
    pub me: String,
    pub role: String,
    pub states: std::collections::BTreeMap<String, State>,
    pub events: Vec<Event>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub id: String,
    pub access: Access,
    pub expires: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<Target>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_until: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<Policy>,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Registry,
    LinkInstallation {
        key: String,
        signature: String,
    },
    Grant {
        access: Access,
        public: String,
        role: Role,
    },
    Limit {
        id: String,
        tunnel: bool,
        revision: u64,
    },
    Change {
        id: String,
        paused: bool,
        revision: u64,
        affected: usize,
    },
    Remove {
        id: String,
        revision: u64,
        affected: usize,
    },
    ClaimRole {
        id: String,
        public: String,
        role: Role,
        hardware: String,
    },
    Inspect,
    List,
    ListWithActivity,
    CheckRelay,
    CheckDelegate,
    RelayProof {
        target: Target,
        id: String,
        public: String,
    },
    DelegateRelay {
        source: String,
        proof: String,
        id: String,
        name: String,
        public: String,
        target: Target,
    },
    ConfirmRelay,
    Invite {
        access: Access,
        public: String,
    },
    InviteRelay {
        id: String,
        name: String,
        public: String,
        target: Target,
    },
    RemoveRelay {
        id: String,
        target: Target,
    },
    Revoke {
        id: String,
        pending: bool,
    },
    Claim {
        id: String,
        public: String,
    },
    Who,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub version: u8,
    pub owner: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dashboard: Option<Dashboard>,
    pub devices: Vec<Device>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub last_started: std::collections::BTreeMap<String, u64>,
}

pub fn installation_message(id: &str, ssh_blob: &str) -> String {
    format!("secret-tunnel/card/v1/{id}/{ssh_blob}")
}
