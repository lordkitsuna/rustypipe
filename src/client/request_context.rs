//! The `context` object and the common bodies of Innertube requests

use std::borrow::Cow;

use serde::Serialize;

use crate::param::{Country, Language};

use super::browser;
use super::client_type::{
    ANDROID_CLIENT_VERSION, ANDROID_VERSION, IOS_CLIENT_VERSION, IOS_DEVICE_MODEL,
    IOS_VERSION_BUILD, VISIONOS_CLIENT_VERSION, VISIONOS_DEVICE_MAKE, VISIONOS_DEVICE_MODEL,
    VISIONOS_OS_NAME, VISIONOS_OS_VERSION,
};
use super::consistency;
use super::endpoints::{YOUTUBE_MOBILE_HOME_URL, YOUTUBE_MUSIC_HOME_URL, YOUTUBE_TV_URL};
use super::{browser_profile, ClientType, RustyPipeQuery};

/// YouTube context request parameter
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct YTContext<'a> {
    client: ContextClient<'a>,
    user: User,
    /// only used on desktop
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) request: Option<RequestYT>,
    /// only used on desktop, for a request that follows a clicked link
    #[serde(skip_serializing_if = "Option::is_none")]
    click_tracking: Option<ClickTracking<'a>>,
    /// only used for the embedded player
    #[serde(skip_serializing_if = "Option::is_none")]
    third_party: Option<ThirdParty<'a>>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ClientInfo<'a> {
    client_name: &'a str,
    client_version: Cow<'a, str>,
    #[serde(skip_serializing_if = "str::is_empty")]
    client_screen: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    device_make: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    device_model: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    os_name: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    os_version: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    android_sdk_version: Option<u8>,
    #[serde(skip_serializing_if = "str::is_empty")]
    platform: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    original_url: &'a str,
    visitor_data: &'a str,
    hl: Language,
    gl: Country,
    time_zone: &'a str,
    utc_offset_minutes: i16,
}

impl Default for ClientInfo<'_> {
    fn default() -> Self {
        Self {
            client_name: "",
            client_version: Cow::default(),
            client_screen: "",
            device_make: "",
            device_model: "",
            os_name: "",
            os_version: "",
            android_sdk_version: None,
            platform: "",
            original_url: "",
            visitor_data: "",
            hl: Language::En,
            gl: Country::Us,
            time_zone: "UTC",
            utc_offset_minutes: 0,
        }
    }
}

/// `context.client`: the desktop WEB client describes its browser
/// (rustpiped patch 21), the others send their fixed fields.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
enum ContextClient<'a> {
    Plain(ClientInfo<'a>),
    Browser(Box<browser::BrowserClientInfo<'a>>),
}

impl<'a> From<ClientInfo<'a>> for ContextClient<'a> {
    fn from(client: ClientInfo<'a>) -> Self {
        Self::Plain(client)
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RequestYT {
    use_ssl: bool,
    /// only sent by the desktop client, whose page always sends the list
    #[serde(skip_serializing_if = "Option::is_none")]
    consistency_token_jars: Option<Vec<consistency::ConsistencyTokenJar>>,
    internal_experiment_flags: Vec<String>,
}

impl Default for RequestYT {
    fn default() -> Self {
        Self {
            use_ssl: true,
            consistency_token_jars: None,
            internal_experiment_flags: vec![],
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ClickTracking<'a> {
    click_tracking_params: &'a str,
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
struct User {
    locked_safety_mode: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ThirdParty<'a> {
    embed_url: &'a str,
}

#[derive(Debug, Serialize)]
pub(super) struct QBody<'a, T> {
    pub(super) context: YTContext<'a>,
    #[serde(flatten)]
    pub(super) body: T,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct QBrowse<'a> {
    pub(super) browse_id: &'a str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct QBrowseParams<'a> {
    pub(super) browse_id: &'a str,
    pub(super) params: &'a str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct QContinuation<'a> {
    pub(super) continuation: &'a str,
}

/// What a desktop WEB request states about the page that makes it
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct WebPage<'a> {
    /// The page's path (`/watch?v=…`); `None` is the home page.
    pub(super) path: Option<&'a str>,
    /// `context.client.clientScreen`
    pub(super) client_screen: Option<&'a str>,
    /// `context.clickTracking.clickTrackingParams` of the clicked link
    pub(super) click_tracking_params: Option<&'a str>,
}

impl RustyPipeQuery {
    /// Create a new context object, which is included in every request to
    /// the YouTube API and contains language, country and device parameters.
    ///
    /// # Parameters
    /// - `ctype`: Client type (`Desktop`, `DesktopMusic`, `Android`, ...)
    /// - `localized`: Whether to include the configured language and country
    pub(super) async fn get_context<'a>(
        &'a self,
        ctype: ClientType,
        localized: bool,
        visitor_data: &'a str,
        page: WebPage<'a>,
    ) -> YTContext<'a> {
        let (hl, gl) = if localized {
            (self.opts.lang, self.opts.country)
        } else {
            (Language::En, Country::Us)
        };
        let utc_offset_minutes = self.opts.utc_offset_minutes;
        let time_zone = self.opts.timezone.as_deref().unwrap_or("UTC");

        match ctype {
            ClientType::Desktop => YTContext {
                client: ContextClient::Browser(Box::new(browser::BrowserClientInfo::new(
                    &browser_profile(),
                    page.path.unwrap_or("/"),
                    page.client_screen,
                    self.client.get_client_version(ctype).await,
                    visitor_data,
                    hl,
                    gl,
                ))),
                request: Some(RequestYT {
                    consistency_token_jars: Some(self.consistency_token_jars()),
                    ..RequestYT::default()
                }),
                click_tracking: page.click_tracking_params.map(|params| ClickTracking {
                    click_tracking_params: params,
                }),
                user: User::default(),
                third_party: None,
            },
            ClientType::DesktopMusic => YTContext {
                client: ClientInfo {
                    client_name: "WEB_REMIX",
                    client_version: self.client.get_client_version(ctype).await,
                    platform: "DESKTOP",
                    original_url: YOUTUBE_MUSIC_HOME_URL,
                    visitor_data,
                    hl,
                    gl,
                    time_zone,
                    utc_offset_minutes,
                    ..Default::default()
                }
                .into(),
                request: Some(RequestYT::default()),
                click_tracking: None,
                user: User::default(),
                third_party: None,
            },
            ClientType::Mobile => YTContext {
                client: ClientInfo {
                    client_name: "MWEB",
                    client_version: self.client.get_client_version(ctype).await,
                    platform: "MOBILE",
                    original_url: YOUTUBE_MOBILE_HOME_URL,
                    visitor_data,
                    hl,
                    gl,
                    time_zone,
                    utc_offset_minutes,
                    ..Default::default()
                }
                .into(),
                request: Some(RequestYT::default()),
                click_tracking: None,
                user: User::default(),
                third_party: None,
            },
            ClientType::Tv => YTContext {
                client: ClientInfo {
                    client_name: "TVHTML5",
                    client_version: self.client.get_client_version(ctype).await,
                    client_screen: "WATCH",
                    platform: "TV",
                    device_model: "SmartTV",
                    visitor_data,
                    hl,
                    gl,
                    time_zone,
                    utc_offset_minutes,
                    ..Default::default()
                }
                .into(),
                request: Some(RequestYT::default()),
                click_tracking: None,
                user: User::default(),
                third_party: Some(ThirdParty {
                    embed_url: YOUTUBE_TV_URL,
                }),
            },
            ClientType::Android => YTContext {
                client: ClientInfo {
                    client_name: "ANDROID",
                    client_version: ANDROID_CLIENT_VERSION.into(),
                    os_name: "Android",
                    os_version: ANDROID_VERSION,
                    android_sdk_version: Some(30),
                    platform: "MOBILE",
                    visitor_data,
                    hl,
                    gl,
                    time_zone,
                    utc_offset_minutes,
                    ..Default::default()
                }
                .into(),
                request: None,
                click_tracking: None,
                user: User::default(),
                third_party: None,
            },
            ClientType::VisionOs => YTContext {
                client: ClientInfo {
                    client_name: "VISIONOS",
                    client_version: VISIONOS_CLIENT_VERSION.into(),
                    device_make: VISIONOS_DEVICE_MAKE,
                    device_model: VISIONOS_DEVICE_MODEL,
                    os_name: VISIONOS_OS_NAME,
                    os_version: VISIONOS_OS_VERSION,
                    visitor_data,
                    hl,
                    gl,
                    time_zone,
                    utc_offset_minutes,
                    ..Default::default()
                }
                .into(),
                request: None,
                click_tracking: None,
                user: User::default(),
                third_party: None,
            },
            ClientType::Ios => YTContext {
                client: ClientInfo {
                    client_name: "IOS",
                    client_version: IOS_CLIENT_VERSION.into(),
                    device_model: IOS_DEVICE_MODEL,
                    os_name: "iPhone",
                    os_version: IOS_VERSION_BUILD,
                    platform: "MOBILE",
                    visitor_data,
                    hl,
                    gl,
                    time_zone,
                    utc_offset_minutes,
                    ..Default::default()
                }
                .into(),
                request: None,
                click_tracking: None,
                user: User::default(),
                third_party: None,
            },
        }
    }
}
