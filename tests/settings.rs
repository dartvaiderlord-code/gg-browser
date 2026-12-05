use gg_browser::{
    adblock,
    settings::{Home, Search, Settings, Shortcut},
};
use url::Url;
#[test]
fn searches_encode_words_and_preserve_explicit_addresses() {
    for (engine, host, key) in [
        (Search::Google, "www.google.com", "q"),
        (Search::Yandex, "ya.ru", "text"),
        (Search::DuckDuckGo, "duckduckgo.com", "q"),
        (Search::Bing, "www.bing.com", "q"),
    ] {
        for words in ["браузер", "rust & c++", "a/b vs c"] {
            let url = engine.resolve(words).unwrap();
            assert_eq!(url.host_str(), Some(host));
            assert_eq!(
                url.query_pairs().next().unwrap(),
                (key.into(), words.into())
            );
        }
        assert_eq!(
            engine.resolve("пример.рф").unwrap().host_str(),
            Some("xn--e1afmkfd.xn--p1ai")
        );
        assert_eq!(
            engine.resolve("localhost:8443/path").unwrap().port(),
            Some(8443)
        );
        for address in [
            "file:///C:/test",
            "file:/tmp/test",
            "mailto:user@example.org",
        ] {
            assert!(engine.resolve(address).is_err());
        }
    }
}

#[test]
fn filters_only_ads_at_dns_boundaries() {
    assert!(adblock::HOSTS.windows(2).all(|p| p[0] < p[1]));
    for url in [
        "https://DOUBLECLICK.net/x",
        "http://a.doubleclick.net.:8080/path",
    ] {
        assert!(adblock::blocked(&Url::parse(url).unwrap()));
    }
    for url in [
        "https://notdoubleclick.net/",
        "https://doubleclick.net.example.org/",
        "https://example.org/a/doubleclick.net",
    ] {
        assert!(!adblock::blocked(&Url::parse(url).unwrap()));
    }
}

#[test]
fn home_and_shortcuts_survive_save_restart_and_invalid_input() {
    let path = std::env::temp_dir()
        .join(format!("gg-pref-{}", std::process::id()))
        .join("browser.json");
    let mut cfg = Settings {
        home: Home::Site,
        site: "example.org".into(),
        search: Search::Yandex,
        block_ads: false,
        ..Default::default()
    };
    cfg.shortcuts[0] = Shortcut {
        name: "Документы".into(),
        url: "docs.rs".into(),
    };
    cfg.validate().unwrap();
    cfg.save(&path).unwrap();
    let loaded = Settings::read(&path);
    assert!(loaded == cfg);
    assert_eq!(loaded.start_url(), Some("https://example.org/"));
    cfg.shortcuts[0].url = "file:///C:/".into();
    assert!(cfg.validate().is_err());
    std::fs::write(&path, "{").unwrap();
    assert!(Settings::read(&path) == Settings::default());
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn updates_legacy_seed_links_and_keeps_custom_links() {
    let mut profile = serde_json::json!({
        "block_ads": false,
        "shortcuts": [
            {"name": "Википедия", "url": "https://ru.wikipedia.org/"},
            {"name": "YouTube", "url": "https://www.youtube.com/"},
            {"name": "Яндекс", "url": "https://ya.ru/"},
            {"name": "GitHub", "url": "https://github.com/"},
        ],
    });
    let seeded: Settings = serde_json::from_value(profile.clone()).unwrap();
    assert_eq!(
        seeded.shortcuts.map(|s| s.name),
        ["Яндекс", "Google", "YouTube", "Steam", "Google Диск"]
    );
    assert!(!seeded.block_ads);
    profile["shortcuts"][0] = serde_json::json!({"name": "My site", "url": "https://example.org/"});
    profile["shortcuts"][3] = serde_json::json!({"name": "", "url": ""});
    let custom: Settings = serde_json::from_value(profile).unwrap();
    assert_eq!(custom.shortcuts[0].name, "My site");
    assert_eq!(custom.shortcuts[1].name, "YouTube");
    assert!(custom.shortcuts[3].url.is_empty());
    assert!(custom.shortcuts[4].url.is_empty());
}
