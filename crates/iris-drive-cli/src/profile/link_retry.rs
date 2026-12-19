use super::{
    APP_KEY_LINK_REQUEST_RETRY_SECS, APP_KEY_LINK_REQUEST_STARTUP_BURST_ATTEMPTS,
    APP_KEY_LINK_REQUEST_STARTUP_RETRY_MILLIS, APP_KEY_LINK_ROSTER_STARTUP_BURST_ATTEMPTS,
    APP_KEY_LINK_ROSTER_STARTUP_RETRY_SECS, APP_KEY_LINK_ROSTER_STEADY_RETRY_SECS,
    SentAppKeyLinkRequest, SentAppKeyLinkRoster,
};

pub(super) fn app_key_link_request_send_due(
    sent: Option<SentAppKeyLinkRequest>,
    now: std::time::Instant,
) -> bool {
    let Some(sent) = sent else {
        return true;
    };
    now.duration_since(sent.last_sent) >= app_key_link_request_retry_interval(sent.attempts)
}

fn app_key_link_request_retry_interval(attempts: u8) -> std::time::Duration {
    if attempts < APP_KEY_LINK_REQUEST_STARTUP_BURST_ATTEMPTS {
        std::time::Duration::from_millis(APP_KEY_LINK_REQUEST_STARTUP_RETRY_MILLIS)
    } else {
        std::time::Duration::from_secs(APP_KEY_LINK_REQUEST_RETRY_SECS)
    }
}

pub(super) fn app_key_link_roster_send_due(
    sent: Option<SentAppKeyLinkRoster>,
    now: std::time::Instant,
) -> bool {
    let Some(sent) = sent else {
        return true;
    };
    now.duration_since(sent.last_sent) >= app_key_link_roster_retry_interval(sent.attempts)
}

fn app_key_link_roster_retry_interval(attempts: u8) -> std::time::Duration {
    if attempts < APP_KEY_LINK_ROSTER_STARTUP_BURST_ATTEMPTS {
        std::time::Duration::from_secs(APP_KEY_LINK_ROSTER_STARTUP_RETRY_SECS)
    } else {
        std::time::Duration::from_secs(APP_KEY_LINK_ROSTER_STEADY_RETRY_SECS)
    }
}
