//! YouTube API Client

pub(crate) mod response;

mod channel;
mod music_artist;
mod music_charts;
mod music_details;
mod music_genres;
mod music_new;
mod music_playlist;
mod music_search;
mod pagination;
mod player;
mod player_streams;
mod playlist;
mod search;
mod trends;
mod url_resolver;
mod video_details;

#[cfg(feature = "userdata")]
#[cfg_attr(docsrs, doc(cfg(feature = "userdata")))]
mod music_userdata;
#[cfg(feature = "userdata")]
#[cfg_attr(docsrs, doc(cfg(feature = "userdata")))]
mod userdata;

#[cfg(feature = "rss")]
#[cfg_attr(docsrs, doc(cfg(feature = "rss")))]
mod channel_rss;

mod browser;
mod builder;
mod client_cache;
mod client_type;
mod client_version;
mod consistency;
mod endpoints;
mod login_cookie;
mod map_response;
mod oauth;
mod playback_report;
mod po_token;
mod query;
mod request_body;
mod request_builder;
mod request_context;
mod request_execution;
mod rusty_pipe;

#[cfg(test)]
mod tests;

pub use browser::{browser_profile, set_browser_profile, BrowserProfile};
pub use builder::RustyPipeBuilder;
pub use client_type::{innertube_client_identity, ClientType, InnertubeClientIdentity};
pub use login_cookie::UserAuthCookie;
pub use oauth::OauthDeviceCode;
pub use player::get_watch_request_layout;
pub use po_token::PoToken;
pub use query::RustyPipeQuery;
pub use rusty_pipe::RustyPipe;

pub(crate) use client_type::DEFAULT_UA;
pub(crate) use endpoints::{CONSENT_COOKIE, YOUTUBE_MUSIC_HOME_URL};

use map_response::{MapRespCtx, MapRespOptions, MapResponse};
use request_context::{QBrowse, QBrowseParams, QContinuation, WebPage};

use crate::serializer::MapResult;
