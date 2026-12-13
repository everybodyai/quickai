//! What was typed: `quickai-headless up <configuration> [options]` and the other words (docs/headless.md, section 5).
//!
//! Kept apart from everything that does anything so that what a mistake says can be tested without a
//! computer: a word it does not know is named, a value it needs is asked for, and nothing is guessed.

use std::path::PathBuf;

use quickai_runtime::gpu::vendors_named;
use quickai_runtime::provision::{FetchWord, Options, Secret};

pub const USAGE: &str = "\
quickai-headless: run a QuickAI configuration with no window

  quickai-headless up <configuration> [options]
      Get everything the configuration needs on this computer (the programs, the models), start it, say
      where it is, and stay until it is stopped (Ctrl-C, or SIGTERM from a service manager). The plan is
      printed first: what will be installed and fetched, from where, to where, and how big it is.

  quickai-headless up <configuration> --detach [options]
      The same, in the background: it goes on when the terminal or the SSH connection that started it
      closes, until `quickai-headless down` stops it. The command returns once the run has started.

  quickai-headless status [--json]
      What runs on this computer (the configuration, since when, where it listens), or how the last run
      ended; `--json` adds the last things a run in the background said.

  quickai-headless models [--json] [--models-dir DIR]...
      The model files this computer keeps for runs: in QuickAI's models folder, copied here for a run
      (from the window of another computer), and in each DIR given (a folder of another disk).

  quickai-headless models --delete FILE [--models-dir DIR]... [--json]
      Delete the model file FILE (a name `models` gives) and the files that came with it that no other
      model uses. One that came with QuickAI, or that the run here uses, is not deleted.

  quickai-headless computer [--json]
      What this computer has for models: its memory and how much is free, the makers of its graphics
      cards, and each device the installed llama.cpp can put a model on, with its memory.

  quickai-headless get FILE [--models-dir DIR] [--connections N] [--detach] [--json]
      Download the files FILE names (JSON, as the window of another computer writes it) into QuickAI's
      models folder here, or DIR; a file that stopped half-way goes on from where it was. One download at
      a time, while a run goes on or not. `--detach` goes on in the background and returns at once.
      `--connections` is the most connections one file may come over, from 1 to 32 (16 when not said).

  quickai-headless get --status [--json]
      The download that goes on here and how far it has got, or how the last one ended.

  quickai-headless get --cancel [--no-wait]
      Stop the download that goes on here, and wait until it has (what came stays, for the next one).

  quickai-headless down [--no-wait]
      Stop what runs on this computer, in the background or in another terminal, and wait until it has.

  quickai-headless free PORT... [--json]
      Stop the programs that listen on these ports, so that a run can have them: a program of yours is
      ended; a service (an Ollama installed as one) is stopped by its service manager through sudo when
      that asks no password, else the command that stops it is said. Exit code 8 when a port stays taken.

  quickai-headless prepare <configuration> [options]
      The same up to starting: install and fetch what is missing, and start nothing.

  quickai-headless check <configuration> [options]
      Say what would be done and change nothing (the same as `up --dry-run`).

  quickai-headless init <configuration> [-o FILE] [--force]
      Write the environment file to fill in for a configuration: what it needs from you, what belongs to
      a computer (folders, a Python, logins, the variables of a program's environment) and the files it
      fetches, each with where from. It is made readable by you only. `-o -` prints it. Then give it back
      with `--environment FILE`.

  quickai-headless plan | config | configuration ...
      QuickAI's other headless commands, unchanged (see `quickai --help`): for example
      `quickai-headless configuration import vision.toml`, and `quickai-headless configuration list`.

<configuration> is the id of one you keep (`quickai-headless configuration list`) or the path of a file.

Options:
  --accept-review      take what a file from outside asks about (free text, wider access, a place it
                       fetches a model from): it is shown and is not used unless you say so
  --build [ID=]LABEL   the build to install when none is installed, instead of the one the configuration
                       names or the engine's document chooses; `openwebui=0.11.4` names the build of a
                       program that goes with the engine
  --port N             the port the engine listens on, instead of the configuration's
  --models-dir DIR     keep the model files in DIR (a bigger disk), instead of the engine's own folder
  --python PATH        the Python an install that builds an environment uses
  --gpu CARDS          what this computer has when it cannot be told (nvidia, amd, intel, apple, or none;
                       several with commas); it decides which build and which PyTorch are installed
  --allow-program HASH let a document of your own start a program QuickAI did not install (the hash is
                       in the question it asks); may be given again
  --dry-run            as `check`
  --json               print one JSON object a line for each thing that happens, instead of sentences
  --quiet              print only the plan, where it is, and what went wrong
  --ready-file PATH    write where everything is to PATH once it runs (and remove it when it stops)

What the computer has to have (a configuration says what it needs of it: a compiler, the headers of Python, a driver):
  --install-system-packages  when the computer lacks something a package brings (a compiler, the headers or the
                       venv module of Python), install the package with the computer's own package manager
                       (apt-get, dnf, zypper, pacman, apk; apt-get's install waits up to two minutes for a
                       lock another process holds, such as the upgrades a new server runs by itself);
                       it has to run as the administrator, or sudo must need no password. Without this flag
                       a missing package is only told, with the exact command that installs it.
  --skip-prerequisites look at none of it, and run no test of the installed environment

What belongs to this computer and not to the configuration:
  --environment FILE   a file of this computer's values (`init` writes one to fill in); may be given
                       again, a later one wins
  --set ENGINE.FIELD=VALUE   one setting of the engine or of a program that goes with it, also the ones
                       a configuration cannot carry (a folder, a Python); may be given again
  --env [PROGRAM:]NAME=VALUE one variable of a program's environment (PROGRAM defaults to the engine);
                       may be given again
  --hf-token TOKEN, --hf-endpoint URL, --github-token TOKEN
                       a login for Hugging Face, another address for it (a mirror), a login for GitHub's
                       list of builds; the variables HF_TOKEN, HF_ENDPOINT and GITHUB_TOKEN do the same
                       (a flag wins). Prefer the variable or the file: a flag shows in `ps`
  --connections N      the connections one download may come over at most, from 1 (each file in one
                       stream) to 32; a file of 256 MB or more comes over as many as make it faster, up
                       to N (16 when not said; also `connections` under [fetch] of an environment file)

Where the models come from, when not where the configuration says:
  --model-source FILE=WHERE  get this file from WHERE: a path of the file (or of a folder that has it),
                       an address, or huggingface:owner/repo; may be given again
  --models-from DIR    look in DIR for the files of the models before fetching them (they are linked,
                       not copied, and checked); may be given again
  --model-file NAME    of the recommended list's model the configuration names, this file instead (a
                       smaller one where its own does not fit; `check` says when it does not)
  --offline            fetch nothing: use what is here, and say what is missing and where each file goes
  --version, --help

It listens on 127.0.0.1 only; to reach it from elsewhere use an SSH tunnel. One run at a time on a computer:
`up` and `prepare` while another runs say what runs, and start nothing. Exit codes: 0 done or stopped,
1 it could not be done, 2 a mistake in the command, 3 the file asks and was not accepted, 4 a program
stopped by itself, 5 the configuration needs something nobody gave, 6 the computer lacks something the
configuration needs (or the installed environment failed its test), 7 another run goes on, 8 a port `free`
was asked for stays taken, 130 interrupted before it ran.
";

/// What `up`, `prepare` and `check` have in common.
#[derive(Debug, PartialEq)]
pub struct Invocation {
    pub target: String,
    pub options: Options,
    pub json: bool,
    pub quiet: bool,
    pub ready_file: Option<PathBuf>,
    /// `--detach`: start it in the background and return.
    pub detach: bool,
    /// `--detached`: this is the run in the background `--detach` started (it is not said in the help).
    pub background: bool,
}

/// `get FILE`: what to download, where to, and how it is said.
#[derive(Debug, PartialEq)]
pub struct GetInvocation {
    /// The JSON file that says what to download.
    pub file: PathBuf,
    /// Where to keep the files, instead of QuickAI's models folder.
    pub models_dir: Option<PathBuf>,
    pub json: bool,
    /// `--detach`: download in the background and return.
    pub detach: bool,
    /// `--detached`: this is the download in the background `--detach` started (it is not said in the help).
    pub background: bool,
    /// `--connections`: the most connections one file may come over; `None` is the default.
    pub connections: Option<usize>,
}

/// `init`: the file to fill in.
#[derive(Debug, PartialEq)]
pub struct InitInvocation {
    pub target: String,
    /// Where to write it, `-` for the standard output; left out, next to the configuration.
    pub output: Option<String>,
    /// Write over a file that is there.
    pub force: bool,
}

#[derive(Debug, PartialEq)]
pub enum Parsed {
    Help,
    Version,
    Run(Box<Invocation>),
    Init(InitInvocation),
    /// `status`, as JSON or not.
    Status {
        json: bool,
    },
    /// `models`: the folders of another disk to look in too, said as JSON or not; with `--delete`, the file to delete.
    Models {
        dirs: Vec<PathBuf>,
        json: bool,
        delete: Option<String>,
    },
    /// `computer`, as JSON or not.
    Computer {
        json: bool,
    },
    /// `get FILE`: a download.
    Get(GetInvocation),
    /// `get --status`, as JSON or not.
    GetStatus {
        json: bool,
    },
    /// `get --cancel`, waiting until it has stopped or not.
    GetCancel {
        wait: bool,
    },
    /// `down`, waiting until it has stopped or not.
    Down {
        wait: bool,
    },
    /// `free`: the ports to free, said as JSON or not.
    Free {
        ports: Vec<u16>,
        json: bool,
    },
}

/// Reads the command line (without the program's name).
pub fn parse(args: &[String]) -> Result<Parsed, String> {
    let Some(first) = args.first() else {
        return Err("say what to do: `up`, `prepare` or `check` and a configuration".into());
    };
    let (prepare, dry_run) = match first.as_str() {
        "--help" | "-h" | "help" => return Ok(Parsed::Help),
        "--version" | "-V" => return Ok(Parsed::Version),
        "up" => (false, false),
        "prepare" => (true, false),
        "check" => (false, true),
        "init" => return parse_init(&args[1..]),
        "status" => return parse_status(&args[1..]),
        "models" => return parse_models(&args[1..]),
        "computer" => return parse_computer(&args[1..]),
        "get" => return parse_get(&args[1..]),
        "down" => return parse_down(&args[1..]),
        "free" => return parse_free(&args[1..]),
        other => return Err(format!("`{other}` is not something this does")),
    };
    let mut invocation = Invocation {
        target: String::new(),
        options: Options {
            prepare_only: prepare,
            dry_run,
            ..Options::default()
        },
        json: false,
        quiet: false,
        ready_file: None,
        detach: false,
        background: false,
    };
    let mut it = args[1..].iter();
    while let Some(arg) = it.next() {
        let mut value = |flag: &str| -> Result<String, String> {
            it.next()
                .cloned()
                .ok_or_else(|| format!("`{flag}` needs a value"))
        };
        match arg.as_str() {
            "--help" | "-h" => return Ok(Parsed::Help),
            "--accept-review" => invocation.options.accept_review = true,
            "--dry-run" => invocation.options.dry_run = true,
            "--json" => invocation.json = true,
            "--detach" => invocation.detach = true,
            "--detached" => invocation.background = true,
            "--quiet" | "-q" => invocation.quiet = true,
            "--build" => {
                let text = value("--build")?;
                match text.split_once('=') {
                    Some((id, label))
                        if !id.is_empty()
                            && id
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) =>
                    {
                        invocation
                            .options
                            .companion_builds
                            .insert(id.to_string(), label.to_string());
                    }
                    _ => invocation.options.build = Some(text),
                }
            }
            "--port" => {
                let text = value("--port")?;
                invocation.options.port =
                    Some(text.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| {
                        format!("`--port` needs a number from 1 to 65535, not `{text}`")
                    })?);
            }
            "--models-dir" => {
                invocation.options.models_dir = Some(PathBuf::from(value("--models-dir")?))
            }
            "--python" => invocation.options.python = Some(PathBuf::from(value("--python")?)),
            "--gpu" => invocation.options.gpus = Some(vendors_named(&value("--gpu")?)?),
            "--allow-program" => {
                let hash = value("--allow-program")?;
                if hash.len() < 12 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
                    return Err(format!(
                        "`--allow-program` needs the hash the question gave (twelve hexadecimal digits or more), not `{hash}`"
                    ));
                }
                invocation.options.confirmed.push(hash.to_ascii_lowercase());
            }
            "--ready-file" => invocation.ready_file = Some(PathBuf::from(value("--ready-file")?)),
            "--environment" => invocation
                .options
                .environment_files
                .push(PathBuf::from(value("--environment")?)),
            "--set" => invocation.options.sets.push(value("--set")?),
            "--env" => invocation.options.env_lines.push(value("--env")?),
            "--model-source" => invocation
                .options
                .model_sources
                .push(value("--model-source")?),
            "--model-file" => invocation.options.model_file = Some(value("--model-file")?),
            "--models-from" => invocation
                .options
                .models_from
                .push(PathBuf::from(value("--models-from")?)),
            "--offline" => invocation.options.offline = true,
            "--install-system-packages" => invocation.options.install_system_packages = true,
            "--skip-prerequisites" => invocation.options.skip_prerequisites = true,
            "--hf-token" => invocation.options.fetch.push(FetchWord {
                key: "huggingface_token".into(),
                value: Secret::new(value("--hf-token")?),
                origin: "--hf-token".into(),
            }),
            "--hf-endpoint" => invocation.options.fetch.push(FetchWord {
                key: "huggingface_endpoint".into(),
                value: Secret::new(value("--hf-endpoint")?),
                origin: "--hf-endpoint".into(),
            }),
            "--github-token" => invocation.options.fetch.push(FetchWord {
                key: "github_token".into(),
                value: Secret::new(value("--github-token")?),
                origin: "--github-token".into(),
            }),
            "--connections" => invocation.options.fetch.push(FetchWord {
                key: "connections".into(),
                value: Secret::new(value("--connections")?),
                origin: "--connections".into(),
            }),
            other if other.starts_with('-') => return Err(format!("`{other}` is not an option")),
            other if invocation.target.is_empty() => invocation.target = other.to_string(),
            other => {
                return Err(format!(
                    "one configuration at a time: `{other}` follows `{}`",
                    invocation.target
                ))
            }
        }
    }
    if invocation.target.is_empty() {
        return Err(format!(
            "`{first}` needs a configuration: an id, or the path of a file"
        ));
    }
    if invocation.detach && first != "up" {
        return Err(format!("`--detach` is for `up`: `{first}` does not stay"));
    }
    Ok(Parsed::Run(Box::new(invocation)))
}

fn parse_status(args: &[String]) -> Result<Parsed, String> {
    let mut json = false;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => return Ok(Parsed::Help),
            "--json" => json = true,
            other => return Err(format!("`{other}` is not an option of `status`")),
        }
    }
    Ok(Parsed::Status { json })
}

fn parse_models(args: &[String]) -> Result<Parsed, String> {
    let mut dirs = Vec::new();
    let mut json = false;
    let mut delete = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--help" | "-h" => return Ok(Parsed::Help),
            "--json" => json = true,
            "--models-dir" => dirs.push(PathBuf::from(
                it.next().ok_or("`--models-dir` needs a value")?,
            )),
            "--delete" => {
                let file = it
                    .next()
                    .ok_or("`--delete` needs the name of a model file")?;
                if delete.replace(file.clone()).is_some() {
                    return Err("one model at a time: `--delete` is given twice".into());
                }
            }
            other => return Err(format!("`{other}` is not an option of `models`")),
        }
    }
    Ok(Parsed::Models { dirs, json, delete })
}

fn parse_computer(args: &[String]) -> Result<Parsed, String> {
    let mut json = false;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => return Ok(Parsed::Help),
            "--json" => json = true,
            other => return Err(format!("`{other}` is not an option of `computer`")),
        }
    }
    Ok(Parsed::Computer { json })
}

fn parse_get(args: &[String]) -> Result<Parsed, String> {
    let mut file: Option<PathBuf> = None;
    let mut models_dir = None;
    let mut connections = None;
    let (mut json, mut detach, mut background) = (false, false, false);
    let (mut status, mut cancel, mut wait) = (false, false, true);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--help" | "-h" => return Ok(Parsed::Help),
            "--json" => json = true,
            "--detach" => detach = true,
            "--detached" => background = true,
            "--status" => status = true,
            "--cancel" => cancel = true,
            "--no-wait" => wait = false,
            "--models-dir" => {
                models_dir = Some(PathBuf::from(
                    it.next().ok_or("`--models-dir` needs a value")?,
                ))
            }
            "--connections" => {
                let text = it.next().ok_or("`--connections` needs a value")?;
                match text.trim().parse::<usize>() {
                    Ok(n) if (1..=32).contains(&n) => connections = Some(n),
                    _ => {
                        return Err(format!(
                            "`--connections {text}`: it is a number from 1 (one stream) to 32"
                        ))
                    }
                }
            }
            other if other.starts_with('-') => {
                return Err(format!("`{other}` is not an option of `get`"))
            }
            other if file.is_none() => file = Some(PathBuf::from(other)),
            other => return Err(format!("one file at a time: `{other}` follows the first")),
        }
    }
    if status && cancel {
        return Err("`get` takes `--status` or `--cancel`, not both".into());
    }
    if status || cancel {
        if let Some(file) = &file {
            return Err(format!(
                "`get --{}` takes no file, and `{}` was given",
                if status { "status" } else { "cancel" },
                file.display()
            ));
        }
        return Ok(if status {
            Parsed::GetStatus { json }
        } else {
            Parsed::GetCancel { wait }
        });
    }
    let Some(file) = file else {
        return Err("`get` needs the file that says what to download".into());
    };
    Ok(Parsed::Get(GetInvocation {
        file,
        models_dir,
        json,
        detach,
        background,
        connections,
    }))
}

fn parse_free(args: &[String]) -> Result<Parsed, String> {
    let mut ports = Vec::new();
    let mut json = false;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => return Ok(Parsed::Help),
            "--json" => json = true,
            other => ports.push(
                other
                    .parse::<u16>()
                    .ok()
                    .filter(|p| *p > 0)
                    .ok_or_else(|| {
                        format!("`free` takes ports, numbers from 1 to 65535, not `{other}`")
                    })?,
            ),
        }
    }
    if ports.is_empty() {
        return Err("`free` needs the ports to free".into());
    }
    Ok(Parsed::Free { ports, json })
}

fn parse_down(args: &[String]) -> Result<Parsed, String> {
    let mut wait = true;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => return Ok(Parsed::Help),
            "--no-wait" => wait = false,
            other => return Err(format!("`{other}` is not an option of `down`")),
        }
    }
    Ok(Parsed::Down { wait })
}

fn parse_init(args: &[String]) -> Result<Parsed, String> {
    let mut init = InitInvocation {
        target: String::new(),
        output: None,
        force: false,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--help" | "-h" => return Ok(Parsed::Help),
            "--force" => init.force = true,
            "-o" | "--output" => {
                init.output = Some(
                    it.next()
                        .cloned()
                        .ok_or_else(|| format!("`{arg}` needs a value"))?,
                )
            }
            other if other.starts_with('-') => {
                return Err(format!("`{other}` is not an option of `init`"))
            }
            other if init.target.is_empty() => init.target = other.to_string(),
            other => {
                return Err(format!(
                    "one configuration at a time: `{other}` follows `{}`",
                    init.target
                ))
            }
        }
    }
    if init.target.is_empty() {
        return Err("`init` needs a configuration: an id, or the path of a file".to_string());
    }
    Ok(Parsed::Init(init))
}

#[cfg(test)]
mod tests {
    use super::*;
    use quickai_runtime::gpu::GpuVendor;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    fn run(line: &str) -> Invocation {
        match parse(&words(line)) {
            Ok(Parsed::Run(invocation)) => *invocation,
            other => panic!("{line}: {other:?}"),
        }
    }

    #[test]
    fn p3_o30_the_words_and_their_options_are_read() {
        let up = run("up vision.toml --port 9000 --gpu nvidia,amd --accept-review --build b1 --json -q --ready-file /run/q.json");
        assert_eq!(up.target, "vision.toml");
        assert_eq!(up.options.port, Some(9000));
        assert_eq!(
            up.options.gpus,
            Some(vec![GpuVendor::Amd, GpuVendor::Nvidia])
        );
        assert!(up.options.accept_review && up.json && up.quiet);
        assert_eq!(up.options.build.as_deref(), Some("b1"));
        assert_eq!(up.ready_file, Some(PathBuf::from("/run/q.json")));
        assert!(!up.options.dry_run && !up.options.prepare_only);

        assert!(run("prepare x").options.prepare_only);
        assert!(run("check x").options.dry_run);
        assert!(run("up x --dry-run").options.dry_run);
        assert_eq!(run("up x --gpu none").options.gpus, Some(Vec::new()));
        assert_eq!(
            run("up x").options.gpus,
            None,
            "not said: the machine is asked"
        );
        assert_eq!(
            run("up x --allow-program ABCDEF012345 --allow-program 0123456789abcdef")
                .options
                .confirmed,
            ["abcdef012345", "0123456789abcdef"]
        );
        assert_eq!(parse(&words("--help")), Ok(Parsed::Help));
        assert_eq!(parse(&words("up --help")), Ok(Parsed::Help));
        assert_eq!(parse(&words("--version")), Ok(Parsed::Version));
    }

    #[test]
    fn a_run_in_the_background_is_started_asked_after_and_stopped() {
        let up = run("up vision.toml --detach");
        assert!(up.detach && !up.background);
        assert!(run("up vision.toml --detached --json").background);
        assert!(parse(&words("prepare x --detach"))
            .unwrap_err()
            .contains("is for `up`"));
        assert_eq!(
            parse(&words("status --json")),
            Ok(Parsed::Status { json: true })
        );
        assert_eq!(parse(&words("status")), Ok(Parsed::Status { json: false }));
        assert_eq!(parse(&words("down")), Ok(Parsed::Down { wait: true }));
        assert_eq!(
            parse(&words("down --no-wait")),
            Ok(Parsed::Down { wait: false })
        );
        assert!(parse(&words("down now")).unwrap_err().contains("`now`"));
        assert_eq!(
            parse(&words("free 11434 8080 --json")),
            Ok(Parsed::Free {
                ports: vec![11434, 8080],
                json: true
            })
        );
        assert!(parse(&words("free")).is_err());
        assert!(parse(&words("free http")).is_err());
    }

    /// C228: what the window of another computer asks: what this one has, a download, how it goes, its stop, and a
    /// delete.
    #[test]
    fn the_words_of_the_window_of_another_computer_are_read() {
        assert_eq!(
            parse(&words("computer --json")),
            Ok(Parsed::Computer { json: true })
        );
        assert!(parse(&words("computer now")).unwrap_err().contains("`now`"));
        assert_eq!(
            parse(&words(
                "get /h/.quickai/remote/get.json --detach --models-dir /data"
            )),
            Ok(Parsed::Get(GetInvocation {
                file: PathBuf::from("/h/.quickai/remote/get.json"),
                models_dir: Some(PathBuf::from("/data")),
                json: false,
                detach: true,
                background: false,
                connections: None,
            }))
        );
        match parse(&words("get g.json --detached --json")) {
            Ok(Parsed::Get(get)) => assert!(get.background && get.json && !get.detach),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            parse(&words("get --status --json")),
            Ok(Parsed::GetStatus { json: true })
        );
        assert_eq!(
            parse(&words("get --cancel --no-wait")),
            Ok(Parsed::GetCancel { wait: false })
        );
        assert!(parse(&words("get")).unwrap_err().contains("needs the file"));
        assert!(parse(&words("get --status --cancel")).is_err());
        assert!(parse(&words("get g.json --status")).is_err());
        assert!(parse(&words("get a.json b.json")).is_err());
        assert_eq!(
            parse(&words("models --delete m.gguf --models-dir /data --json")),
            Ok(Parsed::Models {
                dirs: vec![PathBuf::from("/data")],
                json: true,
                delete: Some("m.gguf".into()),
            })
        );
        assert!(parse(&words("models --delete")).is_err());
        assert!(parse(&words("models --delete a --delete b")).is_err());
    }

    /// Y60: the words that say what belongs to this computer and where the models come from are read, each as
    /// many times as it is given, in the order given; a login is a secret from the moment it is read.
    #[test]
    fn p3_y60_the_words_for_this_computer_and_for_where_models_come_from_are_read() {
        let up = run("up wan.toml --environment a.toml --environment b.toml --set comfyui.models_dir=/mnt/x --set comfyui.port=9000 --env WEBUI_NAME=Studio --env openwebui:ENABLE_SIGNUP=false --model-source v.safetensors=/srv/v.safetensors --model-source u.gguf=https://m.example/u.gguf --models-from /srv/a --models-from /srv/b --offline --hf-token hf_abc --hf-endpoint https://m.example --github-token ghp_abc --build openwebui=0.11.4 --build v0.39.0");
        assert_eq!(
            up.options.environment_files,
            [PathBuf::from("a.toml"), PathBuf::from("b.toml")]
        );
        assert_eq!(
            up.options.sets,
            ["comfyui.models_dir=/mnt/x", "comfyui.port=9000"]
        );
        assert_eq!(
            up.options.env_lines,
            ["WEBUI_NAME=Studio", "openwebui:ENABLE_SIGNUP=false"]
        );
        assert_eq!(
            up.options.model_sources,
            [
                "v.safetensors=/srv/v.safetensors",
                "u.gguf=https://m.example/u.gguf"
            ]
        );
        assert_eq!(
            up.options.models_from,
            [PathBuf::from("/srv/a"), PathBuf::from("/srv/b")]
        );
        assert!(up.options.offline);
        let given: Vec<(&str, &str)> = up
            .options
            .fetch
            .iter()
            .map(|w| (w.key.as_str(), w.origin.as_str()))
            .collect();
        assert_eq!(
            given,
            [
                ("huggingface_token", "--hf-token"),
                ("huggingface_endpoint", "--hf-endpoint"),
                ("github_token", "--github-token")
            ]
        );
        assert!(
            !format!("{:?}", up.options).contains("hf_abc")
                && !format!("{:?}", up).contains("ghp_abc"),
            "a login is not in what prints"
        );
        // the build of a program that goes with the engine, and the engine's own
        assert_eq!(up.options.build.as_deref(), Some("v0.39.0"));
        assert_eq!(
            up.options
                .companion_builds
                .get("openwebui")
                .map(String::as_str),
            Some("0.11.4")
        );
        // and none of it is there when it is not said
        let plain = run("up x");
        assert!(plain.options.environment_files.is_empty() && plain.options.sets.is_empty());
        assert!(plain.options.fetch.is_empty() && !plain.options.offline);

        // `init`
        assert_eq!(
            parse(&words("init wan.toml")),
            Ok(Parsed::Init(InitInvocation {
                target: "wan.toml".into(),
                output: None,
                force: false
            }))
        );
        assert_eq!(
            parse(&words("init wan -o /tmp/env.toml --force")),
            Ok(Parsed::Init(InitInvocation {
                target: "wan".into(),
                output: Some("/tmp/env.toml".into()),
                force: true
            }))
        );
        assert_eq!(
            parse(&words("init wan --output -")),
            Ok(Parsed::Init(InitInvocation {
                target: "wan".into(),
                output: Some("-".into()),
                force: false
            }))
        );
        assert_eq!(parse(&words("init --help")), Ok(Parsed::Help));
    }

    /// Y95: the two words about what the computer has to have are read, off unless said, and the usage says them
    /// and the code of their own.
    #[test]
    fn p3_y95_the_words_for_what_the_computer_has_to_have_are_read_and_in_the_usage() {
        let plain = run("up x");
        assert!(!plain.options.install_system_packages && !plain.options.skip_prerequisites);
        assert!(
            plain.options.machine.is_none(),
            "this computer is the one looked at"
        );
        let both = run("prepare x --install-system-packages --skip-prerequisites");
        assert!(both.options.install_system_packages && both.options.skip_prerequisites);
        assert!(
            run("check x --install-system-packages")
                .options
                .install_system_packages
        );
        for word in [
            "--install-system-packages",
            "--skip-prerequisites",
            "6 the computer lacks something",
            "apt-get, dnf, zypper, pacman, apk",
        ] {
            assert!(USAGE.contains(word), "{word} in the usage");
        }
        // a flag that is not one is still refused, and the new ones take no value
        assert!(parse(&words("up x --install-packages")).is_err());
        assert_eq!(
            parse(&words("up --install-system-packages")),
            Err("`up` needs a configuration: an id, or the path of a file".to_string())
        );
    }

    /// Y61: a mistake in the new words is named, and nothing is guessed.
    #[test]
    fn p3_y61_a_mistake_in_the_new_words_is_named() {
        let wrong = |line: &str| parse(&words(line)).expect_err(line);
        for flag in [
            "--environment",
            "--set",
            "--env",
            "--model-source",
            "--models-from",
            "--hf-token",
            "--hf-endpoint",
            "--github-token",
            "--connections",
            "--build",
        ] {
            assert!(
                wrong(&format!("up x {flag}")).contains("needs a value"),
                "{flag}"
            );
        }
        assert!(wrong("init").contains("needs a configuration"));
        assert!(wrong("init a b").contains("one configuration at a time"));
        assert!(wrong("init a --nonsense").contains("`--nonsense`"));
        assert!(wrong("init a -o").contains("needs a value"));
    }

    /// B37 (C238): `--connections` is read for a run as a word of fetching (checked where the others are), and for
    /// `get`, where a number that is not from 1 to 32 is refused at once; both are in the usage.
    #[test]
    fn p3_b37_the_connections_of_a_download_are_read_for_a_run_and_for_get() {
        let up = run("up x --connections 4");
        let given: Vec<(&str, &str, &str)> = up
            .options
            .fetch
            .iter()
            .map(|w| (w.key.as_str(), w.value.expose(), w.origin.as_str()))
            .collect();
        assert_eq!(given, [("connections", "4", "--connections")]);
        match parse(&words("get g.json --connections 4 --detach")) {
            Ok(Parsed::Get(get)) => assert_eq!((get.connections, get.detach), (Some(4), true)),
            other => panic!("{other:?}"),
        }
        match parse(&words("get g.json")) {
            Ok(Parsed::Get(get)) => assert_eq!(get.connections, None, "the default is not said"),
            other => panic!("{other:?}"),
        }
        for wrong in ["0", "33", "x", "-1"] {
            let said = parse(&words(&format!("get g.json --connections {wrong}"))).unwrap_err();
            assert!(
                said.contains("from 1 (one stream) to 32"),
                "{wrong}: {said}"
            );
        }
        assert!(parse(&words("get g.json --connections"))
            .unwrap_err()
            .contains("needs a value"));
        for word in [
            "--connections N",
            "get FILE [--models-dir DIR] [--connections N]",
        ] {
            assert!(USAGE.contains(word), "{word} in the usage");
        }
    }

    #[test]
    fn p3_o31_a_mistake_is_named_and_nothing_is_guessed() {
        let wrong = |line: &str| parse(&words(line)).expect_err(line);
        assert!(wrong("").contains("say what to do"));
        assert!(wrong("frobnicate x").contains("`frobnicate`"));
        assert!(wrong("up").contains("needs a configuration"));
        assert!(wrong("up a b").contains("one configuration at a time"));
        assert!(wrong("up a --nonsense").contains("`--nonsense`"));
        assert!(wrong("up a --port").contains("needs a value"));
        assert!(wrong("up a --port 99999").contains("1 to 65535"));
        assert!(wrong("up a --port 0").contains("1 to 65535"));
        assert!(wrong("up a --gpu nvidlia").contains("nvidlia"));
        assert!(wrong("up a --allow-program xyz").contains("hexadecimal"));
        assert!(wrong("up a --allow-program abc").contains("twelve"));
    }
}
