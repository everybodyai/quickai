//! The sites a look-up of GGUF repositories can ask, behind one set of words: which addresses it asks, how the answers
//! are read, where a file is fetched from, and what a link to one of its files says.

use super::huggingface::{self, Hit, ReadError, Repo};
use super::modelscope;

/// A site that keeps models in repositories (`owner/name`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Api {
    HuggingFace,
    ModelScope,
}

impl Api {
    /// The kind of place a configuration writes before the name of a repository (`huggingface:owner/name`).
    pub fn word(self) -> &'static str {
        match self {
            Api::HuggingFace => "huggingface",
            Api::ModelScope => "modelscope",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Api::HuggingFace => "Hugging Face",
            Api::ModelScope => "ModelScope",
        }
    }

    /// The root of the site, unless the document says another place.
    pub fn site(self) -> &'static str {
        match self {
            Api::HuggingFace => huggingface::SITE,
            Api::ModelScope => modelscope::SITE,
        }
    }

    /// The branch its files are fetched at.
    pub fn revision(self) -> &'static str {
        match self {
            Api::HuggingFace => "main",
            Api::ModelScope => "master",
        }
    }

    pub fn search_url(self, site: &str, query: Option<&str>, pipeline: Option<&str>) -> String {
        match self {
            Api::HuggingFace => huggingface::search_url_in(site, query, pipeline),
            Api::ModelScope => modelscope::search_url(site, query),
        }
    }

    pub fn parse_search(self, body: &str) -> Result<Vec<Hit>, ReadError> {
        match self {
            Api::HuggingFace => huggingface::parse_search(body),
            Api::ModelScope => modelscope::parse_search(body),
        }
    }

    pub fn repo_url(self, site: &str, id: &str) -> String {
        match self {
            Api::HuggingFace => huggingface::repo_url(site, id),
            Api::ModelScope => modelscope::repo_url(site, id),
        }
    }

    pub fn parse_repo(self, body: &str) -> Result<Repo, ReadError> {
        match self {
            Api::HuggingFace => huggingface::parse_repo(body),
            Api::ModelScope => modelscope::parse_repo(body),
        }
    }

    /// The search for what others made of the repository `id`, where the site can say.
    pub fn quantized_of_url(self, site: &str, id: &str) -> Option<String> {
        match self {
            Api::HuggingFace => Some(huggingface::quantized_of_url(site, id)),
            Api::ModelScope => None,
        }
    }

    pub fn file_url(self, site: &str, repo: &str, revision: &str, path: &str) -> String {
        match self {
            Api::HuggingFace => huggingface::file_url(site, repo, revision, path),
            Api::ModelScope => modelscope::file_url(site, repo, revision, path),
        }
    }

    /// The page of the site where a person looks for models themselves.
    pub fn page_url(self, site: &str, words: &str) -> String {
        match self {
            Api::HuggingFace => huggingface::page_url(site, words),
            Api::ModelScope => modelscope::page_url(site, words),
        }
    }
}

/// A repository a link names, and the file of it when the link is to one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linked {
    pub api: Api,
    pub repo: String,
    /// The path of the file in the repository.
    pub path: Option<String>,
}

/// What `link` names, when it is a page of Hugging Face or of ModelScope: a repository, or a file of one (its page or
/// its address). The site is told by the link's host, and `sites` adds the places the engine's document names (a test's
/// own server).
pub fn read_link(link: &str, sites: &[(Api, &str)]) -> Option<Linked> {
    let link = link.trim();
    let before_query = link.split(['?', '#']).next().unwrap_or(link);
    let (scheme, rest) = before_query.split_once("://")?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return None;
    }
    let (host, path) = rest.split_once('/')?;
    let host = host.to_ascii_lowercase();
    let api = match host.as_str() {
        "huggingface.co" | "www.huggingface.co" | "hf.co" => Api::HuggingFace,
        "modelscope.cn" | "www.modelscope.cn" | "modelscope.ai" | "www.modelscope.ai" => {
            Api::ModelScope
        }
        _ => {
            sites
                .iter()
                .find(|(_, site)| {
                    site.split_once("://")
                        .is_some_and(|(_, h)| h.trim_end_matches('/').eq_ignore_ascii_case(&host))
                })?
                .0
        }
    };
    let parts: Vec<String> = path
        .split('/')
        .filter(|p| !p.is_empty())
        .map(percent_decode)
        .collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let parts = match (api, parts.as_slice()) {
        (Api::ModelScope, ["models", rest @ ..]) => rest,
        (Api::ModelScope, _) => return None,
        (Api::HuggingFace, rest) => rest,
    };
    let [owner, name, tail @ ..] = parts else {
        return None;
    };
    let repo = format!("{owner}/{name}");
    if !huggingface::valid_repo_id(&repo) {
        return None;
    }
    let path = match tail {
        ["resolve" | "blob", _revision, rest @ ..] if !rest.is_empty() => Some(rest.join("/")),
        ["file", "view", _revision, rest @ ..] if !rest.is_empty() => Some(rest.join("/")),
        _ => None,
    }
    .filter(|p| huggingface::valid_file_path(p));
    Some(Linked { api, repo, path })
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| bytes.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linked(api: Api, path: Option<&str>) -> Option<Linked> {
        Some(Linked {
            api,
            repo: "o/r-GGUF".into(),
            path: path.map(str::to_string),
        })
    }

    #[test]
    fn a_link_of_either_site_names_its_repository_and_its_file() {
        let read = |l: &str| read_link(l, &[]);
        for (link, file) in [
            ("https://huggingface.co/o/r-GGUF", None),
            ("https://huggingface.co/o/r-GGUF/tree/main", None),
            (
                "https://huggingface.co/o/r-GGUF/blob/main/Q4/a%20b.gguf?download=true",
                Some("Q4/a b.gguf"),
            ),
            ("https://hf.co/o/r-GGUF/resolve/main/a.gguf", Some("a.gguf")),
        ] {
            assert_eq!(read(link), linked(Api::HuggingFace, file), "{link}");
        }
        for (link, file) in [
            ("https://www.modelscope.cn/models/o/r-GGUF/files", None),
            (
                "https://modelscope.cn/models/o/r-GGUF/file/view/master/a.gguf?status=2",
                Some("a.gguf"),
            ),
            (
                "https://www.modelscope.cn/models/o/r-GGUF/resolve/master/d/a.gguf",
                Some("d/a.gguf"),
            ),
        ] {
            assert_eq!(read(link), linked(Api::ModelScope, file), "{link}");
        }
        assert_eq!(read("https://example.org/o/r-GGUF"), None);
        assert_eq!(read("https://www.modelscope.cn/datasets/o/r-GGUF"), None);
        assert_eq!(
            read("https://huggingface.co/o/r-GGUF/blob/main/%2e%2e/a.gguf"),
            linked(Api::HuggingFace, None),
            "a path that climbs is no path"
        );
        assert_eq!(read("huggingface.co/o/r-GGUF"), None);
        let own = [(Api::ModelScope, "http://127.0.0.1:81")];
        assert_eq!(
            read_link("http://127.0.0.1:81/models/o/r-GGUF", &own),
            linked(Api::ModelScope, None)
        );
    }

    #[test]
    fn the_address_of_a_file_reads_back_as_it_was_written() {
        for api in [Api::HuggingFace, Api::ModelScope] {
            let url = api.file_url(api.site(), "o/r-GGUF", api.revision(), "Q4/a b+c.gguf");
            assert_eq!(read_link(&url, &[]), linked(api, Some("Q4/a b+c.gguf")));
        }
    }
}
