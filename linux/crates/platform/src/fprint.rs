//! Fingerprint verification over `fprintd` D-Bus (`net.reactivated.Fprint`, protocol.md §16).
//! Gracefully reports unavailable when `fprintd` is not installed, not running, has no device, or has no enrolled fingers.

/// Outcome of a local fingerprint check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyOutcome {
    Matched,
    NoMatch(String),
    Cancelled,
    Unavailable(String),
}

/// Maps a `net.reactivated.Fprint.Device.VerifyStatus(result, done)` signal to an outcome, or `None` when
/// the reader wants the user to try scanning again within the same attempt.
pub fn parse_verify_status(result: &str, done: bool) -> Option<VerifyOutcome> {
    match result {
        "verify-match" => Some(VerifyOutcome::Matched),
        "verify-no-match" => {
            if done {
                Some(VerifyOutcome::NoMatch("Fingerprint didn't match. Try again.".into()))
            } else {
                None
            }
        }
        "verify-disconnected" => Some(VerifyOutcome::Unavailable("Fingerprint reader disconnected.".into())),
        "verify-unknown-error" => Some(VerifyOutcome::NoMatch("Fingerprint check failed. Try again.".into())),
        "verify-retry-scan" | "verify-swipe-too-short" | "verify-finger-not-centered" | "verify-remove-and-retry" => {
            if done {
                Some(VerifyOutcome::NoMatch("Couldn't read your fingerprint. Try again.".into()))
            } else {
                None
            }
        }
        _ if done => Some(VerifyOutcome::NoMatch("Fingerprint check failed. Try again.".into())),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{parse_verify_status, VerifyOutcome};
    use futures_util::StreamExt;
    use std::time::Duration;
    use zbus::zvariant::OwnedObjectPath;
    use zbus::{Connection, MatchRule, MessageStream};

    const DEST: &str = "net.reactivated.Fprint";
    const MANAGER_PATH: &str = "/net/reactivated/Fprint/Manager";
    const MANAGER_IFACE: &str = "net.reactivated.Fprint.Manager";
    const DEVICE_IFACE: &str = "net.reactivated.Fprint.Device";
    const VERIFY_TIMEOUT: Duration = Duration::from_secs(30);

    async fn default_device(conn: &Connection) -> Option<OwnedObjectPath> {
        let reply = conn
            .call_method(Some(DEST), MANAGER_PATH, Some(MANAGER_IFACE), "GetDefaultDevice", &())
            .await
            .ok()?;
        reply.body().deserialize::<OwnedObjectPath>().ok()
    }

    pub async fn available() -> bool {
        let Ok(conn) = Connection::system().await else { return false };
        let Some(dev) = default_device(&conn).await else { return false };
        let Ok(reply) = conn
            .call_method(Some(DEST), dev.as_str(), Some(DEVICE_IFACE), "ListEnrolledFingers", &("",))
            .await
        else {
            return false;
        };
        reply.body().deserialize::<Vec<String>>().map_or(false, |fingers| !fingers.is_empty())
    }

    pub async fn verify_fingerprint() -> VerifyOutcome {
        let Ok(conn) = Connection::system().await else {
            return VerifyOutcome::Unavailable("System bus unavailable.".into());
        };
        let Some(dev) = default_device(&conn).await else {
            return VerifyOutcome::Unavailable("No fingerprint reader available.".into());
        };
        let path = dev.as_str();

        // Subscribe to VerifyStatus before starting verification so fast scans are never missed.
        let rule = match MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(DEVICE_IFACE)
            .and_then(|b| b.path(path))
            .and_then(|b| b.member("VerifyStatus"))
        {
            Ok(b) => b.build(),
            Err(_) => return VerifyOutcome::Unavailable("Could not watch fingerprint status.".into()),
        };
        let Ok(mut stream) = MessageStream::for_match_rule(rule, &conn, Some(16)).await else {
            return VerifyOutcome::Unavailable("Could not subscribe to fingerprint events.".into());
        };

        if conn
            .call_method(Some(DEST), path, Some(DEVICE_IFACE), "Claim", &("",))
            .await
            .is_err()
        {
            return VerifyOutcome::Unavailable("Fingerprint reader is busy or unavailable.".into());
        }

        let outcome = if conn
            .call_method(Some(DEST), path, Some(DEVICE_IFACE), "VerifyStart", &("any",))
            .await
            .is_err()
        {
            VerifyOutcome::Unavailable("Could not start fingerprint verification.".into())
        } else {
            let wait = async {
                while let Some(msg) = stream.next().await {
                    let Ok(msg) = msg else { continue };
                    let Ok((result, done)) = msg.body().deserialize::<(String, bool)>() else { continue };
                    if let Some(out) = parse_verify_status(&result, done) {
                        return out;
                    }
                }
                VerifyOutcome::Cancelled
            };
            match tokio::time::timeout(VERIFY_TIMEOUT, wait).await {
                Ok(out) => out,
                Err(_) => VerifyOutcome::Cancelled,
            }
        };

        let _ = conn.call_method(Some(DEST), path, Some(DEVICE_IFACE), "VerifyStop", &()).await;
        let _ = conn.call_method(Some(DEST), path, Some(DEVICE_IFACE), "Release", &()).await;
        outcome
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::VerifyOutcome;

    pub async fn available() -> bool {
        false
    }

    pub async fn verify_fingerprint() -> VerifyOutcome {
        VerifyOutcome::Unavailable("Fingerprint verification requires Linux fprintd.".into())
    }
}

/// True when `fprintd` has a default fingerprint device with at least one enrolled finger for the current user.
pub async fn available() -> bool {
    imp::available().await
}

/// Claims the default `fprintd` reader, runs `VerifyStart("any")`, waits for `VerifyStatus`, and always stops & releases.
pub async fn verify_fingerprint() -> VerifyOutcome {
    imp::verify_fingerprint().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_status_mapping() {
        assert_eq!(parse_verify_status("verify-match", true), Some(VerifyOutcome::Matched));
        assert_eq!(parse_verify_status("verify-match", false), Some(VerifyOutcome::Matched));
        assert_eq!(parse_verify_status("verify-retry-scan", false), None);
        assert_eq!(parse_verify_status("verify-finger-not-centered", false), None);
        assert_eq!(parse_verify_status("verify-no-match", false), None);
        assert!(matches!(parse_verify_status("verify-no-match", true), Some(VerifyOutcome::NoMatch(_))));
        assert!(matches!(parse_verify_status("verify-disconnected", true), Some(VerifyOutcome::Unavailable(_))));
        assert!(matches!(parse_verify_status("verify-unknown-error", true), Some(VerifyOutcome::NoMatch(_))));
    }
}
