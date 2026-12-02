use gg_browser::{
    address,
    document::{self, MAX_SPANS, MAX_TEXT, Style},
    history::{HISTORY_LIMIT, HOME, History, Navigation::*},
    network::{MAX_BODY, fetch},
};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
};
use url::Url;

#[test]
fn addresses_default_to_https_and_exclude_other_protocols() {
    assert_eq!(address(" пример.рф ").unwrap().scheme(), "https");
    assert_eq!(address("localhost:4321/test").unwrap().port(), Some(4321));
    for input in [
        "",
        "file:///secret",
        "javascript:alert(1)",
        "ftp://host/",
        "https://a:b@host",
        "not a URL",
    ] {
        assert!(address(input).is_err(), "{input}");
    }
}

#[test]
fn headings_entities_links_and_utf16_positions() {
    let doc = document::html(
        r#"<head><title>Тест &amp; 🦀</title>
        <base href="/articles/"></head><body><h1>🦀 World</h1>
        <p>A <a href="read?q=1&amp;n=2">ссылка</a> here.</p>
        <script>let x = "<p>bad";</script><style>nothing</style></body>"#,
        &address("https://example.org/old/page").unwrap(),
    );
    assert_eq!(doc.title, "Тест & 🦀");
    assert_eq!(doc.text, "🦀 World\n\nA ссылка here.");
    assert_eq!(doc.spans[0].style, Style::Heading);
    let link = &doc.spans[1];
    assert_eq!(
        link.style,
        Style::Link(address("https://example.org/articles/read?q=1&n=2").unwrap())
    );
    let units: Vec<u16> = doc.text.encode_utf16().collect();
    assert_eq!(
        String::from_utf16(&units[link.start as usize..link.end as usize]).unwrap(),
        "ссылка"
    );
}

#[test]
fn unsafe_schemes_remain_plain_text() {
    let page = document::html(
        "<p><a href='file:///secret'>Local</a> or <a href='javascript:void(0)'>script</a>",
        &address("example.org").unwrap(),
    );
    assert!(page.spans.is_empty());
    assert_eq!(page.text, "Local or script");
}

#[test]
fn document_limits_preserve_unicode_and_bound_metadata() {
    let base = address("example.org").unwrap();
    let page = document::html(&"🦀".repeat(MAX_TEXT / 4 + 1), &base);
    assert!(page.truncated);
    assert_eq!(page.text.len(), MAX_TEXT);
    let page = document::html(&"<a href='/a'>x</a>".repeat(MAX_SPANS + 5), &base);
    assert!(page.truncated);
    assert_eq!(page.spans.len(), MAX_SPANS);
    assert_eq!(
        document::plain("one\r\ntwo\rthree\0").text,
        "one\ntwo\nthree"
    );
}

#[test]
fn history_evicts_and_discards_forward_branch() {
    let mut h = History::default();
    assert_eq!(h.current(), HOME);
    for n in 0..HISTORY_LIMIT + 2 {
        h.commit(Visit, n.to_string());
    }
    for _ in 1..HISTORY_LIMIT {
        h.commit(Back, h.target(Back).unwrap().to_owned());
    }
    assert_eq!(h.current(), "2");
    assert!(h.target(Back).is_none());
    h.commit(Forward, "redirected".into());
    h.commit(Reload, "redirected".into());
    h.commit(Visit, "next".into());
    assert_eq!(h.target(Back), Some("redirected"));
    assert!(h.target(Forward).is_none());
}

// Each fixture accepts exactly one real HTTP GET. Bypass system proxies only for these
// loopback-only test clients so tests work on corporate networks and in offline CI.
fn serve(headers: String, body: Vec<u8>) -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = address(&format!("http://{}/page", listener.local_addr().unwrap())).unwrap();
    thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut request = BufReader::new(&socket);
        let mut line = String::new();
        request.read_line(&mut line).unwrap();
        assert!(line.starts_with("GET /page "));
        loop {
            line.clear();
            if request.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                break;
            }
        }
        write!(
            socket,
            "HTTP/1.1 {headers}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .unwrap();
        // The reader may close early for rejected MIME types or oversized bodies.
        let _ = socket.write_all(&body);
    });
    url
}

fn local_client() -> ureq::Agent {
    ureq::Agent::config_builder().proxy(None).build().into()
}

#[test]
fn redirects_resolve_links_at_the_final_url() {
    let dest = serve(
        "200 OK\r\nContent-Type: text/html; charset=utf-8".into(),
        b"<a href='next'>Next</a>".to_vec(),
    );
    let start = serve(format!("302 Found\r\nLocation: {dest}"), vec![]);
    let page = fetch(&local_client(), start).unwrap();
    assert_eq!(page.location, dest);
    assert_eq!(
        page.document.spans[0].style,
        Style::Link(dest.join("next").unwrap())
    );
}

#[test]
fn applies_charset_and_rejects_unsupported_responses() {
    let url = serve(
        "200 OK\r\nContent-Type: text/plain; charset=windows-1251".into(),
        vec![0xcc, 0xe8, 0xf0],
    );
    assert_eq!(fetch(&local_client(), url).unwrap().document.text, "Мир");
    let url = serve("200 OK\r\nContent-Type: image/png".into(), vec![0]);
    assert!(
        fetch(&local_client(), url)
            .err()
            .unwrap()
            .contains("image/png")
    );
    let url = serve("404 Not Found".into(), vec![]);
    assert!(fetch(&local_client(), url).err().unwrap().contains("404"));
}

#[test]
fn rejects_oversized_body_and_gzip_expansion() {
    let body = vec![b'a'; MAX_BODY as usize + 1];
    for compressed in [false, true] {
        let mut headers = "200 OK\r\nContent-Type: text/plain".to_owned();
        let payload = if compressed {
            use flate2::{Compression, write::GzEncoder};
            let mut writer = GzEncoder::new(Vec::new(), Compression::fast());
            writer.write_all(&body).unwrap();
            headers.push_str("\r\nContent-Encoding: gzip");
            writer.finish().unwrap()
        } else {
            body.clone()
        };
        let url = serve(headers, payload);
        assert!(fetch(&local_client(), url).err().unwrap().contains("2 МиБ"));
    }
}

#[test]
fn preformatted_text_image_labels_and_hidden_subtrees() {
    let page = document::html(
        "<svg/><template><template>hidden</template>also hidden</template><img alt='Map'><pre>  x\n    y</pre>",
        &address("example.org").unwrap(),
    );
    assert_eq!(page.text, "Map\n\n  x\n    y");
}

#[test]
fn scriptless_content_and_search_form() {
    let base = address("https://example.org/home").unwrap();
    let page = document::html(
        r#"<script>noop()</script><noscript><p><b>HTML</b> <a href="/a">A</a><a href="/b">B</a></p></noscript>
      <div hidden><div>hidden</div></div><i style="display: none">ignore</i><input hidden>
      <form action="/search?old=1"><input name="lang" type="hidden" value="ru"><textarea name="q" aria-label="Запрос"></textarea></form>"#,
        &base,
    );
    assert!(page.has_scripts);
    assert_eq!(page.text, "HTML A B");
    assert_eq!(page.spans[0].style, Style::Bold);
    let search = page.search.unwrap();
    assert_eq!(search.label, "Запрос");
    assert_eq!(
        search.submit("c++ & rust").unwrap().as_str(),
        "https://example.org/search?lang=ru&q=c%2B%2B+%26+rust"
    );
    for bad in [
        "<form method=post><input name=q>",
        "<form><input name=q><input name=password type=password>",
    ] {
        assert!(document::html(bad, &base).search.is_none());
    }
}

#[test]
fn text_continues_after_style_budget() {
    let html = format!("{}<p>Last paragraph</p>", "<b>x</b>".repeat(MAX_SPANS + 5));
    let doc = document::html(&html, &address("example.org").unwrap());
    assert!(doc.truncated);
    assert!(doc.text.ends_with("Last paragraph"));
    assert_eq!(doc.spans.len(), MAX_SPANS);
}

#[test]
fn policy_checks_redirects_and_source_can_be_edited_locally() {
    use gg_browser::network::fetch_source;
    let start = serve(
        "302 Found\r\nLocation: https://blocked.invalid/".into(),
        vec![],
    );
    let mut calls = 0;
    let err = fetch_source(&local_client(), start, |url, headers| {
        calls += 1;
        headers.remove("cookie");
        if url.host_str() == Some("blocked.invalid") {
            Err("blocked".into())
        } else {
            Ok(())
        }
    })
    .err()
    .unwrap();
    assert_eq!(err, "blocked");
    assert_eq!(calls, 2);
    let mut bytes = b"<meta charset=windows-1251><p>".to_vec();
    bytes.extend([0xcc, 0xe8, 0xf0]);
    let mut source = fetch_source(
        &local_client(),
        serve("200 OK\r\nContent-Type: text/html".into(), bytes),
        |_, _| Ok(()),
    )
    .unwrap();
    assert_eq!(source.render().text, "Мир");
    source.text = "<h1>Changed</h1>".into();
    assert_eq!(source.render().text, "Changed");
}
