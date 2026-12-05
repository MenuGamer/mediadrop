use std::time::Duration;

use reqwest::blocking::Client;

use crate::Result;

pub(crate) const YOUTUBE_ANDROID_USER_AGENT: &str =
    "com.google.android.youtube/20.10.38 (Linux; U; Android 14) gzip";
pub(crate) const YOUTUBE_IOS_PRODUCER_USER_AGENT: &str =
    "com.google.ios.youtubeproducer/0.147.945 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)";

pub(crate) fn build_client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!("rust-dlp/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .build()?)
}
