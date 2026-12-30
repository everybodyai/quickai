//! The pure half of `lookup.modelscope_gguf@1`: the addresses of ModelScope's API and the reading of what it answers.
//! ModelScope (modelscope.cn) has many of the repositories of Hugging Face under the same names. It is asked only while
//! the person has chosen it as the site their models come from (decision D4 of C238).
//!
//! As for Hugging Face, two kinds of request make a look-up: the search, and for each repository its files with their
//! sizes and SHA-256. What the site says is read as untrusted, with the same rules for a name and a path.

use serde_json::Value;

use super::candidate::RemoteFile;
use super::huggingface::{
    encode_path, percent_encode, search_words, valid_file_path, valid_repo_id, valid_sha256, Hit,
    ReadError, Repo, MAX_FILES, MAX_HITS,
};

/// Where the site is, unless the document says another place.
pub const SITE: &str = "https://www.modelscope.cn";

/// What one search is asked to return: the most the site gives at once.
const SEARCH_LIMIT: usize = 50;

fn root(site: &str) -> &str {
    site.trim().trim_end_matches('/')
}

/// `{site}/openapi/v1/models?search=…&sort=downloads&page_size=50`: the repositories whose names have the words, the most
/// downloaded first. The site has no filter for GGUF, so `GGUF` is one of the words.
pub fn search_url(site: &str, query: Option<&str>) -> String {
    let words = query.map(search_words).unwrap_or_default();
    let said = words.to_ascii_lowercase().contains("gguf");
    let words = match (words.is_empty(), said) {
        (true, _) => "GGUF".to_string(),
        (false, true) => words,
        (false, false) => format!("{words} GGUF"),
    };
    format!(
        "{}/openapi/v1/models?search={}&sort=downloads&page_size={SEARCH_LIMIT}",
        root(site),
        percent_encode(&words)
    )
}

/// The page of the site where a person looks for models themselves, with the words of `query` when there are some.
pub fn page_url(site: &str, query: &str) -> String {
    let words = search_words(query);
    let words = if words.is_empty() {
        "GGUF".to_string()
    } else {
        words
    };
    format!("{}/models?name={}", root(site), percent_encode(&words))
}

/// `{site}/api/v1/models/{id}/repo/files?Revision=master&Recursive=true`: the files of a repository with their sizes.
pub fn repo_url(site: &str, id: &str) -> String {
    format!(
        "{}/api/v1/models/{}/repo/files?Revision=master&Recursive=true",
        root(site),
        encode_path(id)
    )
}

/// `{site}/models/{repo}/resolve/{revision}/{path}`: where a file is fetched from.
pub fn file_url(site: &str, repo: &str, revision: &str, path: &str) -> String {
    format!(
        "{}/models/{}/resolve/{}/{}",
        root(site),
        encode_path(repo),
        encode_path(revision),
        encode_path(path)
    )
}

/// The repositories of a search answer, in the order given; an answer that has no list of them is `Unreadable`.
pub fn parse_search(body: &str) -> Result<Vec<Hit>, ReadError> {
    let value: Value = serde_json::from_str(body).map_err(|_| ReadError::Unreadable)?;
    let items = value
        .pointer("/data/models")
        .and_then(Value::as_array)
        .ok_or(ReadError::Unreadable)?;
    let mut seen = std::collections::BTreeSet::new();
    let count = |v: Option<&Value>| v.and_then(Value::as_u64).unwrap_or(0);
    Ok(items
        .iter()
        .filter_map(|item| {
            let id = item.get("id")?.as_str()?.to_string();
            if !valid_repo_id(&id) || !id.contains('/') || !seen.insert(id.clone()) {
                return None;
            }
            // the licence is said beside the tags; the line of a result takes it from them
            let mut tags = super::huggingface::clean_tags(item.get("tags"));
            if let Some(license) = item.get("license").and_then(Value::as_str) {
                let license = license.trim().to_lowercase();
                if !license.is_empty()
                    && license.len() <= 60
                    && !tags.iter().any(|t| t.starts_with("license:"))
                {
                    tags.push(format!("license:{license}"));
                }
            }
            Some(Hit {
                id,
                downloads: count(item.get("downloads")),
                likes: count(item.get("likes")),
                pipeline: item
                    .get("tasks")
                    .and_then(Value::as_array)
                    .and_then(|t| t.first())
                    .and_then(Value::as_str)
                    .map(str::to_lowercase)
                    .filter(|t| super::huggingface::valid_pipeline(t)),
                tags,
            })
        })
        .take(MAX_HITS)
        .collect())
}

/// The files of a repository from its answer; folders and files whose path is not one inside it are left out.
pub fn parse_repo(body: &str) -> Result<Repo, ReadError> {
    let value: Value = serde_json::from_str(body).map_err(|_| ReadError::Unreadable)?;
    let files = value
        .pointer("/Data/Files")
        .and_then(Value::as_array)
        .ok_or(ReadError::Unreadable)?;
    let files = files
        .iter()
        .filter(|f| f.get("Type").and_then(Value::as_str) != Some("tree"))
        .filter_map(|f| {
            let path = f.get("Path")?.as_str()?;
            if !valid_file_path(path) {
                return None;
            }
            let file = RemoteFile::new(path, f.get("Size").and_then(Value::as_u64));
            Some(
                match f
                    .get("Sha256")
                    .and_then(Value::as_str)
                    .filter(|h| valid_sha256(h))
                {
                    Some(hash) => file.with_sha256(hash),
                    None => file,
                },
            )
        })
        .take(MAX_FILES)
        .collect();
    Ok(Repo {
        files,
        gated: false,
        pipeline: None,
        tags: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_is_for_gguf_and_the_words() {
        assert_eq!(
            search_url("https://www.modelscope.cn/", None),
            "https://www.modelscope.cn/openapi/v1/models?search=GGUF&sort=downloads&page_size=50"
        );
        assert_eq!(
            search_url("https://www.modelscope.cn", Some("inkling  2 mini")),
            "https://www.modelscope.cn/openapi/v1/models?search=inkling%202%20mini%20GGUF&sort=downloads&page_size=50"
        );
        assert_eq!(
            page_url(SITE, "inkling"),
            "https://www.modelscope.cn/models?name=inkling"
        );
    }

    #[test]
    fn what_it_answers_is_read_and_what_is_not_a_repository_or_a_file_is_left_out() {
        let hits = parse_search(
            r#"{"success":true,"data":{"models":[
              {"id":"unsloth/Inkling-2-Mini-GGUF","downloads":136000,"likes":3,"license":"Apache-2.0","tasks":["text-generation"],"tags":["gguf"]},
              {"id":"../../etc","downloads":1},{"id":"bare"},7]}}"#,
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(
            (hits[0].downloads, hits[0].tags.as_slice()),
            (
                136_000,
                ["gguf".to_string(), "license:apache-2.0".to_string()].as_slice()
            )
        );
        let sha = "ab".repeat(32);
        let repo = parse_repo(&format!(
            r#"{{"Code":200,"Data":{{"Files":[
              {{"Path":"Q4","Type":"tree","Size":0}},
              {{"Path":"Q4/a.gguf","Type":"blob","Size":12,"Sha256":"{sha}"}},
              {{"Path":"../b.gguf","Type":"blob","Size":12}}]}}}}"#
        ))
        .unwrap();
        assert_eq!(
            repo.files,
            [RemoteFile::new("Q4/a.gguf", Some(12)).with_sha256(&sha)]
        );
        for bad in [
            "",
            "[]",
            "{}",
            r#"{"data":null}"#,
            r#"{"Data":{"Files":3}}"#,
        ] {
            assert_eq!(parse_search(bad), Err(ReadError::Unreadable), "{bad}");
            assert_eq!(parse_repo(bad), Err(ReadError::Unreadable), "{bad}");
        }
    }
}
