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

/// Cache the effective domain list once per process, including script workers.
pub fn hosts() -> &'static [String] {
    static RULES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    RULES.get_or_init(|| {
        let mut rules: Vec<_> = HOSTS.iter().map(|s| (*s).to_owned()).collect();
        #[cfg(windows)]
        if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
            use std::io::Read;
            let file = std::path::PathBuf::from(dir).join("GG Browser/adblock.txt");
            let mut input = String::new();
            if let Ok(file) = std::fs::File::open(file)
                && file.take(65_537).read_to_string(&mut input).is_ok()
                && input.len() <= 65_536
            {
                for line in input.lines().map(str::trim).take(1024) {
                    if line.is_empty() || line.starts_with('#') {
                        continue;
                    }
                    if let Ok(url::Host::Domain(host)) = url::Host::parse(line)
                        && host.trim_end_matches('.').split('.').all(|label| {
                            !label.is_empty()
                                && label.len() <= 63
                                && label
                                    .bytes()
                                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                        })
                    {
                        rules.push(host.trim_end_matches('.').to_owned());
                    }
                }
            }
        }
        rules.sort_unstable();
        rules.dedup();
        rules
    })
}

pub fn blocked(url: &Url) -> bool {
    if !ENABLED.load(Ordering::Relaxed) || !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let Some(mut host) = url.domain().map(|h| h.trim_end_matches('.')) else {
        return false;
    };
    loop {
        if hosts()
            .binary_search_by(|rule| rule.as_str().cmp(host))
            .is_ok()
        {
            return true;
        }
        let Some((_, suffix)) = host.split_once('.') else {
            return false;
        };
        host = suffix;
    }
}
