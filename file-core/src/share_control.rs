//! SH-02 private status. This contract grants no authority to publish objects.

use serde::{Deserialize, Serialize};

pub const PROTOCOL: u16 = 1;
pub const MAX_FILE: u64 = 16 * 1024 * 1024;
/// Same upper bound on the encrypted age envelope as share-viewer/format.js.
pub const ENVELOPE_ALLOWANCE: u64 = 8192;
pub const MAX_RESPONSE: usize = 1024;
// The optional service is installed independently of the tunnel. A private
// development agent may still provide these commands in the SSH user's home.
macro_rules! bridge {
    ($arg:literal) => {
        concat!(
            r#"if [ -x /opt/secret-tunnel-share/current/secret-tunnel-share ]; then
export HOME=/etc/st-share/bridge
exec /opt/secret-tunnel-share/current/secret-tunnel-share "#,
            $arg,
            r#"
fi
if [ ! -f "$HOME/.local/bin/secret-tunnel-agent" ]; then exit 200; fi
exec "$HOME/.local/bin/secret-tunnel-agent" "#,
            $arg
        )
    };
}
pub const QUERY_COMMAND: &str = bridge!("--capabilities");
pub const STATUS_COMMAND: &str = bridge!("--share-status-v1");
pub const UPLOAD_COMMAND: &str = bridge!("--share-upload-v1");
pub const LINK_COMMAND: &str = bridge!("--share-link-v1");

/// One SSH request, never a URL, bearer token, path or decryption key.
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum LinkCommand {
    Publish {
        id: crate::ObjectId,
        spec: crate::ObjectSpec,
        token_hash: [u8; 32],
        ttl_seconds: u32,
    },
    Inspect {
        id: crate::ObjectId,
    },
    Revoke {
        id: crate::ObjectId,
    },
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    Active,
    Revoked,
    Expired,
}

#[derive(Serialize, Deserialize, Debug, Eq, PartialEq)]
#[serde(tag = "result", rename_all = "snake_case", deny_unknown_fields)]
pub enum LinkReply {
    Link {
        id: crate::ObjectId,
        state: LinkState,
        expires_unix: u64,
    },
    Error {
        code: crate::Failure,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum Status {
    Unsupported,
    Disabled,
    InvalidConfig,
    AccessDenied,
    Unavailable,
    TimedOut,
    Incompatible,
    Online {
        share_protocol: u16,
        worker_version: String,
        max_file_bytes: u64,
        max_ttl_seconds: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        upload: Option<crate::Limits>,
        #[serde(default)]
        lab_links: bool,
        public_https: bool,
        can_publish: bool,
    },
}

impl Status {
    pub fn parse(bytes: &[u8]) -> Self {
        if bytes.len() > MAX_RESPONSE {
            return Self::Incompatible;
        }
        let Ok(value) = serde_json::from_slice::<Self>(bytes) else {
            return Self::Incompatible;
        };
        if let Self::Online {
            share_protocol,
            worker_version,
            max_file_bytes,
            max_ttl_seconds,
            upload,
            lab_links,
            public_https,
            can_publish,
        } = &value
        {
            if *share_protocol != PROTOCOL
                || worker_version.is_empty()
                || worker_version.len() > 64
                || !worker_version
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
                || !(1..=MAX_FILE).contains(max_file_bytes)
                || *max_ttl_seconds == 0
                || (*lab_links && upload.is_none())
                || upload.is_some_and(|limits| {
                    limits.bytes == 0 || !(1..=crate::MAX_OBJECTS).contains(&limits.objects)
                })
                || *public_https
                || *can_publish
            {
                return Self::Incompatible;
            }
        }
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_bounded_private_status_is_accepted() {
        let good = serde_json::json!({"state":"online","share_protocol":1,
            "worker_version":"0.3.51","max_file_bytes":MAX_FILE,"max_ttl_seconds":3600,
            "public_https":false,"can_publish":false});
        assert!(matches!(
            Status::parse(good.to_string().as_bytes()),
            Status::Online { .. }
        ));
        for (field, replacement) in [
            ("share_protocol", 2.into()),
            ("worker_version", "text\nunsafe".into()),
            ("max_file_bytes", (MAX_FILE + 1).into()),
            ("max_ttl_seconds", 0.into()),
            ("upload", serde_json::json!({"bytes":1, "objects":0})),
            ("lab_links", true.into()),
            ("can_publish", true.into()),
            ("public_https", true.into()),
            ("secret", true.into()),
        ] {
            let mut value = good.clone();
            value[field] = replacement;
            assert_eq!(
                Status::parse(value.to_string().as_bytes()),
                Status::Incompatible
            );
        }
        let mut oversized = good.to_string().into_bytes();
        oversized.resize(MAX_RESPONSE + 1, b' ');
        assert_eq!(Status::parse(&oversized), Status::Incompatible);
        assert_eq!(Status::parse(b"not-json"), Status::Incompatible);
    }
}
