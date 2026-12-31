//! Getting Jinson, against a GitHub of the test's own that can be slow, wrong, cut off or closed.

use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::*;
use crate::testkit::archives::{pseudo, sha256_hex};
use crate::testkit::mini_http::MiniServer;
use crate::testkit::{scratch, wait_until};

const WAIT: Duration = Duration::from_secs(20);
const NAME: &str = "jinson-1.2.0-x86_64.AppImage";

fn linux() -> Offer {
    offer("linux", "x86_64", "tar").unwrap()
}

/// What the test's GitHub does next.
struct Github {
    /// The status, the headers and the body of the list of releases.
    list: (u16, Vec<(String, String)>, String),
    /// The bytes of every file.
    file: Vec<u8>,
    file_status: u16,
    /// The next answer with a file is cut after this many bytes.
    cut: Option<usize>,
    /// The next this many requests for a file get their answer only when `held` is set to 0.
    held: usize,
    asked: Vec<(String, Option<String>)>,
}

struct Fake {
    server: MiniServer,
    state: Arc<Mutex<Github>>,
}

impl Fake {
    /// A GitHub whose newest release is 1.2.0, with `file` as every file of it.
    fn with(file: Vec<u8>) -> Fake {
        let state = Arc::new(Mutex::new(Github {
            list: (200, Vec::new(), String::new()),
            file,
            file_status: 200,
            cut: None,
            held: 0,
            asked: Vec::new(),
        }));
        let seen = state.clone();
        let server = MiniServer::start(None, move |request, response| {
            let range = request.header("range").map(str::to_string);
            let agent = request.header("user-agent").unwrap_or("").to_string();
            assert!(agent.starts_with("quickai"), "{agent}");
            let mut now = seen.lock().unwrap();
            now.asked.push((request.path.clone(), range.clone()));
            if request.route().ends_with("/releases") {
                let (status, headers, body) = now.list.clone();
                response.status(status);
                for (name, value) in &headers {
                    response.header(name, value);
                }
                response.send(body.as_bytes());
                return;
            }
            let (file, status, cut) = (now.file.clone(), now.file_status, now.cut.take());
            let holds = now.held > 0;
            drop(now);
            while holds && seen.lock().unwrap().held > 0 {
                std::thread::sleep(Duration::from_millis(5));
            }
            if status != 200 {
                response.status(status).send(b"");
                return;
            }
            let from: usize = range
                .and_then(|r| r.strip_prefix("bytes=")?.strip_suffix('-')?.parse().ok())
                .unwrap_or(0);
            if from > 0 {
                let of = format!("bytes {from}-{}/{}", file.len() - 1, file.len());
                response.status(206).header("Content-Range", &of);
            }
            match cut {
                None => response.send(&file[from..]),
                Some(after) => {
                    response.begin_stream();
                    let _ = response.chunk(&file[from..from + after]);
                    // what came has time to be written down before the connection drops
                    std::thread::sleep(Duration::from_millis(200));
                    response.abort();
                }
            }
        })
        .unwrap();
        let fake = Fake { server, state };
        let release = fake.release("v1.2.0", NAME);
        fake.lists(&json!([release]));
        fake
    }

    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.server.port())
    }

    fn host(&self) -> Host {
        Host {
            api: self.base(),
            files: format!("{}/files/", self.base()),
        }
    }

    /// A release as GitHub lists it, with the size and the SHA-256 the file has.
    fn release(&self, tag: &str, name: &str) -> Value {
        let file = &self.state.lock().unwrap().file;
        json!({"tag_name": tag, "draft": false, "prerelease": true, "assets": [{
            "name": name,
            "browser_download_url": format!("{}/files/{tag}/{name}", self.base()),
            "size": file.len(),
            "digest": format!("sha256:{}", sha256_hex(file)),
        }]})
    }

    fn lists(&self, releases: &Value) {
        self.answers(200, &[], &releases.to_string());
    }

    fn answers(&self, status: u16, headers: &[(&str, &str)], body: &str) {
        let headers = headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        self.state.lock().unwrap().list = (status, headers, body.to_string());
    }

    fn set(&self, change: impl FnOnce(&mut Github)) {
        change(&mut self.state.lock().unwrap());
    }

    /// The requests for a file, with the range each asked for.
    fn files_asked(&self) -> Vec<Option<String>> {
        let state = self.state.lock().unwrap();
        let files = state.asked.iter().filter(|(p, _)| p.contains("/files/"));
        files.map(|(_, range)| range.clone()).collect()
    }

    fn get(&self, folder: &Path) -> Job<PathBuf> {
        spawn_get_from(self.host(), linux(), None, folder.to_path_buf(), || {})
    }

    /// The whole of it, to its end.
    fn got(&self, folder: &Path) -> Result<PathBuf, String> {
        self.get(folder).wait(WAIT).expect("the job ended")
    }
}

fn in_folder(folder: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(folder)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

// ---- what there is for a computer -------------------------------------------------------------------------------------

#[test]
fn there_is_a_file_for_each_system_jinson_is_made_for() {
    for (os, arch, system, file, runs) in [
        ("linux", "x86_64", "Linux", NAME, true),
        (
            "windows",
            "x86_64",
            "Windows",
            "Jinson-1.2.0-windows-x86_64.zip",
            false,
        ),
        (
            "macos",
            "aarch64",
            "macOS",
            "Jinson-1.2.0-macos-aarch64.zip",
            false,
        ),
        (
            "macos",
            "x86_64",
            "macOS",
            "Jinson-1.2.0-macos-x86_64.zip",
            false,
        ),
    ] {
        let offer = offer(os, arch, "other").unwrap();
        assert_eq!((offer.system, offer.runs), (system, runs), "{os} {arch}");
        assert!(
            file.ends_with(offer.ending),
            "{os} {arch}: {}",
            offer.ending
        );
    }
}

#[test]
fn there_is_none_for_another_processor_or_system() {
    for (os, arch) in [
        ("linux", "aarch64"),
        ("linux", "x86"),
        ("windows", "aarch64"),
        ("windows", "x86"),
        ("freebsd", "x86_64"),
        ("", ""),
    ] {
        assert_eq!(offer(os, arch, "other"), None, "{os} {arch}");
    }
}

#[test]
fn every_package_but_those_of_the_stores_offers_the_download() {
    for package in [
        "appimage", "brew", "scoop", "choco", "dmg", "zip", "tar", "other",
    ] {
        assert_eq!(
            offer("linux", "x86_64", package),
            Some(linux()),
            "{package}"
        );
    }
    for package in ["snap", "msix"] {
        for (os, arch) in [
            ("linux", "x86_64"),
            ("windows", "x86_64"),
            ("macos", "aarch64"),
        ] {
            assert_eq!(offer(os, arch, package), None, "{package} {os}");
        }
    }
}

#[test]
fn the_pages_are_jinsons_own_and_encrypted() {
    for page in [SITE, DISCLAIMER] {
        assert!(page.starts_with("https://jinson.everybodyai.dev"), "{page}");
    }
    let host = Host::github();
    assert_eq!(host.api, "https://api.github.com");
    assert!(host
        .files
        .starts_with("https://github.com/everybodyai/jinson/"));
    assert!(host.files.ends_with('/'));
}

// ---- which release ----------------------------------------------------------------------------------------------------

const FILES: &str = "https://github.com/everybodyai/jinson/releases/download/";

/// A release with one file, listed with `digest`.
fn listed(tag: &str, name: &str, digest: Value) -> Value {
    json!({"tag_name": tag, "assets": [
        {"name": "SHA256SUMS", "browser_download_url": format!("{FILES}{tag}/SHA256SUMS"), "size": 1},
        {"name": name, "browser_download_url": format!("{FILES}{tag}/{name}"), "size": 7, "digest": digest},
    ]})
}

fn sha(c: char) -> Value {
    json!(format!("sha256:{}", c.to_string().repeat(64)))
}

fn pick(releases: &[Value], offer: Offer) -> Option<Found> {
    let releases: Vec<feed::GhRelease> = releases
        .iter()
        .map(|r| serde_json::from_value(r.clone()).unwrap())
        .collect();
    newest(&releases, offer, FILES)
}

fn file(version: &str) -> String {
    format!("jinson-{version}-x86_64.AppImage")
}

#[test]
fn a_tag_is_a_version_only_as_jinson_writes_them() {
    assert_eq!(version("v0.3.3"), Some(vec![0, 3, 3]));
    assert_eq!(version("v1.0"), Some(vec![1, 0]));
    assert_eq!(version("v10.20.30"), Some(vec![10, 20, 30]));
    for no in [
        "",
        "v",
        "v1",
        "0.3.3",
        "v0.3.3-beta",
        "v0..3",
        "v0.3.",
        "nightly",
        "v-1.2",
    ] {
        assert_eq!(version(no), None, "{no:?}");
    }
}

#[test]
fn the_newest_is_by_its_numbers_and_not_by_its_place_or_its_letters() {
    for order in [["0.3.9", "0.3.10", "0.2.99"], ["0.2.99", "0.3.10", "0.3.9"]] {
        let list = order.map(|v| listed(&format!("v{v}"), &file(v), sha('a')));
        assert_eq!(pick(&list, linux()).unwrap().name, file("0.3.10"));
    }
    let list = [
        listed("v0.99.99", &file("0.99.99"), sha('a')),
        listed("v1.0", &file("1.0"), sha('a')),
    ];
    assert_eq!(pick(&list, linux()).unwrap().name, file("1.0"));
}

#[test]
fn a_draft_and_a_tag_that_is_no_version_are_passed_over() {
    let mut draft = listed("v9.0.0", &file("9.0.0"), sha('a'));
    draft["draft"] = json!(true);
    let list = [
        draft,
        listed("nightly", &file("nightly"), sha('b')),
        listed("v0.1.0", &file("0.1.0"), sha('c')),
    ];
    assert_eq!(pick(&list, linux()).unwrap().name, file("0.1.0"));
}

#[test]
fn a_pre_release_counts_because_jinson_is_an_alpha() {
    let mut alpha = listed("v0.1.0", &file("0.1.0"), sha('a'));
    alpha["prerelease"] = json!(true);
    assert!(pick(&[alpha], linux()).is_some());
}

#[test]
fn a_file_without_a_whole_sha256_is_not_offered_and_the_one_before_it_is() {
    let whole = "a".repeat(64);
    for bad in [
        Value::Null,
        json!(""),
        json!("sha256:"),
        json!("sha256:beef"),
        json!(whole),                                 // no word of what it is
        json!(format!("sha512:{whole}")),             // another sum
        json!(format!("sha256:{whole}0")),            // one too many
        json!(format!("sha256:{}g", "a".repeat(63))), // not a digit
    ] {
        let list = [
            listed("v2.0.0", &file("2.0.0"), bad.clone()),
            listed("v1.0.0", &file("1.0.0"), sha('a')),
        ];
        assert_eq!(pick(&list, linux()).unwrap().name, file("1.0.0"), "{bad}");
    }
}

#[test]
fn a_checksum_in_capitals_is_the_same_checksum() {
    let found = pick(&[listed("v1.0.0", &file("1.0.0"), sha('B'))], linux()).unwrap();
    assert_eq!(found.sha256, "b".repeat(64));
    assert_eq!(found.size, 7);
}

#[test]
fn a_file_that_is_not_among_jinsons_releases_is_not_fetched() {
    for elsewhere in [
        "https://example.com/jinson-1.0.0-x86_64.AppImage",
        "http://github.com/everybodyai/jinson/releases/download/v1.0.0/x",
        "https://github.com/everybodyai/jinson-teams/releases/download/v1.0.0/x",
        "https://github.com.example.com/everybodyai/jinson/releases/download/v1.0.0/x",
        "",
    ] {
        let mut release = listed("v1.0.0", &file("1.0.0"), sha('a'));
        release["assets"][1]["browser_download_url"] = json!(elsewhere);
        assert_eq!(pick(&[release], linux()), None, "{elsewhere}");
    }
}

#[test]
fn a_release_without_a_size_without_files_or_without_this_system_is_passed_over() {
    let mut unsized_file = listed("v1.0.0", &file("1.0.0"), sha('a'));
    unsized_file["assets"][1]["size"] = Value::Null;
    assert_eq!(pick(&[unsized_file], linux()), None);
    assert_eq!(pick(&[json!({"tag_name": "v1.0.0"})], linux()), None);
    assert_eq!(pick(&[], linux()), None);
    let others = [
        "jinson-1.0.0-linux-x86_64.tar.gz",
        "Jinson-1.0.0-windows-x86_64.zip",
        "jinson-1.0.0-x86_64.AppImage.zsync",
    ];
    for name in others {
        assert_eq!(
            pick(&[listed("v1.0.0", name, sha('a'))], linux()),
            None,
            "{name}"
        );
    }
}

#[test]
fn each_system_gets_its_own_file_of_a_release_that_has_them_all() {
    let mut release = listed("v1.0.0", &file("1.0.0"), sha('a'));
    let files = release["assets"].as_array_mut().unwrap();
    for name in [
        "Jinson-1.0.0-windows-x86_64.zip",
        "Jinson-1.0.0-macos-x86_64.zip",
        "Jinson-1.0.0-macos-aarch64.zip",
        "jinson-1.0.0-linux-x86_64.tar.gz",
    ] {
        files.push(
            json!({"name": name, "browser_download_url": format!("{FILES}v1.0.0/{name}"),
            "size": 9, "digest": sha('c')}),
        );
    }
    for (os, arch, name) in [
        ("linux", "x86_64", "jinson-1.0.0-x86_64.AppImage"),
        ("windows", "x86_64", "Jinson-1.0.0-windows-x86_64.zip"),
        ("macos", "x86_64", "Jinson-1.0.0-macos-x86_64.zip"),
        ("macos", "aarch64", "Jinson-1.0.0-macos-aarch64.zip"),
    ] {
        let offer = offer(os, arch, "other").unwrap();
        assert_eq!(
            pick(std::slice::from_ref(&release), offer).unwrap().name,
            name
        );
    }
}

// ---- getting it -------------------------------------------------------------------------------------------------------

#[test]
fn a_download_asks_once_for_the_list_and_once_for_the_file_and_leaves_it_alone_in_the_folder() {
    let dir = scratch("jinson-whole");
    let body = pseudo(1, 300_000);
    let github = Fake::with(body.clone());
    // the folder is not there yet: a new account has no Downloads
    let folder = dir.join("Downloads");
    let path = github.got(&folder).unwrap();
    assert_eq!(path, folder.join(NAME));
    assert_eq!(std::fs::read(&path).unwrap(), body);
    assert_eq!(in_folder(&folder), [NAME]);
    let asked: Vec<String> = github
        .state
        .lock()
        .unwrap()
        .asked
        .iter()
        .map(|a| a.0.clone())
        .collect();
    assert_eq!(
        asked,
        [
            "/repos/everybodyai/jinson/releases?per_page=20".to_string(),
            format!("/files/v1.2.0/{NAME}")
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_bar_only_goes_up_to_the_size_that_was_listed_and_the_window_is_woken() {
    let dir = scratch("jinson-bar");
    let github = Fake::with(pseudo(2, 2_000_000));
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = wakes.clone();
    let mut job = spawn_get_from(github.host(), linux(), None, dir.clone(), move || {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    let (mut last, end) = (0, Instant::now() + WAIT);
    let outcome = loop {
        assert!(Instant::now() < end, "the job never ended");
        let outcome = job.poll();
        assert!(job.downloaded >= last, "{} after {last}", job.downloaded);
        assert!(job.total.is_none_or(|t| t == 2_000_000));
        last = job.downloaded;
        if let Some(outcome) = outcome {
            break outcome;
        }
    };
    assert!(outcome.is_ok());
    assert_eq!((last, job.fraction()), (2_000_000, Some(1.0)));
    assert!(wakes.load(Ordering::SeqCst) >= 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_github_that_does_not_give_the_list_is_said_and_no_file_is_asked_for() {
    let dir = scratch("jinson-nolist");
    let github = Fake::with(b"x".to_vec());
    let said = |status, headers: &[(&str, &str)], body: &str| {
        github.answers(status, headers, body);
        github.got(&dir).unwrap_err()
    };
    assert!(said(404, &[], "").contains("404"));
    assert!(said(500, &[], "").contains("500"));
    assert!(!said(200, &[], "<html>a hotel's sign-in page</html>").is_empty());
    assert!(!said(200, &[], r#"{"message": "not a list"}"#).is_empty());
    assert_eq!(
        said(200, &[], "[]"),
        "there is no file for Linux in its releases"
    );
    let limit = said(403, &[("x-ratelimit-remaining", "0")], "{}");
    assert!(limit.contains("rate limit"), "{limit}");
    assert!(github.files_asked().is_empty());
    assert!(in_folder(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nobody_answering_is_an_error_and_not_a_download_that_waits() {
    let dir = scratch("jinson-nobody");
    let host = Host {
        api: "http://127.0.0.1:1".to_string(),
        files: String::new(),
    };
    let mut job = spawn_get_from(host, linux(), None, dir.clone(), || {});
    assert!(job.wait(WAIT).expect("it ended").is_err());
    assert!(in_folder(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_with_other_bytes_than_listed_is_not_kept() {
    let dir = scratch("jinson-other");
    let github = Fake::with(pseudo(3, 50_000));
    // as long as listed and not the same; then shorter; then longer; then none at all
    for wrong in [
        pseudo(4, 50_000),
        pseudo(3, 49_999),
        pseudo(3, 50_001),
        Vec::new(),
    ] {
        let length = wrong.len();
        github.set(|g| g.file = wrong);
        let why = github.got(&dir).unwrap_err();
        assert!(!why.is_empty());
        assert!(!dir.join(NAME).exists(), "{length} bytes were kept: {why}");
        let _ = std::fs::remove_file(dir.join(format!("{NAME}.part")));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_that_is_gone_from_the_release_is_said() {
    let dir = scratch("jinson-404");
    let github = Fake::with(pseudo(5, 1000));
    github.set(|g| g.file_status = 404);
    let why = github.got(&dir).unwrap_err();
    assert!(why.contains("404"), "{why}");
    assert!(in_folder(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_download_that_was_cut_goes_on_from_there_when_it_is_asked_for_again() {
    let dir = scratch("jinson-cut");
    let body = pseudo(6, 400_000);
    let github = Fake::with(body.clone());
    github.set(|g| g.cut = Some(150_000));
    let why = github.got(&dir).unwrap_err();
    assert!(!dir.join(NAME).exists(), "{why}");
    let path = github.got(&dir).unwrap();
    assert_eq!(std::fs::read(path).unwrap(), body);
    assert_eq!(in_folder(&dir), [NAME]);
    assert_eq!(
        github.files_asked(),
        [None, Some("bytes=150000-".to_string())]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_is_left_of_another_file_is_not_made_into_jinson() {
    let dir = scratch("jinson-left");
    let body = pseudo(7, 100_000);
    let github = Fake::with(body.clone());
    std::fs::write(dir.join(format!("{NAME}.part")), pseudo(8, 40_000)).unwrap();
    // going on from it gives a file that is not the one listed: not kept, and the next try is whole
    assert!(github.got(&dir).is_err());
    assert!(!dir.join(NAME).exists());
    assert_eq!(std::fs::read(github.got(&dir).unwrap()).unwrap(), body);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_that_cannot_be_written_in_is_said() {
    let dir = scratch("jinson-nofolder");
    let github = Fake::with(pseudo(9, 1000));
    let file = dir.join("Downloads");
    std::fs::write(&file, "a file where the folder should be").unwrap();
    assert!(!github.got(&file).unwrap_err().is_empty());
    assert_eq!(in_folder(&dir), ["Downloads"]);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- what is there already --------------------------------------------------------------------------------------------

#[test]
fn the_same_file_is_not_fetched_again_and_is_made_a_program() {
    let dir = scratch("jinson-same");
    let body = pseudo(10, 10_000);
    let github = Fake::with(body.clone());
    std::fs::write(dir.join(NAME), &body).unwrap();
    let path = github.got(&dir).unwrap();
    assert_eq!(path, dir.join(NAME));
    assert!(github.files_asked().is_empty());
    assert_eq!(in_folder(&dir), [NAME]);
    #[cfg(unix)]
    assert!(runs(&path));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn files_of_that_name_that_are_something_else_stay_as_they_are() {
    let dir = scratch("jinson-theirs");
    let body = pseudo(11, 10_000);
    let github = Fake::with(body.clone());
    // one of the same size and one of another
    let theirs = pseudo(12, 10_000);
    std::fs::write(dir.join(NAME), &theirs).unwrap();
    std::fs::write(dir.join("jinson-1.2.0-x86_64-2.AppImage"), "a note").unwrap();
    let path = github.got(&dir).unwrap();
    assert_eq!(path, dir.join("jinson-1.2.0-x86_64-3.AppImage"));
    assert_eq!(std::fs::read(&path).unwrap(), body);
    assert_eq!(std::fs::read(dir.join(NAME)).unwrap(), theirs);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_copy_that_got_a_number_is_known_again_too() {
    let dir = scratch("jinson-second");
    let github = Fake::with(pseudo(13, 10_000));
    std::fs::write(dir.join(NAME), "a note").unwrap();
    let first = github.got(&dir).unwrap();
    let second = github.got(&dir).unwrap();
    assert_eq!(first, second, "one more copy at every download");
    assert_eq!(github.files_asked().len(), 1);
    assert_eq!(in_folder(&dir).len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_of_that_name_is_left_alone() {
    let dir = scratch("jinson-folder");
    let github = Fake::with(pseudo(14, 1000));
    std::fs::create_dir(dir.join(NAME)).unwrap();
    let path = github.got(&dir).unwrap();
    assert_eq!(path, dir.join("jinson-1.2.0-x86_64-2.AppImage"));
    assert!(dir.join(NAME).is_dir());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_name_that_climbs_out_of_the_folder_does_not() {
    let dir = scratch("jinson-climb");
    let body = pseudo(15, 1000);
    let github = Fake::with(body.clone());
    let climbs = github.release("v1.2.0", "../out-x86_64.AppImage");
    github.lists(&json!([climbs]));
    let folder = dir.join("Downloads");
    std::fs::create_dir(&folder).unwrap();
    // the same bytes outside: not taken for the download, and not made a program
    let outside = dir.join("out-x86_64.AppImage");
    std::fs::write(&outside, &body).unwrap();
    let path = github.got(&folder).unwrap();
    assert_eq!(path, folder.join("out-x86_64.AppImage"));
    #[cfg(unix)]
    assert!(!runs(&outside) && runs(&path));
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- a newer one than the person has -------------------------------------------------------------------------------------

/// What asking for the latest gives the person who has `have`.
fn latest(github: &Fake, have: &Path, folder: &Path) -> Result<PathBuf, String> {
    let (have, folder) = (Some(have.to_path_buf()), folder.to_path_buf());
    let mut job = spawn_get_from(github.host(), linux(), have, folder, || {});
    job.wait(WAIT).expect("the job ended")
}

#[test]
fn a_newer_one_is_fetched_and_the_one_there_is_kept() {
    let dir = scratch("jinson-newer");
    let body = pseudo(30, 10_000);
    let github = Fake::with(body.clone());
    let old = dir.join("jinson-1.1.9-x86_64.AppImage");
    std::fs::write(&old, "the old one").unwrap();
    let path = latest(&github, &old, &dir).unwrap();
    assert_eq!(path, dir.join(NAME));
    assert_eq!(std::fs::read(&path).unwrap(), body);
    assert_eq!(std::fs::read(&old).unwrap(), b"the old one");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_newest_is_not_fetched_again_wherever_it_is_and_whatever_it_is_called() {
    let dir = scratch("jinson-newest");
    let body = pseudo(31, 10_000);
    let github = Fake::with(body.clone());
    let folder = dir.join("Downloads");
    for name in [NAME, "jinson-1.2.0-x86_64-2.AppImage", "my jinson"] {
        let have = dir.join(name);
        std::fs::write(&have, &body).unwrap();
        assert_eq!(latest(&github, &have, &folder), Ok(have), "{name}");
    }
    assert!(github.files_asked().is_empty());
    assert!(!folder.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn there_is_no_step_back_when_a_release_was_taken_back() {
    let dir = scratch("jinson-back");
    let github = Fake::with(pseudo(32, 1000));
    for name in [
        "jinson-1.10.0-x86_64.AppImage",
        "jinson-1.2.1-x86_64-3.AppImage",
    ] {
        let have = dir.join(name);
        std::fs::write(&have, "a later one").unwrap();
        assert_eq!(latest(&github, &have, &dir), Ok(have), "{name}");
    }
    assert!(github.files_asked().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_same_version_with_other_bytes_is_fetched_beside_it() {
    let dir = scratch("jinson-redone");
    let github = Fake::with(pseudo(33, 1000));
    let have = dir.join(NAME);
    std::fs::write(&have, "cut short, or made again").unwrap();
    let path = latest(&github, &have, &dir).unwrap();
    assert_eq!(path, dir.join("jinson-1.2.0-x86_64-2.AppImage"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_github_that_does_not_answer_leaves_the_one_there_as_it_is() {
    let dir = scratch("jinson-stays");
    let github = Fake::with(pseudo(34, 1000));
    github.answers(500, &[], "");
    let have = dir.join("jinson-1.0.0-x86_64.AppImage");
    std::fs::write(&have, "the old one").unwrap();
    assert!(latest(&github, &have, &dir).is_err());
    assert_eq!(in_folder(&dir), ["jinson-1.0.0-x86_64.AppImage"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_version_is_read_from_the_names_jinson_gives_its_files() {
    let of = |name: &str| version_of_file(Path::new(name));
    assert_eq!(of("/x/jinson-0.3.3-x86_64.AppImage"), Some(vec![0, 3, 3]));
    assert_eq!(of("Jinson-0.10.0-macos-aarch64.zip"), Some(vec![0, 10, 0]));
    assert_eq!(of("jinson-0.3.3-x86_64-2.AppImage"), Some(vec![0, 3, 3]));
    for no in ["jinson", "jinson.AppImage", "my-jinson-0.3.3.AppImage", ""] {
        assert_eq!(of(no), None, "{no:?}");
    }
}

// ---- cancelling -------------------------------------------------------------------------------------------------------

#[test]
fn a_cancelled_download_leaves_nothing() {
    let dir = scratch("jinson-cancel");
    let github = Fake::with(pseudo(16, 100_000));
    github.set(|g| g.held = 1);
    let mut job = github.get(&dir);
    wait_until(WAIT, "the file was asked for", || {
        github.files_asked().len() == 1
    });
    job.cancel();
    github.set(|g| g.held = 0);
    assert_eq!(
        job.wait(WAIT).expect("it ended"),
        Err(CANCELLED.to_string())
    );
    assert!(in_folder(&dir).is_empty(), "{:?}", in_folder(&dir));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn one_cancelled_before_the_list_came_asks_for_no_file() {
    let dir = scratch("jinson-early");
    let github = Fake::with(pseudo(17, 1000));
    // the list waits for the lock of the test
    let guard = github.state.lock().unwrap();
    let mut job = github.get(&dir);
    std::thread::sleep(Duration::from_millis(100));
    job.cancel();
    drop(guard);
    assert_eq!(
        job.wait(WAIT).expect("it ended"),
        Err(CANCELLED.to_string())
    );
    assert!(github.files_asked().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_pressed_again_right_after_cancel_is_whole() {
    let dir = scratch("jinson-again");
    let body = pseudo(18, 3_000_000);
    let github = Fake::with(body.clone());
    for round in 0..5 {
        // the first is still waiting for GitHub when it is cancelled and the second is asked for
        github.set(|g| g.held = 1);
        let before = github.files_asked().len();
        let mut first = github.get(&dir);
        wait_until(WAIT, "the file was asked for", || {
            github.files_asked().len() > before
        });
        first.cancel();
        let mut second = github.get(&dir);
        std::thread::sleep(Duration::from_millis(60));
        github.set(|g| g.held = 0);
        let path = second.wait(WAIT).expect("the second ended");
        let path = path.unwrap_or_else(|why| panic!("round {round}: {why}"));
        assert_eq!(
            first.wait(WAIT).expect("the first ended"),
            Err(CANCELLED.to_string())
        );
        assert_eq!(std::fs::read(&path).unwrap(), body, "round {round}");
        assert_eq!(in_folder(&dir), [NAME], "round {round}");
        std::fs::remove_file(path).unwrap();
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- starting it ------------------------------------------------------------------------------------------------------

#[cfg(unix)]
fn runs(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o100 != 0
}

#[cfg(unix)]
#[test]
fn an_appimage_is_made_a_program_and_an_archive_is_not() {
    let dir = scratch("jinson-mode");
    for (name, program) in [("a.AppImage", true), ("a.zip", false), ("a", false)] {
        let path = dir.join(name);
        std::fs::write(&path, "x").unwrap();
        make_runnable(&path).unwrap();
        assert_eq!(runs(&path), program, "{name}");
    }
    assert!(make_runnable(&dir.join("gone.AppImage")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_program_that_ends_well_is_not_said_to_have_failed_and_one_that_does_not_is() {
    let wait = Duration::from_secs(5);
    let said = |path: &str| open(Path::new(path), || {}).recv_timeout(wait);
    assert!(said("/bin/true").is_err());
    assert_eq!(said("/bin/false"), Ok(NotStarted::Closed));
    assert!(matches!(said("/not/there"), Ok(NotStarted::Refused(why)) if !why.is_empty()));
    let dir = scratch("jinson-noexec");
    let plain = dir.join("jinson.AppImage");
    std::fs::write(&plain, "x").unwrap();
    let said = open(&plain, || {}).recv_timeout(wait);
    assert!(matches!(said, Ok(NotStarted::Refused(_))), "{said:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn only_an_error_soon_after_the_start_is_a_start_that_failed() {
    let soon = STARTS_WITHIN - Duration::from_secs(1);
    assert!(did_not_start(false, soon));
    assert!(!did_not_start(true, soon));
    assert!(
        !did_not_start(false, STARTS_WITHIN),
        "it ran, and ended badly later"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn jinson_runs_in_a_group_of_its_own_with_no_words_of_quickai() {
    use crate::testkit::procs::write_script;
    let dir = scratch("jinson-group");
    let out = dir.join("said");
    let script = write_script(
        &dir,
        "jinson.AppImage",
        &format!(
            "echo $# $(ps -o pgid= -p $$) $$ >'{}'\nsleep 1",
            out.display()
        ),
    );
    let _keep = open(&script, || {});
    let mut said = String::new();
    wait_until(WAIT, "Jinson was started", || {
        said = std::fs::read_to_string(&out).unwrap_or_default();
        said.ends_with('\n')
    });
    let words: Vec<&str> = said.split_whitespace().collect();
    assert_eq!(words[0], "0", "started with arguments");
    assert_eq!(
        words[1], words[2],
        "not the head of a group of its own: {said}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn there_is_a_downloads_folder_to_put_it_in() {
    assert!(downloads_dir().is_absolute());
    assert!(downloads_dir().file_name().is_some());
}
