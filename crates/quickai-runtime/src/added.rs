//! Checking a build of a model that a person found, before any of it is downloaded (`[models.check]`): an engine that runs
//! only a few models (Strata) is asked whether it runs this one. The first bytes of each file are read from the site it
//! is on, up to the end of the list of its tensors (some 11 MB for a large model), and files of the real size that begin
//! with them and are empty after that are made beside the models folder. The engine's own program reads those as it reads
//! a whole model, and says which of its models it is; then they are removed.
//!
//! A layout the engine's document does not name is refused before the program is asked: Strata 0.2.46 takes a model of
//! 397 billion parameters for one of 35, by its architecture alone.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use quickai_core::added::{Build, BuildFile};
use quickai_core::gguf::{shape_of, Begins, Shape};
use quickai_core::lookup::present::part_of;
use quickai_core::lookup::site::{Api, Linked};
use quickai_core::registry::engine::Check;

use crate::jobs::CANCELLED;
use crate::prims::lookup::{fetch, host_of, Request, USER_AGENT};
use crate::runtime::process::{run_captured_until, without_package_loader_env, RunFailure};

/// What is read of a file at first, and how much more at a time when its header goes on; and the most of a header.
const FIRST: u64 = 12 * 1024 * 1024;
const FIRST_OF_A_PART: u64 = 1024 * 1024;
const MOST: u64 = 256 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(120);

/// What the check is run with.
pub struct Checking<'a> {
    pub check: &'a Check,
    pub engine_name: &'a str,
    pub binary: &'a Path,
    /// The engine's own environment and the folders it makes, as for a preparation.
    pub engine_env: &'a [(String, String)],
    pub mkdir: &'a [String],
    /// The folder the files are made in while the engine's program looks at them: of the drive the models are on.
    pub beside: &'a Path,
}

/// What the check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The engine runs it, as the values its document takes from the answer say.
    Runs(Vec<(String, String)>),
    /// It does not, and why.
    Cannot(String),
}

/// The folder of the empty files, removed when the check is over.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The files of the build a link names, with their sizes and SHA-256 as the site lists them: of a part of a split model,
/// all its parts.
pub fn linked_build(linked: &Linked, site: &str) -> Result<Build, String> {
    let path = linked.path.as_deref().unwrap_or_default();
    let host = host_of(site);
    let request = Request {
        accept: "application/json",
        max_bytes: 4 * 1024 * 1024,
        timeout: Duration::from_secs(15),
    };
    let body = fetch(&linked.api.repo_url(site, &linked.repo), &request).map_err(|e| {
        e.sentence(
            &host,
            &request,
            "an answer of its API",
            "try the link again.",
        )
    })?;
    let repo = linked
        .api
        .parse_repo(&body)
        .map_err(|e| format!("{host}: {e}"))?;
    if repo.gated {
        return Err(format!(
            "{} asks for a login on {host} before it can be downloaded, and QuickAI does not sign in.",
            linked.repo
        ));
    }
    let set = part_of(path).map(|(whole, _, of)| (whole, of));
    let mut files: Vec<_> = repo
        .files
        .iter()
        .filter(|f| match &set {
            Some((whole, of)) => part_of(&f.path).is_some_and(|(w, _, n)| &w == whole && n == *of),
            None => f.path == path,
        })
        .collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let wanted = set.map_or(1, |(_, of)| of);
    if files.is_empty() {
        return Err(format!("{} has no file {path}.", linked.repo));
    }
    if files.len() != wanted {
        return Err(format!(
            "{} has {} of the {wanted} parts of {path}: the model is not whole there.",
            linked.repo,
            files.len()
        ));
    }
    Ok(Build {
        from: Some((linked.api, linked.repo.clone())),
        license: repo
            .tags
            .iter()
            .find_map(|t| t.strip_prefix("license:"))
            .map(str::to_string),
        files: files
            .into_iter()
            .map(|f| BuildFile {
                path: f.path.clone(),
                size: f.size,
                sha256: f.sha256.clone(),
                url: linked
                    .api
                    .file_url(site, &linked.repo, linked.api.revision(), &f.path),
                local: None,
            })
            .collect(),
    })
}

/// The build a file of this computer is, with the other parts beside it when it is a part of a split model.
pub fn local_build(path: &Path) -> Result<Build, String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let names: Vec<String> = match part_of(&name) {
        Some((_, _, of)) => {
            // the ending is as it is written: `-00002-of-00003.gguf`
            let head = &name[..name.len() - "-00001-of-00003.gguf".len()];
            let ending = &name[name.len() - ".gguf".len()..];
            (1..=of)
                .map(|n| format!("{head}-{n:05}-of-{of:05}{ending}"))
                .collect()
        }
        None => vec![name],
    };
    let mut files = Vec::new();
    for name in names {
        let path = path.with_file_name(&name);
        let size = std::fs::metadata(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .len();
        files.push(BuildFile {
            path: name,
            size: Some(size),
            sha256: None,
            url: String::new(),
            local: Some(std::path::absolute(&path).unwrap_or(path)),
        });
    }
    Ok(Build {
        from: None,
        files,
        license: None,
    })
}

/// Bytes `from..` of the file at `url`, at most `count`, and the size of the whole file.
fn range(
    url: &str,
    from: u64,
    count: u64,
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, Option<u64>), String> {
    let host = host_of(url);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(TIMEOUT))
        .build()
        .into();
    let response = agent
        .get(url)
        .header("User-Agent", USER_AGENT)
        .header("Range", format!("bytes={from}-{}", from + count - 1))
        .call()
        .map_err(|e| format!("Could not reach {host}: {e}."))?;
    let status = response.status().as_u16();
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let of_range =
        || header("content-range").and_then(|r| r.rsplit('/').next()?.trim().parse().ok());
    let total = match status {
        206 => of_range(),
        // a server that gives the whole file whatever is asked: only its beginning is read. ModelScope answers a range of a
        // small file with 200 too, and says the size of the whole beside it
        200 if from == 0 => {
            of_range().or_else(|| header("content-length").and_then(|n| n.trim().parse().ok()))
        }
        429 => {
            return Err(format!(
                "{host} is limiting requests from this network (HTTP 429); try again in a while."
            ))
        }
        401 | 403 => {
            return Err(format!(
            "{host} asks for a login before this can be downloaded, and QuickAI does not sign in."
        ))
        }
        other => return Err(format!("{host} answered with an error (HTTP {other}).")),
    };
    let mut reader = response.into_body().into_reader().take(count);
    let mut bytes = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(CANCELLED.to_string());
        }
        match reader.read(&mut chunk) {
            Ok(0) => return Ok((bytes, total)),
            Ok(n) => bytes.extend_from_slice(&chunk[..n]),
            Err(e) => return Err(format!("The connection to {host} broke: {e}.")),
        }
    }
}

/// The header of a file and what it says: from the site, or from the file of this computer.
fn begins(
    file: &mut BuildFile,
    part: bool,
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, Shape), String> {
    let mut bytes: Vec<u8> = Vec::new();
    let mut step = if part { FIRST_OF_A_PART } else { FIRST };
    let mut on_disk = match &file.local {
        Some(path) => Some(
            std::fs::File::open(path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .take(MOST),
        ),
        None => None,
    };
    loop {
        let had = bytes.len();
        match &mut on_disk {
            Some(open) => {
                open.by_ref()
                    .take(step)
                    .read_to_end(&mut bytes)
                    .map_err(|e| format!("{}: {e}", file.name()))?;
            }
            None => {
                let (more, total) = range(&file.url, had as u64, step, cancel)?;
                if let Some(total) = total {
                    if file.size.is_some_and(|said| said != total) {
                        return Err(format!(
                            "{} is not the size its site lists, so it changed a moment ago. Try again.",
                            file.name()
                        ));
                    }
                    file.size = Some(total);
                }
                bytes.extend(more);
            }
        }
        match shape_of(&bytes) {
            Begins::Shape(shape) => {
                bytes.truncate(shape.header as usize);
                return Ok((bytes, shape));
            }
            Begins::Bad(why) => return Err(format!("{}: {why}.", file.name())),
            Begins::More if bytes.len() == had || bytes.len() as u64 >= MOST => {
                return Err(format!("{} is not a whole GGUF file.", file.name()))
            }
            // as much again as there is: a header a little longer than the first bytes costs little more
            Begins::More => step = (bytes.len() as u64).min(MOST - bytes.len() as u64),
        }
    }
}

/// A file of `size` bytes that begins with `header` and is empty after it, which takes the room of the header alone.
fn hollow(path: &Path, header: &[u8], size: u64) -> std::io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    #[cfg(windows)]
    {
        // only a file marked as one that has holes may have any on Windows
        let mut mark = Command::new("fsutil");
        mark.args(["sparse", "setflag"]).arg(path);
        std::os::windows::process::CommandExt::creation_flags(
            &mut mark,
            crate::runtime::process::windows_creation_flags(),
        );
        let _ = mark.output();
    }
    file.write_all(header)?;
    file.set_len(size.max(header.len() as u64))
}

/// Asks whether the engine runs `build`. The sizes the site does not list are filled in from its answers. `say` is told
/// what is being done. `Err` is a check that could not be made (no connection, the program did not answer): nothing is
/// known of the model then.
pub fn check(
    with: &Checking<'_>,
    build: &mut Build,
    say: &dyn Fn(&str),
    cancel: &AtomicBool,
) -> Result<Verdict, String> {
    let several = build.files.len();
    let mut headers = Vec::new();
    for (n, file) in build.files.iter_mut().enumerate() {
        say(&match (&file.local, several) {
            (Some(_), _) => format!("Reading {}", file.name()),
            (None, 1) => format!(
                "Reading the first part of {} from {}",
                file.name(),
                host_of(&file.url)
            ),
            (None, _) => format!(
                "Reading the first part of file {} of {several} from {}",
                n + 1,
                host_of(&file.url)
            ),
        });
        let (header, shape) = begins(file, n > 0, cancel)?;
        if n == 0 {
            if let Err(why) = with.check.runs(&shape) {
                return Ok(Verdict::Cannot(why));
            }
        }
        headers.push(header);
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(CANCELLED.to_string());
    }

    say(&format!("{} looks at the model", with.engine_name));
    // files of this computer are looked at where they are; of the others, their beginnings
    let folder;
    let first = match &build.files[0].local {
        Some(path) => path.clone(),
        None => {
            let dir = with
                .beside
                .join(format!(".quickai-check-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
            folder = Folder(std::path::absolute(&dir).unwrap_or(dir));
            for (file, header) in build.files.iter().zip(&headers) {
                let path = folder.0.join(file.name());
                hollow(&path, header, file.size.unwrap_or(0))
                    .map_err(|e| format!("Could not write {}: {e}", path.display()))?;
            }
            folder.0.join(build.files[0].name())
        }
    };
    ask(with, &first, cancel)
}

/// Runs the engine's program on `file` and reads its answer.
fn ask(with: &Checking<'_>, file: &Path, cancel: &AtomicBool) -> Result<Verdict, String> {
    for dir in with.mkdir {
        std::fs::create_dir_all(dir).map_err(|e| format!("could not create {dir}: {e}"))?;
    }
    let mut command = Command::new(with.binary);
    for arg in &with.check.args {
        if arg == "${file}" {
            command.arg(file);
        } else {
            command.arg(arg);
        }
    }
    without_package_loader_env(&mut command);
    command.envs(with.engine_env.iter().map(|(k, v)| (k, v)));
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut command,
        crate::runtime::process::windows_creation_flags(),
    );
    let name = with.engine_name;
    let answer = match run_captured_until(&mut command, with.check.timeout, cancel) {
        Ok(answer) => answer,
        Err(RunFailure::Stopped) => return Err(CANCELLED.to_string()),
        Err(RunFailure::TimedOut) => {
            return Err(format!(
                "{name} did not say within {} seconds whether it runs this model.",
                with.check.timeout.as_secs()
            ))
        }
        Err(RunFailure::Start(e) | RunFailure::Wait(e)) => {
            return Err(format!("{name} could not be asked about this model: {e}"))
        }
    };
    let said: Option<serde_json::Value> =
        serde_json::from_str(answer.stdout.trim()).ok().or_else(|| {
            answer
                .stdout
                .lines()
                .rev()
                .find_map(|l| serde_json::from_str(l.trim()).ok())
        });
    let Some(said) = said.filter(|v| v.pointer(&with.check.ok).is_some()) else {
        let last = answer
            .stderr
            .lines()
            .chain(answer.stdout.lines())
            .rfind(|l| !l.trim().is_empty())
            .unwrap_or("it said nothing");
        return Err(format!(
            "{name} could not be asked about this model ({}): {}",
            answer.status,
            last.trim().chars().take(300).collect::<String>()
        ));
    };
    let taken: Option<Vec<(String, String)>> = with
        .check
        .take
        .iter()
        .map(|(field, at)| {
            let text = said.pointer(at)?.as_str()?.trim();
            (!text.is_empty()).then(|| (field.clone(), text.to_string()))
        })
        .collect();
    match (
        said.pointer(&with.check.ok).and_then(|v| v.as_bool()),
        taken,
    ) {
        (Some(true), Some(taken)) => Ok(Verdict::Runs(taken)),
        _ => {
            // its own words, after the document's
            let why = with
                .check
                .why
                .as_ref()
                .and_then(|at| said.pointer(at))
                .and_then(|v| match v {
                    serde_json::Value::Array(list) => list.first()?.as_str(),
                    other => other.as_str(),
                })
                .map(|w| w.trim().trim_end_matches('.').chars().take(200).collect())
                .filter(|w: &String| !w.is_empty());
            Ok(Verdict::Cannot(match why {
                Some(why) => format!("{} {name} says: {why}.", with.check.cannot),
                None => with.check.cannot.clone(),
            }))
        }
    }
}

/// Puts the files of this computer of a build in the models folder, under the names its configuration has: links to
/// them, or copies where no link can be made.
pub fn link_files(build: &Build, folder: &Path) -> Result<(), String> {
    std::fs::create_dir_all(folder)
        .map_err(|e| format!("Could not make {}: {e}", folder.display()))?;
    for file in &build.files {
        let Some(local) = &file.local else { continue };
        let to = folder.join(build.stored_name(file));
        if std::fs::canonicalize(&to)
            .is_ok_and(|there| std::fs::canonicalize(local).is_ok_and(|own| own == there))
        {
            continue;
        }
        if to.exists() {
            return Err(format!("{} is there already.", to.display()));
        }
        // a link whose file is gone
        let _ = std::fs::remove_file(&to);
        crate::downloader::link_or_copy(local, &to)
            .map_err(|e| format!("Could not link {}: {e}", local.display()))?;
    }
    Ok(())
}

/// The site `api` is at for an engine: the one its look-up names, else its own.
pub fn site_of(engine: &quickai_core::registry::Engine, api: Api) -> String {
    quickai_core::models::lookups(engine)
        .iter()
        .find(|l| l.kind.api() == Some(api))
        .map_or_else(
            || api.site().to_string(),
            |l| l.kind.site().trim_end_matches('/').to_string(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::files::FileServer;
    use crate::testkit::scratch;
    use quickai_core::added::{configuration, in_list};
    use quickai_core::profile::{Configuration, ModelSource};
    use quickai_core::registry::{Engine, Registry};

    fn shipped() -> Registry {
        crate::config::build_registry(&crate::config::ConfigDirs::default())
    }

    fn strata(registry: &Registry) -> &Engine {
        registry.engine("strata").expect("Strata's document")
    }

    fn checks(registry: &Registry) -> &Check {
        quickai_core::models::check(strata(registry)).expect("Strata's document says how")
    }

    /// The beginning of a GGUF file of this layout.
    fn header(architecture: &str, blocks: u32, width: u32) -> Vec<u8> {
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend(0u64.to_le_bytes());
        b.extend(3u64.to_le_bytes());
        let mut key = |name: &str, kind: u32, value: &[u8]| {
            b.extend((name.len() as u64).to_le_bytes());
            b.extend(name.as_bytes());
            b.extend(kind.to_le_bytes());
            b.extend(value);
        };
        let mut text = (architecture.len() as u64).to_le_bytes().to_vec();
        text.extend(architecture.as_bytes());
        key("general.architecture", 8, &text);
        key(
            &format!("{architecture}.block_count"),
            4,
            &blocks.to_le_bytes(),
        );
        key(
            &format!("{architecture}.embedding_length"),
            4,
            &width.to_le_bytes(),
        );
        b
    }

    fn whole(architecture: &str, blocks: u32, width: u32) -> Vec<u8> {
        let mut bytes = header(architecture, blocks, width);
        bytes.resize(64 * 1024, 7);
        bytes
    }

    fn build_at(server: &FileServer, names: &[&str]) -> Build {
        Build {
            from: Some((Api::HuggingFace, "AtomicChat/Inkling-2-Mini-GGUF".into())),
            files: names
                .iter()
                .map(|n| BuildFile {
                    path: n.to_string(),
                    size: None,
                    sha256: Some("cd".repeat(32)),
                    url: server.url(&format!("/{n}")),
                    local: None,
                })
                .collect(),
            license: Some("apache-2.0".into()),
        }
    }

    #[cfg(unix)]
    const YES: &str =
        r#"{"ok":true,"plan":{"candidate_selection":{"family":"inkling-2-mini","model":"SQ-15"}}}"#;

    #[cfg(unix)]
    fn asked(
        dir: &Path,
        registry: &Registry,
        build: &mut Build,
        script: &str,
    ) -> Result<Verdict, String> {
        let binary = crate::testkit::procs::write_script(dir, "strata", script);
        let models = dir.join("models");
        std::fs::create_dir_all(&models).unwrap();
        let out = check(
            &Checking {
                check: checks(registry),
                engine_name: "Strata",
                binary: &binary,
                engine_env: &[("STRATA_TEST".into(), "1".into())],
                mkdir: &[],
                beside: &models,
            },
            build,
            &|_| {},
            &AtomicBool::new(false),
        );
        assert_eq!(
            std::fs::read_dir(&models).unwrap().count(),
            0,
            "what was made for the check is gone"
        );
        out
    }

    #[cfg(unix)]
    #[test]
    fn a_build_is_shown_to_the_engine_as_empty_files_of_its_real_size_and_its_answer_is_read() {
        let dir = scratch("added-check");
        let registry = shipped();
        let server = FileServer::start();
        let bytes = whole("inkling2", 24, 2304);
        server.add("/m-00001-of-00002.gguf", bytes.clone());
        server.add("/m-00002-of-00002.gguf", whole("inkling2", 24, 2304));
        let mut build = build_at(&server, &["m-00001-of-00002.gguf", "m-00002-of-00002.gguf"]);
        let head = header("inkling2", 24, 2304).len();
        // both parts are there, at their size, and only the header of each has anything in it
        let script = format!(
            "[ \"$1 $2 $4 $5 $6\" = 'models import --plan --output json' ] || exit 3\n\
             [ \"$STRATA_TEST\" = 1 ] || exit 4\n\
             for f in \"$3\" \"$(dirname \"$3\")/m-00002-of-00002.gguf\"; do\n\
             [ $(stat -c %s \"$f\") = {} ] || exit 5\n\
             [ $(tr -d '\\000' < \"$f\" | wc -c) -lt {head} ] || exit 6\n\
             done\n\
             echo 'a line of its log'\n\
             echo '{YES}'",
            bytes.len()
        );
        assert_eq!(
            asked(&dir, &registry, &mut build, &script),
            Ok(Verdict::Runs(vec![
                ("family".into(), "inkling-2-mini".into()),
                ("pack".into(), "SQ-15".into())
            ]))
        );
        assert_eq!(build.total(), Some(2 * bytes.len() as u64));

        // no, in its own words
        let no = r#"echo '{"ok":false,"plan":{"plain_issues":["this is not a model size Strata knows."]}}'; exit 1"#;
        assert_eq!(
            asked(&dir, &registry, &mut build, no),
            Ok(Verdict::Cannot(
                "Strata only runs the models its engine was built for. Strata says: this is not a model size Strata \
                 knows."
                    .into()
            ))
        );
        // a program that breaks is no answer
        let broken = asked(
            &dir,
            &registry,
            &mut build,
            "echo 'no such option' >&2; exit 2",
        );
        assert!(
            broken
                .as_ref()
                .is_err_and(|e| e.contains("could not be asked") && e.contains("no such option")),
            "{broken:?}"
        );
        // nor is yes without the model it runs it as
        assert!(matches!(
            asked(&dir, &registry, &mut build, "echo '{\"ok\":true}'"),
            Ok(Verdict::Cannot(_))
        ));
    }

    /// ModelScope answers a range of a file it keeps itself with 200 and `Content-Range`, not with 206.
    #[test]
    fn a_part_of_a_file_that_came_with_200_still_says_how_big_the_whole_is() {
        use crate::testkit::mini_http::MiniServer;
        let whole = whole("inkling2", 24, 2304);
        let served = whole.clone();
        let server = MiniServer::start(None, move |_, resp| {
            resp.status(200)
                .header("Content-Range", &format!("bytes 0-999/{}", served.len()));
            resp.send(&served[..1000]);
        })
        .unwrap();
        let url = format!("http://127.0.0.1:{}/m.gguf", server.port());
        let (bytes, total) = range(&url, 0, 1000, &AtomicBool::new(false)).unwrap();
        assert_eq!((bytes.len(), total), (1000, Some(whole.len() as u64)));
    }

    #[cfg(unix)]
    #[test]
    fn a_layout_strata_does_not_run_is_refused_before_its_program_is_asked() {
        let dir = scratch("added-layout");
        let registry = shipped();
        let server = FileServer::start();
        // the architecture of a model it runs, at ten times its size: the program itself would take it
        server.add("/big.gguf", whole("qwen35moe", 61, 4096));
        server.add("/q4.gguf", whole("qwen4exp", 40, 2048));
        server.add("/page.gguf", b"<!DOCTYPE html><p>sign in</p>".to_vec());
        let mark = dir.join("asked");
        let script = format!("touch {}; echo '{YES}'", mark.display());
        let ask = |name: &str| asked(&dir, &registry, &mut build_at(&server, &[name]), &script);
        assert_eq!(
            ask("big.gguf"),
            Ok(Verdict::Cannot(
                "Strata only runs the models its engine was built for.".into()
            ))
        );
        assert!(matches!(ask("q4.gguf"), Ok(Verdict::Cannot(why)) if why.contains("its own list")));
        assert!(ask("page.gguf").is_err_and(|e| e.contains("not a GGUF file")));
        assert!(ask("gone.gguf").is_err_and(|e| e.contains("HTTP 404")));
        assert!(!mark.exists());
    }

    fn list_of(registry: &Registry) -> Vec<Configuration> {
        crate::configurations::built_in_list(registry, "strata")
            .into_iter()
            .map(|e| e.configuration)
            .collect()
    }

    fn said(family: &str, pack: &str) -> Vec<(String, String)> {
        vec![
            ("family".into(), family.into()),
            ("pack".into(), pack.into()),
        ]
    }

    #[test]
    fn a_build_becomes_a_configuration_with_the_files_that_go_with_the_model_and_is_kept_as_one() {
        let registry = shipped();
        let list = list_of(&registry);
        let mut build = Build {
            files: vec![BuildFile {
                path: "Inkling-2-Mini-AD-IQ3_XXS.gguf".into(),
                size: Some(12_576_098_272),
                sha256: Some("cd".repeat(32)),
                url: "https://huggingface.co/AtomicChat/Inkling-2-Mini-GGUF/resolve/main/Inkling-2-Mini-AD-IQ3_XXS.gguf"
                    .into(),
                local: None,
            }],
            ..build_at(&FileServer::start(), &[])
        };
        assert!(in_list(&build, &list).is_none());
        let made = configuration(
            "strata",
            "Strata",
            checks(&registry),
            &list,
            &build,
            &said("inkling-2-mini", "SQ-15"),
        )
        .unwrap();
        let base = list
            .iter()
            .find(|c| c.values.get("strata.pack").and_then(|v| v.as_str()) == Some("SQ-15"))
            .unwrap();
        // its file in the folder of the model's, and the same companions
        let main = &made.models[0];
        assert_eq!(
            main.source,
            ModelSource::File {
                name: "AtomicChat--Inkling-2-Mini-AD-IQ3_XXS.gguf".into()
            }
        );
        assert_eq!(main.into, base.models[0].into);
        let beside = |c: &Configuration| -> Vec<String> {
            c.models
                .iter()
                .filter(|m| m.role != "main" && m.role != "part")
                .map(|m| m.source.label().to_string())
                .collect()
        };
        assert_eq!(beside(&made), beside(base));
        let value = |f: &str| {
            made.values
                .get(&format!("strata.{f}"))
                .and_then(|v| v.as_str())
        };
        assert_eq!(value("family"), Some("inkling-2-mini"));
        assert_eq!(value("pack"), Some("SQ-15"));
        assert_eq!(
            value("own_name"),
            Some("Inkling 2 Mini AD-IQ3_XXS (AtomicChat)")
        );
        assert_eq!(
            value("own_file").map(str::to_string),
            Some(format!(
                "{}/AtomicChat--Inkling-2-Mini-AD-IQ3_XXS.gguf",
                main.into.as_deref().unwrap()
            ))
        );
        assert_eq!(
            made.meta.added.as_deref(),
            Some("huggingface:AtomicChat/Inkling-2-Mini-GGUF")
        );
        // more bytes than the one it is run as take more of the card
        let bigger = made.meta.fit.unwrap();
        assert!(bigger.card_gb > 0.0 && bigger.memory_gb > 0.0);

        // written and read again it is in the engine's list, as the person's own, and says where it is from
        let dir = scratch("added-keep");
        let dirs = crate::config::ConfigDirs {
            user: Some(dir.to_path_buf()),
            ..Default::default()
        };
        let host = crate::configurations::Host::default();
        let id = crate::configurations::add(&dirs, &registry, made.clone(), None, &host).unwrap();
        let again = crate::configurations::add(&dirs, &registry, made, None, &host);
        let registry = crate::config::build_registry(&dirs);
        let entry = crate::configurations::entry(&registry, &id).unwrap();
        assert_eq!(entry.list.as_deref(), Some("strata"));
        assert_eq!(entry.origin, crate::configurations::Origin::Yours);
        assert_eq!(
            entry.configuration.meta.added.as_deref(),
            Some("huggingface:AtomicChat/Inkling-2-Mini-GGUF")
        );
        assert_ne!(again.unwrap(), id);
        let all = crate::configurations::listed(&registry, "strata");
        assert_eq!(all.len(), list.len() + 2);
        assert_eq!(list_of(&registry).len(), list.len());

        // one the list has already is told by its repository and file
        let pick = &base.models[0];
        if let Some(repo) = pick
            .from
            .as_deref()
            .and_then(|f| f.strip_prefix("huggingface:"))
        {
            build.from = Some((Api::HuggingFace, repo.to_string()));
            build.files[0].path = pick.path.clone().unwrap_or(pick.source.label().to_string());
            build.files[0].sha256 = pick.sha256.clone();
            assert!(in_list(&build, &list).is_some());
        }
        // a model the list has nothing of
        assert!(configuration(
            "strata",
            "Strata",
            checks(&registry),
            &list,
            &build,
            &said("other", "x")
        )
        .is_none());
    }

    #[test]
    fn files_of_this_computer_are_all_the_parts_beside_the_one_named_and_are_linked_not_moved() {
        let dir = scratch("added-local");
        for n in 1..=2 {
            std::fs::write(
                dir.join(format!("My-Q4_K_M-0000{n}-of-00002.gguf")),
                vec![n as u8; 10],
            )
            .unwrap();
        }
        let build = local_build(&dir.join("My-Q4_K_M-00002-of-00002.gguf")).unwrap();
        assert_eq!(build.files.len(), 2);
        assert_eq!(build.total(), Some(20));
        let folder = dir.join("models").join("inkling");
        link_files(&build, &folder).unwrap();
        // again is nothing new
        link_files(&build, &folder).unwrap();
        assert_eq!(
            std::fs::read(folder.join("own--My-Q4_K_M-00002-of-00002.gguf")).unwrap(),
            vec![2u8; 10]
        );
        std::fs::remove_file(folder.join("own--My-Q4_K_M-00002-of-00002.gguf")).unwrap();
        assert!(dir.join("My-Q4_K_M-00002-of-00002.gguf").is_file());
        std::fs::remove_file(dir.join("My-Q4_K_M-00001-of-00002.gguf")).unwrap();
        assert!(local_build(&dir.join("My-Q4_K_M-00002-of-00002.gguf")).is_err());
    }
}
