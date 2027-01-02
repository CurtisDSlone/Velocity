//! Native development snapshots. A tree is a sorted manifest of file IDs and modes.
// file-kw: source tree snapshot manifest blob working copy restore
use super::{Result, text};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Write},
    path::{Component, Path, PathBuf},
};
use velocity_store::{Object, ObjectId, ObjectKind, Store};

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub(super) struct Source {
    pub root: PathBuf,
    tree: String,
    #[serde(default)]
    format: Option<String>,
    // History from the prototype remains readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    git_commit: Option<String>,
}
const FORMAT: &str = "velocity-source-v1";
impl Source {
    pub fn native(&self) -> bool {
        self.format.as_deref() == Some(FORMAT)
    }

    /// Automatic recovery is restricted to modified, existing Rust inputs.
    /// Additions, removals, mode changes and configuration need separate decisions.
    pub(super) fn modified(&self, store: &Store, prior: &Self) -> Result<Vec<String>> {
        if self.root != prior.root || !self.native() || !prior.native() {
            return Ok(vec![]);
        }
        let old = prior.manifest(store)?;
        let mut paths = Vec::new();
        for (name, current) in self.manifest(store)? {
            let path = Path::new(&name);
            if path.extension().is_none_or(|ext| ext != "rs")
                || path.ends_with("build.rs")
                || path.iter().any(|s| {
                    s == "tests" || s == "policies" || s.to_string_lossy().starts_with('.')
                })
            {
                continue;
            }
            if old
                .get(&name)
                .is_some_and(|prev| prev.mode == current.mode && prev.blob != current.blob)
            {
                paths.push(name)
            }
        }
        Ok(paths)
    }

    fn manifest(&self, store: &Store) -> Result<Manifest> {
        if !self.native() {
            return Err("legacy snapshot has no native source objects. Run checkpoint to start native recovery history".into());
        }
        let id = ObjectId::from_hex(&self.tree).map_err(text)?;
        serde_json::from_slice(&load(store, &id, ObjectKind::SourceTree)?).map_err(text)
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Entry {
    blob: ObjectId,
    mode: u32,
}
type Manifest = BTreeMap<String, Entry>;

fn load(store: &Store, id: &ObjectId, kind: ObjectKind) -> Result<Vec<u8>> {
    let object = store.get(id).map_err(text)?;
    if object.kind != kind {
        return Err(format!("expected {kind:?} for {}", id.as_str()));
    }
    Ok(object.payload)
}

fn mode(meta: &fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o777
    }
    #[cfg(not(unix))]
    {
        u32::from(meta.permissions().readonly())
    }
}

fn excluded(path: &Path) -> bool {
    path.iter().any(|p| {
        let name = p.to_string_lossy().to_ascii_lowercase();
        name.starts_with(".env")
            || matches!(
                name.as_str(),
                ".velocity-store"
                    | "target"
                    | ".git"
                    | ".hg"
                    | ".svn"
                    | "node_modules"
                    | "source.git"
            )
    })
}

fn eligible(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|s| s.to_str()),
        Some("rs" | "toml" | "yaml" | "yml" | "json" | "lock" | "md" | "txt" | "sh" | "py")
    )
}

pub(super) struct Trees {
    root: PathBuf,
    directory: PathBuf,
}
impl Trees {
    pub fn open(dir: &str, base: &Path) -> Result<Self> {
        let base = base.canonicalize().map_err(text)?;
        let mut root = base.clone();
        for ancestor in base.ancestors() {
            let manifest = ancestor.join("Cargo.toml");
            if manifest.is_file() {
                let contents = fs::read_to_string(&manifest).map_err(text)?;
                if contents
                    .parse::<toml::Value>()
                    .is_ok_and(|v| v.get("workspace").is_some())
                {
                    root = ancestor.to_owned();
                    break;
                }
            }
        }
        let directory = Path::new(dir).canonicalize().map_err(text)?;
        if root.starts_with(&directory) {
            return Err("store must not contain the source root".into());
        }
        Ok(Self { root, directory })
    }

    pub fn snapshot(&self, store: &Store) -> Result<Source> {
        let mut manifest = Manifest::new();
        let mut builder = ignore::WalkBuilder::new(&self.root);
        let dir = self.directory.clone();
        let base = self.root.clone();
        builder
            .hidden(false)
            .parents(false)
            .require_git(false)
            .git_global(false)
            .git_exclude(false)
            .add_custom_ignore_filename(".velocityignore")
            .filter_entry(move |entry| {
                entry.path() != dir && !excluded(entry.path().strip_prefix(&base).unwrap())
            });
        for item in builder.build() {
            let file = item.map_err(text)?;
            if let Some(error) = file.error() {
                return Err(text(error));
            }
            let path = file.path();
            if file.file_type().is_some_and(|ty| ty.is_dir()) || !eligible(path) {
                continue;
            }
            let relative = path
                .strip_prefix(&self.root)
                .map_err(text)?
                .to_str()
                .ok_or("non-UTF-8 source path")?;
            let meta = path.symlink_metadata().map_err(text)?;
            if !meta.is_file() {
                return Err(format!(
                    "cannot snapshot symlink or special file {relative}"
                ));
            }
            let blob = store
                .put(&Object {
                    kind: ObjectKind::SourceBlob,
                    payload: fs::read(path).map_err(text)?,
                })
                .map_err(|e| format!("{relative}: {e}"))?;
            manifest.insert(
                relative.to_owned(),
                Entry {
                    blob,
                    mode: mode(&meta),
                },
            );
        }
        let tree = store
            .put(&Object {
                kind: ObjectKind::SourceTree,
                payload: serde_json::to_vec(&manifest).map_err(text)?,
            })
            .map_err(text)?;
        Ok(Source {
            root: self.root.clone(),
            tree: tree.as_str().into(),
            format: Some(FORMAT.into()),
            git_commit: None,
        })
    }

    // Validate the live path independently of ignore rules. An ignored file can
    // still conflict with a restore that would create a file at the same path.
    fn check(&self, name: &str, expected: Option<&Entry>) -> Result<PathBuf> {
        let relative = Path::new(name);
        let path = self.root.join(relative);
        if !eligible(relative)
            || excluded(relative)
            || path.starts_with(&self.directory)
            || relative
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(format!("invalid checkpoint path {name}"));
        }
        let mut cursor = self.root.clone();
        for part in relative.components() {
            cursor.push(part);
            match cursor.symlink_metadata() {
                Ok(meta) if meta.is_symlink() || (cursor != path && !meta.is_dir()) => {
                    return Err(format!("unsafe restore path {name}"));
                }
                Ok(meta) if cursor == path && !meta.is_file() => {
                    return Err(format!("special file at {name}"));
                }
                Ok(_) => (),
                Err(e) if e.kind() == ErrorKind::NotFound => break,
                Err(e) => return Err(text(e)),
            }
        }
        let current = if path.try_exists().map_err(text)? {
            let blob = Object {
                kind: ObjectKind::SourceBlob,
                payload: fs::read(&path).map_err(text)?,
            }
            .id();
            Some(Entry {
                blob,
                mode: mode(&path.metadata().map_err(text)?),
            })
        } else {
            None
        };
        if current.as_ref() != expected {
            return Err(format!(
                "restore conflict: {name} changed since the latest checkpoint"
            ));
        }
        Ok(path)
    }

    pub fn restore(
        &self,
        store: &Store,
        from: &Source,
        to: &Source,
        apply: bool,
        selected: &[&str],
    ) -> Result<Vec<String>> {
        if from.root != self.root || to.root != self.root {
            return Err("source root differs from checkpoint".into());
        }
        let old = from.manifest(store)?;
        let new = to.manifest(store)?;
        let mut paths: BTreeSet<_> = old
            .keys()
            .chain(new.keys())
            .filter(|p| old.get(*p) != new.get(*p))
            .cloned()
            .collect();
        if !selected.is_empty() {
            for name in selected {
                if !paths.contains(*name) {
                    return Err(format!("no change for {name}"));
                }
            }
            paths.retain(|name| selected.contains(&name.as_str()));
        }
        // Check all conflicts and stage all replacement data before changing files.
        let mut staged = Vec::new();
        for name in &paths {
            let path = self.check(name, old.get(name))?;
            let mut replacement = None;
            if let Some(entry) = new.get(name) {
                let bytes = load(store, &entry.blob, ObjectKind::SourceBlob)?;
                if apply {
                    let parent = path.parent().ok_or("invalid source path")?;
                    fs::create_dir_all(parent).map_err(text)?;
                    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(text)?;
                    file.write_all(&bytes).map_err(text)?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        file.as_file()
                            .set_permissions(fs::Permissions::from_mode(entry.mode & 0o777))
                            .map_err(text)?;
                    }
                    #[cfg(not(unix))]
                    {
                        let mut permissions =
                            file.as_file().metadata().map_err(text)?.permissions();
                        permissions.set_readonly(entry.mode != 0);
                        file.as_file().set_permissions(permissions).map_err(text)?;
                    }
                    file.as_file().sync_all().map_err(text)?;
                    replacement = Some(file);
                }
            }
            if apply {
                staged.push((name, replacement))
            }
        }
        for (name, replacement) in staged {
            let path = self.check(name, old.get(name))?;
            match replacement {
                None => fs::remove_file(path).map_err(text)?,
                Some(file) if old.contains_key(name) => {
                    file.persist(path).map_err(text)?;
                }
                Some(file) => {
                    file.persist_noclobber(path).map_err(text)?;
                }
            }
        }
        Ok(paths.into_iter().collect())
    }
}
