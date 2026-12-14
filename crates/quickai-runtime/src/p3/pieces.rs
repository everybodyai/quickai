//! Group B, from B24: a big file in pieces, over as many connections as make it faster (C238 S3a, after Strata's own
//! downloader). Every test goes through `spawn_files_with`, as the window's Get and `quickai-headless` do, against a
//! hub on this computer that gives files in ranges and has the faults a real network has (`testkit::range_server`).
//! The numbers are small (pieces of 64 KiB, files of a few MiB, windows of 150 ms) so that each test takes a moment.

use std::path::Path;
use std::time::{Duration, Instant};

use quickai_core::lookup::present::{Download, Piece};
use quickai_core::profile::environment::Secret;
use sha2::{Digest, Sha256};

use crate::downloader::pieces::{chunks_path, Rules};
use crate::downloader::{spawn_download, spawn_download_with, spawn_files_with, FetchWith};
use crate::jobs::CANCELLED;
use crate::testkit::range_server::{RangeServer, Served};

const KIB: usize = 1024;
const PIECE: usize = 64 * KIB;

fn bytes(len: usize, seed: usize) -> Vec<u8> {
    (0..len)
        .map(|i| ((i * 31 + seed * 7 + i / 977) % 251) as u8)
        .collect()
}

fn sha(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Strata's numbers made small.
fn quick() -> Rules {
    Rules {
        min_parallel: 256 * KIB as u64,
        piece: PIECE as u64,
        run: 4,
        tries: 3,
        backoff: Duration::from_millis(20),
        rest: Duration::from_millis(100),
        give_up_after: Duration::from_secs(3),
        save_every: Duration::from_millis(50),
        window: Duration::from_millis(150),
        grow_by: 0.10,
        probe_again: Duration::from_secs(30),
        busy_rest: Duration::from_secs(2),
        resolve_early: Duration::from_secs(1),
        floor_rate: 64 * 1024,
    }
}

fn with(connections: usize) -> FetchWith {
    FetchWith {
        connections,
        rules: quick(),
        ..FetchWith::default()
    }
}

fn one_file(url: String, name: &str, data: &[u8]) -> Download {
    Download {
        files: vec![Piece {
            kind: None,
            label: "model".into(),
            url,
            store_as: name.into(),
            name: name.into(),
            size: Some(data.len() as u64),
            sha256: Some(sha(data)),
            place: None,
        }],
        bundle: None,
        source: String::new(),
        mode: None,
    }
}

struct Ran {
    outcome: Result<String, String>,
    statuses: Vec<String>,
    details: Vec<String>,
    took: Duration,
}

/// Runs a download to its end, keeping its lines; `on_progress` is called each time it has said how far it is.
fn run(
    download: Download,
    dir: &Path,
    with: FetchWith,
    on_progress: impl Fn(u64, &crate::jobs::Job<String>),
) -> Ran {
    let job = spawn_files_with(download, dir.to_path_buf(), with, || {});
    follow(job, on_progress)
}

/// Follows a download's job to its end, keeping its lines.
fn follow(
    mut job: crate::jobs::Job<String>,
    on_progress: impl Fn(u64, &crate::jobs::Job<String>),
) -> Ran {
    let began = Instant::now();
    let (mut statuses, mut details) = (Vec::new(), Vec::<String>::new());
    loop {
        let outcome = job.poll();
        statuses.extend(job.take_statuses());
        if let Some(d) = job.detail() {
            if details.last().map(String::as_str) != Some(d) {
                details.push(d.to_string());
            }
        }
        on_progress(job.downloaded, &job);
        if let Some(outcome) = outcome {
            return Ran {
                outcome,
                statuses,
                details,
                took: began.elapsed(),
            };
        }
        assert!(
            began.elapsed() < Duration::from_secs(40),
            "the download did not end"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// What is in the folder, sorted.
fn left(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// The start of each range asked for data (the one byte a download first asks for is left out).
fn data_ranges(hub: &RangeServer) -> Vec<(u64, u64)> {
    hub.seen()
        .iter()
        .filter_map(|s| {
            let (a, b) = s
                .range
                .as_deref()?
                .strip_prefix("bytes=")?
                .split_once('-')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        })
        .filter(|(a, b)| b > a)
        .collect()
}

#[test]
fn p3_b24_a_big_file_comes_in_pieces_over_more_connections_while_that_makes_it_faster_and_never_more_than_the_cap(
) {
    let hub = RangeServer::start();
    let data = bytes(3 * 1024 * KIB, 1);
    hub.add(
        "big.gguf",
        Served {
            per_connection_kbps: Some(768),
            ..Served::new(data.clone())
        },
    );
    let dir = crate::testkit::scratch("b24");
    let ran = run(
        one_file(hub.url("big.gguf"), "big.gguf", &data),
        &dir,
        with(5),
        |_, _| {},
    );
    assert_eq!(ran.outcome.as_deref(), Ok("big.gguf"), "{:?}", ran.statuses);
    assert!(
        std::fs::read(dir.join("big.gguf")).unwrap() == data,
        "the file is not the one served"
    );
    // nothing beside it: no .part, no list of pieces, no record of the source
    assert_eq!(left(&dir), ["big.gguf"]);
    // each connection is slow on its own here, so every one more made it faster: up to the cap, and not past it
    assert!(hub.peak() >= 3, "it stayed at {} connections", hub.peak());
    // (one more: the server still counts a connection for a moment after its last byte was read)
    assert!(
        hub.peak() <= 6,
        "{} connections, more than the cap of 5",
        hub.peak()
    );
    // the pieces were asked for in closed ranges, none longer than a run of 4 pieces
    let ranges = data_ranges(&hub);
    assert!(ranges.len() >= 3, "{ranges:?}");
    assert!(
        ranges.iter().all(|(a, b)| b - a < 4 * PIECE as u64),
        "{ranges:?}"
    );
    // the line under the bar says how many connections and how fast
    assert!(
        ran.details
            .iter()
            .any(|d| d.contains("connections · ") && d.ends_with("/s")),
        "{:?}",
        ran.details
    );
}

#[test]
fn p3_b25_on_a_line_that_one_connection_fills_no_more_connections_are_added() {
    // what a second connection brings is measured over a moment, and on a busy computer (CI's) a moment can be wrong:
    // one time of three is enough
    let data = bytes(3 * 1024 * KIB, 2);
    let mut peaks = Vec::new();
    for _ in 0..3 {
        let hub = RangeServer::start();
        hub.add("thin.gguf", Served::new(data.clone()));
        hub.limit_total(Some(1536));
        let dir = crate::testkit::scratch("b25");
        let ran = run(
            one_file(hub.url("thin.gguf"), "thin.gguf", &data),
            &dir,
            with(8),
            |_, _| {},
        );
        assert_eq!(
            ran.outcome.as_deref(),
            Ok("thin.gguf"),
            "{:?}",
            ran.statuses
        );
        // a second connection did not make it faster, so no third was added (a fourth at most, by the noise of a window)
        if hub.peak() <= 3 {
            return;
        }
        peaks.push(hub.peak());
    }
    panic!("{peaks:?} connections on a line one connection fills");
}

#[test]
fn p3_b26_a_cap_of_one_and_a_small_file_are_the_download_as_it_always_was_one_stream() {
    let hub = RangeServer::start();
    let data = bytes(1024 * KIB, 3);
    hub.add("one.gguf", Served::new(data.clone()));
    let dir = crate::testkit::scratch("b26");
    let ran = run(
        one_file(hub.url("one.gguf"), "one.gguf", &data),
        &dir,
        with(1),
        |_, _| {},
    );
    assert_eq!(ran.outcome.as_deref(), Ok("one.gguf"), "{:?}", ran.statuses);
    let seen = hub.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!((seen[0].range.as_deref(), seen[0].status), (None, 200));
    // a file under the size for pieces, with any cap: one stream too
    let small = bytes(200 * KIB, 4);
    hub.add("small.gguf", Served::new(small.clone()));
    let dir = crate::testkit::scratch("b26-small");
    let ran = run(
        one_file(hub.url("small.gguf"), "small.gguf", &small),
        &dir,
        with(16),
        |_, _| {},
    );
    assert_eq!(ran.outcome.as_deref(), Ok("small.gguf"));
    assert!(hub
        .seen()
        .iter()
        .filter(|s| s.path.ends_with("small.gguf"))
        .all(|s| s.range.is_none()));
    assert_eq!(hub.peak(), 1);
}

#[test]
fn p3_b27_a_connection_that_drops_goes_on_from_the_byte_it_reached() {
    let hub = RangeServer::start();
    let data = bytes(2 * 1024 * KIB, 5);
    hub.add("drops.gguf", Served::new(data.clone()));
    hub.faults.lock().unwrap().cut_after = vec![100_000, 50_000, 70_001];
    let dir = crate::testkit::scratch("b27");
    let ran = run(
        one_file(hub.url("drops.gguf"), "drops.gguf", &data),
        &dir,
        with(2),
        |_, _| {},
    );
    assert_eq!(
        ran.outcome.as_deref(),
        Ok("drops.gguf"),
        "{:?}",
        ran.statuses
    );
    assert!(std::fs::read(dir.join("drops.gguf")).unwrap() == data);
    // the request after a drop began where the bytes stopped, inside a piece, not at its start
    let ranges = data_ranges(&hub);
    assert!(
        ranges.iter().any(|(a, _)| a % PIECE as u64 != 0),
        "{ranges:?}"
    );
}

#[test]
fn p3_b28_a_download_that_stops_keeps_its_finished_pieces_and_the_next_one_fetches_only_the_rest() {
    let hub = RangeServer::start();
    let data = bytes(2 * 1024 * KIB, 6);
    hub.add("stops.gguf", Served::new(data.clone()));
    // the first request is cut after four pieces and a bit, and then the server fails every request
    {
        let mut faults = hub.faults.lock().unwrap();
        faults.cut_after = vec![4 * PIECE + 1000];
        faults.fail = 10_000;
    }
    let dir = crate::testkit::scratch("b28");
    let mut rules = quick();
    rules.give_up_after = Duration::from_millis(1500);
    let first = FetchWith { rules, ..with(2) };
    let ran = run(
        one_file(hub.url("stops.gguf"), "stops.gguf", &data),
        &dir,
        first,
        |_, _| {},
    );
    let message = ran
        .outcome
        .expect_err("a download the server failed was kept");
    assert!(
        message.contains("goes on from where it stopped") && message.contains("500"),
        "{message}"
    );
    // what came is kept, and the list says which pieces are whole
    let part = dir.join("stops.gguf.part");
    let list: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(chunks_path(&part)).unwrap()).unwrap();
    assert_eq!(list["done"][0], serde_json::json!([0, 4]), "{list}");
    // the next try fetches only what is missing
    hub.faults.lock().unwrap().fail = 0;
    let asked_before = hub.seen().len();
    let ran = run(
        one_file(hub.url("stops.gguf"), "stops.gguf", &data),
        &dir,
        with(2),
        |_, _| {},
    );
    assert_eq!(
        ran.outcome.as_deref(),
        Ok("stops.gguf"),
        "{:?}",
        ran.statuses
    );
    assert!(std::fs::read(dir.join("stops.gguf")).unwrap() == data);
    let again: Vec<(u64, u64)> = hub.seen()[asked_before..]
        .iter()
        .filter_map(|s| {
            let (a, b) = s
                .range
                .as_deref()?
                .strip_prefix("bytes=")?
                .split_once('-')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        })
        .filter(|(a, b): &(u64, u64)| b > a)
        .collect();
    assert!(
        again.iter().all(|(a, _)| *a >= 4 * PIECE as u64),
        "the whole pieces were fetched again: {again:?}"
    );
    assert_eq!(left(&dir), ["stops.gguf"]);
}

#[test]
fn p3_b29_a_busy_server_is_waited_for_as_long_as_it_asks() {
    let hub = RangeServer::start();
    let data = bytes(2 * 1024 * KIB, 7);
    hub.add("busy.gguf", Served::new(data.clone()));
    hub.faults.lock().unwrap().busy = 2;
    let dir = crate::testkit::scratch("b29");
    let ran = run(
        one_file(hub.url("busy.gguf"), "busy.gguf", &data),
        &dir,
        with(4),
        |_, _| {},
    );
    assert_eq!(
        ran.outcome.as_deref(),
        Ok("busy.gguf"),
        "{:?}",
        ran.statuses
    );
    assert!(std::fs::read(dir.join("busy.gguf")).unwrap() == data);
    assert_eq!(hub.seen().iter().filter(|s| s.status == 429).count(), 2);
    // it waited the second the server asked for (Retry-After: 1), not its own 20 ms
    assert!(
        ran.took >= Duration::from_millis(950),
        "took {:?}",
        ran.took
    );
}

// Windows looks for `localhost`, the store of this test, for about 2 s at each request: longer than an address that is
// to run out during a short test can live
#[test]
#[cfg_attr(windows, ignore = "localhost is 2 s away on Windows")]
fn p3_b30_a_signed_address_is_asked_for_once_and_again_before_it_runs_out_and_the_login_never_goes_to_the_store(
) {
    let hub = RangeServer::start();
    let data = bytes(3 * 1024 * KIB, 8);
    hub.add(
        "signed.gguf",
        Served {
            signed_for: Some(Duration::from_secs(5)),
            per_connection_kbps: Some(320),
            ..Served::new(data.clone())
        },
    );
    let dir = crate::testkit::scratch("b30");
    let fetch = FetchWith {
        logins: vec![("127.0.0.1".to_string(), Secret::new("hf_secret"))],
        ..with(2)
    };
    let ran = run(
        one_file(hub.url("signed.gguf"), "signed.gguf", &data),
        &dir,
        fetch,
        |_, _| {},
    );
    assert_eq!(
        ran.outcome.as_deref(),
        Ok("signed.gguf"),
        "{:?}",
        ran.statuses
    );
    assert!(std::fs::read(dir.join("signed.gguf")).unwrap() == data);
    let seen = hub.seen();
    // the pieces came from the store, and its address was asked for again while they came (it lives 5 s here)
    let resolves = seen.iter().filter(|s| s.status == 302).count();
    assert!(
        resolves >= 2,
        "the signed address was asked for {resolves} times in {:?}",
        ran.took
    );
    assert!(
        seen.iter().all(|s| s.status != 403),
        "a request went to an address that had run out: {seen:?}"
    );
    // the login went to the hub's own address and never to the store
    assert!(
        seen.iter()
            .filter(|s| s.path.starts_with("/f/"))
            .all(|s| s.login),
        "{seen:?}"
    );
    assert!(
        seen.iter()
            .filter(|s| s.path.starts_with("/cdn/"))
            .all(|s| !s.login),
        "{seen:?}"
    );
}

#[test]
fn p3_b31_a_server_that_does_not_give_ranges_is_read_in_one_stream() {
    let hub = RangeServer::start();
    let data = bytes(1024 * KIB, 9);
    hub.add(
        "whole.gguf",
        Served {
            ranges: false,
            ..Served::new(data.clone())
        },
    );
    let dir = crate::testkit::scratch("b31");
    let ran = run(
        one_file(hub.url("whole.gguf"), "whole.gguf", &data),
        &dir,
        with(8),
        |_, _| {},
    );
    assert_eq!(
        ran.outcome.as_deref(),
        Ok("whole.gguf"),
        "{:?}",
        ran.statuses
    );
    assert!(std::fs::read(dir.join("whole.gguf")).unwrap() == data);
    assert!(
        ran.statuses
            .iter()
            .any(|l| l.contains("comes in one stream")),
        "{:?}",
        ran.statuses
    );
    assert_eq!(left(&dir), ["whole.gguf"]);
}

#[test]
fn p3_b32_a_file_that_changes_on_the_server_while_it_comes_is_not_kept() {
    let hub = RangeServer::start();
    let data = bytes(1024 * KIB, 10);
    hub.add("changes.gguf", Served::new(data.clone()));
    hub.faults.lock().unwrap().new_etag = Some("\"v2\"".to_string());
    let dir = crate::testkit::scratch("b32");
    let ran = run(
        one_file(hub.url("changes.gguf"), "changes.gguf", &data),
        &dir,
        with(4),
        |_, _| {},
    );
    let message = ran
        .outcome
        .expect_err("a file that changed while it came was kept");
    assert!(message.contains("changed on the server"), "{message}");
    assert!(left(&dir).is_empty(), "left {:?}", left(&dir));
}

#[test]
fn p3_b33_a_file_in_pieces_that_does_not_match_its_checksum_is_not_kept() {
    let hub = RangeServer::start();
    let data = bytes(1024 * KIB, 11);
    hub.add("wrong.gguf", Served::new(data.clone()));
    let mut download = one_file(hub.url("wrong.gguf"), "wrong.gguf", &data);
    download.files[0].sha256 = Some(sha(b"another file"));
    let dir = crate::testkit::scratch("b33");
    let ran = run(download, &dir, with(4), |_, _| {});
    let message = ran
        .outcome
        .expect_err("a file of another checksum was kept");
    assert!(message.contains("does not match the checksum"), "{message}");
    assert!(left(&dir).is_empty(), "left {:?}", left(&dir));
    assert!(
        ran.statuses
            .iter()
            .any(|l| l.contains("Checking wrong.gguf")),
        "{:?}",
        ran.statuses
    );
}

#[test]
fn p3_b34_a_download_in_pieces_the_person_stops_leaves_nothing() {
    let hub = RangeServer::start();
    let data = bytes(2 * 1024 * KIB, 12);
    hub.add(
        "stopped.gguf",
        Served {
            per_connection_kbps: Some(256),
            ..Served::new(data.clone())
        },
    );
    let dir = crate::testkit::scratch("b34");
    let ran = run(
        one_file(hub.url("stopped.gguf"), "stopped.gguf", &data),
        &dir,
        with(4),
        |got, job| {
            if got > 200 * KIB as u64 {
                job.cancel();
            }
        },
    );
    assert_eq!(ran.outcome, Err(CANCELLED.to_string()));
    assert!(left(&dir).is_empty(), "left {:?}", left(&dir));
}

#[test]
fn p3_b35_a_link_to_a_big_file_comes_in_pieces_too_and_one_stream_goes_on_from_the_pieces_it_left()
{
    let hub = RangeServer::start();
    let data = bytes(3 * 1024 * KIB, 13);
    hub.add(
        "link.gguf",
        Served {
            per_connection_kbps: Some(768),
            ..Served::new(data.clone())
        },
    );
    // a link pasted in the window: its answer says how long it is, and it comes over more connections than one
    let dir = crate::testkit::scratch("b35");
    let job = spawn_download_with(hub.url("link.gguf"), None, dir.clone(), with(4), || {});
    let ran = follow(job, |_, _| {});
    assert_eq!(
        ran.outcome.as_deref(),
        Ok("link.gguf"),
        "{:?}",
        ran.statuses
    );
    assert!(std::fs::read(dir.join("link.gguf")).unwrap() == data);
    assert_eq!(left(&dir), ["link.gguf"]);
    // (one more than the cap: the server still counts a connection for a moment after its last byte was read)
    assert!(
        (2..=5).contains(&hub.peak()),
        "{} connections, with a cap of 4",
        hub.peak()
    );
    assert!(
        ran.details
            .iter()
            .any(|d| d.starts_with("link.gguf · ") && d.contains("connections · ")),
        "{:?}",
        ran.details
    );

    // a link to a small file is asked for once, whatever the cap: no probe, no second request
    let small = bytes(200 * KIB, 15);
    hub.add("small.gguf", Served::new(small.clone()));
    let dir = crate::testkit::scratch("b35-small");
    let asked_before = hub.seen().len();
    let job = spawn_download_with(hub.url("small.gguf"), None, dir.clone(), with(16), || {});
    let ran = follow(job, |_, _| {});
    assert_eq!(
        ran.outcome.as_deref(),
        Ok("small.gguf"),
        "{:?}",
        ran.statuses
    );
    assert!(std::fs::read(dir.join("small.gguf")).unwrap() == small);
    let seen = hub.seen()[asked_before..].to_vec();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!((seen[0].range.as_deref(), seen[0].status), (None, 200));

    // a download in pieces that stopped, then the same link in one stream: it goes on from the pieces that run from
    // the start, and the list goes
    let data = bytes(2 * 1024 * KIB, 14);
    hub.add("again.gguf", Served::new(data.clone()));
    {
        let mut faults = hub.faults.lock().unwrap();
        faults.cut_after = vec![4 * PIECE + 1000];
        faults.fail = 10_000;
    }
    let dir = crate::testkit::scratch("b35-again");
    let mut rules = quick();
    rules.give_up_after = Duration::from_millis(1500);
    let job = spawn_download_with(
        hub.url("again.gguf"),
        None,
        dir.clone(),
        FetchWith { rules, ..with(2) },
        || {},
    );
    let message = follow(job, |_, _| {})
        .outcome
        .expect_err("a download the server failed was kept");
    assert!(
        message.contains("goes on from where it stopped"),
        "{message}"
    );
    hub.faults.lock().unwrap().fail = 0;
    let asked_before = hub.seen().len();
    let ran = follow(
        spawn_download(hub.url("again.gguf"), None, dir.clone(), || {}),
        |_, _| {},
    );
    assert_eq!(
        ran.outcome.as_deref(),
        Ok("again.gguf"),
        "{:?}",
        ran.statuses
    );
    assert!(std::fs::read(dir.join("again.gguf")).unwrap() == data);
    let asked: Vec<Option<String>> = hub.seen()[asked_before..]
        .iter()
        .map(|s| s.range.clone())
        .collect();
    assert_eq!(asked, [Some(format!("bytes={}-", 4 * PIECE))]);
    assert_eq!(left(&dir), ["again.gguf"]);
}
