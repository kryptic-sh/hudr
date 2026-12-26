//! Zero-fork Git metadata reader.
//!
//! Resolves the active branch, detached HEAD SHA or tag, linked worktree name,
//! and optional repository operation state directly from `.git` files on disk
//! without spawning `git`.

use std::fs::{
    self,
    File,
};
use std::io::{
    BufRead,
    BufReader,
    Read,
};
use std::path::{
    Component,
    Path,
    PathBuf,
};

use serde::{
    Deserialize,
    Serialize,
};

use crate::format::sanitize_text;

const MAX_WALK_DEPTH: usize = 64;
const META_FILE_MAX_BYTES: u64 = 4096;
const PACKED_REFS_MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_TAG_WALK_DEPTH: usize = 8;

/// How detached `HEAD` commits are represented: the `segments.git.detached` key.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DetachedMode {
    /// Show the 7-character short commit SHA.
    #[default]
    Sha,
    /// Show a matching tag name when available, falling back to 7-char SHA.
    TagOrSha,
    /// Omit the git segment when `HEAD` is detached.
    Hide,
}

/// Options governing zero-fork Git inspection.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct GitOptions {
    pub detached: DetachedMode,
    /// Look for an operation in progress; without it [`GitInfo::state`] is
    /// `None`.
    pub show_state: bool,
}

/// In-progress multi-step Git repository operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoState {
    Rebase,
    Merge,
    CherryPick,
    Revert,
    Bisect,
}

impl RepoState {
    /// The operation as the `git` segment shows it, such as `CHERRY-PICK`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rebase => "REBASE",
            Self::Merge => "MERGE",
            Self::CherryPick => "CHERRY-PICK",
            Self::Revert => "REVERT",
            Self::Bisect => "BISECT",
        }
    }
}

/// Resolved Git `HEAD` target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitHead {
    /// The branch's name, without `refs/heads/`.
    Branch(String),
    /// A ref that is not a branch, without `refs/` or `refs/tags/`.
    Ref(String),
    Detached {
        short_sha: String,
        /// A tag of that commit, looked for only with
        /// [`DetachedMode::TagOrSha`].
        tag: Option<String>,
    },
}

/// Git metadata resolved from disk for a working directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitInfo {
    pub head: GitHead,
    /// Name of the linked worktree; `None` in the main one.
    pub worktree: Option<String>,
    /// `None` with no operation in progress, or where
    /// [`GitOptions::show_state`] is off.
    pub state: Option<RepoState>,
}

struct GitDirs {
    gitdir: PathBuf,
    commondir: PathBuf,
    worktree: Option<String>,
}

/// Resolve Git metadata starting from `cwd` and walking up ancestor
/// directories without spawning any subprocess.
///
/// Nothing that cannot be read is reported: the status bar shows what it can.
pub fn resolve(cwd: &Path, options: GitOptions) -> Option<GitInfo> {
    let dirs = locate_git_dirs(cwd)?;
    let head_raw = read_small_text(&dirs.gitdir.join("HEAD"), META_FILE_MAX_BYTES)?;
    let head = parse_head(&head_raw, &dirs.commondir, options.detached)?;
    let state = if options.show_state {
        detect_repo_state(&dirs.gitdir)
    } else {
        None
    };

    Some(GitInfo {
        head,
        worktree: dirs.worktree,
        state,
    })
}

fn locate_git_dirs(start: &Path) -> Option<GitDirs> {
    let mut current = Some(start);
    let mut depth = 0usize;

    while let Some(dir) = current {
        if depth >= MAX_WALK_DEPTH {
            break;
        }
        depth += 1;

        let dot_git = dir.join(".git");
        let Ok(meta) = fs::metadata(&dot_git) else {
            current = dir.parent();
            continue;
        };

        if meta.is_dir() {
            let gitdir = normalize_lexical(&dot_git);
            return Some(GitDirs {
                commondir: gitdir.clone(),
                gitdir,
                worktree: None,
            });
        }

        if meta.is_file() {
            return read_git_file(&dot_git, dir);
        }

        current = dir.parent();
    }

    None
}

/// Follow a `.git` file in `dir`, as a linked worktree or a submodule has.
fn read_git_file(dot_git: &Path, dir: &Path) -> Option<GitDirs> {
    let content = read_small_text(dot_git, META_FILE_MAX_BYTES)?;
    let raw_gitdir = content.trim().strip_prefix("gitdir:")?.trim();
    if raw_gitdir.is_empty() {
        return None;
    }
    let gitdir_path = Path::new(raw_gitdir);
    let joined = if gitdir_path.is_absolute() {
        gitdir_path.to_path_buf()
    } else {
        dir.join(gitdir_path)
    };
    let gitdir = normalize_lexical(&joined);
    if !gitdir.is_dir() {
        return None;
    }

    let commondir = read_commondir(&gitdir);
    let worktree = infer_worktree_name(&gitdir, &commondir);
    Some(GitDirs {
        gitdir,
        commondir,
        worktree,
    })
}

/// The directory `gitdir`'s `commondir` file names, or `gitdir` itself.
fn read_commondir(gitdir: &Path) -> PathBuf {
    match read_small_text(&gitdir.join("commondir"), META_FILE_MAX_BYTES) {
        Some(raw_common) => {
            let trimmed = raw_common.trim();
            if trimmed.is_empty() {
                gitdir.to_path_buf()
            } else {
                let cp = Path::new(trimmed);
                let resolved = if cp.is_absolute() {
                    cp.to_path_buf()
                } else {
                    gitdir.join(cp)
                };
                let norm = normalize_lexical(&resolved);
                if norm.is_dir() {
                    norm
                } else {
                    gitdir.to_path_buf()
                }
            }
        }
        None => gitdir.to_path_buf(),
    }
}

fn infer_worktree_name(gitdir: &Path, commondir: &Path) -> Option<String> {
    let worktrees_root = commondir.join("worktrees");
    let rel = gitdir.strip_prefix(&worktrees_root).ok()?;
    let mut comps = rel.components();
    let name = match comps.next()? {
        Component::Normal(os) => os.to_string_lossy(),
        _ => return None,
    };
    if comps.next().is_some() {
        return None;
    }
    let clean = sanitize_text(&name);
    if clean.is_empty() {
        None
    } else {
        Some(clean.into_owned())
    }
}

/// Collapse `.` and `..` components purely lexically without touching disk.
pub(crate) fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !matches!(out.components().next_back(), Some(Component::RootDir)) {
                    out.push(comp);
                }
            }
            other => out.push(other),
        }
    }
    if out.as_os_str().is_empty() && !path.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

fn parse_head(head_raw: &str, commondir: &Path, detached_mode: DetachedMode) -> Option<GitHead> {
    let head = head_raw.trim();
    if head.is_empty() {
        return None;
    }

    if let Some(target) = head.strip_prefix("ref:") {
        let ref_name = target.trim();
        // Git 2.45+ reftable repositories write `ref: refs/heads/.invalid` as a
        // placeholder stub in HEAD; do not render `.invalid` as a branch name.
        if ref_name == "refs/heads/.invalid" || ref_name.is_empty() {
            return None;
        }
        if let Some(branch) = ref_name.strip_prefix("refs/heads/") {
            let clean = sanitize_text(branch);
            if clean.is_empty() {
                return None;
            }
            return Some(GitHead::Branch(clean.into_owned()));
        }
        let short = ref_name
            .strip_prefix("refs/tags/")
            .or_else(|| ref_name.strip_prefix("refs/"))
            .unwrap_or(ref_name);
        let clean = sanitize_text(short);
        if clean.is_empty() {
            return None;
        }
        return Some(GitHead::Ref(clean.into_owned()));
    }

    if !is_hex_oid(head) {
        return None;
    }

    match detached_mode {
        DetachedMode::Hide => None,
        DetachedMode::Sha => Some(GitHead::Detached {
            short_sha: head[..7].to_string(),
            tag: None,
        }),
        DetachedMode::TagOrSha => {
            let tag = find_tag_for_oid(commondir, head);
            Some(GitHead::Detached {
                short_sha: head[..7].to_string(),
                tag,
            })
        }
    }
}

fn is_hex_oid(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn find_tag_for_oid(commondir: &Path, target_oid: &str) -> Option<String> {
    let tags_dir = commondir.join("refs").join("tags");
    let raw = if tags_dir.is_dir() {
        find_loose_tag(&tags_dir, &tags_dir, target_oid, 0)
    } else {
        None
    }
    .or_else(|| find_packed_tag(&commondir.join("packed-refs"), target_oid))?;

    let clean = sanitize_text(&raw);
    if clean.is_empty() {
        None
    } else {
        Some(clean.into_owned())
    }
}

fn find_loose_tag(root: &Path, dir: &Path, target_oid: &str, depth: usize) -> Option<String> {
    if depth >= MAX_TAG_WALK_DEPTH {
        return None;
    }
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            if let Some(found) = find_loose_tag(root, &path, target_oid, depth + 1) {
                return Some(found);
            }
        } else if ft.is_file()
            && let Some(content) = read_small_text(&path, META_FILE_MAX_BYTES)
            && content.trim().eq_ignore_ascii_case(target_oid)
            && let Ok(rel) = path.strip_prefix(root)
        {
            return Some(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    None
}

/// A tag whose name is not UTF-8 is skipped.
fn find_packed_tag(packed_refs: &Path, target_oid: &str) -> Option<String> {
    let file = File::open(packed_refs).ok()?;
    let target_bytes = target_oid.as_bytes();
    let mut reader = BufReader::with_capacity(64 * 1024, file.take(PACKED_REFS_MAX_BYTES));
    let mut line = Vec::with_capacity(128);
    let mut last_tag_buf: Vec<u8> = Vec::with_capacity(64);
    let mut has_last_tag = false;

    loop {
        line.clear();
        let n = reader.read_until(b'\n', &mut line).ok()?;
        if n == 0 {
            break;
        }
        while matches!(line.last(), Some(b'\n' | b'\r')) {
            line.pop();
        }
        if line.is_empty() || line[0] == b'#' {
            has_last_tag = false;
            continue;
        }
        // Peeled OID for an annotated tag directly preceding this line.
        if line[0] == b'^' {
            if has_last_tag
                && line[1..].trim_ascii().eq_ignore_ascii_case(target_bytes)
                && let Ok(tag_name) = std::str::from_utf8(&last_tag_buf)
            {
                return Some(tag_name.to_string());
            }
            has_last_tag = false;
            continue;
        }

        let Some(space_idx) = line.iter().position(|&b| b == b' ') else {
            has_last_tag = false;
            continue;
        };
        let oid_bytes = &line[..space_idx];
        let ref_bytes = &line[space_idx + 1..];

        let Some(tag_bytes) = ref_bytes.strip_prefix(b"refs/tags/") else {
            has_last_tag = false;
            continue;
        };

        if oid_bytes.eq_ignore_ascii_case(target_bytes) {
            if let Ok(tag_name) = std::str::from_utf8(tag_bytes) {
                return Some(tag_name.to_string());
            }
            has_last_tag = false;
            continue;
        }
        last_tag_buf.clear();
        last_tag_buf.extend_from_slice(tag_bytes);
        has_last_tag = true;
    }

    None
}

fn detect_repo_state(gitdir: &Path) -> Option<RepoState> {
    if gitdir.join("rebase-merge").exists() || gitdir.join("rebase-apply").exists() {
        Some(RepoState::Rebase)
    } else if gitdir.join("MERGE_HEAD").exists() {
        Some(RepoState::Merge)
    } else if gitdir.join("CHERRY_PICK_HEAD").exists() {
        Some(RepoState::CherryPick)
    } else if gitdir.join("REVERT_HEAD").exists() {
        Some(RepoState::Revert)
    } else if gitdir.join("BISECT_LOG").exists() {
        Some(RepoState::Bisect)
    } else {
        None
    }
}

fn read_small_text(path: &Path, max_bytes: u64) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(max_bytes).read_to_end(&mut buf).ok()?;
    String::from_utf8(buf).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_OID: &str = "0123456789abcdef0123456789abcdef01234567";
    const ANNOTATED_TAG_OID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn resolves_standard_branch_from_nested_subdir_with_crlf() {
        let tmp = tempfile::tempdir().unwrap();
        let gitdir = tmp.path().join(".git");
        let nested = tmp.path().join("src").join("nested");
        fs::create_dir_all(&gitdir).unwrap();
        fs::create_dir_all(&nested).unwrap();
        fs::write(gitdir.join("HEAD"), "ref: refs/heads/feat/zero-fork\r\n").unwrap();

        let info = resolve(&nested, GitOptions::default()).unwrap();
        assert_eq!(info.head, GitHead::Branch("feat/zero-fork".to_string()));
        assert_eq!(info.worktree, None);
        assert_eq!(info.state, None);
    }

    #[test]
    fn ignores_reftable_invalid_head_stub() {
        let tmp = tempfile::tempdir().unwrap();
        let gitdir = tmp.path().join(".git");
        fs::create_dir_all(&gitdir).unwrap();
        fs::write(gitdir.join("HEAD"), "ref: refs/heads/.invalid\n").unwrap();

        assert_eq!(resolve(tmp.path(), GitOptions::default()), None);
    }

    #[test]
    fn resolves_linked_worktree_with_relative_commondir_and_worktree_name() {
        let tmp = tempfile::tempdir().unwrap();
        let main_git = tmp.path().join("repo").join(".git");
        let wt_gitdir = main_git.join("worktrees").join("feature-wt");
        let wt_checkout = tmp.path().join("feature-wt");
        fs::create_dir_all(&wt_gitdir).unwrap();
        fs::create_dir_all(&wt_checkout).unwrap();

        fs::write(
            wt_checkout.join(".git"),
            "gitdir: ../repo/.git/worktrees/feature-wt\r\n",
        )
        .unwrap();
        fs::write(wt_gitdir.join("commondir"), "../..\r\n").unwrap();
        fs::write(wt_gitdir.join("HEAD"), "ref: refs/heads/wt-branch\n").unwrap();

        let info = resolve(&wt_checkout, GitOptions::default()).unwrap();
        assert_eq!(info.head, GitHead::Branch("wt-branch".to_string()));
        assert_eq!(info.worktree.as_deref(), Some("feature-wt"));
    }

    #[test]
    fn resolves_submodule_git_file() {
        let tmp = tempfile::tempdir().unwrap();
        let mod_git = tmp.path().join(".git").join("modules").join("sub");
        let sub_dir = tmp.path().join("sub");
        fs::create_dir_all(&mod_git).unwrap();
        fs::create_dir_all(&sub_dir).unwrap();
        fs::write(sub_dir.join(".git"), "gitdir: ../.git/modules/sub\n").unwrap();
        fs::write(mod_git.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        let info = resolve(&sub_dir, GitOptions::default()).unwrap();
        assert_eq!(info.head, GitHead::Branch("main".to_string()));
        assert_eq!(info.worktree, None);
    }

    #[test]
    fn detached_head_modes_and_packed_refs_peeled_tags() {
        let tmp = tempfile::tempdir().unwrap();
        let gitdir = tmp.path().join(".git");
        fs::create_dir_all(&gitdir).unwrap();
        fs::write(gitdir.join("HEAD"), format!("{SAMPLE_OID}\n")).unwrap();
        fs::write(
            gitdir.join("packed-refs"),
            format!(
                "# pack-refs with: peeled fully-peeled sorted\n\
                 {ANNOTATED_TAG_OID} refs/tags/v0.1.0\n\
                 ^{SAMPLE_OID}\n"
            ),
        )
        .unwrap();

        let sha_info = resolve(
            tmp.path(),
            GitOptions {
                detached: DetachedMode::Sha,
                show_state: false,
            },
        )
        .unwrap();
        assert_eq!(
            sha_info.head,
            GitHead::Detached {
                short_sha: "0123456".to_string(),
                tag: None,
            }
        );

        let tag_info = resolve(
            tmp.path(),
            GitOptions {
                detached: DetachedMode::TagOrSha,
                show_state: false,
            },
        )
        .unwrap();
        assert_eq!(
            tag_info.head,
            GitHead::Detached {
                short_sha: "0123456".to_string(),
                tag: Some("v0.1.0".to_string()),
            }
        );

        let hidden = resolve(
            tmp.path(),
            GitOptions {
                detached: DetachedMode::Hide,
                show_state: false,
            },
        );
        assert_eq!(hidden, None);
    }

    #[test]
    fn detached_head_resolves_namespaced_loose_tag_and_repo_state() {
        let tmp = tempfile::tempdir().unwrap();
        let gitdir = tmp.path().join(".git");
        let tag_dir = gitdir.join("refs").join("tags").join("release");
        fs::create_dir_all(&tag_dir).unwrap();
        fs::write(gitdir.join("HEAD"), format!("{SAMPLE_OID}\n")).unwrap();
        fs::write(tag_dir.join("v1.0.0"), format!("{SAMPLE_OID}\n")).unwrap();
        fs::write(gitdir.join("MERGE_HEAD"), format!("{SAMPLE_OID}\n")).unwrap();

        let info = resolve(
            tmp.path(),
            GitOptions {
                detached: DetachedMode::TagOrSha,
                show_state: true,
            },
        )
        .unwrap();
        assert_eq!(
            info.head,
            GitHead::Detached {
                short_sha: "0123456".to_string(),
                tag: Some("release/v1.0.0".to_string()),
            }
        );
        assert_eq!(info.state, Some(RepoState::Merge));
    }

    #[test]
    fn returns_none_outside_git_repo() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(resolve(tmp.path(), GitOptions::default()), None);
    }

    #[test]
    fn packed_refs_tolerates_non_utf8_lines_before_matching_tag() {
        let tmp = tempfile::tempdir().unwrap();
        let gitdir = tmp.path().join(".git");
        fs::create_dir_all(&gitdir).unwrap();
        fs::write(gitdir.join("HEAD"), format!("{SAMPLE_OID}\n")).unwrap();

        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb refs/heads/\xff\xfe\n");
        bytes.extend_from_slice(format!("{SAMPLE_OID} refs/tags/v2.0.0\n").as_bytes());
        fs::write(gitdir.join("packed-refs"), bytes).unwrap();

        let info = resolve(
            tmp.path(),
            GitOptions {
                detached: DetachedMode::TagOrSha,
                show_state: false,
            },
        )
        .unwrap();
        assert_eq!(
            info.head,
            GitHead::Detached {
                short_sha: "0123456".to_string(),
                tag: Some("v2.0.0".to_string()),
            }
        );
    }

    #[test]
    fn normalize_lexical_collapses_dots_and_preserves_roots() {
        assert_eq!(normalize_lexical(Path::new(".")), PathBuf::from("."));
        assert_eq!(
            normalize_lexical(Path::new("a/./b/../c")),
            PathBuf::from("a/c")
        );
        assert_eq!(
            normalize_lexical(Path::new("/a/b/../..")),
            PathBuf::from("/")
        );
        assert_eq!(normalize_lexical(Path::new("../a")), PathBuf::from("../a"));
    }

    #[test]
    fn sanitizes_escape_sequences_in_branch_name() {
        let tmp = tempfile::tempdir().unwrap();
        let gitdir = tmp.path().join(".git");
        fs::create_dir_all(&gitdir).unwrap();
        fs::write(
            gitdir.join("HEAD"),
            "ref: refs/heads/evil\x1b]52;c;abc\x07\u{202e}branch\n",
        )
        .unwrap();

        let info = resolve(tmp.path(), GitOptions::default()).unwrap();
        match info.head {
            GitHead::Branch(name) => {
                assert!(!name.contains('\x1b'));
                assert!(!name.contains('\x07'));
                assert!(!name.contains('\u{202e}'));
            }
            other => panic!("expected branch, got {other:?}"),
        }
    }
}
