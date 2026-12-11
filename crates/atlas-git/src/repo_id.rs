//! The repo id of SDD 5.1 and the credential-free form of the origin URL.

use std::path::Path;

use crate::RepoInfo;

/// Remove user names, passwords and tokens from a remote URL. Plain paths
/// are returned unchanged.
pub(crate) fn strip_credentials(url: &str) -> String {
    let url = url.trim();
    if let Some((scheme, rest)) = url.split_once("://") {
        let (authority, tail) = match rest.find(['/', '?', '#']) {
            Some(i) => rest.split_at(i),
            None => (rest, ""),
        };
        let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        return format!("{scheme}://{host}{tail}");
    }
    if let Some((host, path)) = scp_parts(url) {
        return format!("{host}:{path}");
    }
    url.to_string()
}

/// `[user@]host:path` (scp-like) split into host (no user) and path.
fn scp_parts(url: &str) -> Option<(&str, &str)> {
    // Userinfo (which may itself contain ':') ends at the last '@' before
    // the first '/'; the host then runs to the next ':'.
    let head_end = url.find('/').unwrap_or(url.len());
    let user_end = url[..head_end].rfind('@').map_or(0, |i| i + 1);
    let (host, path) = url[user_end..].split_once(':')?;
    if host.contains(['/', '\\']) || (user_end == 0 && host.len() < 2) {
        return None; // a local path, or a Windows drive letter
    }
    (!host.is_empty()).then_some((host, path))
}

/// `host/path` from a remote URL, without port, user, `.git` or slashes at
/// the ends; `None` for a local path or anything without a host.
fn host_and_path(url: &str) -> Option<String> {
    let (host, path) = if let Some((scheme, rest)) = url.trim().split_once("://") {
        if scheme.eq_ignore_ascii_case("file") {
            return None;
        }
        let (authority, tail) = match rest.find('/') {
            Some(i) => rest.split_at(i),
            None => (rest, ""),
        };
        let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
        let host = match host.strip_prefix('[') {
            // IPv6 literal: keep the brackets, drop the port
            Some(inner) => &host[..inner.find(']').map_or(host.len(), |i| i + 2)],
            None => host.split(':').next().unwrap_or(host),
        };
        (host.to_string(), tail.to_string())
    } else {
        let (h, p) = scp_parts(url.trim())?;
        (h.to_string(), p.to_string())
    };
    let path = path.split(['?', '#']).next().unwrap_or("");
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path).trim_matches('/');
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some(format!("{}/{}", host.to_ascii_lowercase(), path))
}

/// The repo id: the configured id, else host and path of the `origin`
/// remote, else the folder name (SDD 5.1).
pub fn repo_id(config_id: Option<&str>, info: Option<&RepoInfo>, root: &Path) -> String {
    if let Some(id) = config_id.map(str::trim).filter(|s| !s.is_empty()) {
        return id.to_string();
    }
    if let Some(id) = info
        .and_then(|i| i.origin.as_deref())
        .and_then(host_and_path)
    {
        return id;
    }
    let name = root
        .file_name()
        .map(|n| n.to_owned())
        .or_else(|| root.canonicalize().ok()?.file_name().map(|n| n.to_owned()))
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty());
    name.unwrap_or_else(|| "repository".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(origin: Option<&str>) -> RepoInfo {
        RepoInfo {
            origin: origin.map(str::to_string),
            ..RepoInfo::default()
        }
    }

    #[test]
    fn url_forms() {
        let table = [
            ("https://github.com/a/b.git", "github.com/a/b"),
            ("https://github.com/a/b", "github.com/a/b"),
            ("https://github.com/a/b/", "github.com/a/b"),
            ("ssh://git@github.com/a/b", "github.com/a/b"),
            ("ssh://git@github.com:2222/a/b.git", "github.com/a/b"),
            ("git@github.com:a/b.git", "github.com/a/b"),
            ("github.com:a/b", "github.com/a/b"),
            (
                "https://user:ghp_SECRET@Example.COM/a/b.git",
                "example.com/a/b",
            ),
            ("https://ghp_SECRET@example.com/a/b.git", "example.com/a/b"),
            ("git://example.com/a/b.git", "example.com/a/b"),
            ("https://gitlab.com/g/s/p.git", "gitlab.com/g/s/p"),
            ("ghp_SECRET@github.com:a/b.git", "github.com/a/b"),
            ("u:SECRET@host.com:a/b", "host.com/a/b"),
            ("ssh://git@[::1]:2222/a/b", "[::1]/a/b"),
        ];
        for (url, want) in table {
            let stripped = strip_credentials(url);
            assert_eq!(
                repo_id(None, Some(&info(Some(&stripped))), Path::new("/x/folder")),
                want,
                "{url}"
            );
            assert_eq!(
                repo_id(None, Some(&info(Some(url))), Path::new("/x/folder")),
                want,
                "{url}"
            );
            assert!(!stripped.contains("SECRET"), "{url}");
            assert!(!stripped.contains("git@"), "{url}");
        }
    }

    #[test]
    fn fallbacks() {
        let root = Path::new("/work/my-project");
        assert_eq!(repo_id(Some("mine"), None, root), "mine");
        assert_eq!(repo_id(Some(" "), None, root), "my-project");
        assert_eq!(repo_id(None, None, root), "my-project");
        assert_eq!(repo_id(None, Some(&info(None)), root), "my-project");
        for local in [
            "/srv/git/a.git",
            "../a",
            "file:///srv/a.git",
            r"C:\repos\a",
            "",
        ] {
            assert_eq!(
                repo_id(None, Some(&info(Some(local))), root),
                "my-project",
                "{local}"
            );
        }
        assert_eq!(
            repo_id(Some("mine"), Some(&info(Some("https://h/a/b"))), root),
            "mine"
        );
    }

    #[test]
    fn strip_keeps_plain_paths() {
        assert_eq!(strip_credentials("/srv/a.git"), "/srv/a.git");
        assert_eq!(strip_credentials("C:\\r\\a"), "C:\\r\\a");
        assert_eq!(
            strip_credentials("https://u:p@h:8080/a?x=1"),
            "https://h:8080/a?x=1"
        );
        assert_eq!(strip_credentials("git@h:a/b.git"), "h:a/b.git");
    }
}
