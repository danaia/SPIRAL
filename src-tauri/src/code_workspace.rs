use crate::{err, App, Result};
use rustix::{
    fd::OwnedFd,
    fs::{self, Dir, FileType, Mode, OFlags},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fs::File,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    sync::Mutex,
};
use uuid::Uuid;

const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
static SAVE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Serialize)]
pub(crate) struct Entry {
    name: String,
    directory: bool,
}

#[derive(Serialize)]
pub(crate) struct CodeFile {
    text: String,
    revision: String,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum SaveResult {
    Saved { revision: String },
    Changed,
}

fn directory(root: &Path, relative: &Path) -> Result<OwnedFd> {
    if !root.is_absolute() || root.parent().is_none() {
        return Err("Choose a work folder to open its code.".into());
    }
    let mut parent = fs::open(root, DIRECTORY, Mode::empty()).map_err(err)?;
    // Resolve each component relative to the open directory so links cannot
    // redirect reads or writes outside the workspace.
    for component in relative.components() {
        parent = fs::openat(
            &parent,
            component_name(component)?,
            DIRECTORY,
            Mode::empty(),
        )
        .map_err(err)?;
    }
    Ok(parent)
}

fn component_name(component: Component<'_>) -> Result<&OsStr> {
    match component {
        Component::Normal(name) if name != ".git" => Ok(name),
        _ => Err("Invalid project path.".into()),
    }
}

fn file_parent(root: &Path, relative: &Path) -> Result<(OwnedFd, PathBuf)> {
    let name = component_name(relative.components().next_back().ok_or("Choose a file.")?)?;
    let parent = relative.parent().ok_or("Invalid project path.")?;
    Ok((directory(root, parent)?, name.into()))
}

fn list(root: &Path, relative: &Path) -> Result<Vec<Entry>> {
    let folder = directory(root, relative)?;
    let mut entries = Vec::new();
    for entry in Dir::read_from(&folder).map_err(err)? {
        let entry = entry.map_err(err)?;
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if matches!(name, "." | ".." | ".git") || name.starts_with(".spiral-save-") {
            continue;
        }
        let kind = match entry.file_type() {
            FileType::Unknown => match fs::statat(&folder, name, fs::AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) => FileType::from_raw_mode(stat.st_mode),
                Err(rustix::io::Errno::NOENT) => continue,
                Err(error) => return Err(err(error)),
            },
            kind => kind,
        };
        if matches!(kind, FileType::Directory | FileType::RegularFile) {
            entries.push(Entry {
                name: name.into(),
                directory: kind == FileType::Directory,
            });
        }
    }
    entries.sort_unstable_by(|a, b| {
        b.directory
            .cmp(&a.directory)
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

fn read_bytes(parent: &OwnedFd, name: &Path) -> Result<(Vec<u8>, u32)> {
    let fd = fs::openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(err)?;
    let file = File::from(fd);
    let metadata = file.metadata().map_err(err)?;
    if !metadata.is_file() {
        return Err("Only regular files can be edited.".into());
    }
    if metadata.len() > MAX_FILE_BYTES as u64 {
        return Err("The editor supports text files up to 2 MiB.".into());
    }
    let mut bytes = Vec::new();
    file.take((MAX_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err("The editor supports text files up to 2 MiB.".into());
    }
    Ok((bytes, metadata.mode()))
}

fn revision(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn read(root: &Path, path: &Path, known_revision: Option<String>) -> Result<Option<CodeFile>> {
    let (parent, name) = file_parent(root, path)?;
    let (bytes, _) = read_bytes(&parent, &name)?;
    let revision = revision(&bytes);
    if known_revision.as_deref() == Some(&revision) {
        return Ok(None);
    }
    let text = String::from_utf8(bytes).map_err(|_| "This file is not UTF-8 text.")?;
    if text.contains('\0') {
        return Err("This file is not UTF-8 text.".into());
    }
    Ok(Some(CodeFile { text, revision }))
}

fn save(root: &Path, path: &Path, text: &str, expected: &str) -> Result<SaveResult> {
    if text.len() > MAX_FILE_BYTES || text.contains('\0') {
        return Err("The editor supports UTF-8 text files up to 2 MiB.".into());
    }
    let _guard = SAVE_LOCK.lock().map_err(err)?;
    let (parent, name) = file_parent(root, path)?;
    let (before, mode) = read_bytes(&parent, &name)?;
    if revision(&before) != expected {
        return Ok(SaveResult::Changed);
    }

    let temporary = format!(".spiral-save-{}", Uuid::new_v4());
    let fd = fs::openat(
        &parent,
        temporary.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )
    .map_err(err)?;
    let result = (|| {
        let mut file = File::from(fd);
        file.write_all(text.as_bytes()).map_err(err)?;
        file.set_permissions(std::fs::Permissions::from_mode(mode & 0o777))
            .map_err(err)?;
        file.sync_all().map_err(err)?;
        // Agents and file watchers can also write while the editor is open.
        let (current, current_mode) = read_bytes(&parent, &name)?;
        if current != before || current_mode != mode {
            return Ok(SaveResult::Changed);
        }
        fs::renameat(&parent, temporary.as_str(), &parent, &name).map_err(err)?;
        Ok(SaveResult::Saved {
            revision: revision(text.as_bytes()),
        })
    })();
    if !matches!(result, Ok(SaveResult::Saved { .. })) {
        let _ = fs::unlinkat(&parent, temporary.as_str(), fs::AtFlags::empty());
    }
    result
}

#[tauri::command]
pub(crate) async fn open_code_project(
    app: tauri::State<'_, App>,
    folder: String,
) -> Result<PathBuf> {
    let folder = if let Some(run) = app.active()? {
        run.folder
    } else {
        if folder.trim().is_empty() {
            return Err("Choose a work folder in Run setup to open its code.".into());
        }
        PathBuf::from(folder)
    };
    tauri::async_runtime::spawn_blocking(move || {
        let root = folder
            .canonicalize()
            .map_err(|error| format!("Could not open work folder: {error}"))?;
        directory(&root, Path::new(""))?;
        Ok(root)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub(crate) async fn list_code_directory(root: PathBuf, path: PathBuf) -> Result<Vec<Entry>> {
    tauri::async_runtime::spawn_blocking(move || list(&root, &path))
        .await
        .map_err(err)?
}

#[tauri::command]
pub(crate) async fn read_code_file(
    root: PathBuf,
    path: PathBuf,
    known_revision: Option<String>,
) -> Result<Option<CodeFile>> {
    tauri::async_runtime::spawn_blocking(move || read(&root, &path, known_revision))
        .await
        .map_err(err)?
}

#[tauri::command]
pub(crate) async fn save_code_file(
    root: PathBuf,
    path: PathBuf,
    text: String,
    revision: String,
) -> Result<SaveResult> {
    tauri::async_runtime::spawn_blocking(move || save(&root, &path, &text, &revision))
        .await
        .map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn saves_text_atomically_and_rejects_stale_versions() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path();
        let path = Path::new("run.sh");
        let file = root.join(path);
        fs::write(&file, "#!/bin/sh\r\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o744)).unwrap();
        let initial = read(root, path, None).unwrap().unwrap();
        assert!(read(root, path, Some(initial.revision.clone()))
            .unwrap()
            .is_none());

        let text = "#!/bin/sh\r\necho ready\r\n";
        assert!(matches!(
            save(root, path, text, &initial.revision).unwrap(),
            SaveResult::Saved { .. }
        ));
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o744);

        assert!(matches!(
            save(root, path, "stale", &initial.revision).unwrap(),
            SaveResult::Changed
        ));
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }

    #[test]
    fn blocks_symlinks_parent_paths_and_binary_files() {
        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = workspace.path();
        fs::write(outside.path().join("file"), "outside").unwrap();
        symlink(outside.path(), root.join("link")).unwrap();
        symlink(outside.path().join("file"), root.join("direct")).unwrap();
        fs::write(root.join("binary"), b"header\x00").unwrap();
        fs::create_dir(root.join(".git")).unwrap();

        let paths = list(root, Path::new("")).unwrap();
        assert_eq!(
            paths
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["binary"]
        );
        for invalid in ["link/file", "direct", "../file", ".git/config", "binary"] {
            assert!(read(root, Path::new(invalid), None).is_err(), "{invalid}");
        }
        assert!(save(root, Path::new("link/file"), "edit", &revision(b"outside")).is_err());
        assert_eq!(
            fs::read_to_string(outside.path().join("file")).unwrap(),
            "outside"
        );
    }
}
