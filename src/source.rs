//! What goes into a build of the code in a folder: a copy without what `.gitignore` names, without the
//! history of Git, and without env files, which hold secrets that an image would keep.

use std::fs::Permissions;
use std::io;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use thiserror::Error;

use crate::code_file::{self, CodeFile};
use crate::units::Bytes;

pub use crate::code_file::FileError as CodeFileError;

/// The most that is copied. More is nearly always something that `.gitignore` should name.
pub(crate) const MOST: Bytes = Bytes(1_000_000_000);
/// The usual Dockerfile at the top of the code.
pub(crate) const DOCKERFILE: &str = "Dockerfile";

/// Why the folder cannot be built.
#[derive(Debug, Error)]
pub enum SourceError {
    /// There is no such folder.
    #[error("{0} is not a folder")]
    NoFolder(PathBuf),
    /// The default Dockerfile was left out of the copy.
    #[error("the top-level Dockerfile was left out of the copied code; check .gitignore and keep the Dockerfile and any file it links to")]
    LeftOutDockerfile,
    /// A stage cannot be selected without a Dockerfile.
    #[error(
        "orcargo.app.yaml: `build.target` needs a Dockerfile; add one or remove `build.target`"
    )]
    TargetWithoutDockerfile,
    /// The code settings could not be used.
    #[error(transparent)]
    CodeSettings(#[from] CodeFileError),
    /// The copy would hold itself.
    #[error("{0} holds the data folder of the panel; give the folder of the app alone")]
    HoldsPanel(PathBuf),
    /// Too much.
    #[error("the folder holds more than {MOST}; name in `.gitignore` what a build does not need")]
    TooLarge,
    /// The rules or a folder cannot be read.
    #[error("cannot read the folder: {0}")]
    Walk(#[from] ignore::Error),
    /// A file cannot be read or copied.
    #[error("cannot copy {path}: {source}")]
    File {
        /// The file.
        path: PathBuf,
        /// What went wrong.
        source: io::Error,
    },
}

/// What was copied.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Taken {
    /// How many files.
    pub files: u64,
    /// Their size.
    pub bytes: u64,
    /// The env files that stayed behind, by their place in the folder.
    pub left_out: Vec<String>,
}

/// Whether a file of this name holds settings of one machine. An example of them holds none.
fn is_env(name: &str) -> bool {
    name == ".env"
        || name == ".envrc"
        || (name.starts_with(".env.") && !matches!(name, ".env.example" | ".env.sample"))
}

/// Whether the folder can be built at all, before anything is made for it.
///
/// # Errors
/// When it is no folder, its settings are invalid, or a Dockerfile it names is missing.
pub fn check(from: &Path) -> Result<(), SourceError> {
    if !from.is_dir() {
        return Err(SourceError::NoFolder(from.to_owned()));
    }
    settings_in(from).map(drop)
}

/// Whether the rules of `.gitignore` in the folders above count too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Above {
    /// Inside a repository, as in Git.
    InRepository,
    /// Never: what is above has nothing to do with the code.
    Never,
}

/// Copies the folder into the empty folder `to`, which must be private.
///
/// # Errors
/// Why it cannot be built, or not be copied. What was copied until then stays.
pub fn copy(from: &Path, to: &Path, above: Above) -> Result<Taken, SourceError> {
    copy_with_settings(from, to, above).map(|(taken, _)| taken)
}

/// Copies the code and validates its settings in the copy.
pub(crate) fn copy_with_settings(
    from: &Path,
    to: &Path,
    above: Above,
) -> Result<(Taken, Option<CodeFile>), SourceError> {
    let from = from
        .canonicalize()
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| SourceError::NoFolder(from.to_owned()))?;
    if to.canonicalize().map_err(at(to))?.starts_with(&from) {
        return Err(SourceError::HoldsPanel(from));
    }
    // The rules above the folder count only inside a repository: the one of a home folder can name everything.
    let in_repository =
        above == Above::InRepository && from.ancestors().any(|folder| folder.join(".git").exists());
    let walk = WalkBuilder::new(&from)
        .standard_filters(false)
        .git_ignore(true)
        .require_git(false)
        .parents(in_repository)
        .filter_entry(|entry| entry.depth() == 0 || entry.file_name() != ".git")
        .build();
    let mut taken = Taken::default();
    for entry in walk {
        let entry = entry?;
        let Ok(place) = entry.path().strip_prefix(&from) else {
            continue;
        };
        let Some(kind) = entry.file_type().filter(|_| entry.depth() > 0) else {
            continue;
        };
        let target = to.join(place);
        if kind.is_dir() {
            make_folder(&target)?;
        } else if entry.file_name().to_str().is_some_and(is_env) {
            taken.left_out.push(place.display().to_string());
        } else if kind.is_symlink() {
            // The link itself: one that leads out of the folder leads nowhere in the build.
            let leads = std::fs::read_link(entry.path()).map_err(at(entry.path()))?;
            std::os::unix::fs::symlink(leads, &target).map_err(at(&target))?;
            taken.files = taken.files.saturating_add(1);
        } else if kind.is_file() {
            let left = MOST.0.saturating_sub(taken.bytes);
            let bytes = copy_file(entry.path(), &target, left)?;
            taken.files = taken.files.saturating_add(1);
            taken.bytes = taken.bytes.saturating_add(bytes);
        }
    }
    taken.left_out.sort();
    let original = from.join(DOCKERFILE);
    let copied = to.join(DOCKERFILE);
    if (original.symlink_metadata().is_ok() && copied.symlink_metadata().is_err())
        || (original.is_file() && !copied.is_file())
    {
        return Err(SourceError::LeftOutDockerfile);
    }
    let settings = settings_in(to)?;
    Ok((taken, settings))
}

fn settings_in(code: &Path) -> Result<Option<CodeFile>, SourceError> {
    let settings = code_file::read(code)?;
    if let Some(file) = settings.as_ref().and_then(|file| file.dockerfile.as_ref()) {
        let root = code.canonicalize().map_err(at(code))?;
        let kept = root
            .join(file.as_str())
            .canonicalize()
            .is_ok_and(|path| path.starts_with(&root) && path.is_file());
        if !kept {
            return Err(CodeFileError::MissingDockerfile.into());
        }
    } else if settings
        .as_ref()
        .is_some_and(|file| !file.target().is_empty())
        && !code.join(DOCKERFILE).is_file()
    {
        return Err(SourceError::TargetWithoutDockerfile);
    }
    Ok(settings)
}

fn make_folder(path: &Path) -> Result<(), SourceError> {
    std::fs::create_dir(path)
        .and_then(|()| std::fs::set_permissions(path, Permissions::from_mode(0o755)))
        .map_err(at(path))
}

/// Copies one file of at most `most` bytes. As in Git, only whether it can be run is kept of its rights, so the
/// image is the same whoever builds it.
fn copy_file(from: &Path, to: &Path, most: u64) -> Result<u64, SourceError> {
    let file = std::fs::File::open(from).map_err(at(from))?;
    let runs = file.metadata().map_err(at(from))?.permissions().mode() & 0o100 != 0;
    let mode = if runs { 0o755 } else { 0o644 };
    let mut target = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(to)
        .map_err(at(to))?;
    let mut limited = io::Read::take(file, most.saturating_add(1));
    let bytes = io::copy(&mut limited, &mut target).map_err(at(from))?;
    if bytes > most {
        return Err(SourceError::TooLarge);
    }
    target
        .set_permissions(Permissions::from_mode(mode))
        .map_err(at(to))?;
    Ok(bytes)
}

fn at(path: &Path) -> impl FnOnce(io::Error) -> SourceError + '_ {
    |source| SourceError::File {
        path: path.to_owned(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let path =
                std::env::temp_dir().join(format!("orcargo-source-{}-{name}", std::process::id()));
            std::fs::create_dir_all(path.join("private/copy")).unwrap();
            let folder = Self(path);
            for (file, text) in files {
                let file = folder.app().join(file);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, text).unwrap();
            }
            folder
        }

        fn app(&self) -> PathBuf {
            self.0.join("code/app")
        }

        fn copy(&self) -> Result<Taken, SourceError> {
            copy(
                &self.app(),
                &self.0.join("private/copy"),
                Above::InRepository,
            )
        }

        /// The files of the copy, by their place.
        fn copied(&self) -> Vec<String> {
            let root = self.0.join("private/copy");
            let mut found: Vec<_> = WalkBuilder::new(&root)
                .standard_filters(false)
                .build()
                .map(Result::unwrap)
                .filter(|entry| !entry.file_type().unwrap().is_dir())
                .map(|entry| {
                    let place = entry.path().strip_prefix(&root).unwrap();
                    place.display().to_string()
                })
                .collect();
            found.sort();
            found
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn secrets_history_and_what_gitignore_names_stay_behind() {
        let folder = Folder::new(
            "rules",
            &[
                ("Dockerfile", "FROM scratch"),
                (".gitignore", "node_modules/\n*.log\n!keep.log\n"),
                (".git/config", "[remote]"),
                (".env", "TOKEN=x"),
                (".env.production", "TOKEN=x"),
                (".env.example", "TOKEN="),
                ("api/.env", "TOKEN=x"),
                ("api/.gitignore", "made\n"),
                ("api/made", "x"),
                ("api/main.py", "x"),
                ("made", "x"),
                ("node_modules/a/index.js", "x"),
                ("debug.log", "x"),
                ("keep.log", "x"),
                (".hidden", "x"),
            ],
        );
        let taken = folder.copy().unwrap();
        assert_eq!(
            folder.copied(),
            [
                ".env.example",
                ".gitignore",
                ".hidden",
                "Dockerfile",
                "api/.gitignore",
                "api/main.py",
                "keep.log",
                "made"
            ]
        );
        assert_eq!(taken.left_out, [".env", ".env.production", "api/.env"]);
        assert_eq!(taken.files, 8);
    }

    #[test]
    fn rules_above_the_folder_count_only_inside_a_repository() {
        let folder = Folder::new("above", &[("Dockerfile", "x"), ("dist/a", "x")]);
        std::fs::write(folder.0.join("code/.gitignore"), "*\n").unwrap();
        folder.copy().unwrap();
        assert_eq!(folder.copied(), ["Dockerfile", "dist/a"]);
        std::fs::remove_dir_all(folder.0.join("private/copy")).unwrap();
        std::fs::create_dir(folder.0.join("private/copy")).unwrap();
        std::fs::write(folder.0.join("code/.gitignore"), "dist\n").unwrap();
        std::fs::create_dir(folder.0.join("code/.git")).unwrap();
        folder.copy().unwrap();
        assert_eq!(folder.copied(), ["Dockerfile"]);
        let other = folder.0.join("private/other");
        std::fs::create_dir(&other).unwrap();
        copy(&folder.app(), &other, Above::Never).unwrap();
        assert!(
            other.join("dist/a").is_file(),
            "the rules above do not count"
        );
    }

    #[test]
    fn links_stay_links_and_only_the_right_to_run_is_kept() {
        let folder = Folder::new("links", &[("Dockerfile", "x"), ("run.sh", "x")]);
        let app = folder.app();
        std::fs::set_permissions(app.join("run.sh"), Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(app.join("Dockerfile"), Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", app.join("out")).unwrap();
        folder.copy().unwrap();
        let copy = folder.0.join("private/copy");
        assert_eq!(
            std::fs::read_link(copy.join("out")).unwrap(),
            Path::new("/etc/passwd")
        );
        let mode = |name: &str| {
            let found = std::fs::metadata(copy.join(name)).unwrap();
            found.permissions().mode() & 0o777
        };
        assert_eq!((mode("run.sh"), mode("Dockerfile")), (0o755, 0o644));
    }

    #[test]
    fn the_named_dockerfile_is_checked_in_the_copy() {
        let settings = "version: 1\nbuild: {dockerfile: docker/Webfile}";
        let folder = Folder::new(
            "chosen",
            &[(code_file::FILE, settings), ("docker/Webfile", "x")],
        );
        check(&folder.app()).unwrap();
        assert_eq!(folder.copy().unwrap().files, 2);
        let ignored = Folder::new(
            "ignored-dockerfile",
            &[
                (code_file::FILE, settings),
                ("docker/Webfile", "x"),
                (".gitignore", "docker/Webfile"),
            ],
        );
        let error = ignored.copy().unwrap_err().to_string();
        assert!(error.contains("build.dockerfile") && error.contains(".gitignore"));

        let missing = Folder::new("missing-dockerfile", &[(code_file::FILE, settings)]);
        assert!(matches!(
            check(&missing.app()),
            Err(SourceError::CodeSettings(CodeFileError::MissingDockerfile))
        ));
        let linked = Folder::new(
            "linked-dockerfile",
            &[(code_file::FILE, settings), ("docker/Realfile", "x")],
        );
        std::os::unix::fs::symlink("Realfile", linked.app().join("docker/Webfile")).unwrap();
        linked.copy().unwrap();
        let outside = Folder::new(
            "outside-dockerfile",
            &[(code_file::FILE, settings), ("docker/.keep", "x")],
        );
        let outside_file = outside.0.join("outside");
        std::fs::write(&outside_file, "x").unwrap();
        std::os::unix::fs::symlink(outside_file, outside.app().join("docker/Webfile")).unwrap();
        assert!(matches!(
            outside.copy(),
            Err(SourceError::CodeSettings(CodeFileError::MissingDockerfile))
        ));
    }

    #[test]
    fn a_dockerfile_left_out_of_the_copy_and_a_stage_without_one_are_refused() {
        let ignored = Folder::new(
            "ignored-default",
            &[("Dockerfile", "x"), (".gitignore", "Dockerfile")],
        );
        assert!(matches!(
            ignored.copy(),
            Err(SourceError::LeftOutDockerfile)
        ));
        let target = Folder::new(
            "stage-without-file",
            &[(code_file::FILE, "version: 1\nbuild: {target: web}")],
        );
        assert!(matches!(
            check(&target.app()),
            Err(SourceError::TargetWithoutDockerfile)
        ));
        assert!(matches!(
            target.copy(),
            Err(SourceError::TargetWithoutDockerfile)
        ));
    }

    #[test]
    fn the_code_file_is_a_small_regular_file_at_the_top() {
        let folder = Folder::new(
            "linked-settings",
            &[("Dockerfile", "x"), ("answers", "version: 1")],
        );
        std::os::unix::fs::symlink("answers", folder.app().join(code_file::FILE)).unwrap();
        assert!(matches!(
            folder.copy(),
            Err(SourceError::CodeSettings(CodeFileError::NotRegular))
        ));
        let folder = Folder::new(
            "large-settings",
            &[("Dockerfile", "x"), (code_file::FILE, &" ".repeat(65_537))],
        );
        assert!(matches!(
            folder.copy(),
            Err(SourceError::CodeSettings(CodeFileError::Large))
        ));
        let folder = Folder::new(
            "directory-settings",
            &[
                ("Dockerfile", "x"),
                ("orcargo.app.yaml/answers", "version: 1"),
            ],
        );
        assert!(matches!(
            folder.copy(),
            Err(SourceError::CodeSettings(CodeFileError::NotRegular))
        ));
    }

    #[test]
    fn a_folder_that_cannot_be_built_is_refused() {
        let invalid = Folder::new(
            "bad-settings",
            &[
                ("Dockerfile", "FROM scratch"),
                (code_file::FILE, "version: 1\nstart: []"),
            ],
        );
        assert!(matches!(
            check(&invalid.app()),
            Err(SourceError::CodeSettings(CodeFileError::Key("start", _)))
        ));
        let folder = Folder::new("wrong", &[("main.py", "x")]);
        check(&folder.app()).unwrap();
        assert_eq!(folder.copy().unwrap().files, 1);
        let missing = copy(
            &folder.0.join("none"),
            &folder.0.join("private"),
            Above::Never,
        );
        assert!(matches!(missing, Err(SourceError::NoFolder(_))));
        let itself = copy(&folder.0, &folder.0.join("private"), Above::Never);
        assert!(matches!(itself, Err(SourceError::HoldsPanel(_))));
        let from = folder.app().join("main.py");
        let large = copy_file(&from, &folder.0.join("private/large"), 0);
        assert!(matches!(large, Err(SourceError::TooLarge)));
    }
}
