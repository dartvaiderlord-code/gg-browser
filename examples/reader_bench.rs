//! Reproducible CPU baseline for the parser, independent of network and UI.
use gg_browser::{address, document::html};
use std::{hint::black_box, time::Instant};
fn main() {
    let article = "<section><h2>Rust 🦀</h2><p>Текст со <a href='/next'>ссылкой</a> &amp; сущностью.</p></section>".repeat(450);
    let url = address("https://example.org/story").unwrap();
    let parse = || html(black_box(&article), &url);
    let sample = parse();
    assert!(!sample.truncated);
    assert_eq!(sample.spans.len(), 900);
    let mut timings = Vec::with_capacity(201);
    for _ in 0..201 {
        let start = Instant::now();
        black_box(parse());
        timings.push(start.elapsed());
    }
    timings.sort_unstable();
    println!(
        "{} input bytes, {} spans, 201 parses: median {:?}, p95 {:?}",
        article.len(),
        sample.spans.len(),
        timings[100],
        timings[190]
    );
}
