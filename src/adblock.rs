//! Match dedicated advertising hosts at DNS label boundaries, including redirect destinations.
use std::sync::atomic::{AtomicBool, Ordering};
use url::Url;

pub static ENABLED: AtomicBool = AtomicBool::new(true);
// Sorted for binary search. Avoid shared hosting, content CDNs and broad path keywords.
pub const HOSTS: &[&str] = &[
    "2mdn.net",
    "ad-delivery.net",
    "adform.net",
    "adfox.ru",
    "adnxs.com",
    "ads-twitter.com",
    "ads.yahoo.com",
    "adsrvr.org",
    "adsterra.com",
    "adtrafficquality.google",
    "advertising.com",
    "amazon-adsystem.com",
    "an.yandex.ru",
    "bidswitch.net",
    "casalemedia.com",
    "criteo.com",
    "criteo.net",
    "directadvert.ru",
    "doubleclick.net",
    "googleadservices.com",
    "googlesyndication.com",
    "imasdk.googleapis.com",
    "media.net",
    "moatads.com",
    "openx.net",
    "outbrain.com",
    "pubmatic.com",
    "rubiconproject.com",
    "smartadserver.com",
    "taboola.com",
    "trafficjunky.net",
    "yieldmo.com",
];

pub fn blocked(url: &Url) -> bool {
    if !ENABLED.load(Ordering::Relaxed) || !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let Some(mut host) = url.domain().map(|h| h.trim_end_matches('.')) else {
        return false;
    };
    loop {
        if HOSTS.binary_search(&host).is_ok() {
            return true;
        }
        let Some((_, suffix)) = host.split_once('.') else {
            return false;
        };
        host = suffix;
    }
}
