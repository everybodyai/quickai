//! A build of a model that a person found themselves and adds to an engine that has a list of its own (Strata): the
//! files of a repository of Hugging Face or ModelScope, or of their own computer, made into a configuration like those of
//! the list. What the engine's program said of the files (`[models.check]`) decides which of its models the build is run
//! as: the configuration takes that one's folder, the files that go beside it (a picture reader, a draft layer) and its
//! longest context.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::lookup::present::{part_of, safe_file_name, Download};
use crate::lookup::quant;
use crate::lookup::site::{read_link, Api};
use crate::profile::{Configuration, Fit, Meta, ModelPick, ModelSource, MAX_NAME_CHARS};
use crate::registry::engine::Check;
use crate::value::Value;

/// `[meta] added` of a build made of the person's own files.
pub const COMPUTER: &str = "computer";

/// One file of a build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildFile {
    /// Its path in the repository, or its name for a file of this computer.
    pub path: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
    /// Where it is fetched from; empty for a file of this computer.
    pub url: String,
    /// Where it is, for a file of this computer.
    pub local: Option<PathBuf>,
}

impl BuildFile {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

/// The files of one build, in the order of their parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Build {
    /// The repository it is of; `None` for files of this computer.
    pub from: Option<(Api, String)>,
    pub files: Vec<BuildFile>,
    /// The licence its repository says, when it does.
    pub license: Option<String>,
}

impl Build {
    /// The build a button of the look-up fetches. `None` for a download that is not of a repository of a site.
    pub fn of_download(download: &Download, sites: &[(Api, &str)]) -> Option<Build> {
        let mut from = None;
        let mut files = Vec::new();
        for piece in download.files.iter().filter(|p| p.kind.is_none()) {
            let linked = read_link(&piece.url, sites)?;
            from = Some((linked.api, linked.repo));
            files.push(BuildFile {
                path: linked.path?,
                size: piece.size,
                sha256: piece.sha256.clone(),
                url: piece.url.clone(),
                local: None,
            });
        }
        (!files.is_empty()).then_some(Build {
            from,
            files,
            license: None,
        })
    }

    /// Who made it: the owner of its repository.
    pub fn owner(&self) -> Option<&str> {
        self.from
            .as_ref()
            .and_then(|(_, repo)| repo.split_once('/'))
            .map(|(owner, _)| owner)
    }

    /// The model's name as its repository says it, without the packing: `Inkling 2 Mini` of `Inkling-2-Mini-GGUF`. Of files
    /// of this computer, the name of the first without its quantization.
    pub fn title(&self) -> String {
        let raw = match &self.from {
            Some((_, repo)) => repo.rsplit('/').next().unwrap_or(repo).to_string(),
            None => {
                let stem = self.stem();
                match quant::label(&stem)
                    .and_then(|q| stem.to_ascii_uppercase().rfind(&q).filter(|at| *at > 1))
                {
                    Some(at) => stem[..at].to_string(),
                    None => stem,
                }
            }
        };
        words_of(without_packing(&raw))
    }

    /// The name of its first file, without the number of its part and the ending.
    fn stem(&self) -> String {
        let name = self.files.first().map_or("", BuildFile::name);
        let whole = part_of(name).map_or_else(|| name.to_string(), |(whole, _, _)| whole);
        match whole.len().checked_sub(5) {
            Some(at) if whole.is_char_boundary(at) && whole[at..].eq_ignore_ascii_case(".gguf") => {
                whole[..at].to_string()
            }
            _ => whole,
        }
    }

    /// Which build of the model it is: what its file's name says besides the model's (`AD-IQ3_XXS`), else its quantization.
    pub fn label(&self) -> String {
        let stem = self.stem();
        if let Some((_, repo)) = &self.from {
            let base = without_packing(repo.rsplit('/').next().unwrap_or(repo));
            let rest = stem
                .get(..base.len())
                .filter(|head| head.eq_ignore_ascii_case(base))
                .map(|_| stem[base.len()..].trim_start_matches(['-', '_', '.']));
            if let Some(rest) = rest.filter(|r| !r.is_empty()) {
                return rest.to_string();
            }
        }
        quant::label(&stem).unwrap_or(stem)
    }

    /// What the list calls it: `Inkling 2 Mini · AD-IQ3_XXS`, no longer than a configuration's name may be.
    pub fn name(&self) -> String {
        let (title, label) = (self.title(), self.label());
        let label: String = label.chars().take(MAX_NAME_CHARS / 2).collect();
        let room = MAX_NAME_CHARS - label.chars().count() - 3;
        let title = if title.chars().count() > room {
            let cut: String = title.chars().take(room - 1).collect();
            format!("{}…", cut.trim_end())
        } else {
            title
        };
        format!("{title} · {label}")
    }

    /// The name a file of it is kept under: its owner first, so that it never takes the place of a file of the list with
    /// the same name. A part keeps its number, by which the engine finds the others.
    pub fn stored_name(&self, file: &BuildFile) -> String {
        safe_file_name(&format!(
            "{}--{}",
            self.owner().unwrap_or("own"),
            safe_file_name(file.name())
        ))
    }

    /// The bytes of all its files, when every one is known.
    pub fn total(&self) -> Option<u64> {
        self.files.iter().map(|f| f.size).sum()
    }
}

fn without_packing(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    ["-gguf", "_gguf", ".gguf", "-i1"]
        .iter()
        .find(|end| lower.ends_with(*end) && lower.len() > end.len())
        .map_or(name, |end| without_packing(&name[..name.len() - end.len()]))
}

fn words_of(name: &str) -> String {
    name.split(['-', '_', ' '])
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The configuration of the engine's own list that has the files of the build, when one has: the same first file of the
/// same repository.
pub fn in_list<'a>(build: &Build, list: &'a [Configuration]) -> Option<&'a Configuration> {
    let (api, repo) = build.from.as_ref()?;
    let first = build.files.first()?;
    // ModelScope has the repositories of Hugging Face under the same names, and the list names those
    let same_bytes = |pick: &ModelPick| match (&pick.sha256, &first.sha256) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        _ => *api == Api::HuggingFace,
    };
    let from = format!("huggingface:{repo}");
    list.iter().find(|c| {
        c.models.iter().any(|pick| {
            let path = pick.path.as_deref().unwrap_or_else(|| pick.source.label());
            pick.from.as_deref() == Some(from.as_str()) && path == first.path && same_bytes(pick)
        })
    })
}

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// The size of the weights of a configuration: its main file and the other parts of it.
fn weights_of(configuration: &Configuration) -> u64 {
    configuration
        .models
        .iter()
        .filter(|m| m.role == "main" || m.role == "part")
        .filter_map(|m| m.size)
        .sum()
}

/// The memory the build takes, told from the build of the list nearest to it in size: that one's, and the difference of
/// their sizes where most of the model is kept. An estimate, which the note says.
fn fit_of(size: u64, family: &[&Configuration]) -> Option<Fit> {
    let near = family
        .iter()
        .filter(|c| c.meta.fit.is_some())
        .min_by_key(|c| weights_of(c).abs_diff(size))?;
    let mut fit = near.meta.fit?;
    let more = (size as f64 - weights_of(near) as f64) / GIB;
    let tenth = |gb: f64| (gb.max(1.0) * 10.0).round() / 10.0;
    if fit.memory_gb > fit.card_gb {
        fit.memory_gb = tenth(fit.memory_gb + more);
    } else {
        fit.card_gb = tenth(fit.card_gb + more);
    }
    Some(fit)
}

/// The configuration of `build` for `engine`, from what its program said of the files (`said`: the fields of
/// `check.take` with their values) and the engine's own `list`. `None` when the list has nothing of the model the program
/// named, so that nothing is known of the folder and the files that go with it.
pub fn configuration(
    engine: &str,
    engine_name: &str,
    check: &Check,
    list: &[Configuration],
    build: &Build,
    said: &[(String, String)],
) -> Option<Configuration> {
    let value = |c: &Configuration, field: &str| -> Option<String> {
        c.values
            .get(&format!("{engine}.{field}"))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    // the one the program named, else another build of the same model
    let (first_field, first_value) = said.first()?;
    let family: Vec<&Configuration> = list
        .iter()
        .filter(|c| value(c, first_field).as_ref() == Some(first_value))
        .collect();
    let base = family
        .iter()
        .find(|c| {
            said.iter()
                .all(|(field, wanted)| value(c, field).as_ref() == Some(wanted))
        })
        .or(family.first())?;
    let into = base
        .models
        .iter()
        .find(|m| m.role == "main")
        .and_then(|m| m.into.clone());
    let parts = build.files.len();
    let mut models: Vec<ModelPick> = build
        .files
        .iter()
        .enumerate()
        .map(|(n, file)| {
            let stored = build.stored_name(file);
            let hub = build
                .from
                .as_ref()
                .filter(|(api, _)| *api == Api::HuggingFace);
            ModelPick {
                role: if n == 0 { "main" } else { "part" }.to_string(),
                name: Some(if parts > 1 {
                    format!(
                        "{} {}, part {} of {parts}",
                        build.title(),
                        build.label(),
                        n + 1
                    )
                } else {
                    format!("{} {}", build.title(), build.label())
                }),
                size: file.size,
                sha256: file.sha256.clone(),
                from: hub.map(|(api, repo)| format!("{}:{repo}", api.word())),
                path: hub.map(|_| file.path.clone()).filter(|p| *p != stored),
                revision: None,
                // another site's file is named by its address
                url: (hub.is_none() && !file.url.is_empty()).then(|| file.url.clone()),
                into: into.clone(),
                source: ModelSource::File { name: stored },
            }
        })
        .collect();
    models.extend(
        base.models
            .iter()
            .filter(|m| m.role != "main" && m.role != "part")
            .cloned(),
    );
    let first = models.first()?.source.label().to_string();
    let file = into.map_or(first.clone(), |into| format!("{into}/{first}"));

    // what the base says of how it runs (its longest context), then what is the build's own
    let mut values: BTreeMap<String, Value> = base.values.clone();
    for (field, text) in said {
        values.insert(format!("{engine}.{field}"), Value::from(text.clone()));
    }
    let own_name = match build.owner() {
        Some(owner) => format!("{} {} ({owner})", build.title(), build.label()),
        None => format!("{} {}", build.title(), build.label()),
    };
    values.insert(format!("{engine}.{}", check.file), Value::from(file));
    values.insert(format!("{engine}.{}", check.name), Value::from(own_name));

    let run_as = said
        .iter()
        .map(|(_, v)| v.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let source = match &build.from {
        Some((api, repo)) => format!("{repo}, found on {}", api.name()),
        None => "Files of this computer".to_string(),
    };
    let license = build
        .license
        .as_ref()
        .map_or(String::new(), |l| format!(" Licence: {l}."));
    Some(Configuration {
        name: build.name(),
        engine: engine.to_string(),
        meta: Meta {
            note: Some(format!(
                "{source}, added by you. {engine_name} says its files have the layout of {run_as} and runs it as that; it has \
                 not tested this build, so check a few answers before you rely on them. The memory it needs is an estimate, \
                 from the build of the list nearest to it in size.{license}"
            )),
            added: Some(match &build.from {
                Some((api, repo)) => format!("{}:{repo}", api.word()),
                None => COMPUTER.to_string(),
            }),
            fit: build.total().and_then(|size| fit_of(size, &family)),
            ..Meta::default()
        },
        models,
        values,
        ..Configuration::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(api: Api, repo: &str, files: &[&str]) -> Build {
        Build {
            from: Some((api, repo.into())),
            files: files
                .iter()
                .map(|f| BuildFile {
                    path: f.to_string(),
                    size: Some(1 << 30),
                    sha256: Some("ab".repeat(32)),
                    url: api.file_url(api.site(), repo, api.revision(), f),
                    local: None,
                })
                .collect(),
            license: None,
        }
    }

    #[test]
    fn a_build_is_called_by_its_model_and_what_its_file_says_besides() {
        for (repo, file, name) in [
            (
                "AtomicChat/Inkling-2-Mini-GGUF",
                "Inkling-2-Mini-AD-IQ3_XXS.gguf",
                "Inkling 2 Mini · AD-IQ3_XXS",
            ),
            (
                "x/Qwen3.6-35B-A3B-Uncensored-GGUF",
                "Qwen3.6-35B-A3B-Uncensored-Q4_K_M.gguf",
                "Qwen3.6 35B A3B Uncensored · Q4_K_M",
            ),
            (
                "x/Flash-i1-GGUF",
                "Q2/other-name.IQ2_XS-00001-of-00002.gguf",
                "Flash · IQ2_XS",
            ),
        ] {
            assert_eq!(build(Api::HuggingFace, repo, &[file]).name(), name);
        }
        let long = build(
            Api::HuggingFace,
            &format!("x/{}-GGUF", "Very-Long-Name".repeat(8)),
            &["m-Q4_K_M.gguf"],
        )
        .name();
        assert_eq!(long.chars().count(), MAX_NAME_CHARS);
        assert!(long.ends_with("… · Q4_K_M"), "{long}");
        let own = Build {
            from: None,
            files: vec![BuildFile {
                path: "My-Tune-Q5_K_M.gguf".into(),
                size: None,
                sha256: None,
                url: String::new(),
                local: Some("/x/My-Tune-Q5_K_M.gguf".into()),
            }],
            license: None,
        };
        assert_eq!(own.name(), "My Tune · Q5_K_M");
        assert_eq!(own.stored_name(&own.files[0]), "own--My-Tune-Q5_K_M.gguf");
    }
}
