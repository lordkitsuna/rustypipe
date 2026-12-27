//! The Innertube clients and the identity each one presents to YouTube

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use super::browser_profile;

pub(crate) const DEFAULT_UA: &str =
    "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0";
pub(crate) const MOBILE_UA: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.6778.135 Mobile Safari/537.36";
pub(crate) const TV_UA: &str = "Mozilla/5.0 (SMART-TV; Linux; Tizen 5.0) AppleWebKit/538.1 (KHTML, like Gecko) Version/5.0 NativeTVAds Safari/538.1";

// Web client
pub(super) const DESKTOP_CLIENT_VERSION: &str = "2.20241216.05.00";
pub(super) const DESKTOP_MUSIC_CLIENT_VERSION: &str = "1.20241216.01.00";
pub(super) const MOBILE_CLIENT_VERSION: &str = "2.20241217.07.00";
pub(super) const TV_CLIENT_VERSION: &str = "7.20241211.14.00";

// Mobile app client
pub(super) const IOS_CLIENT_VERSION: &str = "20.03.02";
pub(super) const IOS_VERSION: &str = "18_2_1";
pub(super) const IOS_VERSION_BUILD: &str = "18.2.1.22C161";
pub(super) const IOS_DEVICE_MODEL: &str = "iPhone16,2";
// The VISIONOS values YouTube.js sends (src/utils/Constants.ts, 2026-12).
pub(super) const VISIONOS_CLIENT_VERSION: &str = "1.02";
pub(super) const VISIONOS_DEVICE_MAKE: &str = "Apple";
pub(super) const VISIONOS_DEVICE_MODEL: &str = "RealityDevice17,1";
pub(super) const VISIONOS_OS_NAME: &str = "visionOS";
pub(super) const VISIONOS_OS_VERSION: &str = "26.5.23O471";
pub(super) const VISIONOS_UA: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 \
(KHTML, like Gecko) Version/26.0 Safari/605.1.15";
pub(super) const ANDROID_CLIENT_VERSION: &str = "19.44.38";
pub(super) const ANDROID_VERSION: &str = "11";

/// Client types for accessing the YouTube API.
///
/// There are multiple clients for accessing the YouTube API which have
/// slightly different features
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ClientType {
    /// Client used by youtube.com
    Desktop,
    /// Client used by music.youtube.com
    ///
    /// - can access YTM-specific data
    /// - cannot access non-music content
    DesktopMusic,
    /// Client used by m.youtube.com
    ///
    /// - includes lower resolution audio streams
    /// - does not return audio tracks in different languages
    Mobile,
    /// Client used by youtube.com/tv
    ///
    /// - Does not return video metadata when fetching the player
    Tv,
    /// Client used by the Android app
    ///
    /// - no obfuscated stream URLs
    /// - includes lower resolution audio streams
    Android,
    /// Client used by the iOS app
    ///
    /// - no obfuscated stream URLs
    Ios,
    /// Client used by the YouTube app on Apple Vision Pro
    ///
    /// - no obfuscated stream URLs
    /// - its stream URLs serve the whole file without a PO token (the IOS
    ///   client's stop after about a minute, 2026-12)
    VisionOs,
}

/// The Innertube `context.client` identity values a player request sends
/// for one client type, plus the matching user agent.
///
/// Side protocols that echo a player response (e.g. SABR sessions) must
/// present the same client identity as the client that produced the
/// response; they take these values instead of keeping private copies.
///
/// `client_name` is the numeric `clientName` enum value used on the wire
/// (WEB 1, MWEB 2, ANDROID 3, IOS 5). It is 0 where unverified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InnertubeClientIdentity {
    /// Client name as sent in the Innertube context, e.g. `"IOS"`.
    pub name: &'static str,
    /// Numeric `clientName` value (0 = unverified, do not send).
    pub client_name: i32,
    /// Client version string. For the web clients and the TV client this is the built-in
    /// version; their requests state the current one, which is read from YouTube's pages.
    pub client_version: &'static str,
    /// OS name as sent for this client (empty when the client sends none).
    pub os_name: &'static str,
    /// OS version string (empty when the client sends none).
    pub os_version: &'static str,
    /// Device model (empty when the client sends none).
    pub device_model: &'static str,
    /// The user agent this client type sends. For the web clients this is
    /// the default user agent, not a per-client customized one.
    pub user_agent: Cow<'static, str>,
}

/// The Innertube client identity for `ctype` (see [`InnertubeClientIdentity`]).
///
/// The values mirror those of `RustyPipeQuery::get_context`: change both
/// together.
pub fn innertube_client_identity(ctype: ClientType) -> InnertubeClientIdentity {
    match ctype {
        ClientType::Desktop => InnertubeClientIdentity {
            name: "WEB",
            client_name: 1,
            client_version: DESKTOP_CLIENT_VERSION,
            os_name: "",
            os_version: "",
            device_model: "",
            user_agent: Cow::Owned(browser_profile().user_agent.clone()),
        },
        ClientType::DesktopMusic => InnertubeClientIdentity {
            name: "WEB_REMIX",
            // UNVERIFIED: not part of the WEB/MWEB/ANDROID/IOS set.
            client_name: 0,
            client_version: DESKTOP_MUSIC_CLIENT_VERSION,
            os_name: "",
            os_version: "",
            device_model: "",
            user_agent: Cow::Borrowed(DEFAULT_UA),
        },
        ClientType::Mobile => InnertubeClientIdentity {
            name: "MWEB",
            client_name: 2,
            client_version: MOBILE_CLIENT_VERSION,
            os_name: "",
            os_version: "",
            device_model: "",
            user_agent: Cow::Borrowed(MOBILE_UA),
        },
        ClientType::Tv => InnertubeClientIdentity {
            name: "TVHTML5",
            // UNVERIFIED: not part of the WEB/MWEB/ANDROID/IOS set.
            client_name: 0,
            client_version: TV_CLIENT_VERSION,
            os_name: "",
            os_version: "",
            device_model: "SmartTV",
            user_agent: Cow::Borrowed(TV_UA),
        },
        ClientType::Android => InnertubeClientIdentity {
            name: "ANDROID",
            client_name: 3,
            client_version: ANDROID_CLIENT_VERSION,
            os_name: "Android",
            os_version: ANDROID_VERSION,
            device_model: "",
            user_agent: Cow::Owned(format!(
                "com.google.android.youtube/{} (Linux; U; Android {}) gzip",
                ANDROID_CLIENT_VERSION, ANDROID_VERSION
            )),
        },
        ClientType::VisionOs => InnertubeClientIdentity {
            name: "VISIONOS",
            client_name: 101,
            client_version: VISIONOS_CLIENT_VERSION,
            os_name: VISIONOS_OS_NAME,
            os_version: VISIONOS_OS_VERSION,
            device_model: VISIONOS_DEVICE_MODEL,
            user_agent: Cow::Borrowed(VISIONOS_UA),
        },
        ClientType::Ios => InnertubeClientIdentity {
            name: "IOS",
            client_name: 5,
            client_version: IOS_CLIENT_VERSION,
            os_name: "iPhone",
            os_version: IOS_VERSION_BUILD,
            device_model: IOS_DEVICE_MODEL,
            user_agent: Cow::Owned(format!(
                "com.google.ios.youtube/{} ({}; U; CPU iOS {} like Mac OS X)",
                IOS_CLIENT_VERSION, IOS_DEVICE_MODEL, IOS_VERSION
            )),
        },
    }
}

impl ClientType {
    pub(super) fn is_web(self) -> bool {
        matches!(
            self,
            ClientType::Desktop | ClientType::DesktopMusic | ClientType::Mobile
        )
    }

    pub(super) fn needs_deobf(self) -> bool {
        !matches!(self, ClientType::Ios | ClientType::VisionOs)
    }

    pub(super) fn needs_po_token(self) -> bool {
        matches!(
            self,
            ClientType::Desktop | ClientType::DesktopMusic | ClientType::Mobile
        )
    }
}
